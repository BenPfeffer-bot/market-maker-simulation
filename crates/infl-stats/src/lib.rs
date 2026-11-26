//! Changes, correlations and betas of series sampled on a regular grid.
//!
//! Everything is on changes, never on levels: two levels that drift look related when they
//! are not. Changes do not overlap, so the observations counted are the ones there are.

/// Least squares of `y` on `x` with a constant, over the pairs where both are known.
///
/// Textbook formulas (any introduction to regression, e.g. Greene, *Econometric Analysis*,
/// simple regression): `beta = Sxy / Sxx`, `se(beta)² = SSE / ((n − 2)·Sxx)`,
/// `corr = Sxy / √(Sxx·Syy)`, `se(corr)² = (1 − corr²) / (n − 2)`, which is the one for which
/// `corr/se(corr) = beta/se(beta)`. They suppose independent errors of one variance: on
/// intraday quotes they flatter the truth, so they are a floor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fit {
    /// Pairs used.
    pub n: usize,
    /// `None`: fewer than three pairs, or `x` did not move.
    pub beta: Option<f64>,
    pub beta_se: Option<f64>,
    /// `None` also when `y` did not move.
    pub corr: Option<f64>,
    pub corr_se: Option<f64>,
}

/// Fewer pairs than this is a small sample.
pub const SMALL_SAMPLE: usize = 30;

impl Fit {
    pub fn of(pairs: impl IntoIterator<Item = (Option<f64>, Option<f64>)>) -> Self {
        let known: Vec<(f64, f64)> = pairs
            .into_iter()
            .filter_map(|(x, y)| Some((x?, y?)))
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .collect();
        let n = known.len();
        let mut fit = Fit {
            n,
            ..Fit::default()
        };
        if n < 3 {
            return fit;
        }
        let count = n as f64;
        let mean_x = known.iter().map(|p| p.0).sum::<f64>() / count;
        let mean_y = known.iter().map(|p| p.1).sum::<f64>() / count;
        let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
        for (x, y) in &known {
            let (dx, dy) = (x - mean_x, y - mean_y);
            sxx += dx * dx;
            sxy += dx * dy;
            syy += dy * dy;
        }
        // Rounding of series that stay where they are.
        let still = |s: f64, mean: f64| s <= 1e-18 * count * (1.0 + mean * mean);
        if still(sxx, mean_x) {
            return fit;
        }
        let beta = sxy / sxx;
        let dof = count - 2.0;
        fit.beta = Some(beta);
        fit.beta_se = Some(((syy - beta * sxy).max(0.0) / dof / sxx).sqrt());
        if !still(syy, mean_y) {
            let corr = (sxy / (sxx * syy).sqrt()).clamp(-1.0, 1.0);
            fit.corr = Some(corr);
            fit.corr_se = Some(((1.0 - corr * corr) / dof).sqrt());
        }
        fit
    }

    /// Whether the figures rest on few observations.
    pub fn is_small(&self) -> bool {
        self.n < SMALL_SAMPLE
    }

    /// Whether the beta is further than two errors from zero.
    pub fn is_clear(&self) -> bool {
        self.beta
            .zip(self.beta_se)
            .is_some_and(|(b, se)| b.abs() > 2.0 * se)
    }
}

/// Changes over `lag` samples that do not overlap, newest last, over at most the last `span`
/// samples. `None` where one end is unknown. The last change ends on the last sample.
pub fn changes(values: &[Option<f64>], lag: usize, span: usize) -> Vec<Option<f64>> {
    if lag == 0 {
        return Vec::new();
    }
    let count = span.min(values.len().saturating_sub(1)) / lag;
    (0..count)
        .rev()
        .map(|k| {
            let end = values.len() - 1 - k * lag;
            Some(values[end]? - values[end - lag]?)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-9)
    }
    fn pairs(x: &[f64], y: &[f64]) -> Vec<(Option<f64>, Option<f64>)> {
        x.iter().zip(y).map(|(x, y)| (Some(*x), Some(*y))).collect()
    }

    // x = 1 2 3 4, y = 2 4 5 4. Means 2.5 and 3.75.
    // Sxx = 2.25 + 0.25 + 0.25 + 2.25 = 5
    // Sxy = (-1.5)(-1.75) + (-0.5)(0.25) + (0.5)(1.25) + (1.5)(0.25)
    //     = 2.625 - 0.125 + 0.625 + 0.375 = 3.5
    // Syy = 3.0625 + 0.0625 + 1.5625 + 0.0625 = 4.75
    // beta = 3.5/5 = 0.7; SSE = 4.75 - 0.7*3.5 = 2.3; se² = 2.3/2/5 = 0.23
    // corr² = 3.5²/(5*4.75) = 12.25/23.75 = 0.5157894737; se² = 0.4842105263/2 = 0.2421052632
    #[test]
    fn golden_fit() {
        let f = Fit::of(pairs(&[1.0, 2.0, 3.0, 4.0], &[2.0, 4.0, 5.0, 4.0]));
        assert_eq!(f.n, 4);
        assert!(near(f.beta, 0.7));
        assert!(near(f.beta_se, 0.23_f64.sqrt()));
        assert!(near(f.corr, (12.25_f64 / 23.75).sqrt()));
        assert!(near(f.corr_se, 0.242_105_263_157_9_f64.sqrt()));
        // The same test on both: t = beta/se = corr/se.
        let t = f.beta.unwrap() / f.beta_se.unwrap();
        assert!((t - f.corr.unwrap() / f.corr_se.unwrap()).abs() < 1e-9);
        assert!(f.is_small() && !f.is_clear(), "0.7 is under two errors");
    }

    #[test]
    fn an_exact_line_has_no_error_and_the_sign_of_the_slope() {
        let f = Fit::of(pairs(&[0.0, 1.0, 2.0, 5.0], &[1.0, -1.0, -3.0, -9.0]));
        assert!(near(f.beta, -2.0) && near(f.corr, -1.0));
        assert!(f.beta_se.unwrap() < 1e-7 && f.corr_se.unwrap() < 1e-7);
        assert!(f.is_clear());
    }

    #[test]
    fn nothing_is_claimed_without_enough_or_without_a_move() {
        assert_eq!(Fit::of(pairs(&[1.0, 2.0], &[1.0, 2.0])).beta, None);
        let flat_x = Fit::of(pairs(&[2.1; 5], &[1.0, 2.0, 3.0, 4.0, 5.0]));
        assert_eq!((flat_x.n, flat_x.beta, flat_x.corr), (5, None, None));
        let flat_y = Fit::of(pairs(&[1.0, 2.0, 4.0], &[7.0; 3]));
        assert!(near(flat_y.beta, 0.0));
        assert_eq!(flat_y.corr, None);
    }

    #[test]
    fn pairs_with_a_hole_are_left_out_and_not_counted() {
        let mut p = pairs(&[1.0, 2.0, 3.0, 4.0], &[2.0, 4.0, 5.0, 4.0]);
        p.insert(1, (None, Some(99.0)));
        p.insert(3, (Some(99.0), None));
        p.push((Some(f64::NAN), Some(1.0)));
        let f = Fit::of(p);
        assert_eq!(f.n, 4);
        assert!(near(f.beta, 0.7));
    }

    // 0 1 3 6 10 15 by 2, ending on the last: 15-6, 6-1 (0 is left over).
    #[test]
    fn changes_do_not_overlap_and_end_on_the_last_sample() {
        let v: Vec<Option<f64>> = [0.0, 1.0, 3.0, 6.0, 10.0, 15.0].map(Some).to_vec();
        assert_eq!(changes(&v, 2, 100), [Some(5.0), Some(9.0)]);
        assert_eq!(
            changes(&v, 1, 3),
            [Some(3.0), Some(4.0), Some(5.0)],
            "the last three steps"
        );
        assert_eq!(changes(&v, 6, 100), []);
        assert_eq!(changes(&v, 0, 100), []);
        assert_eq!(changes(&[], 1, 10), []);
        let holed = [Some(1.0), None, Some(3.0), Some(4.5)];
        assert_eq!(changes(&holed, 1, 10), [None, None, Some(1.5)]);
    }
}
