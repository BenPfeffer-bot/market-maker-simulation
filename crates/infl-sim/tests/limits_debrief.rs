//! Debrief block "limits and HoD" and the wording of limits.

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::{
    Command, Event, EventRecord, Instrument, LimitState, MacroPrint, PrintKind, Side, SimTime,
    Tenor,
};
use infl_risk::{HeadOfDesk, Limits, LimitsConfig, Pv01Table};
use infl_sim::debrief::{
    Debrief, LimitsReport, Recording, Sample, Timeline, humanise, limit_name, limits_report,
};
use infl_sim::load_session;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The limits as the engine names them, all breached at once.
fn every_limit() -> Vec<(String, f64, LimitState)> {
    let mut limits = Limits::new(LimitsConfig::default());
    let all = limits.evaluate(&[1e9; 6], 1e9, -1e9);
    assert_eq!(all.len(), 8, "six buckets, the total and the stop-loss");
    all
}

// ---------- wording ----------

#[test]
fn limits_have_desk_names() {
    let names: Vec<String> = every_limit().iter().map(|(k, ..)| limit_name(k)).collect();
    assert_eq!(
        names,
        [
            "2y DV01",
            "5y DV01",
            "10y DV01",
            "15y DV01",
            "20y DV01",
            "30y DV01",
            "total DV01",
            "stop-loss"
        ]
    );
    assert_eq!(limit_name("some_new_limit"), "some new limit");
}

#[test]
fn the_head_of_desk_never_says_a_raw_key() {
    let t = SimTime::from_hms(9, 0, 0);
    for state in [LimitState::Warn, LimitState::Breach] {
        let changes: Vec<_> = every_limit()
            .into_iter()
            .map(|(k, u, _)| (k, u, state))
            .collect();
        let texts = HeadOfDesk::new(Vec::new()).evaluate(t, &[0.0; 6], &changes);
        assert_eq!(texts.len(), changes.len());
        for text in texts {
            let said = humanise(&text);
            assert!(!said.contains('_') && !said.contains("dv01"), "{said}");
            assert!(said.starts_with(|c: char| !c.is_lowercase()), "{said}");
        }
    }
}

#[test]
fn only_the_keys_of_a_message_change() {
    for (raw, said) in [
        (
            "dv01_30y limit breached (115%). Get it back inside now.",
            "30y DV01 limit breached (115%). Get it back inside now.",
        ),
        (
            "dv01_total at 83% of limit. Watch it.",
            "Total DV01 at 83% of limit. Watch it.",
        ),
        (
            "Look at dv01_5y, dv01_15y and stop_loss.",
            "Look at 5y DV01, 15y DV01 and stop-loss.",
        ),
        ("cut your front end", "cut your front end"),
        ("", ""),
    ] {
        assert_eq!(humanise(raw), said);
    }
}

// ---------- the block, on a small event list ----------

/// Pillars 2y, 12y and 30y; toy PV01s of 200, 1,000 and 2,000 EUR/bp per mm.
fn tenors() -> Vec<Tenor> {
    [2, 12, 30].map(|y| Tenor::years(y).unwrap()).to_vec()
}

fn pv01() -> Pv01Table {
    Pv01Table::from_map(BTreeMap::from_iter(
        tenors().into_iter().zip([200.0, 1_000.0, 2_000.0]),
    ))
}

/// 09:00 + `min` minutes.
fn at(min: i64) -> SimTime {
    SimTime::from_hms(9, 0, 0).plus(min * SimTime::MINUTE)
}

/// +100mm of 2y and +10mm of 12y throughout, `thirty` mm of 30y.
fn sample(min: i64, thirty: i64, pnl: f64) -> Sample {
    Sample {
        t: at(min),
        mid_bp: vec![200.0; 3],
        fair_bp: vec![200.0; 3],
        dispersion_bp: Vec::new(),
        positions: vec![100, 10, thirty],
        pnl,
        fr_mid_bp: Vec::new(),
        fr_positions: Vec::new(),
        quoted: vec![true; 3],
        screen_bp: vec![Some(200.0); 3],
    }
}

fn status(limit: &str, usage: f64, state: LimitState) -> Event {
    Event::LimitStatus {
        limit: limit.into(),
        usage,
        state,
    }
}

fn hod(text: &str) -> Event {
    Event::HodMessage { text: text.into() }
}

fn print(kind: PrintKind) -> Event {
    Event::MacroRelease(MacroPrint {
        id: "P".into(),
        kind,
        actual: 1.9,
        consensus: 1.7,
        prior: 1.7,
    })
}

fn command() -> Event {
    Event::PlayerCommand {
        cmd: Command::CancelAll,
    }
}

fn report(events: Vec<(i64, Event)>, samples: Vec<Sample>, replaced: Vec<Sample>) -> LimitsReport {
    let end_t = samples.last().unwrap().t;
    let recording = Recording {
        events: events
            .into_iter()
            .enumerate()
            .map(|(k, (min, event))| EventRecord {
                seq: k as u64,
                t: at(min),
                event,
            })
            .collect(),
        timeline: Timeline {
            pillars: tenors(),
            samples,
            fr_tenors: Vec::new(),
        },
        replaced,
        end_t,
    };
    limits_report(&recording, &pv01(), &LimitsConfig::default())
}

/// The 30y goes short: −60mm (120k, 80% of 150k) at 09:01, −80mm (160k, 106.7%) at 09:02,
/// where the player buys 10mm back (−70mm, 93.3%, seen by the limits at 09:03). −100mm
/// (133.3%) from 09:05 to the stop at 09:10, and −120mm for an instant at 09:06, before the
/// player buys 20mm back. Two prints at 09:05.
fn day() -> LimitsReport {
    use LimitState::{Breach, Warn};
    report(
        vec![
            (1, status("dv01_30y", 0.8, Warn)),
            (1, hod("dv01_30y at 80% of limit. Watch it.")),
            (2, status("dv01_30y", 160.0 / 150.0, Breach)),
            (2, hod("dv01_30y limit breached (107%).")),
            (2, command()),
            (3, status("dv01_30y", 140.0 / 150.0, Warn)),
            (3, hod("dv01_30y at 93% of limit. Watch it.")),
            (5, print(PrintKind::HicpFlashHeadline)),
            (5, print(PrintKind::HicpFlashCore)),
            (5, status("dv01_30y", 200.0 / 150.0, Breach)),
            (5, hod("dv01_30y limit breached (133%).")),
            (6, command()),
        ],
        vec![
            sample(0, 0, 0.0),
            sample(1, -60, 10_000.0),
            sample(2, -70, 5_000.0),
            sample(3, -70, 4_000.0),
            sample(4, -70, 4_000.0),
            sample(5, -100, -90_000.0),
            sample(6, -100, -100_000.0),
            sample(10, -100, -200_000.0),
        ],
        vec![sample(2, -80, 6_000.0), sample(6, -120, -95_000.0)],
    )
}

#[test]
fn golden_limits() {
    let r = day();
    // (limit, warnings, breaches, minutes above 100%, worst usage)
    let want = [
        // 100mm x 200 = 20k of 150k.
        ("dv01_2y", 0, 0, 0.0, 20.0 / 150.0),
        ("dv01_5y", 0, 0, 0.0, 0.0),
        // 12y: 10mm x 1,000 = 10k, 3/5 in the 10y bucket and 2/5 in the 15y.
        ("dv01_10y", 0, 0, 0.0, 6.0 / 150.0),
        ("dv01_15y", 0, 0, 0.0, 4.0 / 150.0),
        ("dv01_20y", 0, 0, 0.0, 0.0),
        // One warning (coming back from a breach is not one), two breaches:
        // 09:02-09:03 and 09:05-09:10 = 6 min. Worst: 120mm x 2,000 = 240k of 150k.
        ("dv01_30y", 1, 2, 6.0, 1.6),
        // |20 + 10 - 240| = 210k of 300k.
        ("dv01_total", 0, 0, 0.0, 0.7),
        // -200k of -500k.
        ("stop_loss", 0, 0, 0.0, 0.4),
    ];
    assert_eq!(r.limits.len(), want.len());
    for (l, (name, warnings, breaches, minutes, worst)) in r.limits.iter().zip(want) {
        assert_eq!(l.limit, name);
        assert_eq!((l.warnings, l.breaches), (warnings, breaches), "{name}");
        assert!(close(l.minutes_over, minutes), "{name} {}", l.minutes_over);
        assert!(close(l.worst, worst), "{name} {}", l.worst);
    }
}

#[test]
fn golden_dv01_at_the_prints() {
    let r = day();
    // One line for the two prints of 09:05, with the position of 09:04: 20k in the 2y, 6k
    // and 4k from the 12y, -70mm x 2,000 = -140k in the 30y.
    assert_eq!(r.prints.len(), 1);
    let p = &r.prints[0];
    assert_eq!(p.t, at(5));
    assert_eq!(p.label(), "flash HICP + core");
    let want = [20_000.0, 0.0, 6_000.0, 4_000.0, 0.0, -140_000.0];
    for (got, want) in p.buckets.iter().zip(want) {
        assert!(close(*got, want), "{:?}", p.buckets);
    }
    assert!(close(p.total(), -110_000.0), "{}", p.total());
}

#[test]
fn golden_pnl_from_the_first_warning() {
    let r = day();
    assert_eq!(r.hod_messages, 4);
    let w = r.first_warning.unwrap();
    assert_eq!(w.t, at(1));
    assert_eq!(w.text, "dv01_30y at 80% of limit. Watch it.");
    assert!(close(w.pnl, 10_000.0));
    // -200k at the stop, +10k at the warning.
    assert!(close(w.pnl_since, -210_000.0));
}

#[test]
fn a_warning_is_dated_among_the_commands_of_its_time() {
    // At 09:01 the PnL is 10k after the step, 7k after a first command, 4k after a second.
    let pnl_of = |events: Vec<Event>| {
        let r = report(
            events.into_iter().map(|e| (1, e)).collect(),
            vec![sample(0, 0, 0.0), sample(1, 0, 4_000.0), sample(2, 0, 0.0)],
            vec![sample(1, 0, 10_000.0), sample(1, 0, 7_000.0)],
        );
        let w = r.first_warning.unwrap();
        assert!(close(w.pnl_since, -w.pnl));
        w.pnl
    };
    let warning = || hod("cut");
    assert!(close(
        pnl_of(vec![warning(), command(), command()]),
        10_000.0
    ));
    assert!(close(
        pnl_of(vec![command(), warning(), command()]),
        7_000.0
    ));
    assert!(close(
        pnl_of(vec![command(), command(), warning()]),
        4_000.0
    ));
}

#[test]
fn a_limit_alone_is_a_first_warning_and_a_return_inside_is_not() {
    let samples = || vec![sample(0, 0, 1_000.0), sample(1, 0, 3_000.0)];
    let r = report(
        vec![(0, status("dv01_2y", 0.2, LimitState::Ok))],
        samples(),
        Vec::new(),
    );
    assert_eq!(r.first_warning, None);
    let r = report(
        vec![(0, status("dv01_2y", 1.5, LimitState::Breach))],
        samples(),
        Vec::new(),
    );
    let w = r.first_warning.unwrap();
    assert_eq!(w.text, "dv01_2y breach (150%)");
    assert!(close(w.pnl_since, 2_000.0));
    // Straight to a breach: no warning before it. Never left: 1 min to the stop.
    let two = &r.limits[0];
    assert_eq!((two.warnings, two.breaches), (0, 1));
    assert!(close(two.minutes_over, 1.0));
    // The usage the limits saw counts even without a sample of it.
    assert!(close(two.worst, 1.5));
}

#[test]
fn a_quiet_day_is_all_zeros() {
    let mut flat = sample(0, 0, 0.0);
    flat.positions = vec![0; 3];
    let r = report(
        vec![(0, print(PrintKind::HicpFlashCore))],
        vec![flat],
        Vec::new(),
    );
    assert_eq!(r.limits.len(), 8);
    for l in &r.limits {
        assert_eq!((l.warnings, l.breaches), (0, 0));
        assert!(close(l.minutes_over, 0.0) && close(l.worst, 0.0));
    }
    assert_eq!((r.hod_messages, r.first_warning), (0, None));
    assert_eq!(r.prints.len(), 1, "a print is listed even when flat");
    assert_eq!(r.prints[0].label(), "flash core HICP");
    assert!(close(r.prints[0].total(), 0.0), "nothing held before");
}

// ---------- the block, on a played day ----------

/// Lifts 175mm of 30y in clips at 10:50, goes through the flash, cuts half at 11:30.
#[test]
fn on_a_real_day_the_block_agrees_with_the_recording() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let (_, _, sim) = load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        false,
    )
    .unwrap();
    let thirty = Tenor::years(30).unwrap();
    let trade = |side| Command::Aggress {
        instr: Instrument::HicpZc(thirty),
        side,
        size_mm: 10,
    };
    let mut commands = Vec::new();
    for k in 0..12 {
        commands.push((
            SimTime::from_hms(10, 40, 0).plus(k * 30_000),
            trade(Side::Buy),
        ));
    }
    for k in 0..6 {
        commands.push((
            SimTime::from_hms(11, 30, 0).plus(k * 30_000),
            trade(Side::Sell),
        ));
    }
    let pv01 = sim.player_book().pv01_table().get(thirty);
    let cfg = sim.limits().cfg.clone();
    let d = Debrief::run(sim, &commands, SimTime::from_hms(12, 0, 0)).unwrap();
    let r = &d.limits;
    let row = |name: &str| r.limits.iter().find(|l| l.limit == name).unwrap();
    let l = row("dv01_30y");
    assert!(l.breaches > 0, "the script must breach ({l:?})");

    // Only the 30y trades: its usage at every sample is |position| x PV01 / limit.
    let tl = &d.recording.timeline;
    let k = tl.pillars.iter().position(|t| *t == thirty).unwrap();
    let usage = |s: &Sample| s.positions[k].abs() as f64 * pv01 / cfg.bucket_dv01;
    let worst = tl.samples.iter().map(usage).fold(0.0, f64::max);
    assert!(close(l.worst, worst), "{} {worst}", l.worst);
    // One sample per second; an episode may start or end on a command, one step off.
    let over = tl.samples.iter().filter(|s| usage(s) >= 1.0).count() as f64 / 60.0;
    let slack = 2.0 * l.breaches as f64 / 60.0;
    assert!(
        (l.minutes_over - over).abs() <= slack,
        "{} {over}",
        l.minutes_over
    );
    let flash = SimTime::from_hms(11, 0, 0);
    let before = tl.at(SimTime(flash.0 - 1)).unwrap();
    assert_eq!(r.prints.len(), 1);
    assert_eq!(r.prints[0].t, flash);
    assert!(before.positions[k] > 0, "something is held at the flash");
    assert!(close(
        r.prints[0].total(),
        before.positions[k] as f64 * pv01
    ));
    let w = r.first_warning.as_ref().unwrap();
    assert!(close(w.pnl + w.pnl_since, d.pnl));
    let messages = d
        .recording
        .events
        .iter()
        .filter(|e| matches!(e.event, Event::HodMessage { .. }));
    assert_eq!(r.hod_messages, messages.count());
}
