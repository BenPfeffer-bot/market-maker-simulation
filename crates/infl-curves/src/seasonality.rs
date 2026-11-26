//! Monthly CPI seasonality.
//!
//! Model: the log month-on-month change of the NSA index is a trend plus a calendar-month
//! effect `s[m]`, with Σ s[m] = 0. `s[m]` is estimated as the mean log change of calendar
//! month m over the window, minus the mean of the 12 monthly means. Because the factors
//! sum to zero, the cumulative adjustment over any whole number of years is zero, so
//! yearly swap pillars are unaffected and seasonality only shapes intra-year forwards.

use infl_core::YearMonth;

use crate::{CurveError, FixingSeries};

/// Zero-sum monthly log-change factors, indexed by calendar month (0 = January).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seasonality {
    factors: [f64; 12],
}

impl Seasonality {
    /// No seasonality.
    pub fn none() -> Self {
        Self { factors: [0.0; 12] }
    }

    /// Builds from raw per-month factors; they are re-centred to sum to zero.
    pub fn from_factors(raw: [f64; 12]) -> Self {
        let mean = raw.iter().sum::<f64>() / 12.0;
        Self {
            factors: raw.map(|f| f - mean),
        }
    }

    /// Estimates from `years` full years of monthly changes ending at `end` (inclusive).
    pub fn estimate(
        fixings: &FixingSeries,
        end: YearMonth,
        years: u32,
    ) -> Result<Self, CurveError> {
        let n = years as usize * 12;
        let mut sums = [0.0; 12];
        let mut found = 0;
        for k in 0..n as i32 {
            let m = end.add_months(-k);
            if let (Some(cur), Some(prev)) = (fixings.get(m), fixings.get(m.add_months(-1))) {
                sums[m.month() as usize - 1] += (cur / prev).ln();
                found += 1;
            }
        }
        if found != n {
            return Err(CurveError::SeasonalityWindow {
                end,
                needed: n,
                found,
            });
        }
        Ok(Self::from_factors(sums.map(|s| s / f64::from(years))))
    }

    /// Factor for a calendar month (1–12).
    pub fn factor(&self, month: u32) -> f64 {
        self.factors[month as usize - 1]
    }

    /// Cumulative log adjustment from `from` (exclusive) to `to` (inclusive):
    /// Σ s[month(k)] for k in (from, to]. Zero when `to − from` is a multiple of 12.
    pub fn cumulative(&self, from: YearMonth, to: YearMonth) -> f64 {
        let n = from.months_until(to);
        (1..=n)
            .map(|k| self.factor(from.add_months(k).month()))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden: a synthetic index with 2%/yr trend and a known zero-sum pattern must give
    /// back exactly that pattern.
    #[test]
    fn golden_recovers_known_pattern() {
        let pattern = [
            -0.010, 0.004, 0.009, 0.006, 0.001, 0.002, -0.004, 0.001, -0.002, 0.003, -0.006, -0.004,
        ];
        assert!(pattern.iter().sum::<f64>().abs() < 1e-12);
        let trend = (1.02_f64).ln() / 12.0;
        let start: YearMonth = "2010-12".parse().unwrap();
        let mut level = 100.0;
        let mut pairs = vec![(start, level)];
        for k in 1..=120 {
            let m = start.add_months(k);
            level *= (trend + pattern[m.month() as usize - 1]).exp();
            pairs.push((m, level));
        }
        let fx = FixingSeries::from_pairs(pairs);
        let s = Seasonality::estimate(&fx, "2020-12".parse().unwrap(), 10).unwrap();
        for (m, p) in pattern.iter().enumerate() {
            assert!(
                (s.factor(m as u32 + 1) - p).abs() < 1e-12,
                "month {}",
                m + 1
            );
        }
    }

    #[test]
    fn cumulative_zero_over_whole_years() {
        let s = Seasonality::from_factors([
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0,
        ]);
        let a: YearMonth = "2025-12".parse().unwrap();
        assert!(s.cumulative(a, a.add_months(12)).abs() < 1e-12);
        assert!(s.cumulative(a, a.add_months(36)).abs() < 1e-12);
        // Centred factors: Jan = 1 − 6.5 = −5.5, Feb = −4.5 → Dec→Feb = −10.
        assert!((s.cumulative(a, a.add_months(2)) + 10.0).abs() < 1e-12);
    }

    #[test]
    fn window_must_be_complete() {
        let fx = FixingSeries::from_pairs([("2025-12".parse().unwrap(), 100.0)]);
        assert!(Seasonality::estimate(&fx, "2025-12".parse().unwrap(), 1).is_err());
    }
}
