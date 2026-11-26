//! What the desk remembers is never lost: not by a text it cannot read, not by its own limits.

mod common;

use common::ui::{Desk, app, desk_of};
use common::{Store, open};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::keymap::Action;
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::{DOCK_KEY, KEYS_KEY, PREFS_KEY, Saved, WORKSPACES_KEY};

fn restored(s: &Store) -> DeskApp {
    DeskApp::restored(open(11, JournalTo::Off), Saved::load(s))
}

fn risk() -> Layout {
    Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Risk, 1)]))
}

fn two() -> Layout {
    Layout::docked(Area::tabs(vec![
        Pane::new(PaneKind::Risk, 1),
        Pane::new(PaneKind::Pnl, 2),
    ]))
}

/// One panel on the screen, in a workspace of the player's.
fn user_store() -> Store {
    let mut a = app();
    a.arrange(risk());
    a.save_workspace_as("Morning").unwrap();
    let mut s = Store::default();
    a.store(&mut s);
    s
}

/// Loads, lets the desk write, twice.
fn two_cycles(s: &mut Store) -> DeskApp {
    let a = restored(s);
    a.store(s);
    a.store(s);
    let a = restored(s);
    a.store(s);
    restored(s)
}

fn names(a: &DeskApp) -> Vec<&'static str> {
    a.dock.iter_all_tabs().map(|(_, p)| p.kind.name()).collect()
}

fn message(a: &DeskApp) -> String {
    a.bar.message.clone().map(|m| m.0).unwrap_or_default()
}

fn kept(s: &Store, key: &str, text: &str) -> bool {
    let of = format!("{key}/unreadable");
    s.0.iter().any(|(k, v)| k.starts_with(&of) && v == text)
}

fn replace(s: &mut Store, key: &str, from: &str, to: &str) -> String {
    let text = s.0[key].replace(from, to);
    assert_ne!(text, s.0[key]);
    s.0.insert(key.into(), text.clone());
    text
}

// ---------- unreadable texts ----------

#[test]
fn each_unreadable_text_is_kept_aside() {
    for key in [DOCK_KEY, WORKSPACES_KEY, PREFS_KEY, KEYS_KEY] {
        let mut s = user_store();
        let cut = s.0[key][..s.0[key].len() - 1].to_string();
        s.0.insert(key.into(), cut.clone());
        let first = restored(&s);
        assert!(message(&first).contains("unreadable"), "{key}");
        let again = two_cycles(&mut s);
        assert!(kept(&s, key, &cut), "{key}: {:?}", s.0.keys());
        assert!(!message(&again).contains("unreadable"), "{key}: once");
    }
}

// The default written after a first trouble, spoilt in its turn, does not push out the first.
#[test]
fn a_second_unreadable_text_does_not_replace_the_first() {
    let mut s = user_store();
    s.0.insert(DOCK_KEY.into(), "first".into());
    restored(&s).store(&mut s);
    s.0.insert(DOCK_KEY.into(), "second".into());
    two_cycles(&mut s);
    assert!(kept(&s, DOCK_KEY, "first") && kept(&s, DOCK_KEY, "second"));
    // The same again takes no more room.
    let n = s.0.len();
    s.0.insert(DOCK_KEY.into(), "first".into());
    two_cycles(&mut s);
    assert_eq!(s.0.len(), n);
}

#[test]
fn a_readable_desk_keeps_nothing_aside() {
    let mut s = user_store();
    two_cycles(&mut s);
    assert!(s.0.keys().all(|k| !k.contains("unreadable")));
}

// Shortcuts of another version are dropped one by one: the text of before is kept.
#[test]
fn shortcuts_that_are_dropped_are_kept_aside() {
    let mut s = user_store();
    let text = r#"{"bindings":[["Dance","F3"],["Pause","F9"]],"templates":[]}"#;
    s.0.insert(KEYS_KEY.into(), text.into());
    two_cycles(&mut s);
    assert!(kept(&s, KEYS_KEY, text));
}

// ---------- an unknown panel ----------

#[test]
fn an_unknown_panel_is_dropped_alone_from_the_layout() {
    let mut a = app();
    a.arrange(two());
    let id = a.open(PaneKind::Hod).unwrap();
    a.detach(id);
    let mut s = Store::default();
    a.store(&mut s);
    let text = replace(&mut s, DOCK_KEY, "\"Risk\"", "\"Telex\"");
    let a = restored(&s);
    assert_eq!(names(&a), ["PnL"]);
    assert_eq!(a.windows.list().len(), 1);
    assert!(message(&a).contains("Telex"), "{}", message(&a));
    two_cycles(&mut s);
    assert!(kept(&s, DOCK_KEY, &text));
    // In a window as well, with its own choices.
    let text = replace(
        &mut s,
        DOCK_KEY,
        "\"kind\":\"Hod\"",
        "\"kind\":{\"Bank\":{\"name\":\"x\"}}",
    );
    let a = restored(&s);
    assert_eq!((names(&a), a.windows.list().len()), (vec!["PnL"], 0));
    assert!(message(&a).contains("Bank"), "{}", message(&a));
    two_cycles(&mut s);
    assert!(kept(&s, DOCK_KEY, &text));
}

// What was in front stays in front.
#[test]
fn the_panel_in_front_stays_in_front() {
    let mut s = Store::default();
    let pane = |kind: &str, id| format!(r#"{{"kind":"{kind}","id":{id}}}"#);
    let panes = [pane("Telex", 1), pane("Risk", 2), pane("Pnl", 3)].join(",");
    s.0.insert(
        DOCK_KEY.into(),
        format!(r#"{{"dock":{{"Tabs":{{"panes":[{panes}],"active":1}}}},"windows":[]}}"#),
    );
    let Some(Area::Tabs { panes, active }) = restored(&s).layout().dock else {
        panic!("tabs");
    };
    assert_eq!(panes[active].kind, PaneKind::Risk);
}

#[test]
fn an_unknown_panel_is_dropped_alone_from_a_workspace() {
    let mut a = app();
    a.arrange(two());
    a.save_workspace_as("Morning").unwrap();
    a.switch_workspace("Broker");
    let mut s = Store::default();
    a.store(&mut s);
    let text = replace(&mut s, WORKSPACES_KEY, "\"Pnl\"", "\"Telex\"");
    let mut a = restored(&s);
    let said = message(&a);
    assert!(
        said.contains("`Morning`") && said.contains("Telex"),
        "{said}"
    );
    a.switch_workspace("Morning");
    assert_eq!(names(&a), ["RISK"]);
    two_cycles(&mut s);
    assert!(kept(&s, WORKSPACES_KEY, &text));
}

// ---------- an unreadable workspace ----------

#[test]
fn a_workspace_of_another_version_comes_back_with_it() {
    let mut s = user_store();
    let before = s.0[WORKSPACES_KEY].clone();
    // All that it shows is unknown here.
    s.0.insert(
        WORKSPACES_KEY.into(),
        before.replace("\"kind\":\"Risk\"", "\"kind\":\"Telex\""),
    );
    assert!(s.0[WORKSPACES_KEY].contains("Telex"));
    let a = two_cycles(&mut s);
    assert!(message(&a).contains("`Morning`"), "{}", message(&a));
    // It does not pile up aside: it is where it was.
    assert!(s.0.keys().all(|k| !k.contains("unreadable")));
    // The screen it was on is still the player's, under its name.
    assert_eq!(names(&a), ["RISK"]);
    assert_eq!(a.workspaces.current(), "Morning");
    assert!(s.0[WORKSPACES_KEY].contains("Telex"));
    // Back with the version that knows the panel: both are there.
    replace(&mut s, WORKSPACES_KEY, "Telex", "Spreads");
    let mut a = restored(&s);
    let all = a.workspaces.names();
    let mine: Vec<&String> = all.iter().skip(4).collect();
    assert_eq!(mine.len(), 2, "{all:?}");
    let mut shown = Vec::new();
    for name in mine {
        a.switch_workspace(name);
        shown.push(names(&a));
    }
    shown.sort_unstable();
    assert_eq!(shown, [["RISK"], ["SPREADS / FWD"]]);
}

// One whose entry has another shape costs only itself.
#[test]
fn an_entry_of_another_shape_costs_only_itself() {
    let mut s = user_store();
    replace(
        &mut s,
        WORKSPACES_KEY,
        "\"list\":[",
        "\"list\":[{\"name\":7,\"x\":\"Odd\"},",
    );
    let a = two_cycles(&mut s);
    assert!(a.workspaces.names().contains(&"Morning".to_string()));
    assert!(s.0[WORKSPACES_KEY].contains("Odd"));
}

// A built-in one that only a later version has, as the player left it.
#[test]
fn a_built_in_workspace_of_a_later_version_is_kept() {
    let mut s = user_store();
    let live = serde_json::to_string(&two()).unwrap();
    let entry = format!(r#""list":[{{"name":"Tutorial","saved":null,"live":{live}}},"#);
    replace(&mut s, WORKSPACES_KEY, "\"list\":[", &entry);
    two_cycles(&mut s);
    assert!(s.0[WORKSPACES_KEY].contains("Tutorial"));
}

// How a readable one was left cannot be read: the rest of it can.
#[test]
fn an_unreadable_live_layout_costs_only_itself() {
    let mut a = app();
    a.arrange(risk());
    a.save_workspace_as("Morning").unwrap();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Pnl,
        1,
    )])));
    a.switch_workspace("Broker");
    let mut s = Store::default();
    a.store(&mut s);
    let text = replace(
        &mut s,
        WORKSPACES_KEY,
        "\"kind\":\"Pnl\"}]}},\"windows\":[]",
        "\"kind\":\"Pnl\"}]}},\"windows\":7",
    );
    let mut a = two_cycles(&mut s);
    a.switch_workspace("Morning");
    assert_eq!(names(&a), ["RISK"]);
    assert!(kept(&s, WORKSPACES_KEY, &text));
}

// ---------- names ----------

// A later version has a built-in workspace of that name.
#[test]
fn a_workspace_whose_name_is_taken_gets_another() {
    let mut s = user_store();
    replace(&mut s, WORKSPACES_KEY, "Morning", "Broker");
    let a = restored(&s);
    assert!(message(&a).contains("Broker (2)"), "{}", message(&a));
    assert_eq!(
        a.workspaces.names(),
        ["Market making", "Risk", "Broker", "Tutorial", "Broker (2)"]
    );
    // The player's own was current.
    assert_eq!(a.workspaces.current(), "Broker (2)");
    let mut a = two_cycles(&mut s);
    a.switch_workspace("Broker (2)");
    assert_eq!(names(&a), ["RISK"]);
    // As long as a name may be.
    let long = "x".repeat(40);
    let mut s = user_store();
    replace(&mut s, WORKSPACES_KEY, "Morning", &long);
    let mut twice: serde_json::Value = serde_json::from_str(&s.0[WORKSPACES_KEY]).unwrap();
    let list = twice["list"].as_array_mut().unwrap();
    list.push(list[4].clone());
    s.0.insert(WORKSPACES_KEY.into(), twice.to_string());
    let all = two_cycles(&mut s).workspaces.names();
    assert_eq!(all.len(), 6, "{all:?}");
    assert!(all[4] != all[5] && all[5].chars().count() <= 40, "{all:?}");
}

// ---------- the default layout ----------

#[test]
fn the_default_layout_is_the_default_one() {
    let default = DeskApp::new(open(11, JournalTo::Off), None).layout();
    // Unreadable, with a workspace of one panel current.
    let mut s = user_store();
    s.0.insert(DOCK_KEY.into(), "{".into());
    let a = restored(&s);
    assert_eq!(a.layout(), default);
    assert_eq!(a.workspaces.current(), "Market making");
    // Asked for, though the workspace itself is the trouble.
    let s = user_store();
    let mut saved = Saved::load(&s);
    saved.reset_layout();
    let mut a = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert_eq!(a.layout(), default);
    // The player's own is still there.
    a.switch_workspace("Morning");
    assert_eq!(names(&a), ["RISK"]);
    // Asked for when the default one was left changed.
    let mut a = app();
    a.arrange(risk());
    a.switch_workspace("Broker");
    let mut s = Store::default();
    a.store(&mut s);
    let mut saved = Saved::load(&s);
    saved.reset_layout();
    let a = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert_eq!(a.layout(), default);
}

// ---------- values out of range ----------

#[test]
fn panel_ids_out_of_range_are_given_anew() {
    let mut s = Store::default();
    let text = r#"{"dock":{"Tabs":{"panes":[{"kind":"Risk","id":4294967295},
        {"kind":"Pnl","id":4294967295}],"active":0}},"windows":[]}"#;
    s.0.insert(DOCK_KEY.into(), text.into());
    let mut a = restored(&s);
    assert_eq!(message(&a), "");
    a.open(PaneKind::Pnl);
    a.open(PaneKind::Hod);
    let mut ids: Vec<u32> = a.dock.iter_all_tabs().map(|(_, p)| p.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4);
}

#[test]
fn shortcuts_out_of_range_are_refused_with_a_message() {
    for text in [
        format!(
            r#"{{"bindings":[],"templates":[[{},"cxl all"],[3,"cxl all"]]}}"#,
            u32::MAX
        ),
        format!(
            r#"{{"bindings":[[{{"Workspace":{}}},"F9"],["Pause","F9"]],"templates":[]}}"#,
            usize::MAX
        ),
        r#"{"bindings":[[{"Workspace":6},"F9"]],"templates":[]}"#.into(),
    ] {
        let mut s = Store::default();
        s.0.insert(KEYS_KEY.into(), text.clone());
        let saved = Saved::load(&s);
        assert_eq!(saved.notices.len(), 1, "{text}: {:?}", saved.notices);
        let mut m = saved.keymap;
        for a in m.actions() {
            m.name(a);
        }
        // The number of a template is found again at the next start.
        let n = m.add_template("bid 10y ").unwrap();
        let (again, dropped) = infl_app::keymap::Keymap::from_saved(m.to_saved());
        assert_eq!((dropped, &again), (vec![], &m));
        assert_eq!(again.name(Action::Template(n)), "bid 10y ");
    }
}

// ---------- limits ----------

#[test]
fn a_panel_past_the_limit_is_refused_with_a_message() {
    let mut a = app();
    a.arrange(two());
    for _ in 0..120 {
        if a.open(PaneKind::Pnl).is_none() {
            break;
        }
        let n = a.dock.iter_all_tabs().count();
        assert!(n <= 100, "{n}");
        // Detached ones count.
        if n == 3 {
            let id = a.dock.iter_all_tabs().last().unwrap().1.id;
            a.detach(id);
        }
    }
    let count = |a: &DeskApp| a.dock.iter_all_tabs().count() + a.windows.list().len();
    assert_eq!(count(&a), 100);
    assert!(message(&a).contains("100 panels"), "{}", message(&a));
    a.bar.message = None;
    assert_eq!(a.duplicate(1), None);
    assert_eq!(count(&a), 100);
    assert!(message(&a).contains("100 panels"), "{}", message(&a));
    let mut s = Store::default();
    a.store(&mut s);
    let saved = Saved::load(&s);
    assert_eq!(saved.notices, [""; 0]);
    assert_eq!(saved.layout, Some(a.layout()));
    // One closed makes room for one.
    a.close(1);
    assert!(a.open(PaneKind::Hod).is_some());
    assert!(a.open(PaneKind::Hod).is_none());
}

/// Splits on top of each other, the innermost one with two tabs.
fn nested(n: usize) -> Layout {
    let mut area = Area::tabs(vec![
        Pane::new(PaneKind::Risk, 1),
        Pane::new(PaneKind::Hod, 2),
    ]);
    for k in 0..n {
        let one = Area::tabs(vec![Pane::new(PaneKind::Pnl, 3 + k as u32)]);
        area = Area::right(0.05, one, area);
    }
    Layout::docked(area).repaired().unwrap()
}

/// Drags the tab of the chat to the right of the panel that it is in.
fn split_by_hand(h: &mut Desk) {
    let button = |h: &mut Desk, pos: Pos2, pressed: bool| {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    };
    let from = h.get_by_label("HoD CHAT").rect().center();
    h.event(Event::PointerMoved(from));
    h.step();
    button(h, from, true);
    let rect = h
        .state()
        .dock
        .iter_leaves()
        .map(|(_, l)| l.viewport)
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .unwrap();
    // The icon of a split to the right: see `resolve_icon_based` of egui_dock.
    let to = rect.center() + egui::vec2(100.0, 10.0);
    for k in 1..=10 {
        let at = from + (to - from) * (k as f32 / 10.0);
        h.event(Event::PointerMoved(at));
        h.step();
    }
    button(h, to, false);
    h.run_steps(3);
}

fn depth(a: &Area) -> usize {
    match a {
        Area::Tabs { .. } => 0,
        Area::Split { first, second, .. } => 1 + depth(first).max(depth(second)),
    }
}

#[test]
fn a_split_too_deep_is_refused_with_a_message() {
    // Below the limit it splits: the drag below is a real one.
    let mut a = app();
    a.arrange(nested(13));
    let mut h = desk_of(a, [4000.0, 950.0]);
    h.run_steps(2);
    split_by_hand(&mut h);
    let dock = h.state().layout().dock.unwrap();
    assert_eq!(depth(&dock), 14, "{dock:?}");
    assert_eq!(message(h.state()), "");
    let mut a = app();
    a.arrange(nested(14));
    let mut h = desk_of(a, [4000.0, 950.0]);
    h.run_steps(2);
    split_by_hand(&mut h);
    let dock = h.state().layout().dock.unwrap();
    assert_eq!(depth(&dock), 14, "{dock:?}");
    assert!(
        message(h.state()).contains("splits"),
        "{}",
        message(h.state())
    );
    let mut s = Store::default();
    h.state().store(&mut s);
    assert_eq!(Saved::load(&s).notices, [""; 0]);
}
