//! Day-count fractions.

use chrono::NaiveDate;

/// ACT/365 Fixed: actual days / 365. Used for curve time in this project
/// (curve-internal convention, not a traded leg convention).
pub fn act_365f(start: NaiveDate, end: NaiveDate) -> f64 {
    (end - start).num_days() as f64 / 365.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_act365f() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        // 2026-03-05 → 2036-03-05: 3653 days (leap days 2028, 2032, 2036-02-29) → 10.008219…
        assert!((act_365f(d(2026, 3, 5), d(2036, 3, 5)) - 3653.0 / 365.0).abs() < 1e-12);
        assert!((act_365f(d(2026, 3, 3), d(2026, 3, 4)) - 1.0 / 365.0).abs() < 1e-15);
    }
}
