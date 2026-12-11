//! Shared fixtures for the infl-app integration tests.
#![allow(dead_code)] // each test binary uses a subset

pub mod ui;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_app::view::RfqStatus;
use infl_core::{Bp8, SimTime};
use infl_sim::{Inputs, hash_events, player_commands, replay_commands};

pub const DAY: &str = "2026-03-03";

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn scenarios() -> PathBuf {
    root().join("scenarios")
}

pub fn fixings() -> PathBuf {
    root().join("data/fixings/hicpxt_ea_i15.csv")
}

pub fn fr_fixings() -> PathBuf {
    root().join("data/fixings/frcpixt_fr_i15.csv")
}

pub fn open(seed: u64, journal: JournalTo) -> Session {
    open_in(&scenarios(), seed, journal)
}

pub fn open_in(scenarios_dir: &Path, seed: u64, journal: JournalTo) -> Session {
    open_with(scenarios_dir, &fixings(), seed, journal)
}

pub fn open_with(scenarios_dir: &Path, fixings: &Path, seed: u64, journal: JournalTo) -> Session {
    Session::open(
        scenarios_dir,
        DAY,
        fixings,
        Some(seed),
        journal,
        infl_voice::Persona::plain(infl_voice::Lang::Fr),
    )
    .unwrap()
}

/// With the four old auctions.
pub fn open_old(seed: u64, journal: JournalTo) -> Session {
    let prefs = SessionPrefs {
        platforms: false,
        ..SessionPrefs::default()
    };
    open_prefs(seed, journal, prefs)
}

pub fn open_prefs(seed: u64, journal: JournalTo, prefs: SessionPrefs) -> Session {
    Session::open_with(
        &scenarios(),
        DAY,
        &fixings(),
        Some(seed),
        journal,
        infl_voice::Persona::plain(infl_voice::Lang::Fr),
        prefs,
    )
    .unwrap()
}

/// Replays the journal at `path` on a fresh session, asserts the event stream is
/// identical, and returns the number of player commands it contained.
pub fn assert_replays(path: &Path, hash: u64) -> usize {
    let j = infl_journal::read(path).unwrap();
    let cmds = player_commands(&j.events);
    let inputs = Inputs::load(&scenarios(), &j.header.scenario_id, &fixings())
        .and_then(|i| i.with_bank(&scenarios(), j.header.bank.as_deref()))
        .and_then(|i| i.with_policies(&scenarios(), j.header.policies))
        .and_then(|i| i.with_hours(j.header.game.from, j.header.game.to))
        .and_then(|i| i.with_platforms(&scenarios(), j.header.platforms))
        .and_then(|i| i.with_frcpi(&scenarios(), &fr_fixings(), j.header.frcpi))
        .and_then(|i| i.with_bonds(&scenarios(), &fixings(), &fr_fixings(), j.header.bonds))
        .and_then(|i| i.with_nominals(j.header.nominals))
        .and_then(|i| i.with_iotas(j.header.iotas))
        .and_then(|i| i.with_switches(j.header.switches))
        .map(|i| {
            i.with_fixing_swaps(j.header.fixings)
                .with_rolls(j.header.rolls)
        })
        .and_then(|i| i.with_macro(&scenarios(), j.header.macro_prints))
        .unwrap();
    let (_, _, sim) = inputs
        .session(Some(j.header.seed), j.header.auctions)
        .unwrap();
    let mut sim = sim
        .with_spreads(j.header.spreads)
        .with_flies(j.header.flies)
        .with_brokers(j.header.brokers)
        .with_colour(j.header.colour)
        .with_quotes(j.header.quotes);
    let end_t = j.trailer.as_ref().expect("complete journal").end_t;
    let again = replay_commands(&mut sim, &cmds, end_t).unwrap();
    assert_eq!(
        hash_events(&j.events),
        hash,
        "journal matches what was written"
    );
    assert_eq!(hash_events(&again), hash);
    assert!(again == j.events, "identical event stream");
    cmds.len()
}

/// A file under the test temp dir, unique to `name`.
pub fn tmp(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// Plays at ×60 until `until` (or the close). `trading`: quotes the open RFQs of the
/// player at the IDB mid, and lifts the 10y and shows a 5y two-way along the way.
pub fn play(s: &mut Session, until: SimTime, trading: bool) {
    s.submit("x60").unwrap();
    let mut n = 0;
    while !s.is_over() && s.sim().time() < until {
        s.tick(0.25);
        n += 1;
        if !trading || s.is_over() {
            continue;
        }
        let quotes: Vec<(u64, String)> = s
            .view()
            .rfqs
            .values()
            .filter(|r| r.status == RfqStatus::Open && r.my_quote.is_none())
            .filter_map(|r| {
                let mid = s.sim().order_book(s.sim().pillar_of(r.instr)?).mid_bp8()?;
                Some((r.id, Bp8(mid.round() as i64).to_bp_string()))
            })
            .collect();
        for (id, px) in quotes {
            let _ = s.submit(&format!("q {id} {px}"));
        }
        match n % 400 {
            40 => drop(s.submit("lift 10y 25")),
            41 => {
                let _ = s.submit("5y 204/210 25");
            }
            200 => drop(s.submit("hit 10y 25")),
            300 => drop(s.submit("cxl all")),
            _ => {}
        }
    }
}

/// Plays to the close.
pub fn play_out(s: &mut Session, trading: bool) {
    play(s, SimTime(i64::MAX), trading);
    assert!(s.is_over());
}

/// What eframe would write to disk, in memory.
#[derive(Default)]
pub struct Store(pub BTreeMap<String, String>);

impl eframe::Storage for Store {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}
