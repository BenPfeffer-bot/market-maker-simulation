//! The same risk, said in the ways a desk says it: ladder, buckets, level / slope / curvature,
//! adjacent spreads, forwards.
//!
//! Shapes (the desk's spreads and fly in bp, PLAN.md §2.3), in bp by years to maturity, linear
//! between 2y, 10y and 30y and flat outside, for +1 bp of the quantity:
//!
//! - level: +1 everywhere;
//! - slope, 2s30s: −½ at 2y, 0 at 10y, +½ at 30y;
//! - curvature, the fly 2s10s30s = 2·10y − 2y − 30y: −¼, +¼, −¼.

use infl_risk::BUCKETS;

/// A way the curve moves by 1 bp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Level,
    Slope,
    Curvature,
}

impl Shape {
    pub const ALL: [Shape; 3] = [Shape::Level, Shape::Slope, Shape::Curvature];

    pub fn name(self) -> &'static str {
        match self {
            Shape::Level => "level",
            Shape::Slope => "slope 2s30s",
            Shape::Curvature => "curvature 2s10s30s",
        }
    }

    /// Bp at `years` for +1 bp of it.
    pub fn at(self, years: f64) -> f64 {
        let points = match self {
            Shape::Level => [1.0, 1.0, 1.0],
            Shape::Slope => [-0.5, 0.0, 0.5],
            Shape::Curvature => [-0.25, 0.25, -0.25],
        };
        interpolate(
            &[(2.0, points[0]), (10.0, points[1]), (30.0, points[2])],
            years,
        )
    }
}

/// Linear between the points (increasing in x), flat outside; 0 without any.
pub fn interpolate(points: &[(f64, f64)], x: f64) -> f64 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    let hi = points.partition_point(|p| p.0 <= x);
    let (a, b) = (points[hi - 1], points[hi]);
    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
}

/// EUR for +1 bp of each shape.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Exposure {
    pub level: f64,
    pub slope: f64,
    pub curvature: f64,
    /// Sum of the absolute DV01 of the lines.
    pub gross: f64,
}

impl Exposure {
    /// Of a ladder of (years, DV01).
    pub fn of(ladder: &[(f64, f64)]) -> Self {
        let to = |s: Shape| ladder.iter().map(|(y, d)| d * s.at(*y)).sum();
        Self {
            level: to(Shape::Level),
            slope: to(Shape::Slope),
            curvature: to(Shape::Curvature),
            gross: ladder.iter().map(|(_, d)| d.abs()).sum(),
        }
    }
}

/// Shares of a DV01 at `years` in each bucket: linear in years between the two neighbours, as
/// the limits do ([`infl_risk::bucket_weights`]), of any maturity.
pub fn bucket_shares(years: f64) -> [f64; 6] {
    let mut out = [0.0; 6];
    let at = |i: usize| f64::from(BUCKETS[i]);
    if years <= at(0) {
        out[0] = 1.0;
    } else if years >= at(5) {
        out[5] = 1.0;
    } else {
        let hi = (1..6).find(|i| years <= at(*i)).unwrap_or(5);
        let w = (years - at(hi - 1)) / (at(hi) - at(hi - 1));
        out[hi - 1] = 1.0 - w;
        out[hi] = w;
    }
    out
}

/// EUR/bp by bucket of a ladder of (years, DV01).
pub fn ladder_buckets(ladder: &[(f64, f64)]) -> [f64; 6] {
    let mut out = [0.0; 6];
    for (years, d) in ladder {
        for (o, w) in out.iter_mut().zip(bucket_shares(*years)) {
            *o += w * d;
        }
    }
    out
}

/// The same book as spreads between neighbouring maturities: EUR per bp of each steepening,
/// with the whole DV01 as an outright of the first maturity. Exactly, for
/// z(i) = z(0) + the spreads up to i, Σ DV01(i)·dz(i) = total·dz(0) + Σ spread DV01·d(spread).
/// Each is (from years, to years, EUR/bp). `ladder`: increasing in years.
pub fn adjacent_spreads(ladder: &[(f64, f64)]) -> Vec<(f64, f64, f64)> {
    let pairs = ladder.windows(2).enumerate();
    pairs
        .map(|(i, w)| {
            let beyond = ladder[i + 1..].iter().map(|(_, d)| d).sum();
            (w[0].0, w[1].0, beyond)
        })
        .collect()
}

/// A forward period and what the book makes for +1 bp of its rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForwardRisk {
    pub from: f64,
    pub to: f64,
    /// The forward rate, decimal, annual compounding.
    pub rate: f64,
    /// EUR per bp.
    pub dv01: f64,
}

/// The same book as forwards. With (1 + z(T))^T = Π (1 + f)^length over the periods up to T
/// (annual compounding, no seasonality, as [`infl_curves::forward_zc`]),
/// dz(T)/df = (length / T)·(1 + z(T))/(1 + f).
/// `curve`: (years, ZC rate in decimal, DV01), increasing in years.
pub fn forwards(curve: &[(f64, f64, f64)]) -> Vec<ForwardRisk> {
    let mut out = Vec::new();
    let mut before = (0.0, 0.0);
    for (i, (to, z, _)) in curve.iter().enumerate() {
        let (from, z0): (f64, f64) = before;
        let length = to - from;
        let log = to * (1.0 + z).ln() - from * (1.0 + z0).ln();
        let rate = (log / length).exp() - 1.0;
        let dv01 = curve[i..]
            .iter()
            .map(|(t, zt, d)| d * length / t * (1.0 + zt) / (1.0 + rate))
            .sum();
        out.push(ForwardRisk {
            from,
            to: *to,
            rate,
            dv01,
        });
        before = (*to, *z);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
    }

    #[test]
    fn golden_shapes() {
        // 2s30s is +1 bp and the fly 0 under a slope of 1; the fly 2·10y − 2y − 30y is +1 bp and
        // 2s30s 0 under a curvature of 1.
        for (s, spread, fly) in [(Shape::Slope, 1.0, 0.0), (Shape::Curvature, 0.0, 1.0)] {
            near(s.at(30.0) - s.at(2.0), spread);
            near(2.0 * s.at(10.0) - s.at(2.0) - s.at(30.0), fly);
        }
        // 5y: 3/8 of the way to 10y: −½ + ½·3/8 = −0.3125. 20y: +0.25. 1y and 40y: flat.
        near(Shape::Slope.at(5.0), -0.3125);
        near(Shape::Slope.at(20.0), 0.25);
        near(Shape::Slope.at(1.0), -0.5);
        near(Shape::Slope.at(40.0), 0.5);
        // 5y: −¼ + ½·3/8 = −0.0625. 20y: 0.
        near(Shape::Curvature.at(5.0), -0.0625);
        near(Shape::Curvature.at(20.0), 0.0);
    }

    #[test]
    fn golden_exposures() {
        // Long 20k of 5y, short 30k of 20y: level −10k; slope 20·(−0.3125) − 30·0.25 = −13.75k;
        // curvature 20·(−0.0625) = −1.25k; gross 50k.
        let e = Exposure::of(&[(5.0, 20_000.0), (20.0, -30_000.0)]);
        near(e.level, -10_000.0);
        near(e.slope, -13_750.0);
        near(e.curvature, -1_250.0);
        near(e.gross, 50_000.0);
    }

    #[test]
    fn the_shares_are_those_of_the_limits() {
        for years in 1..=40 {
            let mut want = [0.0; 6];
            for (b, w) in infl_risk::bucket_weights(years) {
                want[b] += w;
            }
            for (a, b) in bucket_shares(f64::from(years)).into_iter().zip(want) {
                near(a, b);
            }
        }
        // 7y 10k: 6k in 5y, 4k in 10y. 12y 10k: 6k in 10y, 4k in 15y.
        let b = ladder_buckets(&[(7.0, 10_000.0), (12.0, 10_000.0)]);
        for (got, want) in b
            .into_iter()
            .zip([0.0, 6_000.0, 10_000.0, 4_000.0, 0.0, 0.0])
        {
            near(got, want);
        }
    }

    #[test]
    fn golden_adjacent_spreads() {
        // 2y −10k, 5y +25k, 10y −15k. Beyond 2y: 10k per bp of 2s5s; beyond 5y: −15k of 5s10s.
        let ladder = [(2.0, -10_000.0), (5.0, 25_000.0), (10.0, -15_000.0)];
        let s = adjacent_spreads(&ladder);
        assert_eq!(s.len(), 2);
        near(s[0].2, 10_000.0);
        near(s[1].2, -15_000.0);
        // A move of +3, +1, −2 bp is an outright 2y of +3 (flat: 0), 2s5s −2, 5s10s −3:
        // −30k + 25k + 30k = 25k, and 10k·(−2) + (−15k)·(−3) = 25k.
        let direct = -10_000.0 * 3.0 + 25_000.0 + 15_000.0 * 2.0;
        near(s[0].2 * -2.0 + s[1].2 * -3.0, direct);
    }

    #[test]
    fn golden_forwards() {
        // Flat 2%: every forward is 2% and (1 + z)/(1 + f) = 1, so 10k of 10y is 10k·5/10 in each
        // 5-year half, and 6k of 5y all in the first one.
        let f = forwards(&[(5.0, 0.02, 6_000.0), (10.0, 0.02, 10_000.0)]);
        near(f[0].rate, 0.02);
        near(f[0].dv01, 11_000.0);
        near(f[1].dv01, 5_000.0);
        // 5y 2%, 10y 3%: (1.03^10 / 1.02^5)^(1/5) − 1 = 1.0609/1.02 − 1 = 4.0098039%.
        // 10y in 5y5y: 10k·½·1.03/1.040098039 = 4,951.4563.
        let f = forwards(&[(5.0, 0.02, 0.0), (10.0, 0.03, 10_000.0)]);
        near(f[1].rate, 0.040_098_039_215_686);
        assert!((f[1].dv01 - 4_951.456_3).abs() < 1e-3, "{}", f[1].dv01);
        // The same rate as the panel of forwards.
        let ty = |n| infl_core::Tenor::years(n).unwrap();
        let panel = infl_curves::forward_zc(ty(5), 0.02, ty(10), 0.03).unwrap();
        near(f[1].rate, panel);
    }

    #[test]
    fn a_book_in_forwards_is_the_same_book() {
        // Bump each forward by 0.01 bp and reprice the ZC rates: same PnL as Σ DV01·dz.
        let curve = [
            (2.0, 0.022, -9_000.0),
            (5.0, 0.0207, 14_000.0),
            (10.0, 0.0209, -3_000.0),
        ];
        let f = forwards(&curve);
        let bump = 1e-6;
        for (k, risk) in f.iter().enumerate() {
            let mut log = 0.0;
            let mut pnl = 0.0;
            for (i, seg) in f.iter().enumerate() {
                let rate = seg.rate + if i == k { bump } else { 0.0 };
                log += (seg.to - seg.from) * (1.0 + rate).ln();
                let z = (log / seg.to).exp() - 1.0;
                pnl += curve[i].2 * (z - curve[i].1) * 1e4;
            }
            let got = pnl / (bump * 1e4);
            assert!((got - risk.dv01).abs() < 0.1, "{got} vs {}", risk.dv01);
        }
    }
}
