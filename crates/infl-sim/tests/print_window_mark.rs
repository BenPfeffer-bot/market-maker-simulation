//! The mark while the dealers are out around the flash (review wave1b, M2): it stays the last
//! mid seen, never the hidden fair, so the live PnL cannot tell the new level before a dealer
//! quotes it.

mod common;

use infl_core::{Instrument, SimTime, Tenor};

/// The seeds of the review that found the leak.
const SEEDS: [u64; 10] = [42, 1, 7, 9, 10, 101, 102, 103, 104, 105];

#[test]
fn the_mark_is_the_last_mid_not_the_hidden_fair_while_the_dealers_are_out() {
    let one = Instrument::HicpZc(Tenor::years(1).unwrap());
    for seed in SEEDS {
        let mut sim = common::session(seed, false);
        let i = sim.pillar_of(one).unwrap();
        sim.run_until(SimTime::from_hms(10, 59, 30), false);
        assert!(
            sim.order_book(i).mid_bp8().is_none(),
            "seed {seed}: the dealers have pulled their quotes"
        );
        let mark_before = sim.mark_bp(one);
        let fair_before = sim.market().fair_bp(i);
        sim.run_until(SimTime::from_hms(11, 0, 1), false);
        assert!(
            sim.order_book(i).mid_bp8().is_none(),
            "seed {seed}: no dealer is back yet"
        );
        let fair = sim.market().fair_bp(i);
        let mark = sim.mark_bp(one);
        assert!(
            (fair - fair_before).abs() > 1.0,
            "seed {seed}: the print moved the 1y fair by {} bp only",
            fair - fair_before
        );
        assert!(
            (mark - mark_before).abs() < 1e-9,
            "seed {seed}: the mark moved from {mark_before} to {mark} with nobody quoting"
        );
        assert!(
            (mark - fair).abs() > 1.0,
            "seed {seed}: the mark {mark} tells the hidden fair {fair}"
        );
    }
}
