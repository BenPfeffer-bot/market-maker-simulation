//! The market's numbers as the lessons use them.

use std::collections::BTreeMap;

use infl_core::{Instrument, Tenor};
use infl_implied::{Product, Pv01};

use super::bp;
use crate::content::amount;
use crate::view::DeskView;

/// What the lessons look at: mids, prices and DV01 by tenor. An empty screen gives an example.
#[derive(Clone, Debug, PartialEq)]
pub struct Numbers {
    touch: BTreeMap<Tenor, (f64, f64)>,
    pv01: Pv01,
    live: bool,
}

/// Tenors a lesson cannot do without.
const NEEDED: [u32; 4] = [2, 5, 10, 30];

fn years(n: u32) -> Tenor {
    Tenor::years(n).unwrap_or(Tenor::years(1).expect("one year"))
}

impl Numbers {
    /// `touch`: bid and offer in bp by tenor; `pv01`: EUR/bp per million.
    pub fn new(touch: BTreeMap<Tenor, (f64, f64)>, pv01: Pv01) -> Self {
        let has = |n: &u32| touch.contains_key(&years(*n)) && pv01.contains_key(&years(*n));
        if NEEDED.iter().all(has) {
            Self {
                touch,
                pv01,
                live: true,
            }
        } else {
            Self::example()
        }
    }

    /// Synthetic levels and DV01, when the screen is empty.
    pub fn example() -> Self {
        let mids = [(2, 200.0), (5, 205.0), (9, 209.0), (10, 210.0), (30, 223.0)];
        let pv01 = [
            (2, 195.0),
            (5, 480.0),
            (9, 840.0),
            (10, 920.0),
            (30, 2_430.0),
        ];
        Self {
            touch: mids
                .into_iter()
                .map(|(n, z)| (years(n), (z - 0.5, z + 0.5)))
                .collect(),
            pv01: pv01.into_iter().map(|(n, x)| (years(n), x)).collect(),
            live: false,
        }
    }

    /// What the desk has before the eyes.
    pub fn of(v: &DeskView) -> Self {
        let mut touch = BTreeMap::new();
        let mut pv01 = BTreeMap::new();
        for (instr, (bid, offer)) in &v.touch {
            let Instrument::HicpZc(t) = instr;
            touch.insert(*t, (bid.as_bp(), offer.as_bp()));
            pv01.insert(*t, v.book.pv01_table().get(*t));
        }
        Self::new(touch, pv01)
    }

    /// The numbers are the market's.
    pub fn live(&self) -> bool {
        self.live
    }

    pub fn pv01(&self) -> &Pv01 {
        &self.pv01
    }

    /// Mid of a tenor: a straight line between its neighbours by years, flat beyond.
    pub fn mid(&self, t: Tenor) -> Option<f64> {
        let mids: BTreeMap<Tenor, f64> = self
            .touch
            .iter()
            .map(|(t, (b, o))| (*t, (b + o) / 2.0))
            .collect();
        interpolate(&mids, t)
    }

    /// Values of the placeholders of the lessons.
    pub fn vars(&self) -> BTreeMap<String, String> {
        let z = |n: u32| self.mid(years(n)).unwrap_or(0.0);
        let touch = |n: u32| {
            self.touch
                .get(&years(n))
                .copied()
                .unwrap_or((z(n) - 0.5, z(n) + 0.5))
        };
        let pv = |n: u32| self.pv01.get(&years(n)).copied().unwrap_or(1.0);
        let level = |p: Product| p.level(|t| self.mid(t)).unwrap_or(0.0);
        let spread = Product::spread(years(10), years(30));
        let spread = spread.map_or(0.0, level);
        let fly = Product::fly(years(5), years(10), years(30)).map_or(0.0, level);
        let forward = Product::forward(years(10), years(20));
        let at = |p: Option<Product>| p.map_or(0.0, level);
        let weights = forward.and_then(|p| p.weights(|t| self.mid(t)));
        let weight = |n: usize| weights.as_ref().map_or(0.0, |w| w[n].1);
        let cap = |n: u32| ((1.0 + z(n) / 10_000.0).powi(n as i32) - 1.0) * 100.0;
        let mm10 = (25.0 * pv(30) / pv(10)).round();
        let belly = 25.0 * pv(10);
        let wing = |n: u32| (belly / 2.0 / pv(n)).round().max(1.0);
        // An inflation that leaves a 10y holder flat: the forward 9y1y.
        let breakeven = Product::forward(years(9), years(1));
        let (bid10, offer10) = touch(10);
        let (bid30, offer30) = touch(30);
        let pairs: Vec<(&str, String)> = vec![
            ("z2", bp(z(2))),
            ("z5", bp(z(5))),
            ("z9", bp(z(9))),
            ("z10", bp(z(10))),
            ("z30", bp(z(30))),
            ("bid10", bp(bid10)),
            ("offer10", bp(offer10)),
            ("bid30", bp(bid30)),
            ("offer30", bp(offer30)),
            ("cap10", format!("{:.1}", cap(10))),
            ("cap30", format!("{:.1}", cap(30))),
            ("pv2", amount(pv(2))),
            ("pv5", amount(pv(5))),
            ("pv10", amount(pv(10))),
            ("pv30", amount(pv(30))),
            ("dv30", amount(25.0 * pv(30))),
            ("mm10", format!("{mm10:.0}")),
            ("s1030", bp(spread)),
            ("s1030_bid", bp(bid30 - offer10)),
            ("s1030_offer", bp(offer30 - bid10)),
            ("fly51030", bp(fly)),
            ("dvbelly", amount(belly)),
            ("wing5", format!("{:.0}", wing(5))),
            ("wing30", format!("{:.0}", wing(30))),
            ("f1020", bp(at(forward))),
            ("w_long", format!("{:.2}", weight(1))),
            ("w_short", format!("{:.2}", -weight(0))),
            ("impl_bid30", bp(bid10 + (bid30 - offer10))),
            ("lock10", bp(offer30 - spread)),
            ("roll", format!("{:.2}", 9.0 * (z(9) - z(10)))),
            ("breakeven", bp(at(breakeven))),
            ("s510", bp(z(10) - z(5))),
        ];
        let bonds = bond_example();
        pairs
            .into_iter()
            .chain(bonds)
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }
}

/// The example of the bond lessons: synthetic levels, the same whatever the screen (see
/// `reference/bonds.md`). A linker of base index 104.475, reference 128.81194, real clean 93.920 and
/// accrued 0.089; its comparator at 2.722%, its real yield 0.989%, the swap over its references
/// at 199.0 bp, z-spreads 36.7 and 12.7 bp; a fly 206.0, 192.4, 197.2 bp of adjusted
/// breakevens; DV01 1,230 EUR/bp per mm for the belly, 700 and 2,150 for the wings.
fn bond_example() -> Vec<(&'static str, String)> {
    const BASE: f64 = 104.475;
    const REFERENCE: f64 = 128.81194;
    const CLEAN: f64 = 93.920;
    const ACCRUED: f64 = 0.089;
    const NOMINAL: f64 = 2.722;
    const REAL: f64 = 0.989;
    const SWAP_BE: f64 = 199.0;
    const Z_LINKER: f64 = 36.7;
    const Z_COMPARATOR: f64 = 12.7;
    const FLY: [f64; 3] = [206.0, 192.4, 197.2];
    const DV01: [f64; 3] = [700.0, 1_230.0, 2_150.0];
    // Five decimals, as the issuers publish it.
    let ratio = (REFERENCE / BASE * 1e5).round() / 1e5;
    let cash_be = (NOMINAL - REAL) * 100.0;
    let belly = 25.0 * DV01[1];
    let wing = |dv01: f64| (belly / 2.0 / dv01).round();
    vec![
        ("base", format!("{BASE:.3}")),
        ("reference", format!("{REFERENCE:.5}")),
        ("ratio", format!("{ratio:.5}")),
        ("clean", format!("{CLEAN:.3}")),
        ("accrued", format!("{ACCRUED:.3}")),
        ("cash", format!("{:.3}", (CLEAN + ACCRUED) * ratio)),
        ("nominal", format!("{NOMINAL:.3}")),
        ("real", format!("{REAL:.3}")),
        ("cash_be", format!("{cash_be:.1}")),
        ("swap_be", format!("{SWAP_BE:.1}")),
        ("iota_y", format!("{:.1}", SWAP_BE - cash_be)),
        ("z_linker", format!("{Z_LINKER:.1}")),
        ("z_comparator", format!("{Z_COMPARATOR:.1}")),
        ("iota_z", format!("{:.1}", Z_LINKER - Z_COMPARATOR)),
        ("fly_short", format!("{:.1}", FLY[0])),
        ("fly_belly", format!("{:.1}", FLY[1])),
        ("fly_long", format!("{:.1}", FLY[2])),
        ("bfly", format!("{:.1}", 2.0 * FLY[1] - FLY[0] - FLY[2])),
        ("dv_short", amount(DV01[0])),
        ("dv_belly", amount(DV01[1])),
        ("dv_long", amount(DV01[2])),
        ("wing_short", format!("{:.0}", wing(DV01[0]))),
        ("wing_long", format!("{:.0}", wing(DV01[2]))),
    ]
}

fn interpolate(mids: &BTreeMap<Tenor, f64>, t: Tenor) -> Option<f64> {
    let before = mids.range(..=t).next_back();
    let after = mids.range(t..).next();
    let years = |t: &Tenor| f64::from(t.n_years());
    Some(match (before, after) {
        (Some((a, x)), Some((b, y))) if a < b => {
            x + (y - x) * (years(&t) - years(a)) / (years(b) - years(a))
        }
        (Some((_, x)), _) | (None, Some((_, x))) => *x,
        (None, None) => return None,
    })
}
