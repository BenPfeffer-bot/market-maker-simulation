//! The named banks: whose limits, who deals, and nothing else moves when they are off.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use infl_core::{Command, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_scenario::banks::{Bank, banks_from_str};
use infl_sim::{Inputs, Sim, hash_events, player_commands, replay_commands};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn shipped() -> Vec<Bank> {
    banks_from_str(&std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap()).unwrap()
}

fn session(seed: u64, auctions: bool, spreads: bool, bank: &str) -> Sim<ReplaySource> {
    common::session(seed, auctions)
        .with_spreads(spreads)
        .with_banks(&shipped(), bank)
        .unwrap()
}

fn close() -> SimTime {
    SimTime::from_hms(23, 0, 0)
}

fn day(mut sim: Sim<ReplaySource>) -> Vec<EventRecord> {
    sim.run_until(close(), false);
    sim.take_events()
}

#[test]
fn the_player_gets_the_limits_of_its_bank() {
    for bank in shipped() {
        let sim = session(42, false, false, &bank.code);
        let cfg = &sim.limits().cfg;
        assert!((cfg.bucket_dv01 - bank.limits.bucket_dv01).abs() < 1e-9);
        assert!((cfg.total_dv01 - bank.limits.total_dv01).abs() < 1e-9);
        assert!((cfg.stop_loss - bank.limits.stop_loss).abs() < 1e-9);
        assert!((cfg.warn_ratio - 0.8).abs() < 1e-12);
        assert_eq!(sim.bank_of(Party::Player), Some(bank.code.as_str()));
    }
    assert!(common::session(42, false).bank_of(Party::Player).is_none());
}

#[test]
fn the_five_other_banks_are_the_dealers() {
    let sim = session(42, true, true, "HLB");
    let codes: Vec<Option<&str>> = (1..=6).map(|i| sim.bank_of(Party::Dealer(i))).collect();
    let want = ["ORS", "KDM", "BTV", "NRV", "CLG"].map(Some);
    assert_eq!(codes, [&want[..], &[None]].concat());
    // All of them quote the screen, answer clients and trade.
    let events = day(sim);
    let mut quoted = BTreeSet::new();
    let mut asked = BTreeSet::new();
    for r in &events {
        match &r.event {
            Event::IdbOrder { by, .. } => drop(quoted.insert(*by)),
            Event::RfqQuote { by, .. } => drop(asked.insert(*by)),
            _ => {}
        }
    }
    let five: BTreeSet<Party> = (1..=5).map(Party::Dealer).collect();
    assert_eq!(quoted, five);
    assert_eq!(asked, five);
}

#[test]
fn an_unknown_bank_is_refused() {
    let e = common::session(42, false).with_banks(&shipped(), "XXX");
    assert!(e.err().unwrap().contains("no bank `XXX`"));
}

#[test]
fn same_seed_and_commands_same_journal_with_every_option() {
    for (auctions, spreads) in [(false, false), (true, false), (false, true), (true, true)] {
        let events = || {
            let mut sim = session(7, auctions, spreads, "KDM");
            sim.run_until(SimTime::from_hms(9, 0, 0), false);
            let _ = sim.command(Command::Aggress {
                instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
                side: Side::Buy,
                size_mm: 25,
            });
            sim.run_until(close(), false);
            sim.take_events()
        };
        let a = events();
        assert_eq!(hash_events(&a), hash_events(&events()));
        let mut again = session(7, auctions, spreads, "KDM");
        let replayed = replay_commands(&mut again, &player_commands(&a), close()).unwrap();
        assert_eq!(
            hash_events(&replayed),
            hash_events(&a),
            "{auctions} {spreads}"
        );
    }
}

#[test]
fn another_bank_is_another_day() {
    let hash = |bank| hash_events(&day(session(42, false, false, bank)));
    assert_ne!(hash("KDM"), hash("HLB"));
    // And any case names the same bank.
    assert_eq!(hash("kdm"), hash("KDM"));
}

/// The inputs apply the bank, and pin the file only when the session uses it.
#[test]
fn inputs_apply_the_bank_and_pin_the_file() {
    let load = || {
        Inputs::load(
            &root().join("scenarios"),
            "2026-03-03",
            &root().join("data/fixings/hicpxt_ea_i15.csv"),
        )
        .unwrap()
    };
    let dir = root().join("scenarios");
    let off = load().fingerprint().to_owned();
    assert_eq!(load().with_bank(&dir, None).unwrap().fingerprint(), off);
    let on = load().with_bank(&dir, Some("KDM")).unwrap();
    assert_ne!(on.fingerprint(), off);
    let (_, _, sim) = on.session(Some(42), false).unwrap();
    assert_eq!(sim.bank_of(Party::Player), Some("KDM"));
    assert!(load().with_bank(&dir, Some("XXX")).is_err());
}

/// A day for a real name, and who deals in it.
fn named_day(code: &str, seed: u64) -> (Vec<String>, Vec<EventRecord>) {
    let dir = root().join("scenarios");
    let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
    let inputs = inputs.with_bank(&dir, Some(code)).unwrap();
    let (_, _, sim) = inputs.session(Some(seed), true).unwrap();
    let who = std::iter::once(Party::Player).chain((1..=5).map(Party::Dealer));
    let codes = who.map(|p| sim.bank_of(p).unwrap().to_owned()).collect();
    (codes, day(sim.with_spreads(true).with_brokers(true)))
}

/// Whichever bank the player chooses, the day is the same to the last event but for the codes in
/// the texts of the intents: nothing that anyone does is a function of a real name.
#[test]
fn a_real_name_changes_nothing_but_its_code() {
    let blind = |events: Vec<EventRecord>| -> Vec<String> {
        let text = |r: EventRecord| match r.event {
            Event::AgentIntent { text, .. } => {
                let rest = text.split_once(' ').map_or("", |(_, rest)| rest);
                format!("{} {} intent {rest}", r.seq, r.t)
            }
            event => format!("{} {} {event:?}", r.seq, r.t),
        };
        events.into_iter().map(text).collect()
    };
    let (codes, events) = named_day("BNP", 11);
    assert_eq!(codes[0], "BNP");
    assert!(events.len() > 5_000, "{} events", events.len());
    let want = blind(events);
    for code in ["UBS", "nom"] {
        let (others, events) = named_day(code, 11);
        assert_eq!(others[0], code.to_uppercase());
        assert_ne!(others, codes);
        assert!(blind(events) == want, "{code}");
    }
    // The seed decides who is there.
    assert_ne!(named_day("BNP", 12).0, codes);
}

/// Banks whose limits are below every RFQ of the scenario: they pass, clients get no trade,
/// nobody goes beyond its limit on client flow and nothing breaks.
#[test]
fn banks_too_small_for_the_flow_pass() {
    let small: Vec<Bank> = shipped()
        .into_iter()
        .map(|mut b| {
            b.limits.bucket_dv01 = 50_000.0;
            b.limits.total_dv01 = 50_000.0;
            b
        })
        .collect();
    let sim = common::session(42, true)
        .with_spreads(true)
        .with_banks(&small, "ORS")
        .unwrap();
    let pv01 = |i: Instrument| sim.player_book().pv01_table().get(i.tenor());
    let pv01s: Vec<(Instrument, f64)> = sim
        .pillars()
        .iter()
        .map(|t| (Instrument::HicpZc(*t), pv01(Instrument::HicpZc(*t))))
        .collect();
    let events = day(sim);
    let mut big = BTreeSet::new();
    let mut quotes = 0;
    for r in &events {
        match &r.event {
            Event::RfqIn {
                rfq_id,
                instr,
                size_mm,
                ..
            } => {
                let pv01 = pv01s.iter().find(|x| x.0 == *instr).unwrap().1;
                // From flat, or reducing: at most from one limit to the other.
                if *size_mm as f64 * pv01 > 100_000.0 {
                    big.insert(*rfq_id);
                }
            }
            Event::RfqQuote { rfq_id, .. } => {
                quotes += 1;
                assert!(!big.contains(rfq_id));
            }
            _ => {}
        }
    }
    assert!(
        !big.is_empty() && quotes > 0,
        "{} big, {quotes} quotes",
        big.len()
    );
}
