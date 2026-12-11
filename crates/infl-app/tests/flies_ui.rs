//! Headless tests of the flies on the desk: with the option on, the broker's fly screen sits
//! under the spreads, a click on a price prepares the trade, and the journal replays.

mod common;

use common::{assert_replays, open_prefs, play, play_out, tmp};
use egui::{Key, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_core::{Bp8, FlyId, Instrument, Party, Side, SimTime, Tenor};

type Desk = Harness<'static, DeskApp>;

fn id(s: &str) -> FlyId {
    s.parse().unwrap()
}

/// Seed 11 just after 08:00 with flies on, paused between two steps.
fn desk(journal: JournalTo) -> Desk {
    let prefs = SessionPrefs {
        platforms: false,
        flies: true,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, journal, prefs);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    harness(s)
}

fn harness(s: Session) -> Desk {
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(0.001)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, None));
    DeskApp::setup_style(&h.ctx);
    h.step();
    h.step();
    h
}

fn sim(h: &Desk) -> &infl_sim::Sim<infl_data::ReplaySource> {
    h.state().session.sim()
}

fn best(h: &Desk, f: &str, side: Side) -> (Bp8, i64) {
    sim(h).fly_book(id(f)).unwrap().best(side).unwrap()
}

fn position(h: &Desk, years: u32) -> i64 {
    let instr = Instrument::HicpZc(Tenor::years(years).unwrap());
    sim(h).player_book().position(instr)
}

#[test]
fn listed_flies_show_the_brokers_screen_and_a_click_trades_one() {
    let mut h = desk(JournalTo::Off);
    for f in ["2s5s10s", "5s10s30s"] {
        for (side, name) in [(Side::Buy, "bid"), (Side::Sell, "offer")] {
            let (px, _) = best(&h, f, side);
            h.get_by_label(&format!("{f} {name} {:+.3}", px.as_bp()));
        }
        // Once: not in the implied section as well.
        h.get_by_label(f);
    }
    let (_, mm) = best(&h, "2s5s10s", Side::Sell);
    h.get_by_label_contains("2s5s10s offer ").click();
    h.step();
    h.step();
    assert_eq!(h.state().bar.input, format!("lift 2s5s10s {mm}"));
    assert_eq!(position(&h, 5), 0, "a click never trades");
    h.key_press(Key::Enter);
    h.step();
    h.step();
    assert_eq!(position(&h, 5), mm);
    assert!(position(&h, 2) < 0 && position(&h, 10) < 0);
}

#[test]
fn a_session_with_flies_journals_the_flag_and_replays() {
    let path = tmp("flies_ui.jsonl");
    let prefs = SessionPrefs {
        platforms: false,
        flies: true,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, JournalTo::At(path.clone()), prefs);
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    s.submit("lift 2s5s10s 10").unwrap();
    s.submit("hit 5s10s30s 10").unwrap();
    play(&mut s, SimTime::from_hms(9, 30, 0), false);
    let (jpath, hash) = s.finish().unwrap();
    assert_eq!(jpath, path);
    let j = infl_journal::read(&path).unwrap();
    assert!(j.header.flies);
    let trades = j
        .events
        .iter()
        .filter(|r| matches!(r.event, infl_core::Event::FlyTrade { .. }))
        .count();
    assert!(trades >= 2, "{trades}");
    assert_eq!(assert_replays(&path, hash), 2);
}

#[test]
fn a_resting_fly_order_is_in_the_blotter_and_cancels_from_it() {
    let mut h = desk(JournalTo::Off);
    let (bid, _) = best(&h, "2s5s10s", Side::Buy);
    let line = format!("bid 2s5s10s {:.3} 10", Bp8(bid.0 - 16).as_bp());
    h.state_mut().session.submit(&line).unwrap();
    let orders = sim(&h).player_fly_orders();
    assert_eq!(orders.len(), 1, "{line}");
    let rows = infl_app::panels::blotter::order_rows(&h.state().session);
    let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [orders[0].1.id]);
    assert_eq!(rows[0].instrument, "2s5s10s");
    h.state_mut()
        .session
        .submit(&format!("cxl {}", rows[0].id))
        .unwrap();
    assert!(sim(&h).player_fly_orders().is_empty());
}

/// Every text painted on the desk.
fn painted(h: &Desk) -> Vec<String> {
    fn walk(s: &Shape, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => out.push(t.galley.job.text.clone()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

/// `imp bid` / `imp off` of each listed fly are its implied prices from the orders of those
/// `counted`, each side the better of the spread book and the outright legs
/// (`Sim::implied_fly`), and at least one side differs from the outright legs alone.
#[track_caller]
fn assert_implied_shown(h: &Desk, counted: impl Fn(Party) -> bool + Copy) {
    let texts = painted(h);
    let shown = |px: Bp8| format!("{:+.3}", px.as_bp());
    let mut through_a_spread = 0;
    for f in ["2s5s10s", "5s10s30s"] {
        let (bid, offer) = sim(h).implied_fly(id(f), counted);
        let [a, b, c] = id(f).instruments();
        let top = |i: Instrument, side| {
            let k = sim(h).pillar_of(i).unwrap();
            sim(h).order_book(k).best_where(side, counted).unwrap().0
        };
        let legs_bid = 2 * top(b, Side::Buy) - top(a, Side::Sell) - top(c, Side::Sell);
        let legs_offer = 2 * top(b, Side::Sell) - top(a, Side::Buy) - top(c, Side::Buy);
        through_a_spread += usize::from(bid.unwrap().0 != legs_bid);
        through_a_spread += usize::from(offer.unwrap().0 != legs_offer);
        for px in [bid.unwrap(), offer.unwrap()] {
            let want = shown(px);
            assert!(texts.iter().any(|t| t.trim() == want), "{f} implied {want}");
        }
    }
    assert!(
        through_a_spread > 0,
        "no side goes through a spread book here"
    );
}

#[test]
fn a_listed_fly_shows_the_implied_price_the_dealers_hedge_at() {
    assert_implied_shown(&desk(JournalTo::Off), |_| true);
}

#[test]
fn at_the_close_a_listed_fly_shows_the_implied_price_without_the_players_orders() {
    let prefs = SessionPrefs {
        platforms: false,
        flies: true,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, JournalTo::Off, prefs);
    play_out(&mut s, false);
    assert_implied_shown(&harness(s), |p| p != Party::Player);
}
