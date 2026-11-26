//! Golden: implied bids and offers, the orders that give them, and arbitrage.

use std::collections::BTreeMap;

use infl_core::Side::{Buy, Sell};
use infl_core::{Bp8, Side, Tenor};
use infl_implied::{Arbitrage, Board, Chain, MAX_LINKS, Price, Product, Pv01, Quote};

fn y(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

fn p(s: &str) -> Product {
    s.parse().unwrap()
}

fn pv01() -> Pv01 {
    BTreeMap::from([
        (y(2), 195.0),
        (y(5), 480.0),
        (y(10), 920.0),
        (y(20), 1_750.0),
        (y(30), 2_430.0),
    ])
}

fn curve(t: Tenor) -> Option<f64> {
    BTreeMap::from([
        (2, 200.0),
        (5, 205.0),
        (10, 210.0),
        (20, 216.0),
        (30, 223.0),
    ])
    .get(&t.n_years())
    .copied()
}

fn board(quotes: &[(&str, &str)]) -> Board {
    let all = [2, 5, 10, 20, 30].map(|n| (y(n), curve(y(n)).unwrap()));
    let mut b = Board::new(BTreeMap::from(all));
    for (name, quote) in quotes {
        b.set(p(name), q(quote));
    }
    b
}

/// `209/211`, `210/`, `/212`, all in 25mm; `210x50/` in 50mm.
fn q(text: &str) -> Quote {
    let side = |s: &str| {
        let (bp, mm) = s.split_once('x').unwrap_or((s, "25"));
        (!s.is_empty()).then(|| Price {
            bp: bp.parse().unwrap(),
            mm: mm.parse().unwrap(),
        })
    };
    let (bid, offer) = text.split_once('/').unwrap();
    Quote {
        bid: side(bid),
        offer: side(offer),
    }
}

/// What the chain does: (product, side, price, weight).
fn links(c: &Chain) -> Vec<(String, Side, f64, f64)> {
    let of = c.links.iter();
    of.map(|l| (l.product.to_string(), l.side, l.bp, l.weight))
        .collect()
}

#[track_caller]
fn gives(b: &Board, target: &str, side: Side, bp: f64, want: &[(&str, Side, f64, f64)]) -> Chain {
    let c = b.implied(p(target), side).expect("an implied price");
    assert!((c.bp - bp).abs() < 1e-6, "{} vs {bp}", c.bp);
    assert_eq!((c.target, c.side), (p(target), side));
    let mut got = links(&c);
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let mut want = want.to_vec();
    want.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (g, w) in got.iter().zip(&want) {
        assert_eq!((g.0.as_str(), g.1), (w.0, w.1), "{got:?}");
        assert!(
            (g.2 - w.2).abs() < 1e-9 && (g.3 - w.3).abs() < 1e-6,
            "{got:?}"
        );
    }
    c
}

// The example of the brief: a bid for 10s30s at 13 and a bid for 10y at 210 imply a 30y bid of
// 223. Who sells 30y there sells the spread at 13 (sells 30y, buys 10y) and sells the 10y it
// got at 210: 13 + 210.
#[test]
fn golden_a_bid_for_the_spread_and_for_the_short_leg_is_a_bid_for_the_long_one() {
    let b = board(&[("10s30s", "13/"), ("10y", "210/")]);
    let sells = [("10s30s", Sell, 13.0, 1.0), ("10y", Sell, 210.0, 1.0)];
    gives(&b, "30y", Buy, 223.0, &sells);
    // Nothing is offered, nor bid elsewhere.
    for (target, side) in [("30y", Sell), ("10y", Buy), ("10y", Sell), ("10s30s", Buy)] {
        assert_eq!(b.implied(p(target), side), None, "{target} {side}");
    }
}

// Offered at 15 and at 212: who buys 30y buys the spread at 15 and the 10y at 212.
#[test]
fn golden_offers_the_same_way() {
    let b = board(&[("10s30s", "13/15"), ("10y", "210/212")]);
    let buys = [("10s30s", Buy, 15.0, 1.0), ("10y", Buy, 212.0, 1.0)];
    gives(&b, "30y", Sell, 227.0, &buys);
}

// To sell 10y: buy the spread at 15 (buys 30y, sells 10y), sell the 30y at 224: 224 − 15 = 209.
// To buy 10y: sell the spread at 13, buy the 30y at 226: 226 − 13 = 213.
#[test]
fn golden_the_short_leg_takes_the_other_side_of_the_spread() {
    let b = board(&[("10s30s", "13/15"), ("30y", "224/226")]);
    let bid = [("10s30s", Buy, 15.0, 1.0), ("30y", Sell, 224.0, 1.0)];
    gives(&b, "10y", Buy, 209.0, &bid);
    let offer = [("10s30s", Sell, 13.0, 1.0), ("30y", Buy, 226.0, 1.0)];
    gives(&b, "10y", Sell, 213.0, &offer);
}

// Bid 224 − 212 = 12, offer 226 − 210 = 16.
#[test]
fn golden_a_spread_by_its_legs() {
    let b = board(&[("10y", "210/212"), ("30y", "224/226")]);
    let bid = [("10y", Buy, 212.0, 1.0), ("30y", Sell, 224.0, 1.0)];
    gives(&b, "10s30s", Buy, 12.0, &bid);
    let offer = [("10y", Sell, 210.0, 1.0), ("30y", Buy, 226.0, 1.0)];
    gives(&b, "10s30s", Sell, 16.0, &offer);
}

// 10s30s = 10s20s + 20s30s: bid 5 + 6 = 11, with no outright at all.
#[test]
fn golden_a_spread_by_two_spreads() {
    let b = board(&[("10s20s", "5/7"), ("20s30s", "6/8")]);
    let sells = [("10s20s", Sell, 5.0, 1.0), ("20s30s", Sell, 6.0, 1.0)];
    gives(&b, "10s30s", Buy, 11.0, &sells);
}

// Four links: 5y + 5s10s + 10s20s + 20s30s: 204 + 4 + 5 + 6 = 219; a fifth would be one too many.
#[test]
fn golden_several_links_and_no_more_than_the_maximum() {
    assert_eq!(MAX_LINKS, 4);
    let mut b = board(&[
        ("5y", "204/206"),
        ("5s10s", "4/6"),
        ("10s20s", "5/7"),
        ("20s30s", "6/8"),
    ]);
    let c = b.implied(p("30y"), Buy).unwrap();
    assert!((c.bp - 219.0).abs() < 1e-9 && c.links.len() == 4, "{c:?}");
    b.set(p("5y"), Quote::default());
    b.set(p("2y"), q("199/201"));
    b.set(p("2s5s"), q("3/5"));
    assert_eq!(b.implied(p("30y"), Buy), None);
}

// Bid of the fly 5s10s30s: sells the fly = sells twice the 10y, buys 5y and 30y:
// 2 × 210 − 206 − 226 = −12. Offer: 2 × 212 − 204 − 224 = −4.
#[test]
fn golden_a_fly_by_its_legs() {
    let b = board(&[("5y", "204/206"), ("10y", "210/212"), ("30y", "224/226")]);
    let bid = [
        ("10y", Sell, 210.0, 2.0),
        ("30y", Buy, 226.0, 1.0),
        ("5y", Buy, 206.0, 1.0),
    ];
    gives(&b, "5s10s30s", Buy, -12.0, &bid);
    let offer = [
        ("10y", Buy, 212.0, 2.0),
        ("30y", Sell, 224.0, 1.0),
        ("5y", Sell, 204.0, 1.0),
    ];
    gives(&b, "5s10s30s", Sell, -4.0, &offer);
}

// A fly bid at −6 says of the belly: sells half the fly, which sells the 10y and buys half of
// each wing, sold at 204 and 224: (−6 + 204 + 224) / 2 = 211. Of a wing: the 5y is sold by
// buying the fly at −2 (buys twice the 10y), selling twice the 10y at 210 and buying the 30y at
// 226: 2 × 210 − 226 + 2 = 196.
#[test]
fn golden_a_belly_and_a_wing_by_the_fly() {
    let b = board(&[("5s10s30s", "-6/-2"), ("5y", "204/206"), ("30y", "224/226")]);
    let bid = [
        ("30y", Sell, 224.0, 0.5),
        ("5s10s30s", Sell, -6.0, 0.5),
        ("5y", Sell, 204.0, 0.5),
    ];
    gives(&b, "10y", Buy, 211.0, &bid);
    let b = board(&[
        ("5s10s30s", "-6/-2"),
        ("10y", "210/212"),
        ("30y", "224/226"),
    ]);
    let bid = [
        ("10y", Sell, 210.0, 2.0),
        ("30y", Buy, 226.0, 1.0),
        ("5s10s30s", Buy, -2.0, 1.0),
    ];
    gives(&b, "5y", Buy, 196.0, &bid);
}

// 2·B − A − C = (B − A) − (C − B): the fly is bid by selling 5s10s at 4 and buying 10s30s at
// 15: 4 − 15 = −11.
#[test]
fn golden_a_fly_by_two_spreads() {
    let b = board(&[("5s10s", "4/6"), ("10s30s", "13/15")]);
    let bid = [("10s30s", Buy, 15.0, 1.0), ("5s10s", Sell, 4.0, 1.0)];
    gives(&b, "5s10s30s", Buy, -11.0, &bid);
}

// The forward rises with the long rate and falls with the short one: its bid is the 30y bid
// over the 10y offer, (1.0223^30 / 1.0212^10)^(1/20) − 1: 30 ln 1.0223 = 0.6616498, 10 ln
// 1.0212 = 0.2098041, difference 0.4518457, over 20 0.0225923; exp less 1 = 2.2850444%.
// Its offer, 1.0226 over 1.0210: 2.3400941%.
#[test]
fn golden_a_forward_by_its_legs() {
    let b = board(&[("10y", "210/212"), ("30y", "223/226")]);
    let c = b.implied(p("10y20y"), Buy).unwrap();
    assert!((c.bp - 228.504_442_504_6).abs() < 1e-6, "{}", c.bp);
    let sides: Vec<(String, Side)> = links(&c).into_iter().map(|l| (l.0, l.1)).collect();
    assert!(sides.contains(&("10y".into(), Buy)) && sides.contains(&("30y".into(), Sell)));
    let c = b.implied(p("10y20y"), Sell).unwrap();
    assert!((c.bp - 234.009_400_092_2).abs() < 1e-6, "{}", c.bp);
}

// (1 + z30)^30 = (1 + z10)^10 (1 + f)^20: a forward bid at 3% and a 10y bid at 2% are a 30y bid
// at 2.665582061591509% (product.rs), far from the curve and exact all the same. Back, the
// 10y: sells it by buying the forward offered at 3% and selling the 30y bid at that rate: 2%.
#[test]
fn golden_an_outright_by_a_forward() {
    let b = board(&[("10y20y", "300/"), ("10y", "200/")]);
    let c = b.implied(p("30y"), Buy).unwrap();
    assert!((c.bp - 266.558_206_159_150_9).abs() < 1e-6, "{}", c.bp);
    assert!(c.links.iter().all(|l| l.side == Sell), "{c:?}");
    let b = board(&[("10y20y", "/300"), ("30y", "266.5582061591509/")]);
    let c = b.implied(p("10y"), Buy).unwrap();
    assert!((c.bp - 200.0).abs() < 1e-6, "{}", c.bp);
    let forward = c.links.iter().find(|l| l.product == p("10y20y")).unwrap();
    assert_eq!(forward.side, Buy);
}

// The best of several: straight from the 5s30s and the 5y, 204 + 20 = 224, better than 223.
#[test]
fn the_best_chain_is_kept_and_the_shorter_of_two_equal_ones() {
    let mut b = board(&[
        ("10s30s", "13/"),
        ("10y", "210/"),
        ("5s30s", "20/"),
        ("5y", "204/"),
    ]);
    gives(
        &b,
        "30y",
        Buy,
        224.0,
        &[("5s30s", Sell, 20.0, 1.0), ("5y", Sell, 204.0, 1.0)],
    );
    // 5y + 5s10s + 10s30s = 206 + 4 + 13 = 223 too, with one link more.
    b.set(p("5s30s"), Quote::default());
    b.set(p("5y"), q("206/"));
    b.set(p("5s10s"), q("4/"));
    assert_eq!(b.implied(p("30y"), Buy).unwrap().links.len(), 2);
}

#[test]
fn implied_is_never_the_price_shown_and_best_may_be() {
    let mut b = board(&[("30y", "222/"), ("10s30s", "13/"), ("10y", "210/")]);
    assert!((b.implied(p("30y"), Buy).unwrap().bp - 223.0).abs() < 1e-9);
    let best = b.best(p("30y"), Buy).unwrap();
    assert!((best.bp - 223.0).abs() < 1e-9 && best.links.len() == 2);
    b.set(p("30y"), q("224/"));
    let best = b.best(p("30y"), Buy).unwrap();
    assert!((best.bp - 224.0).abs() < 1e-9, "{best:?}");
    assert_eq!(links(&best), [("30y".to_owned(), Sell, 224.0, 1.0)]);
    assert_eq!(b.best(p("20y"), Buy), None);
}

/// A crossed market does not run round in circles: no quote is used twice, and no tenor is
/// opened again.
#[test]
fn a_crossed_market_makes_no_cycle() {
    let b = board(&[
        ("10y", "210/212"),
        ("30y", "230/231"),
        ("10s30s", "13/15"),
        ("5s10s", "9/10"),
        ("5y", "204/206"),
        ("5s30s", "18/19"),
    ]);
    for target in ["10y", "30y", "5y", "10s30s", "5s10s30s", "10y20y"] {
        for side in [Buy, Sell] {
            if let Some(c) = b.implied(p(target), side) {
                let mut names: Vec<_> = c.links.iter().map(|l| l.product).collect();
                names.sort();
                names.dedup();
                assert!(names.len() == c.links.len() && names.len() <= MAX_LINKS);
                assert!(!names.contains(&p(target)), "{c:?}");
            }
        }
    }
}

// 10mm of 30y is 24,300 EUR/bp: 10mm of the spread (26mm of 10y bought), and 26.41 → 26mm of
// 10y sold. Short 10mm of 30y, as wanted, and nothing of 10y: 26 − 26.
#[test]
fn golden_the_sizes_of_a_chain() {
    let b = board(&[("10s30s", "13/"), ("10y", "210x50/")]);
    let c = b.implied(p("30y"), Buy).unwrap();
    let plan = c.plan(10, &pv01(), curve).unwrap();
    let orders: Vec<_> = plan
        .orders
        .iter()
        .map(|o| (o.product.to_string(), o.side, o.mm, o.legs.len()))
        .collect();
    let want =
        [("10s30s", Sell, 10, 2), ("10y", Sell, 26, 1)].map(|w| (w.0.to_owned(), w.1, w.2, w.3));
    assert!(
        want.iter().all(|w| orders.contains(w)) && orders.len() == 2,
        "{orders:?}"
    );
    assert!(
        plan.remains.values().all(|r| r.abs() < 1e-9),
        "{:?}",
        plan.remains
    );
}

// 25mm of 30y sold against 25 × 2,430 / 920 = 66.03 → 66mm of 10y bought: the spread is sold in
// 60,750 EUR/bp, the 10y bought carries 60,720: 30 EUR/bp of 10y are missing.
#[test]
fn golden_what_whole_millions_leave() {
    let b = board(&[("10y", "210/212x100"), ("30y", "224/226")]);
    let c = b.implied(p("10s30s"), Buy).unwrap();
    let plan = c.plan(25, &pv01(), curve).unwrap();
    assert_eq!(plan.mm, 25);
    let left = plan.remains[&y(10)];
    assert!((left + 30.0).abs() < 1e-6, "{:?}", plan.remains);
    assert!(plan.remains.get(&y(30)).is_none_or(|r| r.abs() < 1e-9));
    assert_eq!(c.plan(25, &BTreeMap::new(), curve), None, "no DV01");
}

// 50mm of 10y bid: 19mm of 30y is 46,170 EUR/bp, 50.18 → 50mm of 10y; 20mm would be 52.83.
// The spread alone would allow 25.
#[test]
fn golden_the_largest_size_of_a_chain() {
    let b = board(&[("10s30s", "13/"), ("10y", "210x50/")]);
    let c = b.implied(p("30y"), Buy).unwrap();
    assert_eq!(c.max_mm(&pv01()), Some(19));
    let b = board(&[("10s30s", "13x7/"), ("10y", "210x50/")]);
    assert_eq!(b.implied(p("30y"), Buy).unwrap().max_mm(&pv01()), Some(7));
    // 1mm of 30y already needs 3mm of 10y (2.64): none with 1mm there.
    let b = board(&[("10s30s", "13/"), ("10y", "210x1/")]);
    assert_eq!(b.implied(p("30y"), Buy).unwrap().max_mm(&pv01()), Some(0));
}

fn names(a: &Arbitrage) -> Vec<(String, Side)> {
    let mut all: Vec<_> = a
        .links
        .iter()
        .map(|l| (l.product.to_string(), l.side))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

// The 30y is bid at 223 by the chain and offered at 222.5: buy it, sell the spread and the 10y:
// 0.5 bp. 10mm offered: 24,300 EUR/bp, 12,150 EUR.
#[test]
fn golden_an_executable_arbitrage() {
    let b = board(&[("10s30s", "13/"), ("10y", "210x50/"), ("30y", "/222.5x10")]);
    let all = b.arbitrages(&pv01());
    assert_eq!(
        all.len(),
        1,
        "once, whichever quote it is seen from: {all:?}"
    );
    let a = &all[0];
    let want = [("10s30s", Sell), ("10y", Sell), ("30y", Buy)].map(|w| (w.0.to_owned(), w.1));
    assert_eq!(names(a), want);
    assert!((a.edge_bp - 0.5).abs() < 1e-9, "{a:?}");
    assert!((a.edge_eur - 12_150.0).abs() < 1.0, "{a:?}");
    let mm: BTreeMap<String, i64> = a
        .plan
        .orders
        .iter()
        .map(|o| (o.product.to_string(), o.mm))
        .collect();
    assert_eq!((mm["30y"], mm["10s30s"], mm["10y"]), (10, 10, 26));
}

#[test]
fn no_arbitrage_at_the_same_price_nor_without_the_sizes() {
    // 223 against 223.
    let b = board(&[("10s30s", "13/"), ("10y", "210x50/"), ("30y", "/223")]);
    assert!(b.arbitrages(&pv01()).is_empty());
    // One million of 10y: not the 3mm that 1mm of 30y needs.
    let b = board(&[("10s30s", "13/"), ("10y", "210x1/"), ("30y", "/222.5")]);
    assert!(b.arbitrages(&pv01()).is_empty());
    // A DV01 is not known.
    let b = board(&[("10s30s", "13/"), ("10y", "210x50/"), ("30y", "/222.5")]);
    assert!(b.arbitrages(&BTreeMap::new()).is_empty());
}

// Through a forward: 10y offered at 210 and 10y20y offered at 228 give a 30y at
// 30 ln(1 + z) = 10 ln 1.021 + 20 ln 1.0228 = 0.2078254 + 0.4508815 = 0.6587069: 2.2199831%,
// some 222 bp, against a 30y bid at 223: about 1 bp.
#[test]
fn golden_an_arbitrage_through_a_forward() {
    let b = board(&[("10y", "/210x100"), ("10y20y", "/228x100"), ("30y", "223/")]);
    let all = b.arbitrages(&pv01());
    assert_eq!(all.len(), 1, "{all:?}");
    assert!((all[0].edge_bp - 1.0).abs() < 0.01, "{:?}", all[0]);
    let want = [("10y", Buy), ("10y20y", Buy), ("30y", Sell)].map(|w| (w.0.to_owned(), w.1));
    assert_eq!(names(&all[0]), want);
}

#[test]
fn a_price_is_made_of_ticks() {
    let price = Price::at(Bp8(1_959), 25);
    assert!((price.bp - 244.875).abs() < 1e-12);
    assert_eq!(price.mm, 25);
}

/// The same board gives the same chains, whatever the order of its quotes.
#[test]
fn chains_do_not_depend_on_the_order_of_the_quotes() {
    let quotes = [
        ("10y", "210/212"),
        ("30y", "224/226"),
        ("10s30s", "13/15"),
        ("5s10s30s", "-9/-5"),
        ("5y", "204/206"),
        ("10y20y", "229/232"),
    ];
    let reversed: Vec<_> = quotes.iter().copied().rev().collect();
    let (a, b) = (board(&quotes), board(&reversed));
    for target in ["5y", "10y", "30y", "10s30s", "5s10s30s", "10y20y"] {
        for side in [Buy, Sell] {
            assert_eq!(a.implied(p(target), side), b.implied(p(target), side));
        }
    }
}
