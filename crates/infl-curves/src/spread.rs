//! Term structure of a spread in basis points by years to maturity: piecewise linear, flat
//! outside its points.

use crate::CurveError;

/// Spread curve.
#[derive(Clone, Debug, PartialEq)]
pub struct SpreadCurve {
    points: Vec<(f64, f64)>,
}

impl SpreadCurve {
    /// `points`: (years, bp), strictly increasing years.
    pub fn new(points: Vec<(f64, f64)>) -> Result<Self, CurveError> {
        let ordered = points.windows(2).all(|w| w[0].0 < w[1].0);
        let finite = points.iter().all(|(t, s)| t.is_finite() && s.is_finite());
        if points.is_empty() || !ordered || !finite {
            return Err(CurveError::BadPillars);
        }
        Ok(Self { points })
    }

    /// Spread at `years`, bp.
    pub fn at(&self, years: f64) -> f64 {
        let (first, last) = (self.points[0], self.points[self.points.len() - 1]);
        if years <= first.0 {
            return first.1;
        }
        for w in self.points.windows(2) {
            let ((t0, s0), (t1, s1)) = (w[0], w[1]);
            if years <= t1 {
                return s0 + (years - t0) / (t1 - t0) * (s1 - s0);
            }
        }
        last.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_linear_inside_flat_outside() {
        let c = SpreadCurve::new(vec![(2.0, -10.0), (10.0, 30.0)]).unwrap();
        // 5y: −10 + 3/8 · 40 = 5.
        assert!((c.at(5.0) - 5.0).abs() < 1e-12);
        assert!((c.at(1.0) + 10.0).abs() < 1e-12);
        assert!((c.at(30.0) - 30.0).abs() < 1e-12);
    }

    #[test]
    fn rejects_unordered_points() {
        assert!(SpreadCurve::new(vec![]).is_err());
        assert!(SpreadCurve::new(vec![(5.0, 1.0), (5.0, 2.0)]).is_err());
        assert!(SpreadCurve::new(vec![(5.0, f64::NAN)]).is_err());
    }
}
