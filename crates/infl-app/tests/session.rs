//! A UI-driven session journals everything and replays to the identical event stream.

mod common;

use std::path::PathBuf;

use common::{assert_replays, open};
use infl_app::session::{JournalTo, Session};
use infl_app::view::RfqStatus;
use infl_core::{Bp8, SimTime};

/// Ticks at 60 fps-sized steps until `pred` holds (bounded).
fn tick_until(s: &mut Session, mut pred: impl FnMut(&Session) -> bool) {
    for _ in 0..200_000 {
        if pred(s) || s.is_over() {
            return;
        }
        s.tick(0.25);
    }
    panic!("condition never met");
}

#[test]
fn ui_session_replays_identically() {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui_session.jsonl");
    let mut s = open(7, JournalTo::At(path));
    let t0 = s.sim().time();

    // ×1: the sim never runs ahead of released time; a 1 s step fires after 1 s of wall.
    for _ in 0..3 {
        s.tick(0.25);
        assert_eq!(s.sim().time(), t0, "no step before it is fully released");
    }
    s.tick(0.25);
    assert_eq!(s.sim().time().0 - t0.0, SimTime::SECOND);

    assert_eq!(s.submit("x60"), Ok("×60".into()));
    tick_until(&mut s, |s| {
        s.view()
            .rfqs
            .values()
            .any(|r| r.status == RfqStatus::Open && r.seconds_left(s.sim().time()) > 2)
    });
    let rfq = s
        .view()
        .rfqs
        .values()
        .find(|r| r.status == RfqStatus::Open)
        .cloned()
        .expect("an RFQ for the player");
    let pillar = s.sim().pillar_of(rfq.instr).unwrap();
    let mid = s.sim().order_book(pillar).mid_bp8().unwrap();
    let px = Bp8(mid.round() as i64);
    assert_eq!(
        s.submit(&format!("q {} {}", rfq.id, px.to_bp_string())),
        Ok("ok".into())
    );
    assert_eq!(s.view().rfqs[&rfq.id].my_quote, Some(px));

    assert_eq!(s.submit("lift 10y 25"), Ok("ok".into()));
    assert!(
        s.submit("lift 99q").is_err(),
        "parse errors never reach the sim"
    );

    // Paused: trading is refused by the UI and not journaled.
    assert_eq!(s.submit("pause"), Ok("paused".into()));
    let before = s.sim().time();
    s.tick(0.25);
    assert_eq!(s.sim().time(), before);
    assert!(s.submit("hit 10y 25").unwrap_err().contains("paused"));
    s.toggle_pause();

    tick_until(&mut s, |s| {
        s.sim().time().0 > before.0 + 30 * SimTime::MINUTE
    });
    assert_eq!(s.submit("cxl all"), Ok("ok".into()));
    tick_until(&mut s, |s| {
        s.sim().time().0 > before.0 + 40 * SimTime::MINUTE
    });

    let (jpath, hash) = s.finish().expect("journal written");
    assert_eq!(
        s.finish(),
        Some((jpath.clone(), hash)),
        "finish is idempotent"
    );
    drop(s);

    assert_eq!(
        assert_replays(&jpath, hash),
        3,
        "quote, lift, cxl all; the paused hit is not journaled"
    );
}

#[test]
fn slows_down_around_the_flash() {
    let mut s = open(7, JournalTo::Off);
    s.submit("x60").unwrap();
    let flash = s.scenario().prints[0].time;
    tick_until(&mut s, |s| {
        s.sim().time().0 >= flash.0 - 4 * SimTime::MINUTE
    });
    assert_eq!(s.pacer().effective_accel(s.sim().time()), 2);
    let t = s.sim().time();
    s.tick(0.25);
    assert!(
        s.sim().time().0 - t.0 <= SimTime::SECOND,
        "×2 near the flash"
    );
}

#[test]
fn broker_calls_do_not_depend_on_frame_timing() {
    use infl_app::view::SquawkKind;
    let calls = |frame_s: f64| {
        let mut s = open(5, JournalTo::Off);
        let limit = SimTime(s.scenario().session_start.0 + 4 * SimTime::MINUTE);
        s.submit("x60").unwrap();
        while s.sim().time() <= limit {
            s.tick(frame_s);
        }
        assert!(
            s.view().squawk.len() < infl_app::view::SQUAWK_CAP,
            "the squawk buffer must not have dropped lines"
        );
        s.view()
            .squawk
            .iter()
            .filter(|l| l.kind == SquawkKind::Market && l.t <= limit)
            .map(|l| (l.t, l.text.clone()))
            .collect::<Vec<_>>()
    };
    let a = calls(0.25);
    let b = calls(0.07);
    assert!(a.len() > 10, "{} calls", a.len());
    assert!(
        a.iter().any(|(_, t)| t.starts_with("10y ")),
        "{:?}",
        &a[..5]
    );
    let first = a.iter().zip(&b).position(|(x, y)| x != y);
    assert!(
        first.is_none() && a.len() == b.len(),
        "lens {} vs {}, first diff at {first:?}: {:?} vs {:?}",
        a.len(),
        b.len(),
        first.map(|i| &a[i]),
        first.map(|i| &b[i])
    );
}
