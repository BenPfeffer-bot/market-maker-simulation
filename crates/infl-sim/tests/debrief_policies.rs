//! The debrief tells what each trader policy did and why, under its bank, apart from the flows.

use std::path::Path;

use infl_agents::policy::Mlp;
use infl_core::SimTime;
use infl_data::ReplaySource;
use infl_sim::debrief::Debrief;
use infl_sim::{Sim, load_session};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The shipped day with the banks, the player at ORS: the dealers are KDM, HLB, BTV, NRV, CLG.
fn session(policies: bool) -> Sim<ReplaySource> {
    let (_, _, sim) = load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        false,
    )
    .unwrap();
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
    sim.with_banks(&banks, "ORS")
        .unwrap()
        .with_policies(policies)
}

/// Weights from a fixed little generator (no RNG stream of the sim is touched).
fn random_mlp(hidden: usize, salt: u64) -> Mlp {
    let mut x = 0x9e37_79b9_7f4a_7c15_u64 ^ salt;
    let p: Vec<f64> = (0..Mlp::n_params(hidden))
        .map(|_| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((x >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 3.0
        })
        .collect();
    Mlp::from_params(hidden, &p).named(format!("random-{salt}"))
}

fn close() -> SimTime {
    SimTime::from_hms(23, 0, 0)
}

fn debrief(sim: Sim<ReplaySource>) -> Debrief {
    Debrief::run(sim, &[], close()).unwrap()
}

#[test]
fn each_policy_bank_has_its_lines_with_the_policy_and_a_reason() {
    let mut sim = session(true);
    sim.set_policy("KDM", Box::new(random_mlp(8, 1))).unwrap();
    sim.set_policy("CLG", Box::new(random_mlp(8, 2))).unwrap();
    let d = debrief(sim);
    for (bank, name) in [("KDM", "random-1"), ("CLG", "random-2")] {
        let mine: Vec<_> = d.policies.iter().filter(|l| l.bank == bank).collect();
        assert!(!mine.is_empty(), "no line for {bank}");
        for l in &mine {
            assert_eq!(l.policy, name);
            assert!(!l.text.starts_with(bank), "{}", l.text);
            assert!(l.text.contains("; "), "a reason: {}", l.text);
            assert!(l.t <= close());
        }
    }
    let banks: Vec<&str> = d.policies.iter().map(|l| l.bank.as_str()).collect();
    assert!(
        banks.iter().all(|b| *b == "KDM" || *b == "CLG"),
        "{banks:?}"
    );
    // In time order.
    assert!(d.policies.windows(2).all(|w| w[0].t <= w[1].t));
}

#[test]
fn policy_lines_are_not_flows() {
    let mut sim = session(true);
    sim.set_policy("KDM", Box::new(random_mlp(8, 1))).unwrap();
    let d = debrief(sim);
    assert!(!d.policies.is_empty());
    let leaked = d
        .flows
        .iter()
        .filter(|f| f.flow.reason.contains(" policy "));
    assert_eq!(leaked.count(), 0);
}

#[test]
fn rules_have_no_policy_lines_and_the_same_flows() {
    let off = debrief(session(false));
    let on = debrief(session(true));
    assert!(off.policies.is_empty());
    assert!(on.policies.is_empty());
    assert_eq!(off.flows, on.flows);
}

#[test]
fn a_policy_line_reads_its_bank_policy_and_text() {
    use infl_sim::debrief::PolicyLine;
    let l = PolicyLine::parse(
        SimTime::from_hms(9, 0, 0),
        "KDM policy random-1: quotes 1.12 times the typical width (mid); stale +0.40",
    )
    .unwrap();
    assert_eq!(l.bank, "KDM");
    assert_eq!(l.policy, "random-1");
    assert_eq!(
        l.text,
        "quotes 1.12 times the typical width (mid); stale +0.40"
    );
    assert!(
        PolicyLine::parse(SimTime::from_hms(9, 0, 0), "KDM believes the player long").is_none()
    );
}
