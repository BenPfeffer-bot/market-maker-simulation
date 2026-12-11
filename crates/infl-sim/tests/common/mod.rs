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
    if with_macro() {
        return macro_inputs().session(Some(seed), auctions).unwrap().2;
    }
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
    let s = match with_macro() {
        true => macro_inputs().day(seed),
        false => Scenario::load(&root().join("scenarios/2026-03-03")).unwrap(),
    };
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
        flies: false,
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

/// A copy of the shipped scenarios in a fresh directory named after `label`, with `macro_toml` as
/// the 3 March day's `macro.toml`: the shipped day stays untouched by the macro tests. When
/// `macro_toml` has its own EA flash headline, the copy's `scenario.toml` loses its prints: the day's
/// EA flash is then drawn per seed like the rest. Made once per label and process: tests run in
/// threads.
pub fn macro_scenarios(label: &str, macro_toml: &str) -> std::path::PathBuf {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    static MADE: Mutex<BTreeMap<String, std::path::PathBuf>> = Mutex::new(BTreeMap::new());
    let mut made = MADE.lock().unwrap();
    if let Some(dir) = made.get(label) {
        return dir.clone();
    }
    let dir = std::env::temp_dir().join(format!(
        "infl-macro-{}-{}-{label}",
        env!("CARGO_CRATE_NAME"),
        std::process::id()
    ));
    let day = dir.join("2026-03-03");
    std::fs::create_dir_all(&day).unwrap();
    let from = root().join("scenarios");
    std::fs::copy(from.join("banks.toml"), dir.join("banks.toml")).unwrap();
    for e in std::fs::read_dir(from.join("2026-03-03")).unwrap() {
        let path = e.unwrap().path();
        std::fs::copy(&path, day.join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(day.join("macro.toml"), macro_toml).unwrap();
    if macro_toml.contains("kind = \"hicp_flash_headline\"") {
        let scenario = std::fs::read_to_string(day.join("scenario.toml")).unwrap();
        std::fs::write(day.join("scenario.toml"), without_prints(&scenario)).unwrap();
    }
    made.insert(label.to_owned(), dir.clone());
    dir
}

/// `scenario.toml` without its `[[prints]]` tables.
fn without_prints(text: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for line in text.lines() {
        if line.starts_with('[') {
            skip = line.trim() == "[[prints]]";
        }
        if !skip {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The synthetic day of macro prints of the macro suites (spec §4).
pub const MACRO_SYNTHETIC: &str = include_str!("../fixtures/macro_synthetic.toml");

/// Whether this test binary, named `*_macro*`, plays the synthetic day of macro prints with the
/// header flag `macro` on.
pub fn with_macro() -> bool {
    env!("CARGO_CRATE_NAME").contains("_macro")
}

/// Whether this test binary, named `*_frcpi`, adds the FR lines (header flag `frcpi`) and
/// [`FR_CPI_FLASH`] to the synthetic macro day.
pub fn with_frcpi() -> bool {
    env!("CARGO_CRATE_NAME").contains("_frcpi")
}

/// A synthetic FR CPI flash at 08:45 (INSEE's time), drawn per seed given the day's EA flash
/// (`infl_market::MacroParams::synthetic_draw`); made up, not a public figure.
pub const FR_CPI_FLASH: &str = r#"
[[prints]]
id = "SYN_FR_CPI_FLASH"
time = "08:45"
kind = "fr_cpi_flash"
reference_month = "2026-02"
consensus = 1.0
prior = 0.9
importance = 2
source = "synthetic test fixture"
status = "synthetic"
"#;

/// The inputs of the macro suites: the synthetic day, macro on; with the FR lines and a FR CPI
/// flash in the `*_frcpi` binaries.
pub fn macro_inputs() -> infl_sim::Inputs {
    let (label, text) = match with_frcpi() {
        true => ("suite_frcpi", format!("{MACRO_SYNTHETIC}{FR_CPI_FLASH}")),
        false => ("suite", MACRO_SYNTHETIC.to_owned()),
    };
    let dir = macro_scenarios(label, &text);
    let fr = root().join("data/fixings/frcpixt_fr_i15.csv");
    infl_sim::Inputs::load(&dir, "2026-03-03", &root().join(FIXINGS))
        .unwrap()
        .with_frcpi(&dir, &fr, with_frcpi())
        .unwrap()
        .with_macro(&dir, true)
        .unwrap()
}
