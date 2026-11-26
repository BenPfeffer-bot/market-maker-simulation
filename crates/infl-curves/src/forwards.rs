//! Forward zero-coupon inflation rates implied by two spot ZC rates.

use infl_core::Tenor;

/// Forward ZC rate (decimal, annual compounding as ZC swaps are quoted) from `a` to `b`:
///
/// `((1 + z_b)^b / (1 + z_a)^a)^(1 / (b - a)) - 1`
///
/// A forward named `AyBy` starts in `A` years and lasts `B` years, so it runs from `A` to
/// `A + B`: 5y5y uses the 5y and the 10y.
///
/// Convention source (public): construction note of the FRED series T5YIFR, "5-Year,
/// 5-Year Forward Inflation Expectation Rate"
/// (<https://fred.stlouisfed.org/series/T5YIFR>), "the five-year period that begins five
/// years from today", `(((1+be10)^10 / (1+be5)^5)^0.2 - 1)`. It is stated there for US
/// breakevens; the same compounding applies to ZC swap rates, whose inflation leg pays
/// `(1 + z)^n - 1` (see `PLAN.md` §2.3).
///
/// No seasonality: both swaps start and end on the same calendar month, so whole-year
/// forwards carry no seasonal factor. Payment lags and convexity are ignored.
///
/// `None` if `b` is not after `a`, or if a rate is at or below -100%.
pub fn forward_zc(a: Tenor, z_a: f64, b: Tenor, z_b: f64) -> Option<f64> {
    let (n_a, n_b) = (f64::from(a.n_years()), f64::from(b.n_years()));
    if n_b <= n_a || z_a <= -1.0 || z_b <= -1.0 {
        return None;
    }
    let growth = (1.0 + z_b).powf(n_b) / (1.0 + z_a).powf(n_a);
    Some(growth.powf(1.0 / (n_b - n_a)) - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    fn close(got: Option<f64>, want: f64) {
        let got = got.expect("a forward");
        assert!((got - want).abs() < 1e-12, "{got} vs {want}");
    }

    // Golden 1y1y: 1y at 2%, 2y at 3%. Growth over 2 years 1.03² = 1.0609; over the
    // first year 1.02. Second year: 1.0609 / 1.02 − 1 = 4.0098039215686%.
    #[test]
    fn golden_1y1y() {
        close(forward_zc(y(1), 0.02, y(2), 0.03), 0.040_098_039_215_686_27);
    }

    // Golden 5y5y: 2% for five years then 3% for five years. Growth over ten years is
    // (1.02 · 1.03)^5 = 1.0506^5, so z_10 = 1.0506^(1/2) − 1 = 2.4987804805...%, below the
    // 2.5% arithmetic average. The forward must give 3% back.
    #[test]
    fn golden_5y5y() {
        let z10 = 1.0506_f64.sqrt() - 1.0;
        close(forward_zc(y(5), 0.02, y(10), z10), 0.03);
    }

    // Golden 2y3y (unequal periods, so a wrong root shows): 2y at 2%, 5y at 2.5%.
    // 1.025^5 = 1.131408212890625; 1.02² = 1.0404; ratio 1.0874742530667291;
    // cube root 1.0283469424867325 (20-digit decimal arithmetic), minus 1.
    #[test]
    fn golden_2y3y() {
        close(
            forward_zc(y(2), 0.02, y(5), 0.025),
            0.028_346_942_486_732_53,
        );
    }

    // A flat curve has flat forwards.
    #[test]
    fn flat_curve_has_flat_forwards() {
        for (a, b) in [(1, 2), (5, 10), (10, 30)] {
            close(forward_zc(y(a), 0.021, y(b), 0.021), 0.021);
        }
    }

    // No forward without a period, and none from a rate that wipes out the index.
    #[test]
    fn undefined_forwards() {
        assert!(forward_zc(y(5), 0.02, y(5), 0.02).is_none());
        assert!(forward_zc(y(10), 0.02, y(5), 0.02).is_none());
        assert!(forward_zc(y(1), -1.0, y(2), 0.02).is_none());
        assert!(forward_zc(y(1), 0.02, y(2), -1.0).is_none());
    }

    // Compounding the spot then the forward gives the long spot back.
    #[test]
    fn compounds_back() {
        for (a, b, za, zb) in [
            (1, 30, 0.08, 0.02),
            (10, 20, 0.0209, 0.0221),
            (5, 15, -0.01, 0.015),
            (10, 30, 0.0209, 0.0224),
        ] {
            let f = forward_zc(y(a), za, y(b), zb).unwrap();
            let there = (1.0 + za).powi(a as i32) * (1.0 + f).powi((b - a) as i32);
            let direct = (1.0 + zb).powi(b as i32);
            assert!((there / direct - 1.0).abs() < 1e-12);
        }
    }
}
