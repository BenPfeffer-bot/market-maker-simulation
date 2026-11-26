//! Playing a part of the day: the same market as the whole day, and a real close.

use std::path::Path;

use infl_core::{Command, Event, EventRecord, Instrument, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_sim::debrief::Debrief;
use infl_sim::{Inputs, Sim, hash_events, player_commands, replay_commands};

fn inputs() -> Inputs {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let fixings = root.join("data/fixings/hicpxt_ea_i15.csv");
    Inputs::load(&root.join("scenarios"), "2026-03-03", &fixings).unwrap()
}

fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

fn session(from: Option<SimTime>, to: Option<SimTime>) -> Sim<ReplaySource> {
    let inputs = inputs().with_hours(from, to).unwrap();
    let (_, _, sim) = inputs.session(Some(5), true).unwrap();
    sim.with_spreads(true).with_brokers(true)
}

fn until(mut sim: Sim<ReplaySource>, t: SimTime) -> Vec<EventRecord> {
    sim.run_until(t, false);
    sim.take_events()
}

#[test]
fn a_part_of_the_day_is_the_whole_day_cut_by_a_real_close() {
    let whole = until(session(None, None), at(12, 30));
    let part = until(session(Some(at(10, 30)), Some(at(12, 0))), at(23, 0));
    let last = part.last().unwrap();
    assert_eq!((last.t, &last.event), (at(12, 0), &Event::SessionEnd));
    // Up to the closing step, which has a snapshot and ends what waits, event by event.
    let before: Vec<&EventRecord> = part.iter().filter(|r| r.t < at(12, 0)).collect();
    let same: Vec<&EventRecord> = whole.iter().filter(|r| r.t < at(12, 0)).collect();
    assert!(before == same, "{} and {}", before.len(), same.len());
}

#[test]
fn the_scenario_has_the_hours_played() {
    let hours = |from, to| {
        let inputs = inputs().with_hours(from, to).unwrap();
        let pinned = inputs.fingerprint().to_owned();
        let (s, _, sim) = inputs.session(None, false).unwrap();
        (
            s.session_start,
            s.session_end,
            sim.time(),
            sim.config().end,
            pinned,
        )
    };
    let pinned = inputs().fingerprint().to_owned();
    let whole = (at(7, 0), at(18, 30), at(7, 0), at(18, 30), pinned.clone());
    assert_eq!(hours(None, None), whole);
    let part = (at(10, 30), at(12, 0), at(7, 0), at(12, 0), pinned);
    assert_eq!(hours(Some(at(10, 30)), Some(at(12, 0))), part);
}

#[test]
fn hours_out_of_the_day_are_refused() {
    let refused = |from, to| inputs().with_hours(from, to).unwrap_err();
    assert!(refused(Some(at(6, 59)), None).contains("07:00:00 to 18:30:00"));
    refused(None, Some(at(18, 31)));
    refused(Some(at(12, 0)), Some(at(12, 0)));
    refused(Some(at(13, 0)), Some(at(12, 0)));
    let off = refused(Some(SimTime(at(8, 0).0 + 1)), None);
    assert!(off.contains("step"), "{off}");
}

/// The player arrives, trades, the session closes: the journal's commands give it back, the
/// debrief adds up, and nothing is taken after the close.
#[test]
fn a_part_of_the_day_replays_and_debriefs() {
    let hours = (Some(at(10, 30)), Some(at(11, 30)));
    let mut sim = session(hours.0, hours.1);
    sim.run_until(at(10, 30), false);
    let buy = Command::Aggress {
        instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
        side: Side::Buy,
        size_mm: 25,
    };
    sim.command(buy.clone()).unwrap();
    sim.run_until(at(23, 0), false);
    assert!(sim.is_over());
    let (pnl, end) = (sim.player_pnl(), sim.time());
    let events = sim.take_events();
    assert!(sim.command(buy).is_err(), "closed");
    let commands = player_commands(&events);
    let mut again = session(hours.0, hours.1);
    let replayed = replay_commands(&mut again, &commands, end).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&events));
    let d = Debrief::run(session(hours.0, hours.1), &commands, end).unwrap();
    d.verify(&events).unwrap();
    assert!((d.pnl - pnl).abs() < 1e-6);
    assert!((d.attribution.total.total() - pnl).abs() < 1e-6);
    assert_eq!(d.recording.end_t, at(11, 30));
}
