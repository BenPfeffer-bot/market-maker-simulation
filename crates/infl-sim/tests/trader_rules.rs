//! With their temperament as policy (`Rules`), the traders of the named banks do what they did
//! before policies existed: whole days with the banks on, pinned.

#[cfg(target_os = "macos")]
use std::path::Path;

#[cfg(target_os = "macos")]
use infl_core::{Event, SimTime};
#[cfg(target_os = "macos")]
use infl_sim::{Sim, hash_events, load_session};

#[cfg(target_os = "macos")]
fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[cfg(target_os = "macos")]
fn day(seed: u64, quotes: bool) -> u64 {
    let (_, _, sim) = load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(seed),
        false,
    )
    .unwrap();
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
    let mut sim: Sim<_> = sim.with_quotes(quotes).with_banks(&banks, "ORS").unwrap();
    sim.run_until(SimTime::from_hms(23, 0, 0), false);
    let events = sim.take_events();
    // The traders did something worth pinning: they believed, and took stale prices.
    let said = |what: &str| {
        let has = |e: &&infl_core::EventRecord| matches!(&e.event, Event::AgentIntent { text, .. } if text.contains(what));
        events.iter().filter(has).count()
    };
    assert!(
        said("believed") > 0 && said("takes a stale price") > 0,
        "seed {seed}"
    );
    hash_events(&events)
}

/// Taken with the trader of 06bc4ce, before `policy.rs`: every lean, fade, take, width and
/// requote of a bank now comes from its policy's knobs, and `Rules` gives back the temperament.
/// Re-pinned once on 2026-11-30 (hedge): the named banks hedge client flow, see the linker
/// supply, wait after a dealer's stale price and believe with refitted widths; before:
/// 0x7fc7325d1d1f09c9, 0xb9503d696640ac7e, 0x7728d597093368b4.
/// Floats come from the platform's libm: the values hold on the desk's platform only.
#[cfg(target_os = "macos")]
#[test]
fn with_rules_a_day_of_the_banks_is_the_one_before_policies() {
    let pinned = [
        (42, false, 0xe42e_8248_e175_2c0f_u64),
        (7, false, 0xbbfb_d7dd_702f_327f),
        (42, true, 0x6bee_8839_3eb8_36f2),
    ];
    let got: Vec<u64> = pinned
        .iter()
        .map(|(seed, quotes, _)| day(*seed, *quotes))
        .collect();
    for ((seed, quotes, hash), got) in pinned.iter().zip(&got) {
        assert_eq!(got, hash, "seed {seed}, quotes {quotes}: {got:#018x}");
    }
}
