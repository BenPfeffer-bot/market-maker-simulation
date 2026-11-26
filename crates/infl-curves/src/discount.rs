//! EUR discount curve (€STR OIS).
//!
//! Representation: continuously-compounded zero rates at yearly pillars, time in
//! ACT/365F from the anchor (valuation) date. Interpolation is linear in z·t (= log DF),
//! i.e. piecewise-flat instantaneous forwards; flat zero rate outside the pillars.
//! M1 takes zero rates as input (synthetic); OIS par-rate bootstrapping comes with
//! scenario calibration (M2).

use chrono::{Months, NaiveDate};
use infl_core::{Tenor, daycount::act_365f};

use crate::CurveError;

/// Discount curve anchored at a valuation date.
#[derive(Clone, Debug, PartialEq)]
pub struct DiscountCurve {
    anchor: NaiveDate,
    /// (tenor, zero rate as decimal, continuous compounding), increasing tenors.
    pillars: Vec<(Tenor, f64)>,
}

impl DiscountCurve {
    pub fn new(anchor: NaiveDate, pillars: Vec<(Tenor, f64)>) -> Result<Self, CurveError> {
        if pillars.is_empty() || pillars.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(CurveError::BadPillars);
        }
        Ok(Self { anchor, pillars })
    }

    pub fn anchor(&self) -> NaiveDate {
        self.anchor
    }

    fn pillar_time(&self, t: Tenor) -> f64 {
        let date = self.anchor + Months::new(t.n_months());
        act_365f(self.anchor, date)
    }

    /// Zero rate (decimal, continuous) at time `t` in years.
    pub fn zero_rate(&self, t: f64) -> f64 {
        let pts: Vec<(f64, f64)> = self
            .pillars
            .iter()
            .map(|(tn, z)| (self.pillar_time(*tn), *z))
            .collect();
        let (t0, z0) = pts[0];
        let (tn, zn) = pts[pts.len() - 1];
        if t <= t0 {
            return z0;
        }
        if t >= tn {
            return zn;
        }
        let i = pts
            .iter()
            .position(|(ti, _)| *ti >= t)
            .expect("t inside pillars");
        let (ta, za) = pts[i - 1];
        let (tb, zb) = pts[i];
        let w = (t - ta) / (tb - ta);
        (za * ta + w * (zb * tb - za * ta)) / t
    }

    /// Discount factor from the anchor to `date`.
    pub fn df(&self, date: NaiveDate) -> f64 {
        let t = act_365f(self.anchor, date);
        (-self.zero_rate(t) * t).exp()
    }

    /// All zero rates shifted by `dz` (decimal).
    pub fn bumped_parallel(&self, dz: f64) -> Self {
        Self {
            anchor: self.anchor,
            pillars: self.pillars.iter().map(|(t, z)| (*t, z + dz)).collect(),
        }
    }

    /// Same zero rates by tenor, re-anchored at `new_anchor` (roll-down assumption).
    pub fn rolled(&self, new_anchor: NaiveDate) -> Self {
        Self {
            anchor: new_anchor,
            pillars: self.pillars.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }
    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    #[test]
    fn golden_flat_curve() {
        // Flat 2% cc, 3653 days: DF = exp(−0.02 × 3653/365) = exp(−0.200164384) = 0.818596…
        let c = DiscountCurve::new(d(2026, 3, 3), vec![(ty(1), 0.02), (ty(30), 0.02)]).unwrap();
        let df = c.df(d(2036, 3, 3));
        let expected = (-0.02_f64 * 3653.0 / 365.0).exp();
        assert!((df - expected).abs() < 1e-14);
        assert!((expected - 0.818_596).abs() < 1e-6);
    }

    #[test]
    fn golden_log_linear_interpolation() {
        // Pillars 1y @ 2% (t1 = 365/365 = 1, 2026-03-03→2027-03-03) and 2y @ 3%
        // (t2 = 731/365 = 2.002740, 2028 leap). Midpoint date 2027-09-02 (t = 548/365):
        // z·t = 0.02·1 + (548/365 − 1)/(731/365 − 1) · (0.03·731/365 − 0.02)
        let c = DiscountCurve::new(d(2026, 3, 3), vec![(ty(1), 0.02), (ty(2), 0.03)]).unwrap();
        let t: f64 = 548.0 / 365.0;
        let (t1, t2) = (1.0, 731.0 / 365.0);
        let zt = 0.02 * t1 + (t - t1) / (t2 - t1) * (0.03 * t2 - 0.02 * t1);
        assert!((c.df(d(2027, 9, 2)) - (-zt).exp()).abs() < 1e-14);
        // Flat extrapolation both sides.
        assert!((c.zero_rate(0.25) - 0.02).abs() < 1e-15);
        assert!((c.zero_rate(10.0) - 0.03).abs() < 1e-15);
    }

    #[test]
    fn rejects_unsorted_pillars() {
        assert!(DiscountCurve::new(d(2026, 3, 3), vec![(ty(2), 0.02), (ty(1), 0.02)]).is_err());
        assert!(DiscountCurve::new(d(2026, 3, 3), vec![]).is_err());
    }
}
