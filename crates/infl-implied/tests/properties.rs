//! Quotes around one curve: whatever is quoted, what they imply is around it too.

use std::collections::BTreeMap;

use infl_core::{Side, Tenor};
use infl_implied::{Board, Price, Product, Pv01, Quote};
use proptest::prelude::*;

const YEARS: [u32; 6] = [2, 5, 10, 15, 20, 30];
const PRODUCTS: [&str; 14] = [
    "2y",
    "5y",
    "10y",
    "15y",
    "20y",
    "30y",
    "2s5s",
    "5s10s",
    "10s30s",
    "20s30s",
    "5s10s30s",
    "10s20s30s",
    "5y5y",
    "10y20y",
];

fn pv01() -> Pv01 {
    let by = |n: u32| (Tenor::years(n).unwrap(), 98.0 * f64::from(n));
    YEARS.into_iter().map(by).collect()
}

/// A curve, and for each product how far its bid and its offer are from it, if quoted.
type Case = (Vec<f64>, Vec<(Option<f64>, Option<f64>)>);

fn case() -> impl Strategy<Value = Case> {
    let side = || proptest::option::of(0.125..3.0f64);
    (
        proptest::collection::vec(150.0..260.0f64, YEARS.len()),
        proptest::collection::vec((side(), side()), PRODUCTS.len()),
    )
}

fn market((levels, sides): &Case) -> (BTreeMap<Tenor, f64>, Board) {
    let tenors = YEARS.map(|n| Tenor::years(n).unwrap());
    let curve: BTreeMap<Tenor, f64> = tenors.into_iter().zip(levels.iter().copied()).collect();
    // A reference well off the curve.
    let off = curve
        .iter()
        .map(|(t, z)| (*t, z + f64::from(t.n_years()) - 12.0));
    let mut board = Board::new(off.collect());
    for (name, (bid, offer)) in PRODUCTS.iter().zip(sides) {
        let product: Product = name.parse().unwrap();
        let level = product.level(|t| curve.get(&t).copied()).unwrap();
        let price = |bp| Price { bp, mm: 50 };
        let quote = Quote {
            bid: bid.map(|d| price(level - d)),
            offer: offer.map(|d| price(level + d)),
        };
        board.set(product, quote);
    }
    (curve, board)
}

proptest! {
    #[test]
    fn what_is_implied_is_around_the_curve(case in case()) {
        let (curve, board) = market(&case);
        for name in PRODUCTS.iter().chain(&["2s30s", "2s5s10s", "5y25y"]) {
            let product: Product = name.parse().unwrap();
            let level = product.level(|t| curve.get(&t).copied()).unwrap();
            if let Some(c) = board.implied(product, Side::Buy) {
                prop_assert!(c.bp < level, "{name}: bid {} above {level}: {c:?}", c.bp);
            }
            if let Some(c) = board.implied(product, Side::Sell) {
                prop_assert!(c.bp > level, "{name}: offer {} below {level}: {c:?}", c.bp);
            }
        }
        prop_assert!(board.arbitrages(&pv01()).is_empty());
    }

    /// A curve is inside every quote, so the mids are.
    #[test]
    fn mids_are_inside_every_quote(case in case()) {
        let (_, board) = market(&case);
        let mids = board.mids();
        for name in PRODUCTS {
            let product: Product = name.parse().unwrap();
            let level = mids.level(product).unwrap();
            let q = board.quote(product);
            prop_assert!(q.bid.is_none_or(|b| level > b.bp - 0.02), "{name} {level} {q:?}");
            prop_assert!(q.offer.is_none_or(|o| level < o.bp + 0.02), "{name} {level} {q:?}");
        }
    }

    /// The orders of a chain leave the target and nothing else but roundings: less than one
    /// million of every leg of every order. Planned at the mids the chain was found around: a
    /// forward's weights move with the curve, so a plan at another curve also leaves their
    /// difference (a 5y5y found at mids of 539 and 376 weighs 1/0.969 against the 5y of a fly,
    /// and at the curve's 230 and 223 leaves 3% of a 30y's DV01 in the 5y).
    #[test]
    fn a_plan_is_the_target(case in case(), mm in 1i64..200) {
        let (_, board) = market(&case);
        let mids = board.mids();
        let z = |t: Tenor| mids.bp(t);
        for name in PRODUCTS {
            for side in [Side::Buy, Side::Sell] {
                let Some(c) = board.implied(name.parse().unwrap(), side) else {
                    continue;
                };
                let plan = c.plan(mm, &pv01(), z).unwrap();
                for (t, left) in &plan.remains {
                    let one = pv01()[t] * 2.0 * (c.links.len() as f64 + 1.0);
                    prop_assert!(left.abs() <= one.max(6_000.0), "{name} {t} {left} {c:?}");
                }
            }
        }
    }
}
