//! Legging: a package done one outright at a time.

use std::collections::BTreeMap;

use infl_core::{Side, Tenor};

use crate::{Leg, Product, Pv01, long_from_forward, short_from_forward};

/// An outright done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub tenor: Tenor,
    pub side: Side,
    pub mm: i64,
    pub bp: f64,
}

/// Where a package done leg by leg stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Legging {
    target: Product,
    /// Still to trade to have the package, the shortest tenor first.
    pub left: Vec<Leg>,
    /// Carried now, EUR/bp by tenor: what moves until the rest is done.
    pub risk: BTreeMap<Tenor, f64>,
    /// Signed size and average price of what is done, by tenor.
    done: BTreeMap<Tenor, (i64, f64)>,
    /// Signed sizes of the whole package.
    wanted: BTreeMap<Tenor, i64>,
}

/// What `fills` leave of `mm` of `target` on `side`; `z` is needed for a forward only.
pub fn legging(
    target: Product,
    side: Side,
    mm: i64,
    fills: &[Fill],
    pv01: &Pv01,
    z: impl Fn(Tenor) -> Option<f64> + Copy,
) -> Option<Legging> {
    let legs = target.legs(side, mm, pv01, z)?;
    let wanted: BTreeMap<Tenor, i64> = legs
        .iter()
        .map(|l| (l.tenor, l.side.sign() * l.mm))
        .collect();
    let mut sums: BTreeMap<Tenor, (i64, f64)> = BTreeMap::new();
    for f in fills {
        let signed = f.side.sign() * f.mm;
        let sum = sums.entry(f.tenor).or_default();
        sum.0 += signed;
        sum.1 += signed as f64 * f.bp;
    }
    let mut risk = BTreeMap::new();
    let mut done = BTreeMap::new();
    for (tenor, (net, paid)) in sums {
        if net != 0 {
            risk.insert(tenor, net as f64 * pv01.get(&tenor)?);
            done.insert(tenor, (net, paid / net as f64));
        }
    }
    let mut left = BTreeMap::new();
    for tenor in wanted.keys().chain(done.keys()) {
        let have = done.get(tenor).map_or(0, |(net, _)| *net);
        left.insert(*tenor, wanted.get(tenor).copied().unwrap_or(0) - have);
    }
    let left = left.into_iter().filter(|(_, mm)| *mm != 0);
    let leg = |(tenor, mm): (Tenor, i64)| Leg {
        tenor,
        side: if mm > 0 { Side::Buy } else { Side::Sell },
        mm: mm.abs(),
    };
    Some(Legging {
        target,
        left: left.map(leg).collect(),
        risk,
        done,
        wanted,
    })
}

impl Legging {
    /// The price of the only leg left that makes the level of the package `level`, exactly (bp):
    /// `None` unless one leg of it is left, or if what is left is to undo too much of it.
    pub fn lock(&self, level: f64) -> Option<f64> {
        let [last] = self.left[..] else {
            return None;
        };
        let wanted = *self.wanted.get(&last.tenor)?;
        let left = last.side.sign() * last.mm;
        if wanted.signum() != left.signum() {
            return None;
        }
        let of = |t: Tenor| self.done.get(&t).map(|(_, bp)| *bp);
        let whole = self.level_of(last.tenor, level, of)?;
        let (have, paid) = self.done.get(&last.tenor).copied().unwrap_or_default();
        Some((whole * wanted as f64 - paid * have as f64) / left as f64)
    }

    /// The level of `tenor` that makes the package's `level`, its other legs at `of`.
    fn level_of(&self, tenor: Tenor, level: f64, of: impl Fn(Tenor) -> Option<f64>) -> Option<f64> {
        if let Product::Forward { start, end } = self.target {
            return if tenor == end {
                long_from_forward(start, of(start)?, end, level)
            } else {
                short_from_forward(start, end, of(end)?, level)
            };
        }
        let weights = self.target.weights(|_| None)?;
        let mut rest = level;
        let mut own = None;
        for (t, w) in weights {
            if t == tenor {
                own = Some(w);
            } else {
                rest -= w * of(t)?;
            }
        }
        Some(rest / own?)
    }
}
