//! Daily reference index of euro government linkers and their index ratio.
//!
//! Formula, for day d of month m: `I(m−3) + (d − 1)/D · (I(m−2) − I(m−3))`, D days in the
//! month. Both the reference and the index ratio are truncated at the sixth decimal, then
//! rounded to the nearest fifth. Public sources:
//! - Germany: terms of issue of inflation-linked Federal securities, § 2(3)
//!   (Finanzagentur, `Emissionsbedingungen_ILB_2013_en.pdf`);
//! - Spain: Orden ETD/1132/2023, art. 3 g) (BOE-A-2023-21523);
//! - France: the AFT's OAT€i overview for the formula (aft.gouv.fr); the rounding is the
//!   same by the desk's habit, the AFT page was not opened (D);
//! - Italy: the formula in the Treasury's BTP€i FAQ as quoted by the press; the Banca d'Italia
//!   coupon notices show coefficients of five decimals, the truncation is taken to be the same (D).
//!
//! The index used is the first one published. The fixings file holds today's vintage
//! (`data/fixings/SOURCES.md`), so a ratio can differ from the issuer's by a few 1e-4.

use chrono::{Datelike, NaiveDate};
use infl_core::YearMonth;

use crate::{CurveError, InflationCurve, Seasonality};

/// Truncates `x` at the sixth decimal, then rounds half up to the fifth.
pub fn round_reference(x: f64) -> f64 {
    // In units of the sixth decimal; the slack is for a value an f64 holds just below itself.
    let sixth = (x * 1e6 + 1e-4).floor();
    ((sixth + 5.0) / 10.0).floor() / 1e5
}

/// Months a date's reference interpolates between, and the weight of the second.
pub fn reference_months(date: NaiveDate) -> (YearMonth, YearMonth, f64) {
    let m = YearMonth::of(date);
    let days = (m.add_months(1).first_day() - m.first_day()).num_days();
    let w = f64::from(date.day0()) / days as f64;
    (m.add_months(-3), m.add_months(-2), w)
}

/// Reference index of `date`: from the published fixings, or the curve's forecast for the
/// months that are not out. Not rounded, so that it moves smoothly with the curve.
pub fn projected_reference(curve: &InflationCurve, date: NaiveDate) -> Result<f64, CurveError> {
    let (first, second, w) = reference_months(date);
    let from = curve.expected_index(first)?;
    if date.day() == 1 {
        return Ok(from);
    }
    Ok(from + w * (curve.expected_index(second)? - from))
}

/// Reference index of `date` as an issuer publishes it.
pub fn daily_reference(curve: &InflationCurve, date: NaiveDate) -> Result<f64, CurveError> {
    Ok(round_reference(projected_reference(curve, date)?))
}

/// Seasonal part of the log of a date's reference index, up to a constant that is the same
/// for every date: zero for the reference of December.
pub fn seasonal_log(seasonality: &Seasonality, date: NaiveDate) -> f64 {
    let (first, second, w) = reference_months(date);
    let at = |m: YearMonth| {
        let december = YearMonth::new(m.year() - 1, 12).expect("december exists");
        seasonality.cumulative(december, m)
    };
    at(first) + w * (at(second) - at(first))
}

#[cfg(test)]
mod tests {
    use infl_core::Tenor;

    use super::*;
    use crate::FixingSeries;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }

    fn curve(fixings: &[(&str, f64)]) -> InflationCurve {
        let fx = FixingSeries::from_pairs(fixings.iter().map(|(m, v)| (m.parse().unwrap(), *v)));
        let base = fx.iter().next().unwrap().0;
        let one = Tenor::years(1).unwrap();
        InflationCurve::new(base, vec![(one, 0.02)], Seasonality::none(), fx).unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn golden_truncated_then_rounded() {
        // 1.2345649 truncates to 1.234564, below the half.
        assert!(close(round_reference(1.234_564_9), 1.234_56));
        // 1.234565 is the half, rounded up although no f64 is exactly it; 1.23456499 is below.
        assert!(close(round_reference(1.234_565_0), 1.234_57));
        assert!(close(round_reference(1.234_564_99), 1.234_56));
        assert!(close(round_reference(128.811_935_483_9), 128.811_94));
        assert!(close(round_reference(104.475), 104.475));
    }

    #[test]
    fn golden_reference_of_the_first_day_is_the_third_month_before() {
        let c = curve(&[("2025-12", 128.91), ("2026-01", 128.15)]);
        assert!(close(daily_reference(&c, d(2026, 3, 1)).unwrap(), 128.91));
        // 5 March: 128.91 + 4/31 · (128.15 − 128.91) = 128.8119354… → 128.81194.
        assert!(close(
            daily_reference(&c, d(2026, 3, 5)).unwrap(),
            128.811_94
        ));
        // 31 March: 30/31 of the way; not yet January's index, which is that of 1 April.
        let end = daily_reference(&c, d(2026, 3, 31)).unwrap();
        assert!(close(end, 128.174_52));
        assert!(close(daily_reference(&c, d(2026, 4, 1)).unwrap(), 128.15));
    }

    #[test]
    fn golden_published_ratios_are_found_again() {
        // Germany, 0.10% Apr 2033: base 104.47500 (11 Feb 2021), ratio 1.11937 on 6 Oct 2022
        // (Bundesbank tender notice of 4 Oct 2022). HICPxT 2020-11 is 104.35, 2020-12 104.70;
        // 2022-07 is 116.83, 2022-08 117.55: 116.83 + 5/31 · 0.72 = 116.94613.
        let base = daily_reference(
            &curve(&[("2020-11", 104.35), ("2020-12", 104.70)]),
            d(2021, 2, 11),
        );
        let base = base.unwrap();
        assert!(close(base, 104.475));
        let c = curve(&[("2022-07", 116.83), ("2022-08", 117.55)]);
        let r = daily_reference(&c, d(2022, 10, 6)).unwrap();
        assert!(close(r, 116.946_13));
        assert!(close(round_reference(r / base), 1.119_37));
        // Italy, 0.10% May 2033: base 107.78267 (15 Nov 2021), 112.60097 and 1.04470 on
        // 15 May 2022 (the Treasury's published example).
        let base = daily_reference(
            &curve(&[("2021-08", 107.54), ("2021-09", 108.06)]),
            d(2021, 11, 15),
        );
        let base = base.unwrap();
        assert!(close(base, 107.782_67));
        let c = curve(&[("2022-02", 111.35), ("2022-03", 114.12)]);
        let r = daily_reference(&c, d(2022, 5, 15)).unwrap();
        assert!(close(r, 112.600_97));
        assert!(close(round_reference(r / base), 1.044_70));
    }

    #[test]
    fn the_reference_is_the_forecast_where_nothing_is_published() {
        let c = curve(&[("2025-12", 128.91), ("2026-01", 128.15)]);
        // 10 Feb 2027: between 2026-11 and 2026-12, the second on the 1y pillar.
        let (a, b, w) = reference_months(d(2027, 2, 10));
        assert!(close(w, 9.0 / 28.0));
        let (ia, ib) = (c.expected_index(a).unwrap(), c.expected_index(b).unwrap());
        assert!(close(ib, 128.91 * 1.02));
        let r = projected_reference(&c, d(2027, 2, 10)).unwrap();
        assert!(close(r, ia + 9.0 / 28.0 * (ib - ia)));
    }

    #[test]
    fn golden_seasonal_part_of_a_reference() {
        // Raw January −0.012: centred −0.011, every other month +0.001.
        let mut raw = [0.0; 12];
        raw[0] = -0.012;
        let s = Seasonality::from_factors(raw);
        // 5 March: from December (0) to January (−0.011), 4/31 of the way.
        assert!(close(seasonal_log(&s, d(2026, 3, 5)), -0.011 * 4.0 / 31.0));
        // 15 April: from January (−0.011) to February (−0.010), 14/30 of the way.
        let april = -0.011 + 0.001 * 14.0 / 30.0;
        assert!(close(seasonal_log(&s, d(2033, 4, 15)), april));
        // 1 March is December alone, and any year gives the same.
        assert!(close(seasonal_log(&s, d(2029, 3, 1)), 0.0));
        assert!(close(seasonal_log(&s, d(2040, 4, 15)), april));
    }
}
