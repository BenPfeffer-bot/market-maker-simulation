//! The traders' policies of the `policies_*` test binaries (P5 of the trader-policies spec):
//! `super::session` there is the banks' day, the player at ORS, with policies on, so the base
//! files (`market_sanity.rs`, `agent_sanity.rs`, `exploits.rs`) loaded with `#[path]` run their
//! tests, bounds and seeds unchanged against it, and so does `bot.rs`.

use infl_agents::bank::Temperament;
use infl_agents::policy::{
    FADE_RANGE, LEAN_RANGE, Mlp, N_KNOBS, Policy, REQUOTE_RANGE, Rules, TAKE_RANGE, WIDTH_RANGE,
};
use infl_core::{Party, SimTime};
use infl_data::ReplaySource;
use infl_scenario::banks::{Bank, banks_from_str};
use infl_sim::Sim;

fn scenarios() -> std::path::PathBuf {
    super::root().join("scenarios")
}

/// Whether this test binary, named `policies_*`, runs the banks with their policies on.
pub fn on() -> bool {
    env!("CARGO_CRATE_NAME").starts_with("policies_")
}

/// The player's bank.
pub const PLAYER_BANK: &str = "ORS";
/// The banks given a seeded random or a Rules-reproducing policy (`Weights::Random`, `Rules`).
pub const POLICY_BANKS: [&str; 2] = ["KDM", "CLG"];

/// The weights the dealers run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weights {
    /// The weights files `scenarios/banks.toml` names (`policy = ...`).
    Trained,
    /// Seeded random weights on `POLICY_BANKS`: knobs all over their ranges.
    Random,
    /// On `POLICY_BANKS`, an Mlp whose knobs are the bank's temperament: the Rules day through
    /// the policy path.
    Rules,
}

/// The binaries named `policies_*_rules` run the Rules-reproducing Mlps, the others seeded
/// random weights: any policy inside the knob ranges must keep the market sane and unexploitable.
/// `INFL_GUARD_WEIGHTS=trained|random|rules` overrides.
pub fn weights() -> Weights {
    match std::env::var("INFL_GUARD_WEIGHTS").as_deref() {
        Ok("trained") => Weights::Trained,
        Ok("random") => Weights::Random,
        Ok("rules") => Weights::Rules,
        Ok(other) => panic!("INFL_GUARD_WEIGHTS={other}: trained, random or rules"),
        Err(_) if env!("CARGO_CRATE_NAME").ends_with("_rules") => Weights::Rules,
        Err(_) => Weights::Random,
    }
}

/// The trained weights files shipped under `scenarios/policies/`, if any.
pub fn trained_files() -> Vec<std::path::PathBuf> {
    let Ok(dir) = std::fs::read_dir(scenarios().join("policies")) else {
        return Vec::new();
    };
    let mut files: Vec<_> = dir
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    files
}

pub fn banks() -> Vec<Bank> {
    banks_from_str(&std::fs::read_to_string(scenarios().join("banks.toml")).unwrap()).unwrap()
}

/// `session` of a `policies_*` binary: the banks' day with policies on, each dealer running
/// `weights()`.
pub fn apply(sim: Sim<ReplaySource>) -> Sim<ReplaySource> {
    with_weights(sim, weights())
}

/// The shipped day with the banks and policies off: every trader on its temperament.
pub fn rules_session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
    super::anonymous_session(seed, auctions)
        .with_quotes(super::with_quotes())
        .with_banks(&banks(), PLAYER_BANK)
        .unwrap()
}

/// A day with the banks, turned to policies on, running `weights`.
pub fn with_weights(sim: Sim<ReplaySource>, weights: Weights) -> Sim<ReplaySource> {
    let mut sim = sim.with_policies(true);
    match weights {
        Weights::Trained => {
            assert!(!sim.policy_paths().is_empty(), "banks.toml names no policy");
            return sim.load_policies(&scenarios()).unwrap();
        }
        Weights::Random => {
            for (salt, code) in (1..).zip(POLICY_BANKS) {
                sim.set_policy(code, Box::new(random_mlp(8, salt))).unwrap();
            }
        }
        Weights::Rules => {
            let banks = banks();
            for code in POLICY_BANKS {
                let bank = banks.iter().find(|b| b.code == code).unwrap();
                sim.set_policy(code, Box::new(rules_mlp(&temperament(bank))))
                    .unwrap();
            }
        }
    }
    sim
}

/// Weights drawn from a fixed little generator (no RNG stream of the sim is touched), as in
/// `trader_policies.rs`.
pub fn random_mlp(hidden: usize, salt: u64) -> Mlp {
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

/// The trader's temperament as the agents read it from `banks.toml`.
pub fn temperament(bank: &Bank) -> Temperament {
    let t = &bank.temperament;
    Temperament {
        width: t.width,
        requote_ms: t.requote_s * 1000,
        reaction_ms: t.reaction_s * 1000,
        aggressiveness: t.aggressiveness,
        lean: t.lean,
    }
}

/// The knob ranges of an Mlp, in its output order.
pub fn ranges() -> [(f64, f64); N_KNOBS] {
    let mut r = [LEAN_RANGE; N_KNOBS];
    r[6..12].fill(FADE_RANGE);
    r[12] = TAKE_RANGE;
    r[13] = WIDTH_RANGE;
    r[14] = REQUOTE_RANGE;
    r
}

/// The knobs flat, in an Mlp's output order.
pub fn flat(k: &infl_agents::policy::Knobs) -> [f64; N_KNOBS] {
    let mut out = [0.0; N_KNOBS];
    out[..6].copy_from_slice(&k.lean);
    out[6..12].copy_from_slice(&k.fade);
    out[12] = k.take_margin;
    out[13] = k.width;
    out[14] = k.requote;
    out
}

/// Hidden 1, every weight 0: each output bias is the inverse of the squashing at the
/// temperament's knob, `b2 = atanh(2 (x - lo) / (hi - lo) - 1)`, so the knobs are Rules' to
/// rounding, whatever the features.
pub fn rules_mlp(t: &Temperament) -> Mlp {
    let rules = flat(&Rules::new(t).knobs(&Default::default()));
    let mut p = vec![0.0; Mlp::n_params(1)];
    let b2 = p.len() - N_KNOBS;
    for (k, ((x, (lo, hi)), b)) in rules.iter().zip(ranges()).zip(&mut p[b2..]).enumerate() {
        let u = 2.0 * (x - lo) / (hi - lo) - 1.0;
        assert!(
            u.abs() < 1.0,
            "knob {k} of the temperament, {x}, is outside {lo}..{hi}"
        );
        *b = u.atanh();
    }
    Mlp::from_params(1, &p).named("rules-mlp")
}

/// The dealer seat of a bank.
pub fn party_of(sim: &Sim<ReplaySource>, code: &str) -> Party {
    (1..=16)
        .map(Party::Dealer)
        .find(|p| sim.bank_of(*p) == Some(code))
        .unwrap_or_else(|| panic!("no dealer {code}"))
}

/// The dealers running a policy other than their temperament in `session`.
pub fn policy_banks(sim: &Sim<ReplaySource>) -> Vec<String> {
    match weights() {
        Weights::Trained => sim.policy_paths().into_iter().map(|(c, _)| c).collect(),
        _ => POLICY_BANKS.iter().map(|c| c.to_string()).collect(),
    }
}

pub fn end() -> SimTime {
    SimTime::from_hms(23, 0, 0)
}
