//! A refused command changes nothing: what the player reads as refused must not trade.

use std::path::Path;

use infl_core::{Bp8, Command, Instrument, Side, SimTime, SpreadId, Tenor};
use infl_data::ReplaySource;
use infl_sim::{Sim, load_session};

/// The shipped day at 09:00, with spreads: every book is two-sided.
fn at_nine() -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let (_, _, sim) = load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        false,
    )
    .unwrap();
    let mut sim = sim.with_spreads(true);
    sim.run_until(SimTime::from_hms(9, 0, 0), false);
    sim
}

/// The market fell under a bid the player left: the two-way around the new level crosses it.
#[test]
fn a_two_way_refused_for_its_offer_posts_no_bid() {
    let mut sim = at_nine();
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let i = sim.pillar_of(ten).unwrap();
    let bid = sim.order_book(i).best(Side::Buy).unwrap().0;
    sim.command(Command::Post {
        instr: ten,
        side: Side::Buy,
        px: bid,
        size_mm: 25,
    })
    .unwrap();
    let before = sim.player_orders();
    assert_eq!(before.len(), 1);
    let refused = sim.command(Command::TwoWay {
        instr: ten,
        bid: Bp8(bid.0 - 8),
        offer: bid,
        size_mm: 25,
    });
    assert_eq!(
        refused,
        Err("would cross your own resting order".to_string())
    );
    assert_eq!(sim.player_orders(), before);
}

#[test]
fn a_spread_two_way_refused_for_its_offer_posts_no_bid() {
    let mut sim = at_nine();
    let spread: SpreadId = "5s10s".parse().unwrap();
    let bid = sim
        .spread_book(spread)
        .and_then(|b| b.best(Side::Buy))
        .unwrap()
        .0;
    sim.command(Command::PostSpread {
        spread,
        side: Side::Buy,
        px: bid,
        size_mm: 10,
    })
    .unwrap();
    let before = sim.player_spread_orders();
    assert_eq!(before.len(), 1);
    let refused = sim.command(Command::TwoWaySpread {
        spread,
        bid: Bp8(bid.0 - 8),
        offer: bid,
        size_mm: 10,
    });
    assert_eq!(
        refused,
        Err("would cross your own resting order".to_string())
    );
    assert_eq!(sim.player_spread_orders(), before);
}
