//! Named workspaces: three come with the desk, the player makes others.

mod common;

use common::ui::{Desk, app_to, click, desk, desk_of, shows, type_line};
use common::{Store, assert_replays, open, tmp};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout, Preset};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::{Saved, WORKSPACES_KEY};
use infl_app::workspace::Workspaces;

const TEN: usize = 5;

fn risk_only() -> Layout {
    Layout::docked(Area::tabs(vec![Pane::new(PaneKind::Risk, 1)]))
}

#[test]
fn four_come_with_the_desk_and_cannot_be_deleted_nor_renamed() {
    let mut w = Workspaces::new(TEN);
    assert_eq!(w.names(), ["Market making", "Risk", "Broker", "Tutorial"]);
    assert_eq!(w.current(), "Market making");
    for name in ["Market making", "Risk", "Broker", "Tutorial"] {
        w.switch(name, &risk_only()).unwrap();
        assert!(w.delete().unwrap_err().contains("built in"));
        assert!(w.rename("Mine").unwrap_err().contains("built in"));
        assert!(w.save(&risk_only()).unwrap_err().contains("built in"));
    }
    assert_eq!(w.names().len(), 4);
}

// Each on the screen and back, and through the text it is saved as.
#[test]
fn each_one_round_trips() {
    for preset in Preset::ALL {
        let layout = preset.layout(TEN);
        assert_eq!(layout.clone().repaired().unwrap(), layout);
        let (dock, windows) = layout.build();
        assert_eq!(Layout::of(&dock, &windows), layout, "{}", preset.name());
        let text = serde_json::to_string(&layout).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), layout);
        // And on the desk, where the tabs get their places.
        let mut a = DeskApp::new(open(11, JournalTo::Off), None);
        a.switch_workspace(preset.name());
        let mut h = desk_of(a, [1600.0, 950.0]);
        h.run_steps(2);
        let shown = h.state().layout();
        assert_eq!(names(&shown), names(&layout), "{}", preset.name());
        let text = serde_json::to_string(&shown).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), shown);
    }
}

fn names(l: &Layout) -> Vec<&'static str> {
    fn walk(a: &Area, out: &mut Vec<&'static str>) {
        match a {
            Area::Tabs { panes, .. } => out.extend(panes.iter().map(|p| p.kind.name())),
            Area::Split { first, second, .. } => {
                walk(first, out);
                walk(second, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(a) = &l.dock {
        walk(a, &mut out);
    }
    out
}

#[test]
fn saved_renamed_switched_reset_deleted() {
    let mut w = Workspaces::new(TEN);
    w.save_as(" Morning ", &risk_only()).unwrap();
    assert_eq!(w.current(), "Morning");
    assert_eq!(w.names().len(), 5);
    // Moved around, then left and come back to: as it was left.
    let moved = Preset::Broker.layout(TEN);
    let market = w.switch("Market making", &moved).unwrap();
    assert_eq!(market, Preset::MarketMaking.layout(TEN));
    assert_eq!(w.switch("Morning", &market).unwrap(), moved);
    // Reset: as it was saved.
    assert_eq!(w.reset(), risk_only());
    w.save(&moved).unwrap();
    assert_eq!(w.reset(), moved);
    w.rename("Evening").unwrap();
    assert_eq!(w.current(), "Evening");
    assert!(!w.names().contains(&"Morning".to_string()));
    // Deleted: back on the first one.
    let next = w.delete().unwrap();
    assert_eq!((w.current(), w.names().len()), ("Market making", 4));
    assert_eq!(next, Preset::MarketMaking.layout(TEN));
    assert!(w.switch("Evening", &next).is_err());
    // A built-in one resets to what it came with.
    w.switch("Risk", &next).unwrap();
    w.switch("Broker", &risk_only()).unwrap();
    assert_eq!(w.switch("Risk", &moved).unwrap(), risk_only());
    assert_eq!(w.reset(), Preset::Risk.layout(TEN));
}

#[test]
fn a_duplicate_or_empty_name_is_refused() {
    let mut w = Workspaces::new(TEN);
    for name in ["", "   ", "\t"] {
        assert!(w.save_as(name, &risk_only()).unwrap_err().contains("name"));
    }
    for name in ["Risk", " risk ", "MARKET MAKING"] {
        let e = w.save_as(name, &risk_only()).unwrap_err();
        assert!(e.contains("already"), "{e}");
    }
    w.save_as("A", &risk_only()).unwrap();
    w.save_as("B", &risk_only()).unwrap();
    assert!(w.rename("a").unwrap_err().contains("already"));
    assert!(w.rename(" ").unwrap_err().contains("name"));
    // Its own name, written otherwise, is fine.
    w.rename("b").unwrap();
    let long = "x".repeat(200);
    assert!(w.save_as(&long, &risk_only()).unwrap_err().contains("long"));
    assert_eq!(
        w.names(),
        ["Market making", "Risk", "Broker", "Tutorial", "A", "b"]
    );
}

#[test]
fn they_persist_with_the_current_one() {
    let mut h = desk();
    h.state_mut().save_workspace_as("Morning").unwrap();
    h.state_mut().open(PaneKind::Pnl);
    h.run_steps(2);
    h.state_mut().switch_workspace("Broker");
    h.run_steps(2);
    let mut store = Store::default();
    h.state_mut().store(&mut store);
    let saved = Saved::load(&store);
    assert_eq!(saved.notices, [""; 0]);
    let mut again = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert_eq!(again.workspaces.current(), "Broker");
    assert_eq!(again.layout(), h.state().layout());
    again.switch_workspace("Morning");
    let count = names(&again.layout())
        .iter()
        .filter(|n| **n == "PnL")
        .count();
    assert_eq!(count, 2);
}

#[test]
fn workspaces_that_cannot_be_read_leave_the_layout_and_the_others_alone() {
    let mut h = desk();
    h.state_mut().save_workspace_as("Morning").unwrap();
    h.state_mut().save_workspace_as("Evening").unwrap();
    let mut store = Store::default();
    h.state_mut().store(&mut store);
    // One that names a panel kind that no longer exists: it opens without that panel.
    let text = store.0[WORKSPACES_KEY].replacen("\"Runs\"", "\"Telex\"", 1);
    assert_ne!(text, store.0[WORKSPACES_KEY]);
    store.0.insert(WORKSPACES_KEY.into(), text);
    let saved = Saved::load(&store);
    let mut again = DeskApp::restored(open(11, JournalTo::Off), saved);
    let (text, error) = again.bar.message.clone().unwrap();
    assert!(error && text.contains("`Morning`"), "{text}");
    assert_eq!(again.workspaces.names()[4..], ["Morning", "Evening"]);
    let all = names(&again.layout());
    again.switch_workspace("Morning");
    let left = names(&again.layout());
    assert_eq!(left.len(), all.len() - 1);
    assert!(!left.contains(&"RUNS / CURVE"));
    // Nothing readable at all.
    store.0.insert(WORKSPACES_KEY.into(), "[".into());
    let saved = Saved::load(&store);
    assert!(saved.notices.iter().any(|n| n.contains("workspaces")));
    assert!(saved.layout.is_some());
    let again = DeskApp::restored(open(11, JournalTo::Off), saved);
    assert_eq!(
        again.workspaces.names(),
        ["Market making", "Risk", "Broker", "Tutorial"]
    );
}

#[test]
fn switching_from_the_menu_never_touches_the_session() {
    let path = tmp("workspaces.jsonl");
    let mut h = desk_of(app_to(JournalTo::At(path)), [1600.0, 950.0]);
    type_line(&mut h, "lift 10y 25");
    let state = |h: &Desk| {
        let s = h.state().session.sim();
        (
            s.time(),
            s.player_book().trades().len(),
            h.state().session.pacer().accel(),
        )
    };
    let before = state(&h);
    h.state_mut().bar.set("bid 10y ".into());
    for name in ["Risk", "Broker", "Market making"] {
        let current = h.state().workspaces.current().to_string();
        click(&mut h, &format!("Workspace: {current}"));
        click(&mut h, &format!("switch to {name}"));
        assert_eq!(h.state().workspaces.current(), name);
        assert!(shows(&h, &format!("Workspace: {name}")));
        // What was being typed stays.
        assert_eq!(h.state().bar.input, "bid 10y ");
    }
    assert_eq!(state(&h), before);
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(assert_replays(&jpath, hash), 1);
}

#[test]
fn they_are_managed_in_the_settings_window() {
    let mut h = desk();
    click(&mut h, "Settings");
    click(&mut h, "WORKSPACES");
    h.get_by_label("workspace name").click();
    h.run_steps(2);
    common::ui::type_text(&mut h, "Morning");
    h.step();
    assert_eq!(
        h.state().bar.input,
        "",
        "the name is not typed in the command bar"
    );
    click(&mut h, "save as");
    assert_eq!(h.state().workspaces.current(), "Morning");
    // The same again: refused, and said.
    h.get_by_label("workspace name").click();
    h.run_steps(2);
    common::ui::type_text(&mut h, "morning");
    h.step();
    click(&mut h, "save as");
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(error && text.contains("already"), "{text}");
    click(&mut h, "delete");
    assert_eq!(h.state().workspaces.current(), "Market making");
    // The keyboard is the bar's again once the window is closed.
    click(&mut h, "Settings");
    common::ui::type_text(&mut h, "x5");
    assert_eq!(h.state().bar.input, "x5");
}

/// The names of the panels of each group of tabs.
fn groups(area: &Area, out: &mut Vec<Vec<&'static str>>) {
    match area {
        Area::Tabs { panes, .. } => out.push(panes.iter().map(|p| p.kind.name()).collect()),
        Area::Split { first, second, .. } => {
            groups(first, out);
            groups(second, out);
        }
    }
}

#[test]
fn the_new_panels_are_beside_those_they_go_with() {
    for (preset, front, behind) in [
        (Preset::MarketMaking, "MACRO", "NEWS"),
        (Preset::MarketMaking, "SPREADS / FWD", "MATRIX"),
        (Preset::Risk, "RISK", "BOOK"),
        (Preset::Tutorial, "GUIDE", "MATHS"),
    ] {
        let mut all = Vec::new();
        groups(preset.layout(TEN).dock.as_ref().unwrap(), &mut all);
        // In its tabs, and not in front: what was shown is still shown.
        let beside = all.iter().any(|g| g[0] == front && g.contains(&behind));
        assert!(beside, "{preset:?}: {all:?}");
    }
}

/// A workspace saved before they came is the one the player left: nothing is added to it.
#[test]
fn a_workspace_saved_before_them_loads_as_it_was() {
    let text = r#"{"dock":{"Split":{"dir":"Right","fraction":0.6,
        "first":{"Tabs":{"panes":[{"kind":"Macro","id":1},{"kind":"Spreads","id":2}],"active":1}},
        "second":{"Tabs":{"panes":[{"kind":"Guide","id":3},{"kind":"Risk","id":4}],"active":0}}}},
        "windows":[]}"#;
    let layout: Layout = serde_json::from_str(text).unwrap();
    assert_eq!(layout.clone().repaired().unwrap(), layout);
    let (dock, windows) = layout.build();
    assert_eq!(Layout::of(&dock, &windows), layout);
    assert_eq!(names(&layout), ["MACRO", "SPREADS / FWD", "GUIDE", "RISK"]);
}
