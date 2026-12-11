//! Completion in the command bar: Tab completes from the grammar and the screen, the line
//! is still sent as typed, and the journal is the one of the same commands typed in full.

mod common;

use common::play;
use common::ui::{DEFAULT, Desk, app_to, desk, desk_of, press};
use common::{open_prefs, tmp};
use egui::Key;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::session::{JournalTo, SessionPrefs};
use infl_app::tutor::desk_view;
use infl_core::{Instrument, Side, SimTime, Tenor};

fn input(h: &Desk) -> String {
    h.state().bar.input.clone()
}

/// The proposals listed, in order.
fn listed(h: &Desk) -> Vec<String> {
    h.query_all_by_label_contains("completion ")
        .filter_map(|n| n.accesskit_node().label())
        .map(|l| l.trim_start_matches("completion ").to_string())
        .collect()
}

/// Types `text`, and the frames the bar asks for: one to list from the new line, one for
/// egui to size the list the first time it shows.
fn type_text(h: &mut Desk, text: &str) {
    common::ui::type_text(h, text);
    h.run_steps(2);
}

fn tab(h: &mut Desk) {
    press(h, Key::Tab);
}

/// Paused, so that prices hold still while keys are pressed.
fn paused_desk(prefs: SessionPrefs) -> Desk {
    let mut s = open_prefs(11, JournalTo::Off, prefs);
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    s.submit("pause").unwrap();
    desk_of(DeskApp::new(s, None), DEFAULT)
}

fn ten_years() -> Instrument {
    Instrument::HicpZc(Tenor::years(10).unwrap())
}

#[test]
fn tab_completes_the_verb_and_the_instrument() {
    let mut h = desk();
    type_text(&mut h, "li");
    assert_eq!(listed(&h), ["lift"]);
    tab(&mut h);
    assert_eq!(input(&h), "lift ");
    type_text(&mut h, "1");
    let lines = h.state().session.autofill().lines;
    let ones = lines
        .into_iter()
        .map(|l| l.name)
        .filter(|n| n.starts_with('1'));
    let ones: Vec<String> = ones.collect();
    assert_eq!(listed(&h), ones);
    for name in ["10y", "12y", "15y", "10s30s"] {
        assert!(ones.iter().any(|n| n == name), "{name} in {ones:?}");
    }
    // Right accepts as well.
    press(&mut h, Key::ArrowRight);
    assert_eq!(input(&h), format!("lift {} ", ones[0]));
}

#[test]
fn flies_are_proposed_when_they_are_on() {
    let flies = SessionPrefs {
        flies: true,
        ..SessionPrefs::default()
    };
    let mut h = paused_desk(flies);
    type_text(&mut h, "lift 5s1");
    assert!(
        listed(&h).iter().any(|l| l == "5s10s30s"),
        "{:?}",
        listed(&h)
    );
    let mut h = paused_desk(SessionPrefs::default());
    type_text(&mut h, "lift 5s1");
    assert_eq!(listed(&h), ["5s10s"], "no fly when they are off");
}

#[test]
fn a_price_is_proposed_off_the_screen() {
    let mut h = paused_desk(SessionPrefs::default());
    let (bid, offer) = desk_view(h.state().session.sim()).touch[&ten_years()];
    type_text(&mut h, "bid 10y ");
    assert_eq!(listed(&h), [bid.to_string()]);
    tab(&mut h);
    assert_eq!(input(&h), format!("bid 10y {bid} "));
    assert_eq!(listed(&h), ["25"], "then the size");
    h.state_mut().bar.input.clear();
    h.run_steps(2);
    type_text(&mut h, "offer 10y ");
    assert_eq!(listed(&h), [offer.to_string()]);
}

#[test]
fn an_open_rfq_is_proposed_on_the_right_side_of_the_screen() {
    let mut s = open_prefs(11, JournalTo::Off, SessionPrefs::default());
    let mut t = SimTime::from_hms(8, 0, 0);
    play(&mut s, t, false);
    while desk_view(s.sim()).rfqs.is_empty() {
        assert!(t < SimTime::from_hms(12, 0, 0), "no RFQ");
        t = t.plus(5_000);
        play(&mut s, t, false);
    }
    s.submit("pause").unwrap();
    let v = desk_view(s.sim());
    let r = v.rfqs[0].clone();
    let (bid, offer) = v.touch[&r.instr];
    let px = if r.side == Side::Sell { offer } else { bid };
    let mut h = desk_of(DeskApp::new(s, None), DEFAULT);
    type_text(&mut h, "q ");
    assert_eq!(listed(&h)[0], format!("{} {px}", r.id));
    tab(&mut h);
    assert_eq!(input(&h), format!("q {} {px} ", r.id));
}

#[test]
fn arrows_move_in_the_list_and_escape_closes_it() {
    let mut h = desk();
    type_text(&mut h, "l");
    assert_eq!(listed(&h), ["lift", "leave"]);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowUp);
    press(&mut h, Key::ArrowDown);
    tab(&mut h);
    assert_eq!(input(&h), "leave ");
    h.state_mut().bar.input.clear();
    h.run_steps(2);
    type_text(&mut h, "li");
    press(&mut h, Key::Escape);
    assert!(listed(&h).is_empty(), "closed");
    assert_eq!(input(&h), "li", "the line is kept");
    tab(&mut h);
    assert_eq!(input(&h), "li", "Tab does nothing once it is closed");
    type_text(&mut h, "f");
    assert_eq!(listed(&h), ["lift"], "open again once the line changes");
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    assert_eq!(input(&h), "", "a second Escape clears the line as before");
}

/// Escape closes the list of the line as it is: typed again after an edit, it opens again.
#[test]
fn escape_closes_the_list_of_that_line_only() {
    let mut h = desk();
    type_text(&mut h, "li");
    press(&mut h, Key::Escape);
    assert!(listed(&h).is_empty(), "closed");
    press(&mut h, Key::Backspace);
    press(&mut h, Key::Backspace);
    h.run_steps(2);
    assert_eq!(input(&h), "");
    type_text(&mut h, "li");
    assert_eq!(listed(&h), ["lift"], "the line was edited: open again");
}

#[test]
fn enter_sends_the_line_as_typed() {
    let mut h = desk();
    type_text(&mut h, "pa");
    assert_eq!(listed(&h)[0], "pass");
    press(&mut h, Key::Enter);
    assert_eq!(input(&h), "pa", "refused and kept, not completed to `pass`");
    assert!(h.state().bar.message.as_ref().is_some_and(|(_, err)| *err));
    assert!(!h.state().session.pacer().paused());
    h.state_mut().bar.input.clear();
    type_text(&mut h, "pause");
    press(&mut h, Key::Enter);
    assert!(h.state().session.pacer().paused());
}

/// The same commands at the same times, typed in full or with Tab.
fn journal(name: &str, completed: bool) -> (Vec<u8>, u64) {
    let mut h = desk_of(app_to(JournalTo::At(tmp(name))), DEFAULT);
    let mut t = SimTime::from_hms(8, 0, 0);
    // Keys, Tab between them; the line in full is what the screen proposes at that time.
    for keys in [
        &["li", "10", "", ""][..],
        &["b", "5", "", ""],
        &["hi", "5s1", "", ""],
        &["o", "10y", "", "10"],
        &["cx", ""],
    ] {
        t = t.plus(5 * SimTime::MINUTE);
        let s = &mut h.state_mut().session;
        play(s, t, false);
        s.submit("pause").unwrap();
        h.run_steps(2);
        for (n, k) in keys.iter().enumerate() {
            type_text(&mut h, k);
            if n + 1 < keys.len() || k.is_empty() {
                tab(&mut h);
            }
        }
        let line = input(&h);
        if !completed {
            h.state_mut().bar.input.clear();
            h.run_steps(2);
            type_text(&mut h, line.trim());
        }
        // Trading waits for the pace; the frames before held the market still.
        h.state_mut().session.submit("go").unwrap();
        press(&mut h, Key::Enter);
        assert_eq!(input(&h), "", "`{line}` sent");
    }
    let s = &mut h.state_mut().session;
    play(s, t.plus(SimTime::MINUTE), false);
    let (path, hash) = s.finish().unwrap();
    (std::fs::read(path).unwrap(), hash)
}

#[test]
fn the_journal_is_the_same_as_with_the_commands_typed_in_full() {
    let typed = journal("autofill-off.jsonl", false);
    let completed = journal("autofill-on.jsonl", true);
    // Not assert_eq: never print a journal.
    assert_eq!(typed.1, completed.1);
    assert!(typed.0 == completed.0);
}

// The list sits above the line, inside the window, even small and long.
#[test]
fn the_list_never_covers_the_line_and_fits_at_900_by_600() {
    for size in [DEFAULT, [900.0, 600.0]] {
        let mut h = desk_of(common::ui::app(), size);
        type_text(&mut h, "lift ");
        let all = h.state().session.autofill().lines.len();
        let bar = h.get_by_label("command bar").rect();
        let rows: Vec<egui::Rect> = h
            .query_all_by_label_contains("completion ")
            .map(|n| n.rect())
            .collect();
        assert_eq!(rows.len(), all.min(8), "{size:?}");
        for r in rows {
            assert!(
                r.bottom() <= bar.top() && r.top() >= 0.0,
                "{size:?}: {r:?} {bar:?}"
            );
            assert!(r.right() <= size[0], "{size:?}: {r:?}");
        }
    }
}

/// Writes `target/infl-app-autofill-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test autofill_ui -- --ignored`.
#[test]
#[ignore]
fn render_autofill() {
    for (size, name) in [(DEFAULT, "1600x950"), ([900.0, 600.0], "900x600")] {
        let mut h = desk_of(common::ui::app(), size);
        type_text(&mut h, "lift 1");
        let out = common::root().join(format!("target/infl-app-autofill-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
    }
}
