//! `market_sanity.rs` with the named banks, same bounds: the market without a player.

#[path = "market_sanity.rs"]
mod base;

/// Guards the switch in `common`: without it this binary would repeat the other one.
#[test]
fn the_banks_are_on() {
    let sim = base::common::session(1, false);
    assert_eq!(sim.bank_of(infl_core::Party::Player), Some("ORS"));
}
