//! Golden: a package done leg by leg.

use std::collections::BTreeMap;

use infl_core::Side::{self, Buy, Sell};
use infl_core::Tenor;
use infl_implied::{Fill, Legging, Product, Pv01, legging};

fn y(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

fn pv01() -> Pv01 {
    BTreeMap::from([(y(5), 480.0), (y(10), 920.0), (y(30), 2_430.0)])
}

fn curve(t: Tenor) -> Option<f64> {
    BTreeMap::from([(5, 205.0), (10, 210.0), (30, 223.0)])
        .get(&t.n_years())
        .copied()
}

fn fill(years: u32, side: Side, mm: i64, bp: f64) -> Fill {
    Fill {
        tenor: y(years),
        side,
        mm,
        bp,
    }
}

fn after(target: &str, side: Side, mm: i64, fills: &[Fill]) -> Legging {
    let target: Product = target.parse().unwrap();
    legging(target, side, mm, fills, &pv01(), curve).unwrap()
}

fn left(l: &Legging) -> Vec<(u32, Side, i64)> {
    l.left
        .iter()
        .map(|l| (l.tenor.n_years(), l.side, l.mm))
        .collect()
}

#[track_caller]
fn near(got: Option<f64>, want: f64) {
    let got = got.expect("a price");
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

// Buy 10mm of 10s30s: sell 26mm of 10y, buy 10mm of 30y. Nothing done: both legs are left, no
// risk, and no single price locks anything.
#[test]
fn golden_before_the_first_leg() {
    let l = after("10s30s", Buy, 10, &[]);
    assert_eq!(left(&l), [(10, Sell, 26), (30, Buy, 10)]);
    assert!(l.risk.is_empty());
    assert_eq!(l.lock(13.0), None);
}

// The 30y is bought at 223.5: long 24,300 EUR/bp of 30y until the 10y is sold. To have the
// spread at 13, sell it at 223.5 − 13 = 210.5; to have it at 14, 209.5.
#[test]
fn golden_the_last_leg_of_a_spread() {
    let l = after("10s30s", Buy, 10, &[fill(30, Buy, 10, 223.5)]);
    assert_eq!(left(&l), [(10, Sell, 26)]);
    assert!((l.risk[&y(30)] - 24_300.0).abs() < 1e-9, "{:?}", l.risk);
    near(l.lock(13.0), 210.5);
    near(l.lock(14.0), 209.5);
}

// The other leg first, spread sold: 26mm of 10y bought at 210: the 30y is sold at 210 + 13.
#[test]
fn golden_the_long_leg_last() {
    let l = after("10s30s", Sell, 10, &[fill(10, Buy, 26, 210.0)]);
    assert_eq!(left(&l), [(30, Sell, 10)]);
    assert!((l.risk[&y(10)] - 26.0 * 920.0).abs() < 1e-9);
    near(l.lock(13.0), 223.0);
}

// The 30y bought at 223 (4mm) and 224 (6mm): 223.6 on average. 10mm of the 26 of 10y sold at
// 211: for 13 the 26 must average 210.6, so the last 16 at (26 × 210.6 − 10 × 211) / 16 = 210.35.
#[test]
fn golden_legs_done_in_several_times() {
    let fills = [
        fill(30, Buy, 4, 223.0),
        fill(30, Buy, 6, 224.0),
        fill(10, Sell, 10, 211.0),
    ];
    let l = after("10s30s", Buy, 10, &fills);
    assert_eq!(left(&l), [(10, Sell, 16)]);
    assert!((l.risk[&y(10)] + 9_200.0).abs() < 1e-9);
    near(l.lock(13.0), 210.35);
}

// Buy 25mm of 5s10s30s: 25mm of 10y is 23,000 EUR/bp, 11,500 a wing: 23.96 → 24mm of 5y and
// 4.73 → 5mm of 30y sold. With 10y at 210.5 and 5y at 205 done, 2 × 210.5 − 205 − C = −8 gives
// C = 224.
#[test]
fn golden_the_last_wing_of_a_fly() {
    let fills = [fill(10, Buy, 25, 210.5), fill(5, Sell, 24, 205.0)];
    let l = after("5s10s30s", Buy, 25, &fills);
    assert_eq!(left(&l), [(30, Sell, 5)]);
    near(l.lock(-8.0), 224.0);
    // The belly last: 2·B = −8 + 205 + 224, B = 210.5.
    let fills = [fill(5, Sell, 24, 205.0), fill(30, Sell, 5, 224.0)];
    near(after("5s10s30s", Buy, 25, &fills).lock(-8.0), 210.5);
    // Two legs left.
    assert_eq!(after("5s10s30s", Buy, 25, &fills[..1]).lock(-8.0), None);
}

// 1.02^10 × 1.03^20 = (1 + z30)^30, z30 = 2.665582061591509% (product.rs): the 10y sold at 2%,
// the 30y bought there locks the 10y20y at 3%; and the other way round.
#[test]
fn golden_the_last_leg_of_a_forward() {
    let l = after("10y20y", Buy, 10, &[fill(10, Sell, 9, 200.0)]);
    assert_eq!(left(&l), [(30, Buy, 10)]);
    near(l.lock(300.0), 266.558_206_159_150_9);
    let l = after(
        "10y20y",
        Buy,
        10,
        &[fill(30, Buy, 10, 266.558_206_159_150_9)],
    );
    assert_eq!(left(&l), [(10, Sell, 9)]);
    near(l.lock(300.0), 200.0);
}

// Done: nothing is left, what remains is the rounding, 24,300 − 26 × 920 = 380 EUR/bp, tenor by
// tenor. Too much of a leg is left the other way round.
#[test]
fn golden_done_and_overdone() {
    let done = [fill(30, Buy, 10, 223.0), fill(10, Sell, 26, 210.0)];
    let l = after("10s30s", Buy, 10, &done);
    assert!(l.left.is_empty());
    assert!((l.risk.values().sum::<f64>() - 380.0).abs() < 1e-9);
    assert_eq!(l.lock(13.0), None);
    let over = [fill(30, Buy, 12, 223.0), fill(10, Sell, 26, 210.0)];
    let l = after("10s30s", Buy, 10, &over);
    assert_eq!(left(&l), [(30, Sell, 2)]);
    assert_eq!(l.lock(13.0), None, "an exit, not the last leg");
    // Another tenor is no leg of it: it is to be undone.
    let l = after("10s30s", Buy, 10, &[fill(5, Buy, 3, 205.0)]);
    assert!(left(&l).contains(&(5, Sell, 3)));
}
