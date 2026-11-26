//! What if: the curve moves, the book is closed, an exposure is flattened.
//!
//! First order, with the DV01 of the day, like the official PnL: no convexity.

use std::collections::BTreeMap;

use infl_core::Side;

use crate::risk::{Exposure, Shape, bucket_shares, interpolate, ladder_buckets};
use crate::{Line, LineId};

/// Bp at `years` for a headline surprise of `pp` points, as a desk scales it: a surprise of
/// s points of year-on-year lifts the index level of the month by s%, hence every later one by
/// the share of it that stays, and a ZC rate of N years by share·100·s/N bp. `stays` is the
/// player's own view of that share. Below a year, as at a year.
pub fn surprise_bp(years: f64, pp: f64, stays: f64) -> f64 {
    100.0 * pp * stays / years.max(1.0)
}

/// A move of the curve, bp; its parts add up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Move {
    pub parallel: f64,
    /// Of 2s30s: see [`Shape::Slope`].
    pub steepen: f64,
    /// Of the fly 2s10s30s: see [`Shape::Curvature`].
    pub fly: f64,
    /// Points of surprise, and the share that stays.
    pub surprise: (f64, f64),
    /// Typed, by years: linear between, flat outside.
    pub typed: BTreeMap<u32, f64>,
}

impl Move {
    /// Bp at `years`.
    pub fn at(&self, years: f64) -> f64 {
        let typed: Vec<(f64, f64)> = self
            .typed
            .iter()
            .map(|(y, bp)| (f64::from(*y), *bp))
            .collect();
        self.parallel
            + self.steepen * Shape::Slope.at(years)
            + self.fly * Shape::Curvature.at(years)
            + surprise_bp(years, self.surprise.0, self.surprise.1)
            + interpolate(&typed, years)
    }

    /// EUR on a ladder of (years, DV01).
    pub fn pnl(&self, ladder: &[(f64, f64)]) -> f64 {
        ladder.iter().map(|(y, d)| d * self.at(*y)).sum()
    }
}

/// Closing a line at the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    /// The player's side to close.
    pub side: Side,
    /// EUR mm that the screen takes.
    pub filled_mm: i64,
    /// EUR mm beyond the screen.
    pub beyond_mm: i64,
    /// Average price, in the unit of the line; `None`: the screen is empty on that side.
    pub avg: Option<f64>,
    /// EUR lost against the mark on what the screen takes: positive is a cost.
    pub cost: f64,
}

/// Closes `net_mm` against `levels`, (price, mm) of the others on the other side, best first.
/// `None`: flat.
pub fn go_flat(net_mm: i64, levels: &[(f64, i64)], mark: f64, value: f64) -> Option<Exit> {
    let side = match net_mm.signum() {
        1 => Side::Sell,
        -1 => Side::Buy,
        _ => return None,
    };
    let mut left = net_mm.abs();
    let mut paid = 0.0;
    for (px, mm) in levels {
        let take = left.min(*mm);
        paid += px * take as f64;
        left -= take;
    }
    let filled = net_mm.abs() - left;
    let avg = (filled > 0).then(|| paid / filled as f64);
    let worse = avg.map_or(0.0, |a| side.sign() as f64 * (a - mark));
    Some(Exit {
        side,
        filled_mm: filled,
        beyond_mm: left,
        avg,
        cost: worse * filled as f64 * value,
    })
}

/// What to flatten.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Level,
    /// The level unchanged.
    Slope,
    /// The level and the slope unchanged.
    Curvature,
    /// Rank of the bucket.
    Bucket(usize),
    Line(LineId),
    /// Every line.
    Everything,
}

/// Trades that flatten a target, in whole EUR mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub trades: Vec<(LineId, Side, i64)>,
    /// EUR/bp of the target, before and after.
    pub before: f64,
    pub after: f64,
    /// The exposures of the book once done.
    pub exposure: Exposure,
}

/// The smallest trades that flatten `target`: of all the sets of as few lines as it takes (one,
/// two with the level unchanged, three with the level and the slope unchanged), the one that
/// trades the least DV01; of those within 1% of it, the one that leaves the least DV01 in the
/// buckets. `lines`: those that can be traded; `held`: EUR mm by line. `None`: nothing to do,
/// or no set does it.
pub fn suggest(
    target: &Target,
    lines: &[&dyn Line],
    held: &BTreeMap<LineId, i64>,
) -> Option<Suggestion> {
    let ladder = |extra: &[(usize, f64)]| -> Vec<(f64, f64)> {
        let of = |(i, l): (usize, &&dyn Line)| {
            let net = held.get(l.id()).copied().unwrap_or(0);
            let more: f64 = extra.iter().filter(|e| e.0 == i).map(|e| e.1).sum();
            (l.years(), net as f64 * l.dv01() + more)
        };
        lines.iter().enumerate().map(of).collect()
    };
    // How much 1 EUR/bp of line `i` is of the target.
    let share = |i: usize| {
        let y = lines[i].years();
        match target {
            Target::Level => Shape::Level.at(y),
            Target::Slope => Shape::Slope.at(y),
            Target::Curvature => Shape::Curvature.at(y),
            Target::Bucket(b) => bucket_shares(y).get(*b).copied().unwrap_or(0.0),
            Target::Line(id) => f64::from(u8::from(lines[i].id() == id)),
            Target::Everything => 0.0,
        }
    };
    let now = ladder(&[]);
    let before: f64 = match target {
        Target::Everything => now.iter().map(|(_, d)| d.abs()).sum(),
        _ => now.iter().enumerate().map(|(i, (_, d))| d * share(i)).sum(),
    };
    let dv01s: Vec<(usize, f64)> = match target {
        Target::Everything => {
            let all = now.iter().enumerate().map(|(i, (_, d))| (i, -d));
            all.collect()
        }
        Target::Slope => best(lines, &[&|_| 1.0, &share], before, &ladder)?,
        Target::Curvature => {
            let slope = |i: usize| Shape::Slope.at(lines[i].years());
            best(lines, &[&|_| 1.0, &slope, &share], before, &ladder)?
        }
        _ => best(lines, &[&share], before, &ladder)?,
    };
    let whole = |(i, d): (usize, f64)| {
        let mm = (d / lines[i].dv01()).round() as i64;
        (mm != 0).then_some((i, mm))
    };
    let mm: Vec<(usize, i64)> = dv01s.into_iter().filter_map(whole).collect();
    if mm.is_empty() {
        return None;
    }
    let done: Vec<(usize, f64)> = mm
        .iter()
        .map(|(i, mm)| (*i, *mm as f64 * lines[*i].dv01()))
        .collect();
    let then = ladder(&done);
    let after = match target {
        Target::Everything => then.iter().map(|(_, d)| d.abs()).sum(),
        _ => then
            .iter()
            .enumerate()
            .map(|(i, (_, d))| d * share(i))
            .sum(),
    };
    let trade = |(i, mm): (usize, i64)| {
        let side = if mm > 0 { Side::Buy } else { Side::Sell };
        (lines[i].id().clone(), side, mm.abs())
    };
    Some(Suggestion {
        trades: mm.into_iter().map(trade).collect(),
        before,
        after,
        exposure: Exposure::of(&then),
    })
}

type Share<'a> = &'a dyn Fn(usize) -> f64;
/// DV01 by rank of line.
type Trades = Vec<(usize, f64)>;
/// The ladder once some DV01 is added.
type Ladder<'a> = &'a dyn Fn(&[(usize, f64)]) -> Vec<(f64, f64)>;

/// DV01 by line that takes `before` off the last of `shares` and leaves the others.
fn best(
    lines: &[&dyn Line],
    shares: &[Share<'_>],
    before: f64,
    ladder: Ladder<'_>,
) -> Option<Trades> {
    let k = shares.len();
    let mut sets: Vec<Vec<usize>> = vec![Vec::new()];
    for _ in 0..k {
        let longer = |s: &Vec<usize>| {
            let from = s.last().map_or(0, |l| l + 1);
            let s = s.clone();
            (from..lines.len()).map(move |i| [s.clone(), vec![i]].concat())
        };
        sets = sets.iter().flat_map(longer).collect();
    }
    let mut want = vec![0.0; k];
    want[k - 1] = -before;
    let mut found: Vec<(f64, f64, Trades)> = Vec::new();
    for set in sets {
        let rows: Vec<Vec<f64>> = shares
            .iter()
            .map(|s| set.iter().map(|i| s(*i)).collect())
            .collect();
        let Some(x) = solve(rows, want.clone()) else {
            continue;
        };
        let trades: Vec<(usize, f64)> = set.into_iter().zip(x).collect();
        let size = trades.iter().map(|t| t.1.abs()).sum();
        let rest = ladder_buckets(&ladder(&trades));
        found.push((size, rest.iter().map(|d| d.abs()).sum(), trades));
    }
    let least = found.iter().map(|f| f.0).min_by(f64::total_cmp)?;
    found
        .into_iter()
        .filter(|f| f.0 <= least * 1.01)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|f| f.2)
}

/// Solves a small square system; `None`: it has no single solution.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|x, y| a[*x][c].abs().total_cmp(&a[*y][c].abs()))?;
        if a[p][c].abs() < 1e-6 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in 0..n {
            if r != c {
                let w = a[r][c] / a[c][c];
                let pivot = a[c].clone();
                a[r].iter_mut().zip(&pivot).for_each(|(x, y)| *x -= w * y);
                b[r] -= w * b[c];
            }
        }
    }
    Some((0..n).map(|i| b[i] / a[i][i]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZcLine;
    use infl_core::Tenor;

    fn zc(n: u32, pv01: f64) -> ZcLine {
        ZcLine::new(Tenor::years(n).unwrap(), pv01, None)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
    }

    #[test]
    fn golden_moves() {
        // 20k of 5y, −30k of 20y (see the exposures): parallel +2 → −20k; steepener 4 →
        // 4·(−13.75k) = −55k; fly −8 → +10k.
        let ladder = [(5.0, 20_000.0), (20.0, -30_000.0)];
        let only = |parallel, steepen, fly| Move {
            parallel,
            steepen,
            fly,
            ..Move::default()
        };
        near(only(2.0, 0.0, 0.0).pnl(&ladder), -20_000.0);
        near(only(0.0, 4.0, 0.0).pnl(&ladder), -55_000.0);
        near(only(0.0, 0.0, -8.0).pnl(&ladder), 10_000.0);
        near(only(2.0, 4.0, -8.0).pnl(&ladder), -65_000.0);
        // +0.2 points, half of it stays: 100·0.2·0.5/5 = 2 bp of 5y, 0.5 bp of 20y:
        // 40k − 15k = 25k. 1y: 10 bp.
        let m = Move {
            surprise: (0.2, 0.5),
            ..Move::default()
        };
        near(m.at(1.0), 10.0);
        near(m.pnl(&ladder), 25_000.0);
        // Typed 5y +3, 15y −2: 20y −2 (flat), 10y +0.5.
        let m = Move {
            typed: [(5, 3.0), (15, -2.0)].into(),
            ..Move::default()
        };
        near(m.at(10.0), 0.5);
        near(m.pnl(&ladder), 120_000.0);
    }

    #[test]
    fn golden_going_flat() {
        // Long 40mm of 900 EUR/bp, mark 245.0; bids 244.75 for 25mm, 244.5 for 10mm: 35mm at
        // (25·244.75 + 10·244.5)/35 = 244.678571, cost 25·900·0.25 + 10·900·0.5 = 10,125; 5mm
        // beyond the screen.
        let e = go_flat(40, &[(244.75, 25), (244.5, 10)], 245.0, 900.0).unwrap();
        assert_eq!((e.side, e.filled_mm, e.beyond_mm), (Side::Sell, 35, 5));
        near(e.cost, 10_125.0);
        near(e.avg.unwrap(), (25.0 * 244.75 + 10.0 * 244.5) / 35.0);
        // Short 10mm, offers 245.5 for 25mm: 10·900·0.5 = 4,500.
        let e = go_flat(-10, &[(245.5, 25)], 245.0, 900.0).unwrap();
        assert_eq!((e.side, e.filled_mm, e.beyond_mm), (Side::Buy, 10, 0));
        near(e.cost, 4_500.0);
        let e = go_flat(-10, &[], 245.0, 900.0).unwrap();
        assert_eq!((e.avg, e.beyond_mm), (None, 10));
        near(e.cost, 0.0);
        assert_eq!(go_flat(0, &[(245.5, 25)], 245.0, 900.0), None);
    }

    #[test]
    fn golden_suggestions() {
        // PV01: 2y 200, 5y 500, 10y 1,000, 30y 2,000. Long 50mm of 5y (25k), short 5mm of 10y
        // (5k): level 20k, slope 25·(−0.3125) = −7.8125k, curvature −25·0.0625 − 5·0.25 =
        // −2.8125k.
        let all = [zc(2, 200.0), zc(5, 500.0), zc(10, 1_000.0), zc(30, 2_000.0)];
        let lines: Vec<&dyn Line> = all.iter().map(|l| l as &dyn Line).collect();
        let id = |s: &str| LineId::new(s);
        let held: BTreeMap<LineId, i64> = [(id("5y"), 50), (id("10y"), -5)].into();
        let of = |t: &Target| suggest(t, &lines, &held).unwrap();

        // Level: any line takes 20k; the 5y leaves 5k + 5k in the buckets, the 10y 25k + 25k.
        let s = of(&Target::Level);
        assert_eq!(s.trades, [(id("5y"), Side::Sell, 40)]);
        near(s.before, 20_000.0);
        near(s.after, 0.0);
        // The 10y bucket alone.
        let s = of(&Target::Bucket(2));
        assert_eq!(s.trades, [(id("10y"), Side::Buy, 5)]);
        assert_eq!(
            of(&Target::Line(id("5y"))).trades,
            [(id("5y"), Side::Sell, 50)]
        );
        assert_eq!(
            of(&Target::Everything).trades,
            [(id("5y"), Side::Sell, 50), (id("10y"), Side::Buy, 5)]
        );
        // Slope: 2s30s is worth 1 per EUR/bp of it, the widest: 7.8125k of 30y bought, as much
        // of 2y sold: 3.9 → 4mm of 30y (8k) and 39mm of 2y (7.8k).
        let s = of(&Target::Slope);
        assert_eq!(
            s.trades,
            [(id("2y"), Side::Sell, 39), (id("30y"), Side::Buy, 4)]
        );
        // −7,812.5 + 0.5·7,800 + 0.5·8,000 = 87.5; the level moves by 200 only.
        near(s.after, 87.5);
        near(s.exposure.level, 20_200.0);
        // Curvature, level and slope kept: 2y −x, 10y +2x, 30y −x makes −(−¼)x·2 + ¼·2x = x:
        // x = 2,812.5: 14mm of 2y (2.8k), 6mm of 10y (6k), 1mm of 30y (2k).
        let s = of(&Target::Curvature);
        assert_eq!(
            s.trades,
            [
                (id("2y"), Side::Sell, 14),
                (id("10y"), Side::Buy, 6),
                (id("30y"), Side::Sell, 1)
            ]
        );
        // Flat: nothing to do.
        assert_eq!(suggest(&Target::Level, &lines, &BTreeMap::new()), None);
        assert_eq!(suggest(&Target::Everything, &lines, &BTreeMap::new()), None);
    }
}
