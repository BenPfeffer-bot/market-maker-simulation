//! Debrief of a live session and of a saved journal (M6).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{DAY, fixings, open, open_in, open_with, play, play_out, scenarios, tmp};
use infl_app::debrief::debrief_journal;
use infl_app::session::{JournalTo, Session};
use infl_core::{Event, SimTime};
use infl_journal::{Header, JournalWriter};
use infl_sim::debrief::Debrief;
use infl_sim::hash_events;

/// Attribution tolerance (design doc), EUR.
const TOL: f64 = 1e-6;

fn assert_sums(d: &Debrief, pnl: f64) {
    assert!((d.pnl - pnl).abs() < TOL, "{} vs {pnl}", d.pnl);
    assert!((d.attribution.total.total() - pnl).abs() < TOL);
    let by_trade: f64 = d.trades.iter().map(|t| t.split.total()).sum();
    let by_group: f64 = d.groups.iter().map(|g| g.split.total()).sum();
    assert!((by_trade - pnl).abs() < TOL && (by_group - pnl).abs() < TOL);
}

fn refused(r: Result<Debrief, String>, why: &str) {
    let e = r.expect_err("must be refused");
    assert!(e.contains(why), "`{e}` should mention `{why}`");
}

#[test]
fn no_debrief_before_the_close() {
    let mut s = open(7, JournalTo::Off);
    refused(s.debrief(), "close");
    play(&mut s, SimTime::from_hms(9, 0, 0), true);
    s.submit("pause").unwrap();
    refused(s.debrief(), "close");
}

#[test]
fn debrief_of_a_finished_session_sums_to_its_pnl() {
    let mut s = open(7, JournalTo::Off);
    play_out(&mut s, true);
    let d = s.debrief().unwrap();
    assert_sums(&d, s.sim().player_pnl());
    assert!(d.pnl.abs() > 1.0);
    assert_eq!(d.trades.len(), s.sim().player_book().trades().len());
    assert!(d.trades.len() > 5, "{} trades", d.trades.len());
    assert!(d.flows.iter().any(|f| f.flow.informed));
    assert_eq!(d.recording.end_t, s.sim().time());

    // Nothing reaches the sim after the close, so the debrief stays the session's.
    s.submit("go").unwrap();
    let e = s.submit("lift 10y 25").unwrap_err();
    assert!(e.contains("debrief"), "{e}");
    assert_eq!(s.debrief().unwrap(), d);
}

#[test]
fn debrief_of_a_session_without_trades() {
    let mut s = open(7, JournalTo::Off);
    play_out(&mut s, false);
    let d = s.debrief().unwrap();
    assert_sums(&d, 0.0);
    assert!(d.trades.is_empty() && !d.flows.is_empty());
}

/// A private copy of the scenario, for tests that change it.
fn scenario_copy(name: &str) -> PathBuf {
    let dir = tmp(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(DAY)).unwrap();
    for f in ["scenario.toml", "drivers.csv"] {
        fs::copy(scenarios().join(DAY).join(f), dir.join(DAY).join(f)).unwrap();
    }
    dir
}

#[test]
fn a_rerun_that_diverges_from_the_session_is_refused() {
    let dir = scenario_copy("debrief_diverges");
    let mut s = open_in(&dir, 7, JournalTo::Off);
    play_out(&mut s, false);
    assert!(s.debrief().is_ok());
    let toml = dir.join(DAY).join("scenario.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(&toml, text.replace("[\"10y\", 2.09]", "[\"10y\", 2.10]")).unwrap();
    refused(s.debrief(), "diverges");
    refused(s.debrief(), "inputs changed");
}

// The session loaded them, so they changed: the loader's error alone would not say it.
#[test]
fn inputs_that_no_longer_load_or_price_are_changed_inputs() {
    let dir = scenario_copy("debrief_gone");
    let short = tmp("debrief_gone.csv");
    fs::copy(fixings(), &short).unwrap();
    let mut s = open_with(&dir, &short, 7, JournalTo::Off);
    play_out(&mut s, false);
    assert!(s.debrief().is_ok());

    // Fixings without the months the curve is built on: they load, the session does not.
    let text = fs::read_to_string(fixings()).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| *l < "2025-06").collect();
    fs::write(&short, lines.join("\n")).unwrap();
    refused(s.debrief(), "inputs changed");

    fs::remove_dir_all(&dir).unwrap();
    let loader = infl_sim::Inputs::load(&dir, DAY, &short).unwrap_err();
    refused(s.debrief(), "inputs changed");
    refused(s.debrief(), &loader);
}

#[test]
fn a_saved_journal_says_whether_the_inputs_or_the_engine_changed() {
    let dir = scenario_copy("debrief_inputs");
    let path = tmp("debrief_inputs.jsonl");
    let mut s = open_in(&dir, 7, JournalTo::At(path.clone()));
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    s.finish().unwrap();
    let again = || debrief_journal(&path, &dir, &fixings());
    assert!(again().is_ok());

    let j = infl_journal::read(&path).unwrap();
    let pinned = infl_sim::Inputs::load(&dir, DAY, &fixings()).unwrap();
    assert_eq!(j.header.inputs.as_deref(), Some(pinned.fingerprint()));

    // The same inputs, another stream.
    let altered = tmp("debrief_inputs_engine.jsonl");
    let mut w = JournalWriter::create(&altered, j.header.clone()).unwrap();
    for r in &j.events[..j.events.len() - 1] {
        w.write(r).unwrap();
    }
    w.finish(j.trailer.unwrap().end_t).unwrap();
    refused(
        debrief_journal(&altered, &dir, &fixings()),
        "engine changed",
    );

    let drivers = dir.join(DAY).join("drivers.csv");
    let text = fs::read_to_string(&drivers).unwrap();
    fs::write(
        &drivers,
        text.replace("08:00,brent,79.40", "08:00,brent,79.90"),
    )
    .unwrap();
    refused(again(), "inputs changed");
}

// ---------- saved journals ----------

fn from(path: &Path) -> Result<Debrief, String> {
    debrief_journal(path, &scenarios(), &fixings())
}

/// Plays `[open, 9:00]` with trades and leaves a complete journal.
fn morning(name: &str) -> (PathBuf, Session) {
    let path = tmp(name);
    let mut s = open(7, JournalTo::At(path.clone()));
    play(&mut s, SimTime::from_hms(9, 0, 0), true);
    s.finish().unwrap();
    (path, s)
}

#[test]
fn a_mid_day_journal_is_debriefed() {
    let (path, s) = morning("debrief_morning.jsonl");
    let d = from(&path).unwrap();
    assert!(!s.is_over());
    assert_sums(&d, s.sim().player_pnl());
    assert!(!d.trades.is_empty());
    assert_eq!(d.recording.end_t, s.sim().time());
}

#[test]
fn a_full_journal_gives_the_live_debrief() {
    let path = tmp("debrief_full.jsonl");
    let mut s = open(7, JournalTo::At(path.clone()));
    play_out(&mut s, true);
    s.finish().unwrap();
    assert_eq!(from(&path).unwrap(), s.debrief().unwrap());
}

#[test]
fn incomplete_or_altered_journals_are_refused() {
    let (path, _s) = morning("debrief_refused.jsonl");
    let text = fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let (trailer, body) = lines.split_last().unwrap();
    let n = body.len() - 1; // events, without the header
    let variant = |name: &str, text: String| {
        let p = tmp(name);
        fs::write(&p, text).unwrap();
        from(&p)
    };
    let with_trailer = |t: String| format!("{}\n{t}\n", body.join("\n"));

    refused(
        variant("debrief_no_trailer.jsonl", format!("{}\n", body.join("\n"))),
        "trailer",
    );
    refused(
        variant("debrief_cut_trailer.jsonl", text[..text.len() - 10].into()),
        "truncated",
    );
    let count = format!("\"events\":{n}");
    assert!(trailer.contains(&count), "{trailer}");
    refused(
        variant(
            "debrief_count.jsonl",
            with_trailer(trailer.replace(&count, &format!("\"events\":{}", n + 1))),
        ),
        "events",
    );
    let j = infl_journal::read(&path).unwrap();
    let hash = j.trailer.clone().unwrap().hash;
    refused(
        variant(
            "debrief_hash.jsonl",
            with_trailer(trailer.replace(&hash, "0000000000000000")),
        ),
        "hash",
    );
    refused(
        variant(
            "debrief_missing_event.jsonl",
            text.replacen(&format!("{}\n", lines[5]), "", 1),
        ),
        "events",
    );

    // A journal consistent with itself, but not with what the engine replays.
    let p = tmp("debrief_altered.jsonl");
    let mut w = JournalWriter::create(
        &p,
        Header::new(DAY, 7)
            .with_spreads(true)
            .with_brokers(true)
            .with_colour(true),
    )
    .unwrap();
    let mut events = j.events.clone();
    let k = events
        .iter()
        .position(|r| matches!(r.event, Event::AgentIntent { .. }))
        .unwrap();
    let Event::AgentIntent { informed, .. } = &mut events[k].event else {
        unreachable!()
    };
    *informed = !*informed;
    for r in &events {
        w.write(r).unwrap();
    }
    let h = w.finish(j.trailer.unwrap().end_t).unwrap();
    assert_eq!(h, hash_events(&events));
    refused(from(&p), &format!("event {k}"));

    refused(from(&tmp("no_such_journal.jsonl")), "no_such_journal");
}
