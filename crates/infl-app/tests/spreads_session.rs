//! A session with the broker's spreads, without a window: journal, replay, risk and PnL,
//! squawk, debrief.

mod common;

use common::{assert_replays, fixings, open, play, play_out, scenarios, tmp};
use infl_app::debrief::debrief_journal;
use infl_app::session::{JournalTo, Session};
use infl_app::view::{SquawkKind, SquawkLine};
use infl_core::{Event, Instrument, Party, Side, SimTime, Tenor};

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// Seed 11 just after 08:00, running at ×1.
fn at_eight(journal: JournalTo) -> Session {
    let mut s = open(11, journal);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s
}

fn lines<'a>(s: &'a Session, what: &str) -> Vec<&'a SquawkLine> {
    let all = s.view().squawk.iter();
    all.filter(|l| l.text.contains(what)).collect()
}

#[test]
fn a_session_plays_spreads_and_its_journal_says_so_and_replays() {
    let path = tmp("spreads_session.jsonl");
    let mut s = at_eight(JournalTo::At(path.clone()));
    let listed: Vec<String> = s.sim().spreads().iter().map(|s| s.to_string()).collect();
    assert_eq!(listed, ["2s5s", "2s10s", "5s10s", "10s30s"]);
    for line in [
        "lift 5s10s 10",
        "bid 5s10s -3 5",
        "2s5s -40/40 5",
        "cxl all",
    ] {
        assert_eq!(s.submit(line), Ok("ok".into()), "{line}");
    }
    let refused = s.submit("lift 5s30s 10").unwrap_err();
    assert!(refused.contains("not a listed spread"), "{refused}");
    play(&mut s, SimTime::from_hms(8, 10, 0), false);
    let (_, hash) = s.finish().unwrap();
    assert!(infl_journal::read(&path).unwrap().header.spreads);
    assert_eq!(assert_replays(&path, hash), 5);
    let d = debrief_journal(&path, &scenarios(), &fixings()).unwrap();
    assert!((d.pnl - s.sim().player_pnl()).abs() < 1e-6);
    assert_eq!((d.trades.len(), d.lines.len()), (2, 1));
}

#[test]
fn the_debrief_after_the_close_has_the_spreads() {
    let mut s = at_eight(JournalTo::Off);
    s.submit("lift 5s10s 10").unwrap();
    play_out(&mut s, false);
    let d = s.debrief().unwrap();
    assert!((d.pnl - s.sim().player_pnl()).abs() < 1e-6);
    assert_eq!((d.trades.len(), d.lines.len()), (2, 1));
}

#[test]
fn a_package_moves_the_risk_and_the_pnl_at_once() {
    let mut s = at_eight(JournalTo::Off);
    // Marked at some earlier second; the next one is not due yet.
    s.submit("lift 5s10s 25").unwrap();
    let book = s.sim().player_book();
    assert_eq!(book.position(zc(10)), 25);
    assert!(book.position(zc(5)) < -25);
    let now = s.sim().player_pnl();
    assert!(now < -100.0, "crossing costs: {now}");
    assert!((s.pnl() - now).abs() < 1e-9, "{} vs {now}", s.pnl());
    assert!((s.exit_pnl() - s.sim().player_exit_pnl()).abs() < 1e-9);
    assert!((s.view().pnl.back().unwrap().1 - now).abs() < 1e-9);
}

#[test]
fn a_package_is_one_squawk_line_with_its_legs_kept_aside() {
    let mut s = at_eight(JournalTo::Off);
    s.submit("yours 5s10s 10").unwrap();
    let t = s.sim().player_book().trades().to_vec();
    let [short, long] = &t[..] else {
        panic!("{t:?}")
    };
    assert_eq!((short.side, long.side), (Side::Buy, Side::Sell));
    let mine = lines(&s, "5s10s");
    let [line] = &mine[..] else {
        panic!("{mine:?}")
    };
    assert_eq!(line.kind, SquawkKind::Mine);
    let px = infl_app::panels::spread_px(infl_core::Bp8(long.px.0 - short.px.0));
    assert_eq!(line.text, format!("5s10s DONE with you: SELL 10 at {px}"));
    let legs = &line.legs.as_ref().expect("legs").text;
    let want = format!(
        "BUY {} 5y at {}, SELL 10 10y at {}",
        short.size_mm, short.px, long.px
    );
    assert_eq!(legs, &want);
    // The legs are not outright trades: no broker's call, nothing on the outright tapes.
    let on_tape = s.view().tape.iter().filter(|t| t.mine);
    assert_eq!(
        on_tape.map(|t| t.what.to_string()).collect::<Vec<_>>(),
        ["5s10s"]
    );
    assert!(lines(&s, "5y").iter().all(|l| l.kind != SquawkKind::Mine));
}

// Seed 11's RV fund trades 2s10s: size, price and who initiated, no name and no legs.
#[test]
fn the_packages_of_others_are_on_the_tape_without_names() {
    let path = tmp("spreads_tape.jsonl");
    let mut s = open(11, JournalTo::At(path.clone()));
    play_out(&mut s, false);
    s.finish().unwrap();
    let j = infl_journal::read(&path).unwrap();
    let mut want = Vec::new();
    for r in &j.events {
        if let Event::SpreadTrade {
            spread,
            aggressor,
            aggressor_side,
            px,
            size_mm,
            ..
        } = &r.event
        {
            assert_ne!(*aggressor, Party::Player);
            let word = match aggressor_side {
                Side::Buy => "lifted",
                Side::Sell => "hit",
            };
            let px = infl_app::panels::spread_px(*px);
            want.push(format!("{spread} {word} at {px}, {size_mm}"));
        }
    }
    assert!(!want.is_empty());
    // The squawk is capped: what is left of it, at the end of the day, in order.
    let tape: Vec<&SquawkLine> = lines(&s, " at ")
        .into_iter()
        .filter(|l| l.text.contains("s lifted at ") || l.text.contains("s hit at "))
        .collect();
    assert!(!tape.is_empty());
    let got: Vec<&str> = tape.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(got, want[want.len() - got.len()..]);
    for l in tape {
        assert_eq!(l.kind, SquawkKind::Market);
        assert!(l.legs.is_none() && !l.text.contains("DLR"));
    }
}
