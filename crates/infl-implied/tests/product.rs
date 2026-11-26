//! Golden: products, their levels, weights and whole-million legs.

use std::collections::BTreeMap;

use infl_core::{Side, Tenor};
use infl_implied::{Leg, Product, Pv01, long_from_forward, short_from_forward};

fn y(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

fn p(s: &str) -> Product {
    s.parse().unwrap()
}

#[track_caller]
fn near(got: Option<f64>, want: f64) {
    let got = got.expect("a value");
    assert!((got - want).abs() < 1e-9, "{got} vs {want}");
}

/// 2y 200, 5y 205, 10y 210, 30y 223 bp.
fn curve(t: Tenor) -> Option<f64> {
    BTreeMap::from([(2, 200.0), (5, 205.0), (10, 210.0), (30, 223.0)])
        .get(&t.n_years())
        .copied()
}

/// EUR/bp per mm.
fn pv01() -> Pv01 {
    BTreeMap::from([
        (y(2), 195.0),
        (y(5), 480.0),
        (y(10), 920.0),
        (y(30), 2_430.0),
    ])
}

#[test]
fn a_product_reads_back_its_name() {
    for name in ["10y", "10s30s", "2s5s10s", "10y20y"] {
        assert_eq!(p(name).to_string(), name);
    }
    assert_eq!(p("5S10S"), p("5s10s"));
    assert_eq!(p("10y20y"), Product::forward(y(10), y(20)).unwrap());
    for bad in [
        "", "10", "10s", "30s10s", "10s5s2s", "2s5s5s", "0y5y", "10y0y", "y", "10y20", "1s2s3s4s",
        "10s20y", "+5s10s",
    ] {
        assert!(bad.parse::<Product>().is_err(), "{bad}");
    }
}

#[test]
fn a_product_knows_its_tenors_and_the_one_its_size_is_in() {
    let of = |s: &str| {
        let years: Vec<u32> = p(s).tenors().iter().map(|t| t.n_years()).collect();
        (years, p(s).reference().n_years())
    };
    assert_eq!(of("10y"), (vec![10], 10));
    assert_eq!(of("10s30s"), (vec![10, 30], 30));
    assert_eq!(of("2s5s10s"), (vec![2, 5, 10], 5));
    // Starts in 10 years and lasts 20: from 10 to 30.
    assert_eq!(of("10y20y"), (vec![10, 30], 30));
}

#[test]
fn golden_levels() {
    near(p("10y").level(curve), 210.0);
    // 223 − 210.
    near(p("10s30s").level(curve), 13.0);
    // 2 × 205 − 200 − 210 = 0.
    near(p("2s5s10s").level(curve), 0.0);
    // 2 × 210 − 205 − 223 = −8.
    near(p("5s10s30s").level(curve), -8.0);
    // ((1.0223^30 / 1.021^10)^(1/20) − 1): 30 ln 1.0223 = 30 × 0.0220549939 = 0.6616498,
    // less 10 ln 1.021 = 0.2078254, is 0.4538244; over 20, 0.02269122; exp less 1 = 2.2950623%.
    let f = p("10y20y").level(curve).unwrap();
    assert!((f - 229.506).abs() < 0.001, "{f}");
    assert_eq!(p("10s20s").level(curve), None, "no 20y");
}

// (1 + z30)^30 = (1 + z10)^10 (1 + f)^20 with z10 = 2% and f = 3%: 10 ln 1.02 = 0.198026273,
// 20 ln 1.03 = 0.591176045, sum 0.789202318, over 30 = 0.0263067439; exp less 1 = 2.66558%.
#[test]
fn golden_a_forward_and_back() {
    let z30 = long_from_forward(y(10), 200.0, y(30), 300.0).unwrap();
    assert!((z30 - 266.558).abs() < 0.001, "{z30}");
    near(short_from_forward(y(10), y(30), z30, 300.0), 200.0);
    let z = |t: Tenor| Some(if t == y(10) { 200.0 } else { z30 });
    near(p("10y20y").level(z), 300.0);
    // 1y at 2%, 1y1y at 4.00980392156863%: 1.02 × 1.0400980392 = 1.0609 = 1.03²: 2y at 3%.
    near(
        long_from_forward(y(1), 200.0, y(2), 400.980_392_156_862_7),
        300.0,
    );
    for bad in [
        long_from_forward(y(10), 200.0, y(10), 300.0),
        long_from_forward(y(10), -10_000.0, y(30), 300.0),
        long_from_forward(y(10), 200.0, y(30), -10_000.0),
        short_from_forward(y(30), y(10), 200.0, 300.0),
        short_from_forward(y(10), y(30), -10_001.0, 300.0),
    ] {
        assert_eq!(bad, None);
    }
}

#[test]
fn golden_weights() {
    let w = |s: &str| p(s).weights(curve).unwrap();
    assert_eq!(w("10y"), [(y(10), 1.0)]);
    assert_eq!(w("10s30s"), [(y(10), -1.0), (y(30), 1.0)]);
    assert_eq!(w("2s5s10s"), [(y(2), -1.0), (y(5), 2.0), (y(10), -1.0)]);
    // 1y at 2%, 2y at 3%: 1 + f = 1.03² / 1.02, so df/dz2 = 2 × 1.03 / 1.02 = 2.0196078 and
    // df/dz1 = −1.03² / 1.02² = −1.0609 / 1.0404 = −1.0197040.
    let z = |t: Tenor| Some(if t == y(1) { 200.0 } else { 300.0 });
    let f = p("1y1y").weights(z).unwrap();
    assert!((f[0].1 + 1.0609 / 1.0404).abs() < 1e-12, "{f:?}");
    assert!((f[1].1 - 2.06 / 1.02).abs() < 1e-12, "{f:?}");
    assert_eq!(p("10y20y").weights(|_| None), None);
}

fn legs(s: &str, side: Side, mm: i64) -> Vec<(u32, Side, i64)> {
    let legs = p(s).legs(side, mm, &pv01(), curve).unwrap();
    let of = |l: Leg| (l.tenor.n_years(), l.side, l.mm);
    legs.into_iter().map(of).collect()
}

#[test]
fn golden_legs_in_whole_millions() {
    use Side::{Buy, Sell};
    assert_eq!(legs("10y", Sell, 25), [(10, Sell, 25)]);
    // 10mm of 30y is 24,300 EUR/bp, 26.41mm of 10y. Buying the spread buys the long leg.
    assert_eq!(legs("10s30s", Buy, 10), [(10, Sell, 26), (30, Buy, 10)]);
    assert_eq!(legs("10s30s", Sell, 10), [(10, Buy, 26), (30, Sell, 10)]);
    // 25mm of 5y is 12,000 EUR/bp: each wing has half, 6,000, 30.77mm of 2y and 6.52mm of 10y.
    assert_eq!(
        legs("2s5s10s", Buy, 25),
        [(2, Sell, 31), (5, Buy, 25), (10, Sell, 7)]
    );
    // Weights of the 10y20y at 210 and 223: 1.5 × 1.0229506 / 1.0223 = 1.5009546 and
    // −0.5 × 1.0229506 / 1.021 = −0.5009552. 10mm of 30y is 24,300 EUR/bp; the 10y carries
    // 24,300 × 0.5009552 / 1.5009546 = 8,110.4, 8.82mm.
    assert_eq!(legs("10y20y", Buy, 10), [(10, Sell, 9), (30, Buy, 10)]);
    // A leg is never empty: 1mm of 2y is 195 EUR/bp, 0.08mm of 30y.
    assert_eq!(
        legs("2s5s30s", Buy, 1),
        [(2, Sell, 1), (5, Buy, 1), (30, Sell, 1)]
    );
    assert_eq!(p("10s20s").legs(Buy, 10, &pv01(), curve), None, "no DV01");
}
