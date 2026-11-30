//! Trained policies in a session: behind the `policies` flag, deterministic, replayed.

use std::path::Path;

use infl_agents::policy::{Mlp, Policy};
use infl_core::{Command, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_sim::{Sim, Stop, hash_events, load_session, replay_commands};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The shipped day with the banks, the player at ORS: the dealers are KDM, HLB, BTV, NRV, CLG.
fn session(seed: u64, policies: bool) -> Sim<ReplaySource> {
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
    sim.with_banks(&banks, "ORS")
        .unwrap()
        .with_policies(policies)
}

/// Weights drawn from a fixed little generator (no RNG stream of the sim is touched).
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

fn with_two_policies(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, true);
    sim.set_policy("KDM", Box::new(random_mlp(8, 1))).unwrap();
    sim.set_policy("clg", Box::new(random_mlp(8, 2))).unwrap();
    sim
}

fn day(mut sim: Sim<ReplaySource>) -> Vec<EventRecord> {
    sim.run_until(SimTime::from_hms(23, 0, 0), false);
    sim.take_events()
}

fn said(events: &[EventRecord], what: &str) -> usize {
    let has = |e: &&EventRecord| matches!(&e.event, Event::AgentIntent { text, .. } if text.contains(what));
    events.iter().filter(has).count()
}

#[test]
fn a_policy_is_set_only_with_policies_on_and_only_for_a_dealer() {
    let mut off = session(42, false);
    let e = off
        .set_policy("KDM", Box::new(random_mlp(2, 1)))
        .unwrap_err();
    assert!(e.contains("policies are off"), "{e}");
    let mut on = session(42, true);
    assert!(
        on.set_policy("ORS", Box::new(random_mlp(2, 1)))
            .unwrap_err()
            .contains("player")
    );
    assert!(
        on.set_policy("XYZ", Box::new(random_mlp(2, 1)))
            .unwrap_err()
            .contains("no bank")
    );
    on.set_policy("KDM", Box::new(random_mlp(2, 1))).unwrap();
    // Nothing named in the shipped banks.toml: loading reads nothing and sets nothing.
    assert!(on.policy_paths().is_empty());
}

/// With the flag on and no policy named, the traders run their temperament: the same day.
#[test]
fn policies_on_without_a_policy_is_the_same_day() {
    let off = day(session(7, false));
    let on = day(session(7, true)
        .load_policies(&root().join("scenarios"))
        .unwrap());
    assert_eq!(hash_events(&on), hash_events(&off));
}

/// Random weights on two banks: another day, told in the debrief, the same twice, and their
/// knobs in their ranges.
#[test]
fn a_policy_changes_the_day_deterministically_and_tells_why() {
    let rules = day(session(42, false));
    let a = day(with_two_policies(42));
    let b = day(with_two_policies(42));
    assert_eq!(hash_events(&a), hash_events(&b));
    assert_ne!(hash_events(&a), hash_events(&rules));
    assert!(said(&a, "policy random-") > 0, "no policy line");
    // Told when a knob changes thirds, not at every step: 259 lines of 37119 events here.
    assert!(said(&a, "policy random-") < a.len() / 50);
    assert_eq!(said(&rules, "policy "), 0);
    let mut sim = with_two_policies(42);
    sim.run_until(SimTime::from_hms(10, 0, 0), false);
    let kdm = sim.trader_knobs(Party::Dealer(1)).unwrap();
    assert!((0.5..=2.0).contains(&kdm.requote) && (0.8..=1.5).contains(&kdm.width));
    let hlb = sim.trader_knobs(Party::Dealer(2)).unwrap();
    assert!((hlb.width - 1.1).abs() < 1e-12, "HLB runs its temperament");
}

/// Played with policies on (RFQs answered near the mid, one lift): the commands replay to the
/// same journal.
#[test]
fn a_session_with_policies_replays_identically() {
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let mut sim = with_two_policies(7);
    let (mut journal, mut commands) = (Vec::new(), Vec::new());
    let mut lifted = false;
    let mut issue = |sim: &mut Sim<ReplaySource>, cmd: Command, journal: &mut Vec<EventRecord>| {
        commands.push((sim.time(), cmd.clone()));
        let _ = sim.command(cmd);
        journal.extend(sim.take_events());
    };
    loop {
        let stop = sim.run_until(SimTime::from_hms(23, 0, 0), true);
        journal.extend(sim.take_events());
        let Stop::PlayerRfq(id) = stop else { break };
        let rfq = sim.rfq(id).unwrap().clone();
        let mark = sim.mark_bp(rfq.instr);
        let px = match rfq.client_side {
            Side::Buy => infl_agents::ceil_tick(mark + 0.25),
            Side::Sell => infl_agents::floor_tick(mark - 0.25),
        };
        issue(&mut sim, Command::QuoteRfq { rfq_id: id, px }, &mut journal);
        if !lifted && sim.time() > SimTime::from_hms(11, 30, 0) {
            lifted = true;
            let lift = Command::Aggress {
                instr: ten,
                side: Side::Buy,
                size_mm: 25,
            };
            issue(&mut sim, lift, &mut journal);
        }
    }
    assert!(said(&journal, "policy random-") > 0);
    let end_t = sim.time();
    let mut again = with_two_policies(7);
    let replayed = replay_commands(&mut again, &commands, end_t).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
    assert_eq!(again.player_book().trades(), sim.player_book().trades());
}

#[test]
fn a_policy_names_itself() {
    assert_eq!(random_mlp(1, 3).name(), "random-3");
}

/// A bank whose entry names a weights file runs it, read from the scenarios directory, with
/// policies on only; the weights file round-trips to the same day as the policy it was made of.
#[test]
fn a_policy_named_in_banks_toml_is_loaded_with_policies_on() {
    let dir = std::env::temp_dir().join(format!("infl-policies-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("policies")).unwrap();
    std::fs::write(dir.join("policies/kdm.toml"), random_mlp(8, 1).to_toml()).unwrap();
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let kdm = "aggressiveness = 0.9, lean = 0.7 }";
    let text = text.replacen(kdm, &format!("{kdm}\npolicy = \"policies/kdm.toml\""), 1);
    let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
    let with = |on: bool| {
        let (_, _, sim) = load_session(
            &root().join("scenarios"),
            "2026-03-03",
            &root().join("data/fixings/hicpxt_ea_i15.csv"),
            Some(42),
            false,
        )
        .unwrap();
        let sim = sim.with_banks(&banks, "ORS").unwrap().with_policies(on);
        assert_eq!(
            sim.policy_paths(),
            [("KDM".into(), "policies/kdm.toml".into())]
        );
        day(sim.load_policies(&dir).unwrap())
    };
    let mut set = session(42, true);
    set.set_policy("KDM", Box::new(random_mlp(8, 1))).unwrap();
    assert_eq!(hash_events(&with(true)), hash_events(&day(set)));
    assert_eq!(
        hash_events(&with(false)),
        hash_events(&day(session(42, false)))
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A scenarios directory of its own: the shipped `banks.toml` with KDM naming `policy`, and the
/// files given.
fn scenarios_with(tag: &str, policy: &str, files: &[(&str, String)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("infl-inputs-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("policies")).unwrap();
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let kdm = "aggressiveness = 0.9, lean = 0.7 }";
    let text = text.replacen(kdm, &format!("{kdm}\npolicy = \"{policy}\""), 1);
    std::fs::write(dir.join("banks.toml"), text).unwrap();
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    dir
}

fn inputs(dir: &Path, on: bool) -> Result<infl_sim::Inputs, String> {
    infl_sim::Inputs::load(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
    )?
    .with_bank(dir, Some("ORS"))?
    .with_policies(dir, on)
}

/// Off: nothing is read (the file may as well be missing), the fingerprint and the day are those
/// of a session without policies. On: the fingerprint covers the file, and KDM runs it.
#[test]
fn inputs_read_and_fingerprint_policies_only_when_on() {
    let mlp = random_mlp(8, 1);
    let dir = scenarios_with(
        "on",
        "policies/kdm.toml",
        &[("policies/kdm.toml", mlp.to_toml())],
    );
    let missing = scenarios_with("off", "policies/none.toml", &[]);
    let off = inputs(&missing, false).unwrap();
    let plain = infl_sim::Inputs::load(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
    )
    .unwrap()
    .with_bank(&missing, Some("ORS"))
    .unwrap();
    assert_eq!(off.fingerprint(), plain.fingerprint());
    let on = inputs(&dir, true).unwrap();
    assert_ne!(on.fingerprint(), inputs(&dir, false).unwrap().fingerprint());
    let run = |i: infl_sim::Inputs| day(i.session(Some(42), false).unwrap().2);
    assert_eq!(
        hash_events(&run(off)),
        hash_events(&day(session(42, false)))
    );
    let mut set = session(42, true);
    set.set_policy("KDM", Box::new(mlp)).unwrap();
    assert_eq!(hash_events(&run(on)), hash_events(&day(set)));
    for d in [dir, missing] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Never a silent fallback to the temperament.
#[test]
fn a_missing_or_malformed_policy_is_an_error_naming_the_bank_and_the_path() {
    let missing = scenarios_with("missing", "policies/none.toml", &[]);
    let e = inputs(&missing, true).unwrap_err();
    assert!(e.contains("KDM") && e.contains("policies/none.toml"), "{e}");
    let bad = scenarios_with(
        "bad",
        "policies/bad.toml",
        &[("policies/bad.toml", "hidden = 2\n".into())],
    );
    let e = inputs(&bad, true).unwrap_err();
    assert!(
        e.contains("KDM") && e.contains("policies/bad.toml") && e.contains("no `"),
        "{e}"
    );
    for d in [missing, bad] {
        std::fs::remove_dir_all(d).unwrap();
    }
}
