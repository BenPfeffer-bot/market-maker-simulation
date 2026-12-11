//! Carry and roll-down per day of a HICPxT ZC swap.
//!
//! Convention (default awaiting the desk): the next month, as the full pricer rolls it
//! ([`infl_pricing::ZcisRisk`]), shared evenly over its calendar days, because the index of the
//! swap changes month only once a month (3-month lag, no interpolation: ISDA 2008 Inflation
//! Derivatives Definitions) and the pillars are whole months.
//!
//! - carry: the forwards are realised, so the value accretes at the discount rate,
//!   PV·(1/DF(1 month) − 1); nothing at par;
//! - roll-down: ZC quotes and discount zeros unchanged by tenor, beyond the carry.
//!
//! Carry as what a position earns if prices do not change, the roll down the curve included:
//! Koijen, Moskowitz, Pedersen and Vrugt, "Carry", Journal of Financial Economics 127(2), 2018.

use chrono::{Months, NaiveDate};
use infl_core::{Bp8, Tenor, YearMonth};
use infl_curves::{CurveError, DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::{Direction, PricingError, Zcis};

use crate::CarryRoll;

/// EUR of one mm.
const MM: f64 = 1_000_000.0;

/// What the carry of a day rests on, but for the curve of the moment.
#[derive(Clone, Debug)]
pub struct CarryBase {
    date: NaiveDate,
    seasonality: Seasonality,
    /// As known on the date.
    fixings: FixingSeries,
    discount: DiscountCurve,
}

impl CarryBase {
    /// `fixings` are cut to what was published on `date`; the seasonality is estimated over 10
    /// years, as for the DV01 of the session.
    pub fn new(
        date: NaiveDate,
        discount: &[(Tenor, f64)],
        fixings: &FixingSeries,
    ) -> Result<Self, PricingError> {
        let known = fixings.known_as_of(date);
        let (last, _) = known.last().ok_or(CurveError::BadPillars)?;
        Ok(Self {
            date,
            seasonality: Seasonality::estimate(&known, last, 10)?,
            fixings: known,
            discount: DiscountCurve::new(date, discount.to_vec())?,
        })
    }

    /// The monthly factors the curve is built with.
    pub fn seasonality(&self) -> Seasonality {
        self.seasonality
    }

    /// The index curve of `curve` (ZC rates in decimal, increasing tenors).
    fn index_curve(&self, curve: &[(Tenor, f64)]) -> Result<InflationCurve, PricingError> {
        let (first, _) = *curve.first().ok_or(CurveError::BadPillars)?;
        let probe = Zcis::spot_start(self.date, first, Bp8(0), 1, Direction::PayFixed);
        Ok(InflationCurve::new(
            probe.base_month(),
            curve.to_vec(),
            self.seasonality,
            self.fixings.clone(),
        )?)
    }

    /// The `months` reference months after the last published fixing, each with the change of
    /// the index `curve` projects for it: the index carry of what references that month, a
    /// linker or a swap. The season is in it, January's fall the largest (Deacon et al., ch. 2.1).
    pub fn accruals(
        &self,
        curve: &[(Tenor, f64)],
        months: u32,
    ) -> Result<Vec<MonthAccrual>, PricingError> {
        let infl = self.index_curve(curve)?;
        let (last, _) = self.fixings.last().ok_or(CurveError::BadPillars)?;
        (1..=months as i32)
            .map(|k| {
                let month = last.add_months(k);
                let before = infl.expected_index(month.add_months(-1))?;
                Ok(MonthAccrual {
                    month,
                    change: (infl.expected_index(month)? / before).ln(),
                    seasonal: self.seasonality.factor(month.month()),
                })
            })
            .collect()
    }

    /// For each tenor of `curve` (ZC rates in decimal, increasing tenors).
    pub fn terms(&self, curve: &[(Tenor, f64)]) -> Result<Vec<(Tenor, CarryTerms)>, PricingError> {
        let swap = |t: Tenor| Zcis::spot_start(self.date, t, Bp8(0), 1, Direction::PayFixed);
        let infl = self.index_curve(curve)?;
        let later = self.date + Months::new(1);
        let (rolled, discount) = (infl.rolled(1)?, self.discount.rolled(later));
        let of = |(t, _): &(Tenor, f64)| {
            let (now, then) = (
                swap(*t).value(&infl, &self.discount)?,
                swap(*t).value(&rolled, &discount)?,
            );
            let terms = CarryTerms {
                years: t.n_years() as i32,
                now: (now.index_ratio, now.df),
                then: (then.index_ratio, then.df),
                accretion: 1.0 / self.discount.df(later) - 1.0,
                days: (later - self.date).num_days() as f64,
            };
            Ok((*t, terms))
        };
        curve.iter().map(of).collect()
    }
}

/// What the curve expects the index to do over one reference month.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonthAccrual {
    pub month: YearMonth,
    /// Log change of the index from the month before.
    pub change: f64,
    /// Of which the seasonal factor of the calendar month.
    pub seasonal: f64,
}

impl MonthAccrual {
    /// The change without the season.
    pub fn trend(&self) -> f64 {
        self.change - self.seasonal
    }

    /// The change as a yearly rate, decimal: `e^(12·change) − 1`.
    pub fn annualised(&self) -> f64 {
        (12.0 * self.change).exp_m1()
    }
}

/// What the carry of a swap of one tenor is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarryTerms {
    years: i32,
    /// Index ratio and discount factor of the swap today, and one month later.
    now: (f64, f64),
    then: (f64, f64),
    /// 1/DF(1 month) − 1.
    accretion: f64,
    /// In that month.
    days: f64,
}

impl CarryTerms {
    /// EUR per calendar day of 1mm long at a fixed rate `rate` (decimal).
    pub fn per_day(&self, rate: f64) -> CarryRoll {
        let fixed = (1.0 + rate).powi(self.years);
        let pv = |(ratio, df): (f64, f64)| MM * df * (ratio - fixed);
        let carry = pv(self.now) * self.accretion;
        let roll = pv(self.then) - pv(self.now) - carry;
        CarryRoll { carry, roll }.scaled(1.0 / self.days)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 3).unwrap()
    }

    /// Discount zeros flat at `zero`, no seasonality. Spot is 5 March 2026: the base month is
    /// December 2025.
    fn base(zero: f64) -> CarryBase {
        CarryBase {
            date: date(),
            seasonality: Seasonality::none(),
            fixings: FixingSeries::from_pairs([("2025-12".parse().unwrap(), 128.91)]),
            discount: DiscountCurve::new(date(), vec![(ty(1), zero), (ty(30), zero)]).unwrap(),
        }
    }

    fn ten(b: &CarryBase, curve: &[(Tenor, f64)]) -> CarryTerms {
        let terms = b.terms(curve).unwrap();
        terms.iter().find(|(t, _)| *t == ty(10)).unwrap().1
    }

    #[test]
    fn golden_accruals_follow_the_season() {
        // Only December 2025 published, the base: 1y and 2y at 2.40%, so the trend is
        // ln 1.024 / 12 = 0.00197637721811 a month, and each month adds its factor. January
        // −1.0%: −0.00802362278189, an annual −9.18%; February +0.4%: +0.00597637721811.
        let pattern = [
            -0.010, 0.004, 0.009, 0.006, 0.001, 0.002, -0.004, 0.001, -0.002, 0.003, -0.006, -0.004,
        ];
        let b = CarryBase {
            seasonality: Seasonality::from_factors(pattern),
            ..base(0.03)
        };
        let a = b.accruals(&[(ty(1), 0.024), (ty(2), 0.024)], 12).unwrap();
        assert_eq!(a.len(), 12);
        assert_eq!(a[0].month, "2026-01".parse().unwrap());
        assert!(
            (a[0].change + 0.008_023_622_781_89).abs() < 1e-12,
            "{:?}",
            a[0]
        );
        assert!((a[0].trend() - 0.001_976_377_218_11).abs() < 1e-12);
        // e^(12 · −0.00802362278189) − 1 = −0.0917934728.
        assert!(
            (a[0].annualised() + 0.091_793_472_8).abs() < 1e-9,
            "{}",
            a[0].annualised()
        );
        assert!(
            (a[1].change - 0.005_976_377_218_11).abs() < 1e-12,
            "{:?}",
            a[1]
        );
        // The year adds up to the 1y rate: the factors sum to zero.
        let year: f64 = a.iter().map(|m| m.change).sum();
        assert!((year - 1.024_f64.ln()).abs() < 1e-12);
    }

    #[test]
    fn golden_a_flat_curve_neither_carries_nor_rolls_at_par() {
        let c = ten(&base(0.03), &[(ty(9), 0.02), (ty(10), 0.02)]).per_day(0.02);
        assert!(c.carry.abs() < 1e-6 && c.roll.abs() < 1e-6, "{c:?}");
    }

    #[test]
    fn golden_roll_down() {
        // No discounting. 9y 2.0%, 10y 2.1%, par 10y swap: ratio 1.021^10 = 1.2309982.
        // One month later the index of the base is I·1.02^(1/12) and 119 months remain, on the
        // unchanged quotes at ln = 9·ln 1.02 + 11/12·(10·ln 1.021 − 9·ln 1.02) = 0.2053586:
        // ratio exp(0.0016502 + 0.2053586) = 1.2299934. −1,004.8 EUR over the 31 days from
        // 3 March to 3 April, −32.41 a day (0.83 bp, a twelfth of the 10 bp between 9y and 10y,
        // at 1,206 EUR/bp).
        let curve = [(ty(9), 0.02), (ty(10), 0.021)];
        let c = ten(&base(0.0), &curve).per_day(0.021);
        assert!(c.carry.abs() < 1e-6, "{c:?}");
        assert!((c.roll + 32.41).abs() < 0.02, "{c:?}");
    }

    #[test]
    fn golden_carry_is_the_accretion_of_the_value() {
        // Discount zeros 3%, long 1mm of 10y at 1.9% on a flat 2%: PV = 1e6·DF·(1.02^10 −
        // 1.019^10) = 1e6·DF·(1.2189944 − 1.2070967) = 11,897.7·DF. Payment Thursday 5 March
        // 2036 is 3,655 days away: DF = e^(−0.03·3655/365) = 0.740496, PV = 8,810.2. One month,
        // 31 days: e^(0.03·31/365) − 1 = 0.00255117. 22.476 EUR over 31 days: 0.7250 a day.
        // The flat curve rolls nothing.
        let c = ten(&base(0.03), &[(ty(9), 0.02), (ty(10), 0.02)]).per_day(0.019);
        assert!((c.carry - 0.725_0).abs() < 2e-3, "{c:?}");
        assert!(c.roll.abs() < 0.02, "{c:?}");
    }

    #[test]
    fn it_is_the_roll_of_the_full_pricer() {
        let fixings =
            FixingSeries::from_csv_str(include_str!("../../../data/fixings/hicpxt_ea_i15.csv"))
                .unwrap();
        let discount = vec![(ty(1), 0.021), (ty(10), 0.027), (ty(30), 0.0285)];
        let curve = [(ty(1), 0.0245), (ty(5), 0.0207), (ty(10), 0.0209)];
        let b = CarryBase::new(date(), &discount, &fixings).unwrap();
        let infl = InflationCurve::new(
            "2025-12".parse().unwrap(),
            curve.to_vec(),
            b.seasonality,
            b.fixings.clone(),
        )
        .unwrap();
        for (t, terms) in b.terms(&curve).unwrap() {
            let swap = Zcis::spot_start(date(), t, Bp8(1_640), 1_000_000, Direction::PayFixed);
            let full = swap.risk(&infl, &b.discount).unwrap().carry_roll_1m;
            let mine = terms.per_day(0.0205).total() * 31.0;
            assert!((full - mine).abs() < 1e-6, "{t}: {mine} vs {full}");
        }
    }
}
