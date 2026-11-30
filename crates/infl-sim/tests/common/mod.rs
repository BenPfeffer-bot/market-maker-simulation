//! Sessions shared by the market integrity tests.
#![allow(dead_code)] // each test file uses its own part

pub mod bot;
pub mod policies;

use std::path::Path;

use infl_agents::Agents;
use infl_curves::FixingSeries;
use infl_data::{ReplayParams, ReplaySource};
use infl_market::{MarketEngine, MarketParams};
use infl_risk::{Book, HeadOfDesk, LimitsConfig, Pv01Table};
use infl_scenario::Scenario;
use infl_sim::{Sim, SimConfig, load_session};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

const FIXINGS: &str = "data/fixings/hicpxt_ea_i15.csv";

/// The player's bank in the test binaries named `*_banks`, which run the tests of another file
/// with the named banks, and in those named `policies_*`, which add the traders' policies.
fn bank() -> Option<&'static str> {
    let with_banks = env!("CARGO_CRATE_NAME").contains("_banks") || policies::on();
    with_banks.then_some("ORS")
}

/// Whether this test binary plays with the named banks.
pub fn with_banks() -> bool {
    bank().is_some()
}

/// Whether this test binary, named `*_quotes`, plays the quote-driven market.
pub fn with_quotes() -> bool {
    env!("CARGO_CRATE_NAME").contains("_quotes")
}

/// The shipped day.
pub fn session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
    let sim = anonymous_session(seed, auctions).with_quotes(with_quotes());
    let Some(bank) = bank() else {
        return sim;
    };
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
    let sim = sim.with_banks(&banks, bank).unwrap();
    if policies::on() {
        return policies::apply(sim);
    }
    sim
}

fn anonymous_session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
    load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join(FIXINGS),
        Some(seed),
        auctions,
    )
    .unwrap()
    .2
}

/// The same day without agents, so without flow: same factors, Brent, prints and noise. For a
/// quote-driven market: the path of the public information alone (Brent and prints at the betas
/// of `MarketParams`, which are the middle of the agents'), without factors or noise.
pub fn no_flow_session(seed: u64) -> Sim<ReplaySource> {
    let s = Scenario::load(&root().join("scenarios/2026-03-03")).unwrap();
    let fx = FixingSeries::from_csv_str(&std::fs::read_to_string(root().join(FIXINGS)).unwrap())
        .unwrap();
    let pv01 =
        Pv01Table::from_curves(s.date, &s.inflation_open, &s.discount_open, &fx, 10).unwrap();
    let cfg = SimConfig {
        scenario_id: s.id.clone(),
        seed,
        start: s.session_start,
        end: s.session_end,
        step_ms: s.step_ms,
        snapshot_every_ms: s.snapshot_every_ms,
        auctions: false,
        spreads: false,
        brokers: false,
        quotes: false,
    };
    let params = if with_quotes() {
        MarketParams::default().without_noise()
    } else {
        MarketParams::default()
    };
    let market = MarketEngine::new(params, &s.inflation_open, s.session_start, seed);
    Sim::new(
        cfg,
        market,
        ReplaySource::new(&s, seed, ReplayParams::default()),
        Agents {
            dealers: Vec::new(),
            clients: Vec::new(),
        },
        Book::new(pv01),
        LimitsConfig::default(),
        HeadOfDesk::new(Vec::new()),
    )
}

/// The auction platforms of the shipped day.
pub fn platforms() -> Vec<infl_scenario::platforms::PlatformSpec> {
    let dir = root().join("scenarios/2026-03-03");
    let text = infl_scenario::platforms::read_platforms(&dir).unwrap();
    let day = Scenario::load(&dir).unwrap();
    infl_scenario::platforms::platforms_from_str(&text, &day).unwrap()
}
