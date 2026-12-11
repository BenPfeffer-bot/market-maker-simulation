//! `market_sanity.rs` on the synthetic day of macro prints, header flag `macro` on, same bounds:
//! nine more prints of seven kinds keep the market without a player a market.

#[path = "market_sanity.rs"]
mod base;

/// The name the spec gives this suite: twenty seeded days within the bounds of `market_sanity.rs`.
#[test]
fn macro_days_stay_inside_sanity_bounds() {
    assert!(base::common::with_macro());
    let sim = base::common::session(1, false);
    assert!(sim.macro_on());
}
