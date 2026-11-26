//! HICPxT inflation index curve built from ZC swap breakevens.
//!
//! Conventions (EUR HICPxT ZCIS, interbank market, ISDA 2008 inflation definitions):
//! - reference index for a month = NSA HICP ex-tobacco, 3-month lag, no interpolation;
//! - a standard N-year swap starting at spot has base month = (effective month − 3)
//!   and end month = base + 12·N; its fair rate K_N satisfies
//!   E[I(end)] = I(base) · (1 + K_N)^N.
//!
//! Construction: anchor at the curve's base month (the reference month of spot-starting
//! swaps). Pillar log-levels L_N = ln I(base) + N·ln(1 + K_N). Between pillars (and
//! between the base and the first pillar) the log-index is linear in months, plus the
//! cumulative seasonal adjustment (zero at every pillar). Beyond the last pillar, the
//! last ZC rate is extended flat. Published fixings always take precedence, and the months
//! after the last one of them run from its (deseasonalised) level to the next pillar instead
//! of from the base or the previous pillar: a surprise in a published fixing fades to zero
//! there, so the quotes still reprice.

use infl_core::{Tenor, YearMonth};

use crate::{CurveError, FixingSeries, Seasonality};

/// Inflation index curve: expected index level by reference month.
#[derive(Clone, Debug, PartialEq)]
pub struct InflationCurve {
    base: YearMonth,
    base_index: f64,
    /// (tenor, ZC breakeven as decimal, annual compounding), increasing tenors.
    pillars: Vec<(Tenor, f64)>,
    seasonality: Seasonality,
    fixings: FixingSeries,
}

impl InflationCurve {
    /// `base` is the reference month of spot-starting swaps (spot month − 3). Its index
    /// level must be in `fixings`; otherwise use [`InflationCurve::with_base_index`].
    pub fn new(
        base: YearMonth,
        pillars: Vec<(Tenor, f64)>,
        seasonality: Seasonality,
        fixings: FixingSeries,
    ) -> Result<Self, CurveError> {
        let base_index = fixings.get(base).ok_or(CurveError::MissingFixing(base))?;
        Self::with_base_index(base, base_index, pillars, seasonality, fixings)
    }

    /// Like [`InflationCurve::new`] but with an explicit (possibly forecast) base level.
    pub fn with_base_index(
        base: YearMonth,
        base_index: f64,
        pillars: Vec<(Tenor, f64)>,
        seasonality: Seasonality,
        fixings: FixingSeries,
    ) -> Result<Self, CurveError> {
        if pillars.is_empty() || pillars.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(CurveError::BadPillars);
        }
        Ok(Self {
            base,
            base_index,
            pillars,
            seasonality,
            fixings,
        })
    }

    pub fn base(&self) -> YearMonth {
        self.base
    }

    pub fn base_index(&self) -> f64 {
        self.base_index
    }

    pub fn pillars(&self) -> &[(Tenor, f64)] {
        &self.pillars
    }

    pub fn fixings(&self) -> &FixingSeries {
        &self.fixings
    }

    /// Deseasonalised log-level at `k` months after the base, an unpublished month.
    fn trend_log(&self, k: i32) -> f64 {
        self.quoted_trend_log(k) + self.fixing_surprise_log(k)
    }

    /// What is left at month `k` of the last published fixing's distance from the quoted trend:
    /// all of it at the fixing, nothing from the next pillar on (both sides are linear between
    /// the two, so this is the line from the fixing to the pillar). Exactly zero, not only up
    /// to rounding, where there is nothing to condition on.
    fn fixing_surprise_log(&self, k: i32) -> f64 {
        let Some((month, level)) = self.fixings.last_up_to(self.base.add_months(k)) else {
            return 0.0;
        };
        let known = self.base.months_until(month);
        let mut after = self.pillars.iter().map(|(t, _)| t.n_months() as i32);
        let Some(next) = after.find(|km| *km > known) else {
            return 0.0;
        };
        if known <= 0 || k >= next {
            return 0.0;
        }
        let trend = level.ln() - self.seasonality.cumulative(self.base, month);
        let surprise = trend - self.quoted_trend_log(known);
        surprise * f64::from(next - k) / f64::from(next - known)
    }

    /// Same as [`Self::trend_log`], from the base level and the quotes alone.
    fn quoted_trend_log(&self, k: i32) -> f64 {
        let l0 = self.base_index.ln();
        let pts = self.pillars.iter().map(|(t, r)| {
            (
                t.n_months() as i32,
                l0 + f64::from(t.n_years()) * (1.0 + r).ln(),
            )
        });
        let mut prev = (0, l0);
        for (km, lm) in pts {
            if k <= km {
                let w = f64::from(k - prev.0) / f64::from(km - prev.0);
                return prev.1 + w * (lm - prev.1);
            }
            prev = (km, lm);
        }
        let (_, r_last) = self.pillars[self.pillars.len() - 1];
        l0 + f64::from(k) / 12.0 * (1.0 + r_last).ln()
    }

    /// Expected index level for reference month `m`: the published fixing if known,
    /// otherwise the curve forecast. Months before the base must be published.
    pub fn expected_index(&self, m: YearMonth) -> Result<f64, CurveError> {
        if let Some(v) = self.fixings.get(m) {
            return Ok(v);
        }
        let k = self.base.months_until(m);
        if k < 0 {
            return Err(CurveError::MissingFixing(m));
        }
        if k == 0 {
            return Ok(self.base_index);
        }
        Ok((self.trend_log(k) + self.seasonality.cumulative(self.base, m)).exp())
    }

    /// All pillars shifted by `d` (decimal, e.g. 0.0001 = 1 bp).
    pub fn bumped_parallel(&self, d: f64) -> Self {
        let mut c = self.clone();
        c.pillars.iter_mut().for_each(|(_, r)| *r += d);
        c
    }

    /// Pillar `i` shifted by `d`.
    pub fn bumped_pillar(&self, i: usize, d: f64) -> Self {
        let mut c = self.clone();
        c.pillars[i].1 += d;
        c
    }

    /// Curve `months` later with ZC quotes unchanged by tenor (roll-down assumption):
    /// new base = base + months, new base level = today's expectation of it.
    pub fn rolled(&self, months: i32) -> Result<Self, CurveError> {
        let new_base = self.base.add_months(months);
        let new_level = self.expected_index(new_base)?;
        Self::with_base_index(
            new_base,
            new_level,
            self.pillars.clone(),
            self.seasonality,
            self.fixings.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ym(s: &str) -> YearMonth {
        s.parse().unwrap()
    }
    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    fn curve(seas: Seasonality) -> InflationCurve {
        let fx = FixingSeries::from_pairs([(ym("2025-12"), 128.91)]);
        InflationCurve::new(
            ym("2025-12"),
            vec![(ty(1), 0.025), (ty(2), 0.022), (ty(10), 0.021)],
            seas,
            fx,
        )
        .unwrap()
    }

    #[test]
    fn golden_pillars_reprice() {
        // E[I(2035-12)] = 128.91 · 1.021^10 = 158.68798…; E[I(2026-12)] = 128.91 · 1.025 = 132.13275.
        let c = curve(Seasonality::none());
        assert!(
            (c.expected_index(ym("2035-12")).unwrap() - 128.91 * 1.021_f64.powi(10)).abs() < 1e-9
        );
        assert!((c.expected_index(ym("2026-12")).unwrap() - 132.132_75).abs() < 1e-9);
        assert!((128.91 * 1.021_f64.powi(10) - 158.687_98).abs() < 1e-5);
    }

    #[test]
    fn golden_intra_year_interpolation() {
        // 2026-06 is 6 months after base: ln I = ln 128.91 + 6/12 · ln 1.025 → 128.91 · √1.025.
        let c = curve(Seasonality::none());
        let v = c.expected_index(ym("2026-06")).unwrap();
        assert!((v - 128.91 * 1.025_f64.sqrt()).abs() < 1e-9);
        // 2027-06 between 1y and 2y pillars: geometric midpoint of 132.13275 and 128.91·1.022².
        let mid = (132.132_75_f64 * 128.91 * 1.022_f64.powi(2)).sqrt();
        assert!((c.expected_index(ym("2027-06")).unwrap() - mid).abs() < 1e-9);
    }

    #[test]
    fn golden_flat_extrapolation() {
        // 2045-12 = 20y: 128.91 · 1.021^20.
        let c = curve(Seasonality::none());
        assert!(
            (c.expected_index(ym("2045-12")).unwrap() - 128.91 * 1.021_f64.powi(20)).abs() < 1e-8
        );
    }

    #[test]
    fn golden_seasonality_shapes_but_keeps_pillars() {
        let mut raw = [0.0; 12];
        raw[0] = -0.012; // January drop, compensated elsewhere after centring
        let s = Seasonality::from_factors(raw);
        let c = curve(s);
        // Pillar unchanged.
        assert!((c.expected_index(ym("2026-12")).unwrap() - 132.132_75).abs() < 1e-9);
        // 2026-01: trend 1/12 of a year plus centred Jan factor (−0.012 + 0.001 = −0.011).
        let expected = (128.91_f64.ln() + 1.025_f64.ln() / 12.0 - 0.011).exp();
        assert!((c.expected_index(ym("2026-01")).unwrap() - expected).abs() < 1e-9);
    }

    #[test]
    fn known_fixings_override_forecast() {
        let fx = FixingSeries::from_pairs([(ym("2025-12"), 128.91), (ym("2026-01"), 128.15)]);
        let c = InflationCurve::new(ym("2025-12"), vec![(ty(1), 0.025)], Seasonality::none(), fx)
            .unwrap();
        assert!((c.expected_index(ym("2026-01")).unwrap() - 128.15).abs() < 1e-12);
        assert!(c.expected_index(ym("2025-11")).is_err());
    }

    // Published fixings used below: Eurostat HICPxT (dataset `prc_hicp_minr`, unit I15,
    // coicop18 TOT_X_TBC, geo EA; data/fixings/SOURCES.md): 2025-12 = 128.91, 2026-01 = 128.15,
    // 2026-02 = 128.98. Figures from 30-digit decimal arithmetic, outside this crate.

    fn with_fixings(fixings: &[(&str, f64)], seas: Seasonality) -> InflationCurve {
        let fx = FixingSeries::from_pairs(fixings.iter().map(|(m, v)| (ym(m), *v)));
        let pillars = vec![(ty(1), 0.025), (ty(2), 0.022)];
        InflationCurve::new(ym("2025-12"), pillars, seas, fx).unwrap()
    }

    #[test]
    fn golden_forecast_starts_from_the_last_published_fixing() {
        // The 1y pillar (2026-12) stays at ln 132.13275. January is published, so the months
        // after it run from ln 128.15 over the 11 months left:
        // 2026-02: ln 128.15 + 1/11 · (ln 132.13275 − ln 128.15) → 128.507052267182670
        // 2026-06: ln 128.15 + 5/11 · (…)                         → 129.945237303118410
        // From the base instead, February is 128.91 · 1.025^(2/12) = 129.4416.
        let c = with_fixings(
            &[("2025-12", 128.91), ("2026-01", 128.15)],
            Seasonality::none(),
        );
        let at = |m| c.expected_index(ym(m)).unwrap();
        assert!((at("2026-02") - 128.507_052_267_182_67).abs() < 1e-9);
        assert!((at("2026-06") - 129.945_237_303_118_4).abs() < 1e-9);
        assert!((at("2026-12") - 132.132_75).abs() < 1e-9);
        // Past the pillar nothing changes: geometric midpoint of the 1y and the 2y.
        let mid = (132.132_75_f64 * 128.91 * 1.022_f64.powi(2)).sqrt();
        assert!((at("2027-06") - mid).abs() < 1e-9);
    }

    #[test]
    fn golden_conditioning_compares_like_with_like_seasonally() {
        // Raw January −0.012 and June +0.006, mean −0.0005: centred −0.0115, +0.0065, others
        // +0.0005. January's surprise is measured on its deseasonalised level
        // T = ln 128.15 + 0.0115; then ln I(k) = T + (k − 1)/11 · (ln 132.13275 − T) + cum(k),
        // cum(2) = −0.0110, cum(6) = −0.0030, cum(12) = 0:
        // 2026-02 → 128.436976624676848, 2026-06 → 130.371209290064557.
        let mut raw = [0.0; 12];
        raw[0] = -0.012;
        raw[5] = 0.006;
        let c = with_fixings(
            &[("2025-12", 128.91), ("2026-01", 128.15)],
            Seasonality::from_factors(raw),
        );
        let at = |m| c.expected_index(ym(m)).unwrap();
        assert!((at("2026-02") - 128.436_976_624_676_85).abs() < 1e-9);
        assert!((at("2026-06") - 130.371_209_290_064_56).abs() < 1e-9);
        assert!((at("2026-12") - 132.132_75).abs() < 1e-9);
    }

    #[test]
    fn golden_the_latest_of_two_fixings_is_the_start() {
        // January and February out: 2026-03 = ln 128.98 + 1/10 · (ln 132.13275 − ln 128.98).
        let c = with_fixings(
            &[
                ("2025-12", 128.91),
                ("2026-01", 128.15),
                ("2026-02", 128.98),
            ],
            Seasonality::none(),
        );
        let v = c.expected_index(ym("2026-03")).unwrap();
        assert!((v - 129.291_859_832_195_62).abs() < 1e-9);
    }

    #[test]
    fn golden_a_pillar_bump_spreads_over_the_unpublished_months() {
        // 1y +1 bp: 2026-06 takes 5/11 of it, not 6/12: 129.950999688038761.
        let c = with_fixings(
            &[("2025-12", 128.91), ("2026-01", 128.15)],
            Seasonality::none(),
        );
        let v = c
            .bumped_pillar(0, 1e-4)
            .expected_index(ym("2026-06"))
            .unwrap();
        assert!((v - 129.950_999_688_038_76).abs() < 1e-9);
    }

    #[test]
    fn golden_a_fixing_on_a_pillar_month_restarts_from_it() {
        // 2026-12 published at 133.0 (the quote said 132.13275): months up to the 2y run from
        // the fixing, 2027-06 = √(133.0 · 128.91 · 1.022²), and the 2y pillar is untouched.
        let c = with_fixings(
            &[("2025-12", 128.91), ("2026-12", 133.0)],
            Seasonality::none(),
        );
        let two = 128.91 * 1.022_f64.powi(2);
        let v = c.expected_index(ym("2027-06")).unwrap();
        assert!((v - (133.0 * two).sqrt()).abs() < 1e-9);
        assert!((c.expected_index(ym("2027-12")).unwrap() - two).abs() < 1e-9);
    }
}
