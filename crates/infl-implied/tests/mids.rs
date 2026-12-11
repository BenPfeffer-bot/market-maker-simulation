//! Golden: mids from two-way quotes, one-sided bounds and links.

use std::collections::BTreeMap;

use infl_core::Tenor;
use infl_implied::{Basis, Board, Price, Product, Quote};

fn y(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

fn p(s: &str) -> Product {
    s.parse().unwrap()
}

fn at(bp: f64) -> Option<Price> {
    Some(Price { bp, mm: 25 })
}

fn two_way(bid: f64, offer: f64) -> Quote {
    Quote {
        bid: at(bid),
        offer: at(offer),
    }
}

fn bid(bp: f64) -> Quote {
    Quote {
        bid: at(bp),
        offer: None,
    }
}

fn board(reference: &[(u32, f64)], quotes: &[(&str, Quote)]) -> Board {
    let mut b = Board::new(reference.iter().map(|(n, bp)| (y(*n), *bp)).collect());
    for (name, quote) in quotes {
        b.set(p(name), *quote);
    }
    b
}

#[track_caller]
fn mid(b: &Board, tenor: u32, want: f64, basis: Basis) {
    let m = b.mids().get(y(tenor)).expect("a mid");
    assert!((m.bp - want).abs() < 2e-3, "{tenor}y: {} vs {want}", m.bp);
    assert_eq!(m.basis, basis, "{tenor}y");
}

const REF: [(u32, f64); 4] = [(5, 205.0), (10, 210.0), (20, 216.0), (30, 223.0)];

#[test]
fn an_empty_board_has_its_reference() {
    let b = board(&REF, &[]);
    mid(&b, 10, 210.0, Basis::Reference);
    assert_eq!(b.mids().get(y(7)), None, "unknown");
    assert!(board(&[], &[]).mids().iter().next().is_none());
}

// (209 + 211) / 2.
#[test]
fn a_two_way_gives_its_middle() {
    let b = board(&[(10, 300.0)], &[("10y", two_way(209.0, 211.0))]);
    mid(&b, 10, 210.0, Basis::TwoWay);
}

// 10y 209/211 is 210, 10s30s 12/14 is 13: the 30y is 223. One more link: 20s30s 7/9 is 8, the
// 20y is 215. Then 2·B − A − C = 0 for 10s20s30s says nothing new of them: 2 × 215 − 210 − 223
// = −3, the fly is at −3.
#[test]
fn golden_mids_through_one_and_two_links() {
    let mut b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("10s30s", two_way(12.0, 14.0)),
            ("20s30s", two_way(7.0, 9.0)),
        ],
    );
    mid(&b, 10, 210.0, Basis::TwoWay);
    mid(&b, 30, 223.0, Basis::Linked);
    mid(&b, 20, 215.0, Basis::Linked);
    let fly = b.mids().level(p("10s20s30s")).unwrap();
    assert!((fly + 3.0).abs() < 5e-3, "{fly}");
    // Through a fly: 2 × 205.5 − 210 − z5... the 5s10s20s at −2/0, −1, gives
    // 5y = 2 × 210 − 215 + 1 = 206.
    b.set(p("5s10s20s"), two_way(-2.0, 0.0));
    mid(&b, 5, 206.0, Basis::Linked);
}

// 1y at 2%, 1y1y at 4.00980392156863%: 2y at 3%, as 1.02 × 1.0400980392 = 1.03².
#[test]
fn golden_a_mid_through_a_forward() {
    let f = 400.980_392_156_862_7;
    let b = board(
        &[(1, 190.0), (2, 250.0)],
        &[
            ("1y", two_way(199.0, 201.0)),
            ("1y1y", two_way(f - 1.0, f + 1.0)),
        ],
    );
    mid(&b, 2, 300.0, Basis::Linked);
}

// Reference 205: a bid at 210 alone says at least 210, an offer at 203 alone at most 203, and
// a bid at 200 nothing.
#[test]
fn golden_one_sided_quotes_are_bounds() {
    mid(
        &board(&[(10, 205.0)], &[("10y", bid(210.0))]),
        10,
        210.0,
        Basis::Bounded,
    );
    mid(
        &board(&[(10, 205.0)], &[("10y", bid(200.0))]),
        10,
        205.0,
        Basis::Bounded,
    );
    let offer = Quote {
        bid: None,
        offer: at(203.0),
    };
    mid(
        &board(&[(10, 205.0)], &[("10y", offer)]),
        10,
        203.0,
        Basis::Bounded,
    );
}

// 10y 209/211 and 30y 222/224: 13 between the mids. A bid at 14 for the 10s30s: each is moved
// by half a bp, to 209.5 and 223.5, as the two weigh the same.
#[test]
fn golden_a_bound_on_a_spread_moves_both_legs() {
    let b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("30y", two_way(222.0, 224.0)),
            ("10s30s", bid(14.0)),
        ],
    );
    mid(&b, 10, 209.5, Basis::TwoWay);
    mid(&b, 30, 223.5, Basis::TwoWay);
}

// Weights 1/width²: 10y at 210 (2 wide, weight 1/4), 30y at 223 (2 wide), their spread at 14
// (1 wide, weight 1). Minimise (d10² + d30²)/4 + (d30 − d10 − 1)²: d30 = −d10 = d with
// d/2 + 4d − 2 = 0 → by symmetry f(d) = d²/2 + (2d − 1)², f' = d + 4(2d − 1) = 0, d = 4/9.
#[test]
fn golden_a_tight_quote_weighs_more() {
    let b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("30y", two_way(222.0, 224.0)),
            ("10s30s", two_way(13.5, 14.5)),
        ],
    );
    mid(&b, 10, 210.0 - 4.0 / 9.0, Basis::TwoWay);
    mid(&b, 30, 223.0 + 4.0 / 9.0, Basis::TwoWay);
}

// The 10y at 215 is 5 above its reference: the 20y, about which nothing is said, is 5 above its
// own; between a 10y up 5 and a 30y up 1, the 20y is up 3.
#[test]
fn golden_a_tenor_nobody_quotes_moves_with_its_neighbours() {
    let mut b = board(&REF, &[("10y", two_way(214.0, 216.0))]);
    mid(&b, 20, 221.0, Basis::Reference);
    b.set(p("30y"), two_way(223.0, 225.0));
    mid(&b, 20, 219.0, Basis::Reference);
}

// (220 + 220.5) / 2 = 220.25, whatever the reference and however many tenors there are.
#[test]
fn golden_a_two_way_alone_is_exact() {
    for reference in [&REF[..], &REF[1..2], &[]] {
        let b = board(reference, &[("10y", two_way(220.0, 220.5))]);
        let m = b.mids().get(y(10)).unwrap();
        assert!((m.bp - 220.25).abs() < 1e-9, "{}", m.bp);
    }
}

// 10y 2 wide (weight 1/4) and 30y 1 wide (weight 1), their spread at 14 not 13, 1 wide: minimise
// d10²/4 + d30² + (d30 − d10 − 1)². d10/4 = −(d30 − d10 − 1)·1 and d30 = −(d30 − d10 − 1):
// d10 = −4 d30, and d30 = 1 − 5 d30 → d30 = 1/6, d10 = −2/3. The wide one moves four times more.
#[test]
fn golden_the_wide_quote_moves_more_than_the_tight_one() {
    let b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("30y", two_way(222.5, 223.5)),
            ("10s30s", two_way(13.5, 14.5)),
        ],
    );
    mid(&b, 10, 210.0 - 2.0 / 3.0, Basis::TwoWay);
    mid(&b, 30, 223.0 + 1.0 / 6.0, Basis::TwoWay);
    // The spread's mid is approached: 13 + 5/6 of the way to 14.
    let spread = b.mids().level(p("10s30s")).unwrap();
    assert!((spread - 13.0 - 5.0 / 6.0).abs() < 2e-3, "{spread}");
}

// The same widths of 2 for both, but the 10y is old: trusted half, it weighs 1/8 and the 30y 1/4:
// d10 = −2 d30; with the spread 2 wide (1/4): d30 = 1 − d30 − 2 d30... in weights:
// d30/4 = −(d30 − d10 − 1)/4 and d10/8 = (d30 − d10 − 1)/4 → d10 = −2 d30, d30 = 1 − 3 d30,
// d30 = 1/4, d10 = −1/2.
#[test]
fn golden_the_old_quote_moves_more_than_the_fresh_one() {
    let mut b = board(
        &REF,
        &[
            ("30y", two_way(222.0, 224.0)),
            ("10s30s", two_way(13.0, 15.0)),
        ],
    );
    b.set_trusted(p("10y"), two_way(209.0, 211.0), 0.5);
    mid(&b, 10, 209.5, Basis::TwoWay);
    mid(&b, 30, 223.25, Basis::TwoWay);
    // Fresh again: as without the age.
    b.set(p("10y"), two_way(209.0, 211.0));
    mid(&b, 10, 210.0 - 1.0 / 3.0, Basis::TwoWay);
}

// 210 and 223 are 13 apart, the middle of the spread: nothing moves.
#[test]
fn golden_outrights_consistent_with_the_spread_are_not_moved() {
    let b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("30y", two_way(222.5, 223.5)),
            ("10s30s", two_way(12.0, 14.0)),
        ],
    );
    mid(&b, 10, 210.0, Basis::TwoWay);
    mid(&b, 30, 223.0, Basis::TwoWay);
}

// The spread at 16/17 wants the legs 16.5 apart, but a 10y bid at 209 and a 30y offer at 224 let
// them be 15 at most: buying the spread at 15 that way and selling it at 16 is an arbitrage of
// 1 bp, reported; the mids stay inside their own two-ways, at 209 and 224.
#[test]
fn golden_a_quote_that_crosses_another_is_an_arbitrage_and_leaves_the_mids_inside() {
    let b = board(
        &REF,
        &[
            ("10y", two_way(209.0, 211.0)),
            ("30y", two_way(222.0, 224.0)),
            ("10s30s", two_way(16.0, 17.0)),
        ],
    );
    let mids = b.mids();
    for (tenor, low, high) in [(10, 209.0, 211.0), (30, 222.0, 224.0)] {
        let bp = mids.bp(y(tenor)).unwrap();
        assert!((low..=high).contains(&bp), "{tenor}y: {bp}");
    }
    mid(&b, 10, 209.0, Basis::TwoWay);
    mid(&b, 30, 224.0, Basis::TwoWay);
    let pv01 = BTreeMap::from([(y(10), 920.0), (y(30), 2_430.0)]);
    let all = b.arbitrages(&pv01);
    assert_eq!(all.len(), 1, "{all:?}");
    assert!((all[0].edge_bp - 1.0).abs() < 1e-9, "{all:?}");
}

// Nothing live but the 10s30s at 15, the reference being 13: both legs by half of the 2 bp, the
// average of the two staying where it was, as the quote says nothing of the level: 209 and 224.
// Between them a straight line by years (20y: 216), beyond the neighbour's move (5y: 204).
#[test]
fn golden_a_spread_alone_is_shared_by_its_legs() {
    let b = board(&REF, &[("10s30s", two_way(14.0, 16.0))]);
    mid(&b, 10, 209.0, Basis::Bounded);
    mid(&b, 30, 224.0, Basis::Bounded);
    mid(&b, 20, 216.0, Basis::Reference);
    mid(&b, 5, 204.0, Basis::Reference);
}

#[test]
fn a_quote_set_empty_is_forgotten() {
    let mut b = board(&[(10, 205.0)], &[("10y", two_way(209.0, 211.0))]);
    b.set(p("10y"), Quote::default());
    assert_eq!(b.quote(p("10y")), Quote::default());
    mid(&b, 10, 205.0, Basis::Reference);
}

/// The order in which quotes come is nothing, and the same board gives the same bits.
#[test]
fn mids_do_not_depend_on_the_order_of_the_quotes() {
    let quotes = [
        ("10y", two_way(209.0, 211.0)),
        ("10s30s", two_way(12.0, 14.0)),
        ("10y20y", two_way(228.0, 231.0)),
        ("5s10s30s", bid(-9.0)),
        ("5y", two_way(204.5, 205.5)),
    ];
    let reversed: Vec<_> = quotes.iter().copied().rev().collect();
    let bits = |b: &Board| -> BTreeMap<u32, u64> {
        let of = b.mids();
        of.iter()
            .map(|(t, m)| (t.n_years(), m.bp.to_bits()))
            .collect()
    };
    assert_eq!(bits(&board(&REF, &quotes)), bits(&board(&REF, &reversed)));
}

// The second case of `properties.proptest-regressions`, by hand. Bounds only: 2y bid 149.875;
// offers 20y 150.125, 30y 152.0970, 2s5s 64.8719, 20s30s 2.6621, 5y5y 160.8188; and a bid at
// 9.7699 for the 5s10s30s fly. A curve at 150 / 214.747 / 187.321 / 150 / 150 / 150 (2, 5, 10,
// 15, 20, 30y) is inside all of them: the board is not crossed.
//
// The fly says 2·z10 − z5 − z30 ≥ 9.7699 and the forward 5y5y ≈ 2·z10 − z5 (to a few hundredths
// of a bp of convexity at these levels) ≤ 160.8188, so z30 ≤ 160.8188 − 9.7699 ≈ 151.05: the 30y
// must leave its offer of 152.097, where the reference (168) pushes it. An offer that holds a
// tenor down never holds it up: once others need it lower, it is no bound any more.
#[test]
fn golden_a_one_sided_fly_is_a_hard_bound_with_an_offer_that_does_not_bind() {
    let offer = |bp: f64| Quote {
        bid: None,
        offer: at(bp),
    };
    let b = board(
        &[
            (2, 140.0),
            (5, 207.746_942_144_778_4),
            (10, 185.320_937_709_086_42),
            (15, 153.0),
            (20, 158.0),
            (30, 168.0),
        ],
        &[
            ("2y", bid(149.875)),
            ("20y", offer(150.125)),
            ("30y", offer(152.096_978_445_569_25)),
            ("2s5s", offer(64.871_942_144_778_39)),
            ("20s30s", offer(2.662_133_785_428_389_3)),
            ("5s10s30s", bid(9.769_933_273_394_457)),
            ("5y5y", offer(160.818_801_124_254_07)),
        ],
    );
    let mids = b.mids();
    let level = |name: &str| mids.level(p(name)).unwrap();
    // Every quote holds, to the 0.02 bp of the property.
    assert!(
        level("5s10s30s") > 9.769_933 - 0.02,
        "fly {}",
        level("5s10s30s")
    );
    assert!(level("5y5y") < 160.818_801 + 0.02, "5y5y {}", level("5y5y"));
    assert!(level("2y") > 149.875 - 0.02 && level("20y") < 150.125 + 0.02);
    assert!(level("2s5s") < 64.871_942 + 0.02 && level("20s30s") < 2.662_134 + 0.02);
    // The 30y left its offer, below the 151.05 that the fly and the forward leave it.
    assert!(level("30y") < 151.06, "30y {}", level("30y"));
}

// The fly 5s10s30s bid and the 5y5y offer both bound about 2·z10 − z5, the forward but for its
// convexity: a valley one ten-thousandth wide. Moved alike from the reference (what the
// smoothness wants), the fly is 480.4 − 246.2 − 168 = 66.2 under its bid at 80.94 and the
// forward about 234.2 over its offer at 231.62, so both bind: 2·z10 − z5 at the forward's offer
// and the 30y at about 231.62 − 80.94 = 150.68, inside the 20s30s offer (2.22 over a 20y bid at
// 149.07). Nothing else moves the 15y off the middle of its two-way, 150.9525. Linear steps
// alone crossed the valley by ±17,000 bp, kept 3e-5 of each and stopped after 1,000 with the
// 20s30s 0.03 over its offer.
#[test]
fn golden_two_bounds_along_the_same_valley_both_hold() {
    let offer = |bp: f64| Quote {
        bid: None,
        offer: at(bp),
    };
    let b = board(
        &[
            (2, 140.0),
            (5, 246.2),
            (10, 240.2),
            (15, 153.0),
            (20, 158.0),
            (30, 168.0),
        ],
        &[
            ("15y", two_way(149.875, 152.03)),
            ("20y", bid(149.07)),
            ("20s30s", offer(2.22)),
            ("5s10s30s", bid(80.94)),
            ("5y5y", offer(231.62)),
        ],
    );
    let mids = b.mids();
    let level = |name: &str| mids.level(p(name)).unwrap();
    assert!(
        (level("5s10s30s") - 80.94).abs() < 1e-3,
        "fly {}",
        level("5s10s30s")
    );
    assert!(
        (level("5y5y") - 231.62).abs() < 1e-3,
        "5y5y {}",
        level("5y5y")
    );
    assert!(level("20s30s") < 2.22 && level("20y") > 149.07);
    assert!((level("30y") - 150.68).abs() < 0.01, "30y {}", level("30y"));
    mid(&b, 15, 150.9525, Basis::TwoWay);
}

// The same valley with the 30y pinned: one-sided quotes only, around a curve of 150 at 2y, 15y,
// 20y and 30y, 166.08 at 5y and 164.66 at 10y, which meets them all. The fly bid wants
// 2·z10 − z5 at least 13.10 over the 30y, the 5y5y offer at most 163.35, so the 30y must go
// below about 150.25, well under its offer at 151.785. Started from the reference, the 30y
// lands 0.002 over its offer and is held there as an equality; the linear step then runs the
// valley by ±20,000 bp, the section keeps 1e-4 of it, and after 1,000 steps the fly is 0.77
// under its bid and the 5y5y 0.77 over its offer. The damped step lets the 30y go.
#[test]
fn golden_a_bound_held_as_an_equality_is_let_go() {
    let offer = |bp: f64| Quote {
        bid: None,
        offer: at(bp),
    };
    let b = board(
        &[
            (2, 140.0),
            (5, 159.0839),
            (10, 162.6564),
            (15, 153.0),
            (20, 158.0),
            (30, 168.0),
        ],
        &[
            ("10y", bid(163.7798)),
            ("20y", offer(152.3788)),
            ("30y", offer(151.785)),
            ("20s30s", offer(2.343)),
            ("5s10s30s", bid(13.1039)),
            ("5y5y", offer(163.3541)),
        ],
    );
    let mids = b.mids();
    let level = |name: &str| mids.level(p(name)).unwrap();
    // Every quote holds, to the 0.02 bp of the property.
    assert!(
        level("5s10s30s") > 13.1039 - 0.02,
        "fly {}",
        level("5s10s30s")
    );
    assert!(level("5y5y") < 163.3541 + 0.02, "5y5y {}", level("5y5y"));
    assert!(level("10y") > 163.7798 - 0.02 && level("20y") < 152.3788 + 0.02);
    assert!(level("20s30s") < 2.343 + 0.02);
    // The 30y left its offer, below the 150.25 that the fly and the forward leave it.
    assert!(level("30y") < 150.26, "30y {}", level("30y"));
}
