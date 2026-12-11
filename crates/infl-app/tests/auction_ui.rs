//! Headless tests of the auction: popup window, buttons and commands, status line, runs.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{DAY, assert_replays, fixings, open_old, play, play_out, root, scenarios, tmp};
use egui::{Event as Input, Key, Rect, Shape};
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::view::SquawkKind;
use infl_core::{Bp8, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_sim::{AuctionLine, load_session};

type Desk = Harness<'static, DeskApp>;

const DEFAULT: [f32; 2] = [1600.0, 950.0];
/// Wall seconds per frame; one sim step every four frames at ×1.
const DT: f32 = 0.25;

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// A desk at `t` or just after, running at ×1.
fn desk_at(t: SimTime, seed: u64, size: [f32; 2], journal: JournalTo) -> Desk {
    let mut s = open_old(seed, journal);
    play(&mut s, t, false);
    s.submit("x1").unwrap();
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(DT)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, None));
    DeskApp::setup_style(&h.ctx);
    h.step();
    h
}

/// A desk just after the opening of the first auction, before the dealers had time to act.
fn opened() -> Desk {
    let mut h = desk_at(at(8, 44, 55), 11, DEFAULT, JournalTo::Off);
    run_to(&mut h, at(8, 45, 0));
    h
}

/// Frames until sim time `t`.
fn run_to(h: &mut Desk, t: SimTime) {
    for _ in 0..4_000 {
        if h.state().session.sim().time() >= t {
            // The window is drawn before the next frame's events.
            h.step();
            return;
        }
        h.step();
    }
    panic!("never reached {t}");
}

fn type_text(h: &mut Desk, text: &str) {
    h.event(Input::Text(text.into()));
    h.step();
}

fn type_line(h: &mut Desk, line: &str) {
    type_text(h, line);
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

#[track_caller]
fn click(h: &mut Desk, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

fn shows(h: &Desk, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

/// Where the popup is, if it shows.
fn popup(h: &Desk) -> Option<Rect> {
    h.query_by_role_and_label(egui::accesskit::Role::Window, "AUCTION")
        .map(|n| n.rect())
}

fn line(h: &Desk, instr: Instrument) -> AuctionLine {
    let v = h.state().session.sim().auction().expect("an auction");
    *v.lines.iter().find(|l| l.instr == instr).unwrap()
}

fn own(h: &Desk, instr: Instrument) -> Option<(Side, i64)> {
    line(h, instr).own
}

fn position(h: &Desk, instr: Instrument) -> i64 {
    h.state().session.sim().player_book().position(instr)
}

fn message(h: &Desk) -> (String, bool) {
    h.state().bar.message.clone().expect("a message")
}

/// Replaces the content of the size field of `instr`.
fn set_size(h: &mut Desk, instr: Instrument, size: &str) {
    click(h, &format!("size {instr}"));
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.step();
    type_text(h, size);
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

/// Every text painted inside `r`.
fn painted(h: &Desk, r: Rect) -> Vec<String> {
    fn walk(s: &Shape, r: Rect, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, r, out)),
            Shape::Text(t) if r.contains(t.pos) => out.push(t.galley.job.text.clone()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, r, &mut out);
    }
    out
}

// ---------- opening, closing, status line ----------

#[test]
fn the_popup_opens_and_closes_with_the_session() {
    let mut h = desk_at(at(8, 44, 15), 11, DEFAULT, JournalTo::Off);
    assert!(popup(&h).is_none());
    assert!(!shows(&h, "auction in"), "more than 30 s before");
    run_to(&mut h, at(8, 44, 35));
    h.get_by_label("auction in 25 s");
    assert!(popup(&h).is_none());

    run_to(&mut h, at(8, 45, 0));
    assert!(popup(&h).is_some(), "shows on its own");
    assert!(!shows(&h, "auction in"));
    h.get_by_label_contains("AUCTION 5:00");
    assert!(shows(&h, "auction swaps open until 08:50:00"), "squawk");

    h.state_mut().session.submit("x60").unwrap();
    h.step();
    h.get_by_label("SLOW (×60 set, auction)");
    run_to(&mut h, at(8, 49, 30));
    h.get_by_label_contains("AUCTION 0:30");
    run_to(&mut h, at(8, 50, 0));
    assert!(popup(&h).is_none(), "closes with the session");
    assert!(!shows(&h, "AUCTION 0:"));
    assert!(shows(&h, "auction closed"), "squawk");
}

#[test]
fn one_row_per_instrument_at_the_frozen_mid() {
    let h = opened();
    let r = popup(&h).unwrap();
    let texts = painted(&h, r);
    let v = h.state().session.sim().auction().unwrap();
    assert_eq!(v.lines.len(), 12);
    for l in &v.lines {
        assert!(texts.contains(&l.instr.to_string()), "{}", l.instr);
        assert!(
            texts.iter().any(|t| t.trim() == l.mid.to_string()),
            "{} {}: {texts:?}",
            l.instr,
            l.mid
        );
        for what in ["buy", "sell", "size"] {
            h.get_by_label(&format!("{what} {}", l.instr));
        }
        assert!(
            h.query_by_label(&format!("pull {}", l.instr)).is_none(),
            "nothing to pull"
        );
    }
}

#[test]
fn it_is_minimised_to_the_status_line_and_reopened() {
    let mut h = opened();
    click(&mut h, "minimise");
    assert!(popup(&h).is_none());
    let label = "AUCTION 4:59";
    run_to(&mut h, at(8, 45, 1));
    click(&mut h, label);
    assert!(popup(&h).is_some());
    run_to(&mut h, at(8, 45, 2));
    click(&mut h, "minimise");

    // The next session shows on its own again.
    h.state_mut().session.submit("x60").unwrap();
    run_to(&mut h, at(8, 51, 0));
    assert!(popup(&h).is_none());
    play(&mut h.state_mut().session, at(10, 15, 1), false);
    h.step();
    h.step();
    assert!(popup(&h).is_some());
}

#[test]
fn only_swaps_are_modelled() {
    let mut h = opened();
    h.get_by_label("buy 10y");
    for tab in ["NOMINALS", "FIXINGS", "IL BONDS"] {
        click(&mut h, tab);
        assert!(shows(&h, "not modelled yet"), "{tab}");
        assert!(h.query_by_label("buy 10y").is_none(), "{tab}");
    }
    click(&mut h, "SWAPS");
    h.get_by_label("buy 10y");
    assert!(!shows(&h, "not modelled yet"));
}

#[test]
fn it_shows_how_far_the_live_mid_is_from_the_frozen_one() {
    let mut h = opened();
    // Lift the 10y: its offer moves, so does the mid, not the frozen one.
    type_line(&mut h, "lift 10y 100");
    run_to(&mut h, at(8, 45, 20));
    let (i, l) = {
        let s = h.state().session.sim();
        (s.pillar_of(zc(10)).unwrap(), line(&h, zc(10)))
    };
    let mid = h.state().session.sim().order_book(i).mid_bp8().unwrap();
    let away = (mid - l.mid.0 as f64) / Bp8::PER_BP as f64;
    assert!(away.abs() > 0.1, "the live mid moved: {away}");
    let texts = painted(&h, popup(&h).unwrap());
    assert!(
        texts.iter().any(|t| {
            let shown = t.trim().parse::<f64>();
            t.starts_with(['+', '-', ' ']) && shown.is_ok_and(|x| (x - away).abs() < 0.006)
        }),
        "{away:+.2}: {texts:?}"
    );
}

// ---------- trading ----------

#[test]
fn a_session_by_buttons() {
    let mut h = opened();
    let ten = zc(10);
    // Post at the default size.
    click(&mut h, "buy 10y");
    assert_eq!(own(&h, ten), Some((Side::Buy, 10)));
    assert_eq!(message(&h), ("int 10y buy 10: ok".into(), false));
    let texts = painted(&h, popup(&h).unwrap());
    assert!(texts.iter().any(|t| t.trim() == "BUY 10"), "{texts:?}");

    // Replace with another size.
    set_size(&mut h, ten, "35");
    click(&mut h, "buy 10y");
    assert_eq!(own(&h, ten), Some((Side::Buy, 35)));
    // The other side is refused, and said so.
    click(&mut h, "sell 10y");
    assert!(message(&h).1 && message(&h).0.contains("pull it first"));
    assert_eq!(own(&h, ten), Some((Side::Buy, 35)));
    // So is a size that is not one; what is being typed in the bar is kept.
    type_text(&mut h, "q 1");
    set_size(&mut h, ten, "lots");
    click(&mut h, "buy 10y");
    assert!(message(&h).1, "{:?}", message(&h));
    assert_eq!(h.state().bar.input, "q 1");
    assert_eq!(own(&h, ten), Some((Side::Buy, 35)));

    click(&mut h, "pull 10y");
    assert_eq!(own(&h, ten), None);
    assert!(h.query_by_label("pull 10y").is_none());

    // An interest still resting at the close is gone, without a trade.
    set_size(&mut h, ten, "5");
    click(&mut h, "sell 10y");
    assert_eq!(own(&h, ten), Some((Side::Sell, 5)));
    run_to(&mut h, at(8, 50, 0));
    assert!(popup(&h).is_none());
    click_is_gone(&h);
}

fn click_is_gone(h: &Desk) {
    for label in ["buy 10y", "sell 10y", "pull 10y", "size 10y"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
}

#[test]
fn a_session_by_commands_replays() {
    let path = tmp("auction_ui.jsonl");
    let mut h = desk_at(at(8, 44, 59), 11, DEFAULT, JournalTo::At(path));
    run_to(&mut h, at(8, 45, 0));
    type_line(&mut h, "int 5y sell 20");
    assert_eq!(own(&h, zc(5)), Some((Side::Sell, 20)));
    let texts = painted(&h, popup(&h).unwrap());
    assert!(texts.iter().any(|t| t.trim() == "SELL 20"), "{texts:?}");
    type_line(&mut h, "int 5y sell 30");
    click(&mut h, "buy 7y");
    assert_eq!(own(&h, zc(5)), Some((Side::Sell, 30)));
    type_line(&mut h, "pull 5y");
    assert_eq!(own(&h, zc(5)), None);
    type_line(&mut h, "int 5y buy 10");
    type_line(&mut h, "pull all");
    assert!(own(&h, zc(5)).is_none() && own(&h, zc(7)).is_none());

    // Buttons and commands are journaled alike.
    let (p, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(assert_replays(&p, hash), 6);
}

/// Events of the session of `seed` as it goes without a player, up to `t`.
fn events_without_player(seed: u64, t: SimTime) -> Vec<EventRecord> {
    let (_, _, mut sim) = load_session(&scenarios(), DAY, &fixings(), Some(seed), true).unwrap();
    sim.run_until(t, false);
    sim.take_events()
}

/// Interests of the dealers that nothing pulled or traded against, by id.
fn resting(events: &[EventRecord]) -> BTreeMap<u64, (Instrument, Party, Side, i64)> {
    let mut m = BTreeMap::new();
    for r in events {
        match &r.event {
            Event::AuctionInterest {
                interest_id,
                by,
                instr,
                side,
                size_mm,
                ..
            } => {
                m.insert(*interest_id, (*instr, *by, *side, *size_mm));
            }
            Event::AuctionPull { interest_id } => {
                m.remove(interest_id);
            }
            Event::AuctionTrade { instr, .. } => m.retain(|_, (i, ..)| i != instr),
            _ => {}
        }
    }
    m
}

/// Seed and time of an auction where a dealer has interest.
const SEED: u64 = 11;
const DEALERS_IN: SimTime = SimTime(10 * SimTime::HOUR + 16 * SimTime::MINUTE);

#[test]
fn testing_a_flash_fills_and_is_called_mine() {
    let dealers = resting(&events_without_player(SEED, DEALERS_IN));
    let (instr, _, side, size) = *dealers.values().next().expect("a dealer's interest");
    let mut h = desk_at(DEALERS_IN, SEED, DEFAULT, JournalTo::Off);
    run_to(&mut h, DEALERS_IN);
    assert!(line(&h, instr).flashing);
    let frozen = line(&h, instr).mid;
    let (button, sign) = match side {
        Side::Buy => ("sell", -1),
        Side::Sell => ("buy", 1),
    };
    set_size(&mut h, instr, "1");
    click(&mut h, &format!("{button} {instr}"));
    assert!(size >= 1);
    assert_eq!(position(&h, instr), sign);
    assert_eq!(own(&h, instr), None, "filled: nothing rests");
    let mine = h
        .state()
        .session
        .view()
        .squawk
        .iter()
        .rfind(|l| l.kind == SquawkKind::Mine)
        .unwrap()
        .text
        .clone();
    let my_side = side.opposite();
    assert_eq!(
        mine,
        format!("auction {instr} DONE with you: {my_side} 1 at {frozen}")
    );
}

#[test]
fn a_fill_marks_the_pnl_at_once() {
    let dealers = resting(&events_without_player(SEED, DEALERS_IN));
    let mut s = open_old(SEED, JournalTo::Off);
    play(&mut s, DEALERS_IN, false);
    // Where the live mid left the frozen one: the fill makes or loses something.
    let a = s.sim().auction().unwrap();
    let (instr, side) = dealers
        .values()
        .map(|(instr, _, side, _)| (*instr, *side))
        .find(|(instr, _)| {
            let l = a.lines.iter().find(|l| l.instr == *instr).unwrap();
            let book = s.sim().order_book(s.sim().pillar_of(*instr).unwrap());
            l.flashing && (book.mid_bp8().unwrap() - l.mid.0 as f64).abs() > 0.1
        })
        .unwrap();
    let mine = match side {
        Side::Buy => "sell",
        Side::Sell => "buy",
    };
    s.submit(&format!("int {instr} {mine} 1")).unwrap();
    let pnl = s.sim().player_pnl();
    assert!(pnl.abs() > 1.0 && (s.pnl() - pnl).abs() < 1e-6, "{pnl}");
}

#[test]
fn paused_buttons_are_refused_in_the_bar() {
    let mut h = opened();
    type_line(&mut h, "pause");
    for label in ["buy 10y", "sell 10y"] {
        click(&mut h, label);
        let (m, error) = message(&h);
        assert!(error && m.contains("paused"), "{m}");
        assert_eq!(own(&h, zc(10)), None);
    }
    assert!(popup(&h).is_some(), "still there");
    type_line(&mut h, "go");
    click(&mut h, "buy 10y");
    assert_eq!(own(&h, zc(10)), Some((Side::Buy, 10)));
    type_line(&mut h, "pause");
    click(&mut h, "pull 10y");
    assert!(message(&h).0.contains("paused"));
    assert_eq!(own(&h, zc(10)), Some((Side::Buy, 10)));
}

// ---------- keyboard ----------

#[test]
fn the_popup_does_not_take_the_keyboard() {
    let mut h = desk_at(at(8, 44, 58), 11, DEFAULT, JournalTo::Off);
    // Typing across the opening.
    let mut typed = String::new();
    for c in "lift 10y 25".chars() {
        type_text(&mut h, &c.to_string());
        typed.push(c);
        assert_eq!(h.state().bar.input, typed);
        h.step();
    }
    assert!(popup(&h).is_some(), "it opened meanwhile");
    h.key_press(Key::Enter);
    h.step();
    assert_eq!(position(&h, zc(10)), 25);

    // Buttons, tabs and minimising leave the keyboard to the bar, the very next frame.
    for label in ["buy 5y", "NOMINALS", "SWAPS", "minimise"] {
        h.get_by_label(label).click();
        h.step();
        type_text(&mut h, "x");
        assert_eq!(h.state().bar.input, "x", "after {label}");
        // The first Escape closes the completion list (`x10`), the second clears the line.
        for _ in 0..2 {
            h.key_press(Key::Escape);
            h.step();
        }
        assert_eq!(h.state().bar.input, "");
    }
    // Nor does the tab key go into the window.
    click_status(&mut h);
    for _ in 0..6 {
        h.key_press(Key::Tab);
        h.step();
        h.step();
    }
    type_text(&mut h, "ack");
    assert_eq!(h.state().bar.input, "ack");
}

fn click_status(h: &mut Desk) {
    h.query_all_by_label_contains("AUCTION ")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("status button")
        .click();
    h.step();
    h.step();
    assert!(popup(h).is_some());
}

#[test]
fn the_size_field_is_typed_into_only_once_clicked() {
    let mut h = opened();
    type_text(&mut h, "q 1");
    click(&mut h, "size 10y");
    // Space in the field does not pause, text does not reach the bar.
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.step();
    type_text(&mut h, "4");
    h.step();
    h.step();
    type_text(&mut h, "0");
    h.key_press(Key::Space);
    h.step();
    assert!(!h.state().session.pacer().paused());
    assert_eq!(h.state().bar.input, "q 1");
    // Enter gives the keyboard back; it submits nothing.
    h.key_press(Key::Enter);
    h.step();
    type_text(&mut h, "2");
    assert_eq!(h.state().bar.input, "q 12");
    click(&mut h, "buy 10y");
    assert_eq!(own(&h, zc(10)), Some((Side::Buy, 40)));

    // From one field to another.
    click(&mut h, "size 10y");
    click(&mut h, "size 5y");
    type_text(&mut h, "7");
    assert_eq!(h.state().bar.input, "q 12");
    h.key_press(Key::Enter);
    h.step();
    click(&mut h, "buy 5y");
    let size = own(&h, zc(5)).map(|(_, n)| n);
    assert!(size.is_some_and(|n| n > 10), "{size:?}");

    // So does Escape, and the end of the session.
    click(&mut h, "size 10y");
    h.key_press(Key::Escape);
    h.step();
    type_text(&mut h, " ");
    assert_eq!(h.state().bar.input, "q 12 ");
    click(&mut h, "size 10y");
    run_to(&mut h, at(8, 50, 0));
    type_text(&mut h, "2");
    assert_eq!(h.state().bar.input, "q 12 2");
}

// ---------- flashing ----------

/// Texts of the runs' mids that pulse: underlined, over a background.
fn pulsing(h: &Desk) -> Vec<(String, egui::Color32)> {
    fn walk(s: &Shape, out: &mut Vec<(String, egui::Color32)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            Shape::Text(t) => {
                let f = &t.galley.job.sections[..];
                if let [s] = f
                    && s.format.underline.width > 0.0
                {
                    out.push((t.galley.job.text.clone(), s.format.background));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

#[test]
fn a_flashing_mid_pulses_in_the_runs_and_the_popup() {
    let mut h = opened();
    click(&mut h, "minimise");
    assert!(pulsing(&h).is_empty(), "nothing flashes: {:?}", pulsing(&h));
    type_line(&mut h, "int 10y buy 10");
    let i = h.state().session.sim().pillar_of(zc(10)).unwrap();
    let mid = h.state().session.sim().order_book(i).mid_bp8().unwrap();
    // Ticks to bp: half an eighth has four decimals.
    let live = format!("{:.4}", mid / 8.0);
    let runs = pulsing(&h);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].0.trim(), live);

    // In the popup: the frozen mid, with a mark next to it.
    click_status(&mut h);
    let frozen = line(&h, zc(10)).mid.to_string();
    let texts: Vec<String> = pulsing(&h).into_iter().map(|(t, _)| t).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts.contains(&format!("» {frozen}")), "{texts:?}");

    // It pulses on wall time, even paused.
    type_line(&mut h, "pause");
    h.run_steps(8); // no input left to repaint for
    let repaint = h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(repaint.as_millis() < 100, "{repaint:?}");
    let shades: BTreeSet<[u8; 4]> = (0..8)
        .map(|_| {
            h.step();
            pulsing(&h)[0].1.to_array()
        })
        .collect();
    assert!(shades.len() >= 3, "{shades:?}");
    type_line(&mut h, "go");
    type_line(&mut h, "pull all");
    assert!(pulsing(&h).is_empty());
}

// The popup shows the instruments, the frozen mids, the flash and the player's own row:
// whatever it paints is one of these, whoever else has interests.
#[test]
fn nothing_about_others_leaks() {
    let dealers = resting(&events_without_player(SEED, DEALERS_IN));
    assert!(!dealers.is_empty(), "a dealer's interest rests");
    let mut h = desk_at(at(10, 14, 58), SEED, DEFAULT, JournalTo::Off);
    // Nothing behind the popup.
    h.state_mut().dock = DockState::new(vec![Pane::new(PaneKind::Hod, 1)]);
    run_to(&mut h, at(10, 15, 0));
    let mut flashed = false;
    while let Some(v) = h.state().session.sim().auction() {
        let mut allowed: BTreeSet<String> = [
            "AUCTION", "SWAPS", "NOMINALS", "FIXINGS", "IL BONDS", "minimise", "frozen", "live bp",
            "you", "size mm", "buy", "sell", "10", "pull", "-",
        ]
        .map(String::from)
        .into();
        for (n, l) in v.lines.iter().enumerate() {
            flashed |= l.flashing;
            assert_eq!(l.own, None);
            let mid = l.mid.to_string();
            allowed.insert(if l.flashing { format!("» {mid}") } else { mid });
            allowed.insert(l.instr.to_string());
            if let Some(m) = h.state().session.sim().order_book(n).mid_bp8() {
                // Half away from zero: one eighth of a bp is 0.13.
                let x = ((m - l.mid.0 as f64) * 12.5).round() / 100.0;
                allowed.insert(if x.abs() < 0.005 {
                    "0.00".into()
                } else {
                    format!("{x:+.2}")
                });
            }
        }
        let r = popup(&h).expect("the popup");
        for text in painted(&h, r) {
            let t = text.trim();
            assert!(
                t.is_empty() || allowed.contains(t) || t.starts_with("closes 10:20:00"),
                "`{t}`"
            );
        }
        for s in &h.state().session.view().squawk {
            assert!(!s.text.contains("DLR"), "{}", s.text);
        }
        h.run_steps(8);
    }
    assert!(flashed);
}

// ---------- debrief ----------

/// A finished day with a fill in the 10:15 auction, its debrief on the replay tab.
fn replayed() -> (Desk, Instrument) {
    let dealers = resting(&events_without_player(SEED, DEALERS_IN));
    let (instr, _, side, _) = *dealers.values().next().expect("a dealer's interest");
    let mut s = open_old(SEED, JournalTo::Off);
    play(&mut s, DEALERS_IN, false);
    let button = match side {
        Side::Buy => "sell",
        Side::Sell => "buy",
    };
    s.submit(&format!("int {instr} {button} 1")).unwrap();
    s.submit(&format!("lift {instr} 10")).unwrap();
    play_out(&mut s, false);
    let mut h = Harness::builder()
        .with_size(DEFAULT)
        .with_step_dt(DT)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, None));
    DeskApp::setup_style(&h.ctx);
    h.step();
    type_line(&mut h, "debrief");
    click(&mut h, "REPLAY");
    click(&mut h, &instr.to_string());
    (h, instr)
}

/// Filled outlines of `corners` corners on screen.
fn marks(h: &Desk, corners: usize) -> usize {
    fn walk(s: &Shape, n: usize) -> usize {
        match s {
            Shape::Vec(v) => v.iter().map(|s| walk(s, n)).sum(),
            Shape::Path(p) => usize::from(p.closed && p.points.len() == n),
            _ => 0,
        }
    }
    h.output()
        .shapes
        .iter()
        .map(|s| walk(&s.shape, corners))
        .sum()
}

#[test]
fn the_replay_marks_auction_fills() {
    let (h, _) = replayed();
    assert!(shows(&h, "diamonds: auction fills"));
    assert_eq!((marks(&h, 4), marks(&h, 3)), (1, 1), "one fill, one lift");
}

// ---------- sizes ----------

#[test]
fn a_narrow_window_keeps_the_popup_usable() {
    for size in [[700.0, 420.0], [480.0, 320.0]] {
        let mut h = desk_at(at(8, 44, 59), 11, size, JournalTo::Off);
        run_to(&mut h, at(8, 45, 0));
        let r = popup(&h).unwrap_or_else(|| panic!("{size:?}"));
        assert!(
            r.left() >= 0.0 && r.right() <= size[0] + 0.5,
            "{size:?}: {r:?}"
        );
        // Clear of the status line and of the command bar.
        assert!(
            r.top() >= 20.0 && r.bottom() <= size[1] - 20.0,
            "{size:?}: {r:?}"
        );
        type_text(&mut h, "ack");
        assert_eq!(h.state().bar.input, "ack");
        click(&mut h, "buy 1y");
        assert_eq!(own(&h, zc(1)), Some((Side::Buy, 10)), "{size:?}");
        click(&mut h, "minimise");
        click_status(&mut h);
    }
}

/// Writes `target/infl-app-auction.png`, `-auction-tab.png`, `-auction-minimised.png`,
/// `-auction-narrow.png` and `-auction-replay.png`. Needs a GPU adapter. Run: `cargo test -p infl-app --test auction_ui -- --ignored`.
#[test]
#[ignore]
fn render_auction() {
    let save = |h: &mut Desk, name: &str| {
        let out = root().join(format!("target/infl-app-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = desk_at(DEALERS_IN, SEED, DEFAULT, JournalTo::Off);
    type_line(&mut h, "int 5y buy 25");
    type_line(&mut h, "int 20y sell 10");
    h.step();
    save(&mut h, "auction");
    click(&mut h, "IL BONDS");
    save(&mut h, "auction-tab");
    click(&mut h, "minimise");
    save(&mut h, "auction-minimised");
    let mut h = desk_at(DEALERS_IN, SEED, [700.0, 420.0], JournalTo::Off);
    type_line(&mut h, "int 5y buy 25");
    save(&mut h, "auction-narrow");
    let (mut h, _) = replayed();
    h.get_by_label("replay chart").click();
    h.step();
    h.step();
    save(&mut h, "auction-replay");
}
