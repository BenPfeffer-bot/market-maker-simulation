//! `market_sanity.rs` in the quote-driven market, same bounds. The latent fair is the composite there, and
//! the no-flow path the one of the public information alone (`common::no_flow_session`).

#[path = "market_sanity.rs"]
mod base;

#[test]
fn the_market_is_quote_driven() {
    let mut sim = base::common::session(1, false);
    sim.run_until(infl_core::SimTime::from_hms(9, 0, 0), false);
    assert!(sim.composite_bp().is_some());
}
