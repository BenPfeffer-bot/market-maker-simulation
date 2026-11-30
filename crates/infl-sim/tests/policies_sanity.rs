//! `market_sanity.rs` and `agent_sanity.rs` with the named banks and the traders' policies on,
//! same seeds, same bounds (P5 of the trader-policies spec). The base files run unchanged: in a
//! binary named `policies_*`, `common::session` turns the policies on (`common/policies.rs`).
//!
//! The weights: `common::policies::weights()`, the trained files once `banks.toml` names them,
//! seeded random weights on KDM and CLG before (`INFL_GUARD_WEIGHTS` to choose).

// Both base files load `common`, as two `*_banks` binaries would: on purpose.
#![allow(clippy::duplicate_mod)]

#[path = "market_sanity.rs"]
mod market;

#[path = "agent_sanity.rs"]
mod agent;

use std::collections::BTreeMap;

use infl_agents::policy::{N_KNOBS, Policy, Rules};
use infl_core::SimTime;
use market::common::{self, policies as pol};
use pol::Weights;

const KNOB_NAMES: [&str; N_KNOBS] = [
    "lean_2y",
    "lean_5y",
    "lean_10y",
    "lean_15y",
    "lean_20y",
    "lean_30y",
    "fade_2y",
    "fade_5y",
    "fade_10y",
    "fade_15y",
    "fade_20y",
    "fade_30y",
    "take_margin",
    "width",
    "requote",
];

/// Guards the switch: without it this binary would repeat `*_banks`. With random weights the
/// knobs move off the temperament; with Rules-reproducing weights they stay on it.
#[test]
fn the_policies_are_on() {
    let mut sim = common::session(1, false);
    assert_eq!(sim.bank_of(infl_core::Party::Player), Some("ORS"));
    assert!(sim.policies());
    sim.run_until(SimTime::from_hms(10, 0, 0), false);
    let banks = pol::banks();
    for code in pol::policy_banks(&sim) {
        let bank = banks.iter().find(|b| b.code == code).unwrap();
        let rules = pol::flat(&Rules::new(&pol::temperament(bank)).knobs(&Default::default()));
        let knobs = pol::flat(&sim.trader_knobs(pol::party_of(&sim, &code)).unwrap());
        let off = (0..N_KNOBS)
            .map(|k| (knobs[k] - rules[k]).abs())
            .fold(0.0, f64::max);
        println!("{code}: knobs {knobs:.3?}, temperament {rules:.3?}");
        match pol::weights() {
            Weights::Rules => assert!(off < 1e-9, "{code} off its temperament by {off}"),
            _ => assert!(off > 1e-3, "{code} runs its temperament"),
        }
    }
}

/// The ranges the policies' knobs went over: every minute of three days, by bank.
#[test]
fn knob_ranges_seen() {
    let mut seen: BTreeMap<String, [(f64, f64); N_KNOBS]> = BTreeMap::new();
    for seed in [1, 2, 3] {
        let mut sim = common::session(seed, true);
        let codes = pol::policy_banks(&sim);
        let mut t = sim.config().start;
        while t < pol::end() {
            t = t.plus(SimTime::MINUTE);
            sim.run_until(t, false);
            let _ = sim.take_events();
            for code in &codes {
                let Some(k) = sim.trader_knobs(pol::party_of(&sim, code)) else {
                    continue;
                };
                let range = seen
                    .entry(code.clone())
                    .or_insert([(f64::INFINITY, f64::NEG_INFINITY); N_KNOBS]);
                for (r, x) in range.iter_mut().zip(pol::flat(&k)) {
                    *r = (r.0.min(x), r.1.max(x));
                }
            }
        }
    }
    println!("weights {:?}", pol::weights());
    for (code, range) in &seen {
        for ((name, (lo, hi)), (min, max)) in KNOB_NAMES.iter().zip(range).zip(pol::ranges()) {
            println!("knob {code} {name:<12} seen {lo:.3}..{hi:.3} of {min}..{max}");
            assert!(*lo >= min - 1e-12 && *hi <= max + 1e-12, "{code} {name}");
        }
    }
    assert_eq!(
        seen.len(),
        pol::policy_banks(&common::session(1, false)).len()
    );
}
