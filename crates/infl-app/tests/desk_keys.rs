//! Shortcuts: editable, never in the way of typing, and they never trade by themselves.

mod common;

use common::ui::{Desk, app, app_to, click, desk, desk_of, shows, type_text};
use common::{Store, open, open_old, tmp};
use egui::{Event, Key, KeyboardShortcut, Modifiers};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::command_bar::route;
use infl_app::keymap::{Action, Keymap};
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::{KEYS_KEY, Saved};
use infl_core::SimTime;

fn key(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::NONE, k)
}

fn ctrl(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::CTRL, k)
}

fn press(h: &mut Desk, s: KeyboardShortcut) {
    h.key_press_modifiers(s.modifiers, s.logical_key);
    h.run_steps(2);
}

#[test]
fn a_conflict_is_refused_with_the_name_of_the_other_action() {
    let mut m = Keymap::default();
    m.bind(Action::Pause, key(Key::F8)).unwrap();
    let e = m.bind(Action::Faster, key(Key::F8)).unwrap_err();
    assert!(e.contains("Pause or resume"), "{e}");
    assert_ne!(m.shortcut(Action::Faster), Some(key(Key::F8)));
    // Its own again is fine.
    m.bind(Action::Pause, key(Key::F8)).unwrap();
    // A template counts as well.
    let n = m.add_template("lift 10y 25").unwrap();
    m.bind(Action::Template(n), key(Key::F9)).unwrap();
    let e = m.bind(Action::Pause, key(Key::F9)).unwrap_err();
    assert!(e.contains("lift 10y 25"), "{e}");
    // Freed, it can be taken.
    m.unbind(Action::Template(n));
    m.bind(Action::Pause, key(Key::F9)).unwrap();
}

// The command bar is a text field with the keyboard nearly always: what types must not act.
#[test]
fn keys_that_type_or_edit_text_are_refused() {
    let mut m = Keymap::default();
    for s in [
        key(Key::A),
        key(Key::Num5),
        key(Key::Space),
        key(Key::Enter),
        key(Key::Escape),
        key(Key::Backspace),
        key(Key::ArrowUp),
        KeyboardShortcut::new(Modifiers::SHIFT, Key::A),
        // Types œ, @ and the like on many keyboards.
        KeyboardShortcut::new(Modifiers::ALT, Key::Q),
        // Copy, paste, cut, select all, undo, words.
        KeyboardShortcut::new(Modifiers::COMMAND, Key::C),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::V),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::X),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::A),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Z),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::ArrowLeft),
        ctrl(Key::A),
        ctrl(Key::W),
        ctrl(Key::Backspace),
    ] {
        let e = m.bind(Action::Pause, s).unwrap_err();
        assert!(e.contains("typing"), "{s:?}: {e}");
    }
    for s in [
        key(Key::F1),
        ctrl(Key::D),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1),
    ] {
        Keymap::empty().bind(Action::Pause, s).unwrap();
    }
}

#[test]
fn the_defaults_do_not_conflict_and_come_back() {
    let default = Keymap::default();
    let mut copy = Keymap::empty();
    for a in Action::ALL {
        if let Some(s) = default.shortcut(a) {
            copy.bind(a, s).unwrap_or_else(|e| panic!("{a:?}: {e}"));
        }
    }
    assert!(default.shortcut(Action::Pause).is_some());
    let mut m = Keymap::default();
    m.bind(Action::Pause, key(Key::F12)).unwrap();
    m.add_template("hit 5y 25").unwrap();
    m.reset();
    assert_eq!(m, default);
}

#[test]
fn a_template_is_a_command_that_parses() {
    let mut m = Keymap::default();
    for bad in ["", "  ", "lift", "lift 99q 25", "x5", "pause"] {
        assert!(m.add_template(bad).is_err(), "{bad}");
    }
    // A line to finish is one too.
    for good in ["lift 10y 25", "cxl all", "bid 10y ", "q "] {
        m.add_template(good).unwrap();
    }
}

#[test]
fn a_template_fills_the_bar_and_never_submits() {
    let path = tmp("template_keys.jsonl");
    let mut a = app_to(JournalTo::At(path));
    let n = a.keymap.add_template("lift 10y 25").unwrap();
    a.keymap.bind(Action::Template(n), key(Key::F9)).unwrap();
    let mut h = desk_of(a, [1600.0, 950.0]);
    let trades = |h: &Desk| h.state().session.sim().player_book().trades().len();
    for _ in 0..3 {
        press(&mut h, key(Key::F9));
        assert_eq!(h.state().bar.input, "lift 10y 25");
        assert_eq!(trades(&h), 0);
    }
    assert!(route(&h.state().bar.input).is_ok());
    // The player does, by Enter.
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(trades(&h), 1);
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(common::assert_replays(&jpath, hash), 1);
}

#[test]
fn actions_act() {
    let mut h = desk();
    for a in [Action::Take, Action::Leave] {
        h.state_mut().keymap.unbind(a);
    }
    for (a, k) in [
        (Action::Pause, Key::F1),
        (Action::Faster, Key::F2),
        (Action::Slower, Key::F3),
        (Action::Acknowledge, Key::F4),
        (Action::Workspace(1), Key::F5),
        (Action::Settings, Key::F6),
        (Action::ClearBar, Key::F7),
    ] {
        let m = &mut h.state_mut().keymap;
        m.unbind(a);
        m.bind(a, key(k)).unwrap_or_else(|e| panic!("{a:?}: {e}"));
    }
    press(&mut h, key(Key::F1));
    assert!(shows(&h, "PAUSED"));
    press(&mut h, key(Key::F1));
    assert!(shows(&h, "LIVE"));
    press(&mut h, key(Key::F2));
    assert_eq!(h.state().session.pacer().accel(), 2);
    press(&mut h, key(Key::F3));
    press(&mut h, key(Key::F3));
    assert_eq!(h.state().session.pacer().accel(), 1);
    press(&mut h, key(Key::F5));
    assert_eq!(h.state().workspaces.current(), "Risk");
    type_text(&mut h, "lift 10y");
    press(&mut h, key(Key::F7));
    assert_eq!(h.state().bar.input, "");
    press(&mut h, key(Key::F6));
    assert!(shows(&h, "SETTINGS"));
}

// With a modifier, as the window system sends it: the key, and no text.
#[test]
fn a_shortcut_with_a_modifier_leaves_the_text_alone() {
    let mut a = app();
    a.keymap.bind(Action::Faster, ctrl(Key::D)).unwrap();
    let mut h = desk_of(a, [1600.0, 950.0]);
    type_text(&mut h, "bid 10y ");
    press(&mut h, ctrl(Key::D));
    assert_eq!(h.state().session.pacer().accel(), 2);
    assert_eq!(h.state().bar.input, "bid 10y ");
    // The plain key types.
    h.event(Event::Text("d".into()));
    h.key_press(Key::D);
    h.run_steps(2);
    assert_eq!(h.state().session.pacer().accel(), 2);
    assert_eq!(h.state().bar.input, "bid 10y d");
    // Nor does more than what was bound: Ctrl+Shift+D is something else.
    let more = KeyboardShortcut::new(Modifiers::CTRL | Modifiers::SHIFT, Key::D);
    press(&mut h, more);
    assert_eq!(h.state().session.pacer().accel(), 2);
}

/// 08:45:30, an auction is open.
fn in_auction() -> Desk {
    let mut s = open_old(11, JournalTo::Off);
    common::play(&mut s, SimTime::from_hms(8, 45, 30), false);
    s.submit("x1").unwrap();
    let mut a = DeskApp::new(s, None);
    let n = a.keymap.add_template("cxl all").unwrap();
    a.keymap.bind(Action::Template(n), key(Key::F9)).unwrap();
    a.keymap.unbind(Action::Pause);
    a.keymap.bind(Action::Pause, key(Key::F8)).unwrap();
    desk_of(a, [1600.0, 950.0])
}

#[test]
fn typing_in_an_auction_size_triggers_nothing() {
    let mut h = in_auction();
    h.get_by_label("size 10y").click();
    h.run_steps(2);
    press(&mut h, key(Key::F9));
    press(&mut h, key(Key::F8));
    type_text(&mut h, "7");
    assert_eq!(h.state().bar.input, "");
    assert!(shows(&h, "LIVE"));
    // Space neither: it is typed.
    type_text(&mut h, " ");
    h.key_press(Key::Space);
    h.run_steps(2);
    assert!(shows(&h, "LIVE"));
    // Back to the bar, they act again.
    h.key_press(Key::Escape);
    h.run_steps(3);
    press(&mut h, key(Key::F8));
    assert!(shows(&h, "PAUSED"));
}

// The popup goes while its size is being typed: the keyboard is the command bar's again.
#[test]
fn an_auction_that_closes_while_its_size_is_typed_gives_the_keyboard_back() {
    let mut h = in_auction();
    h.get_by_label("size 10y").click();
    h.run_steps(2);
    type_text(&mut h, "3");
    assert_eq!(h.state().bar.input, "");
    common::play(
        &mut h.state_mut().session,
        SimTime::from_hms(8, 51, 0),
        false,
    );
    h.state_mut().session.submit("x1").unwrap();
    assert!(h.state().session.sim().auction().is_none());
    h.run_steps(3);
    type_text(&mut h, "x5");
    assert_eq!(h.state().bar.input, "x5");
    press(&mut h, key(Key::F8));
    assert!(shows(&h, "PAUSED"));
}

#[test]
fn they_persist_and_a_bad_file_is_the_default() {
    let mut a = DeskApp::new(open(11, JournalTo::Off), None);
    a.keymap.bind(Action::Pause, ctrl(Key::J)).unwrap();
    let n = a.keymap.add_template("bid 10y ").unwrap();
    a.keymap.bind(Action::Template(n), key(Key::F11)).unwrap();
    let mut store = Store::default();
    a.store(&mut store);
    let saved = Saved::load(&store);
    assert_eq!(saved.notices, [""; 0]);
    assert_eq!(saved.keymap, a.keymap);
    for text in ["{", "3"] {
        store.0.insert(KEYS_KEY.into(), text.into());
        let saved = Saved::load(&store);
        assert_eq!(saved.keymap, Keymap::default());
        assert!(saved.notices.iter().any(|n| n.contains("shortcuts")));
    }
    // A file edited by hand into a conflict, or into keys that type: those are dropped.
    let twice = r#"{"bindings":[["Pause","F9"],["Faster","F9"],["Slower","A"],["Dance","F3"]],
        "templates":[[0,"lift 10y 25"],[1,"nonsense"]]}"#;
    store.0.insert(KEYS_KEY.into(), twice.into());
    let saved = Saved::load(&store);
    assert_eq!(saved.keymap.shortcut(Action::Pause), Some(key(Key::F9)));
    assert_eq!(saved.keymap.shortcut(Action::Faster), None);
    assert_eq!(saved.keymap.shortcut(Action::Slower), None);
    assert_eq!(saved.notices.len(), 4, "{:?}", saved.notices);
}

#[test]
fn they_are_edited_in_the_settings_window() {
    let mut h = desk();
    click(&mut h, "Settings");
    click(&mut h, "SHORTCUTS");
    click(&mut h, "change Pause or resume");
    assert!(shows(&h, "press a key"));
    // Captured: neither typed nor acted on.
    press(&mut h, ctrl(Key::J));
    let pause = |h: &Desk| h.state().keymap.shortcut(Action::Pause);
    assert_eq!(pause(&h), Some(ctrl(Key::J)));
    assert!(shows(&h, "LIVE"));
    assert_eq!(h.state().bar.input, "");
    // A conflict is said, and changes nothing.
    click(&mut h, "change Faster");
    press(&mut h, ctrl(Key::J));
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(error && text.contains("Pause or resume"), "{text}");
    // Escape gives up.
    click(&mut h, "change Pause or resume");
    press(&mut h, key(Key::Escape));
    assert!(!shows(&h, "press a key"));
    assert_eq!(pause(&h), Some(ctrl(Key::J)));
    // A template of one's own.
    h.get_by_label("new template").click();
    h.run_steps(2);
    type_text(&mut h, "lift 10y 25");
    h.step();
    assert_eq!(h.state().bar.input, "");
    click(&mut h, "add template");
    click(&mut h, "change lift 10y 25");
    press(&mut h, key(Key::F11));
    press(&mut h, key(Key::F11));
    assert_eq!(h.state().bar.input, "lift 10y 25");
    click(&mut h, "remove lift 10y 25");
    h.key_press(Key::Escape);
    h.run_steps(2);
    press(&mut h, key(Key::F11));
    assert_eq!(h.state().bar.input, "");
    click(&mut h, "default shortcuts");
    assert_eq!(h.state().keymap, Keymap::default());
}

// The settings go while keys are awaited: the next key is the command bar's, or the desk's.
#[test]
fn keys_are_no_longer_awaited_once_the_settings_are_closed() {
    let mut h = desk();
    click(&mut h, "Settings");
    click(&mut h, "SHORTCUTS");
    click(&mut h, "change Pause or resume");
    assert!(shows(&h, "press a key"));
    let status = h
        .get_all_by_label("Settings")
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap();
    status.click();
    h.run_steps(3);
    assert!(!shows(&h, "press a key"));
    // As the window system sends it: the key and its text in one frame.
    let events = &mut h.input_mut().events;
    events.push(Event::Key {
        key: Key::L,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    events.push(Event::Text("l".into()));
    h.step();
    type_text(&mut h, "ift 10y 25");
    assert_eq!(h.state().bar.input, "lift 10y 25");
    let before = h.state().keymap.clone();
    press(&mut h, key(Key::F8));
    assert!(shows(&h, "PAUSED"));
    assert_eq!(h.state().keymap, before);
}

// A filter, a search, the name of a workspace: no shortcut acts while they are typed in.
#[test]
fn nothing_fires_while_a_field_of_a_panel_is_typed_in() {
    let panel = |kind| {
        let mut a = app();
        let n = a.keymap.add_template("cxl all").unwrap();
        a.keymap.bind(Action::Template(n), key(Key::F9)).unwrap();
        a.arrange(Layout::docked(Area::tabs(vec![Pane::new(kind, 1)])));
        desk_of(a, [1600.0, 950.0])
    };
    for (kind, field) in [
        (PaneKind::blotter(), "filter"),
        (PaneKind::activity(), "search"),
        (PaneKind::Risk, "workspace name"),
    ] {
        let mut h = panel(kind);
        if field == "workspace name" {
            click(&mut h, "Settings");
        }
        type_text(&mut h, "lift 10y 25");
        h.get_by_label(field).click();
        h.run_steps(3);
        type_text(&mut h, "10y");
        press(&mut h, key(Key::F8));
        press(&mut h, key(Key::F10));
        press(&mut h, key(Key::F9));
        assert!(shows(&h, "LIVE"), "{field}");
        assert_eq!(h.state().session.pacer().accel(), 1, "{field}");
        assert_eq!(h.state().bar.input, "lift 10y 25", "{field}");
        // Enter is the field's: the line stays, unsent.
        press(&mut h, key(Key::Enter));
        assert!(h.state().session.sim().player_book().trades().is_empty());
        assert_eq!(h.state().bar.input, "lift 10y 25", "{field}");
        // Back to the bar, they act again.
        h.key_press(Key::Escape);
        h.run_steps(3);
        press(&mut h, key(Key::F8));
        assert!(shows(&h, "PAUSED"), "{field}");
    }
}

// Alt types on many keyboards, with Ctrl too, and Alt+F4 closes the window on some systems.
#[test]
fn alt_is_refused() {
    for m in [
        Modifiers::ALT,
        Modifiers::ALT | Modifiers::CTRL,
        Modifiers::ALT | Modifiers::COMMAND,
    ] {
        for k in [Key::D, Key::Num1, Key::F4] {
            let s = KeyboardShortcut::new(m, k);
            assert!(Keymap::empty().bind(Action::Pause, s).is_err(), "{s:?}");
        }
    }
}

#[test]
fn the_keys_that_quit_are_refused() {
    for m in [
        Modifiers::COMMAND,
        Modifiers::CTRL,
        Modifiers::COMMAND | Modifiers::SHIFT,
    ] {
        let s = KeyboardShortcut::new(m, Key::Q);
        let e = Keymap::empty().bind(Action::Pause, s).unwrap_err();
        assert!(e.contains("quit"), "{e}");
    }
}

// Nor while a menu is open.
#[test]
fn nothing_fires_under_an_open_menu() {
    let mut a = app();
    a.keymap.unbind(Action::Pause);
    a.keymap.bind(Action::Pause, key(Key::F8)).unwrap();
    let mut h = desk_of(a, [1600.0, 950.0]);
    click(&mut h, "Panels");
    press(&mut h, key(Key::F8));
    assert!(shows(&h, "LIVE"));
}
