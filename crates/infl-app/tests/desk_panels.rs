//! Panels as instances: opened, closed, duplicated, each with its own state, and what a saved
//! layout that cannot be read does.

mod common;

use common::ui::{Desk, app, click, desk, desk_of, shows};
use common::{Store, open};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::{DOCK_KEY, OLD_DOCK_KEYS, Saved};

fn panes(h: &Desk) -> Vec<Pane> {
    let dock = &h.state().dock;
    dock.iter_all_tabs().map(|(_, p)| p.clone()).collect()
}

#[test]
fn two_idb_panels_keep_their_own_tenor() {
    let mut h = desk();
    let idb = panes(&h)
        .into_iter()
        .find(|p| matches!(p.kind, PaneKind::Idb { .. }))
        .unwrap();
    let copy = h.state_mut().duplicate(idb.id).unwrap();
    assert_ne!(copy, idb.id);
    h.run_steps(2);
    // The copy is in front: it is the one that moves.
    h.get_by_role(Role::ComboBox).click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "2y").click();
    h.run_steps(2);
    assert!(shows(&h, "IDB 2y") && shows(&h, "IDB 10y"));
    let pillar = |id: u32| {
        panes(&h).into_iter().find_map(|p| match p.kind {
            PaneKind::Idb { pillar } if p.id == id => Some(pillar),
            _ => None,
        })
    };
    assert_ne!(pillar(copy), pillar(idb.id));
}

#[test]
fn panels_of_one_kind_keep_their_own_tab() {
    let mut h = desk();
    let blotter = panes(&h)
        .into_iter()
        .find(|p| p.kind.name() == "BLOTTER")
        .unwrap();
    click(&mut h, "my trades (0)");
    assert!(shows(&h, "no trades"));
    let copy = h.state_mut().duplicate(blotter.id).unwrap();
    h.run_steps(2);
    // A copy starts where the original is, then goes its own way.
    assert!(shows(&h, "no trades"));
    h.get_by_label_contains("RFQs (").click();
    h.run_steps(3);
    assert!(!shows(&h, "no trades"));
    h.state_mut().close(copy);
    h.run_steps(2);
    assert!(shows(&h, "no trades"));
}

#[test]
fn every_kind_opens_from_the_menu() {
    let mut h = desk();
    for kind in PaneKind::all() {
        let name = kind.name();
        let before = panes(&h).iter().filter(|p| p.kind.name() == name).count();
        click(&mut h, "Panels");
        click(&mut h, &format!("open {name}"));
        let after = panes(&h);
        let count = after.iter().filter(|p| p.kind.name() == name).count();
        assert_eq!(count, before + 1, "{name}");
        let mut ids: Vec<u32> = after.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), after.len(), "ids are unique");
    }
}

#[test]
fn everything_closes_and_reopens() {
    let mut h = desk();
    for p in panes(&h) {
        h.state_mut().close(p.id);
        h.run_steps(2);
    }
    assert!(panes(&h).is_empty());
    assert!(shows(&h, "no panel is open"));
    click(&mut h, "Panels");
    click(&mut h, "open RISK");
    assert_eq!(panes(&h).len(), 1);
    assert!(shows(&h, "RISK") && !shows(&h, "no panel is open"));
    // And by its own close button, the last one included.
    let id = panes(&h)[0].id;
    h.state_mut().close(id);
    h.run_steps(2);
    assert!(panes(&h).is_empty());
}

#[test]
fn the_close_button_of_a_tab_closes_it() {
    let risk = Pane::new(PaneKind::Risk, 4);
    let mut h = desk_of(
        DeskApp::new(
            open(11, JournalTo::Off),
            Some(egui_dock::DockState::new(vec![risk])),
        ),
        [900.0, 600.0],
    );
    let close: Vec<_> = h
        .get_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    let label = close
        .iter()
        .find(|l| l.to_lowercase().contains("close"))
        .unwrap_or_else(|| panic!("{close:?}"))
        .clone();
    click(&mut h, &label);
    assert!(panes(&h).is_empty());
}

fn load(store: &Store) -> Saved {
    Saved::load(store)
}

#[test]
fn the_live_layout_round_trips_through_the_storage() {
    let mut h = desk();
    let id = panes(&h)[0].id;
    h.state_mut().duplicate(id);
    h.run_steps(3);
    let mut store = Store::default();
    h.state_mut().store(&mut store);
    let saved = load(&store);
    assert_eq!(saved.notices, [""; 0]);
    let again = DeskApp::restored(open(11, JournalTo::Off), saved);
    let layout = |a: &DeskApp| Layout::of(&a.dock, &a.windows);
    assert_eq!(layout(&again), layout(h.state()));
}

#[test]
fn a_layout_of_before_falls_back_to_the_default_and_says_so() {
    assert_eq!(DOCK_KEY, "infl-app/dock/v4");
    assert!(OLD_DOCK_KEYS.contains(&"infl-app/dock/v3"));
    let mut store = Store::default();
    store.0.insert(OLD_DOCK_KEYS[0].into(), "(whatever)".into());
    falls_back(load(&store), "older version");
}

#[test]
fn a_layout_that_cannot_be_read_falls_back_to_the_default_and_says_so() {
    let deep = |n: usize| {
        let mut a = Area::tabs(vec![Pane::new(PaneKind::Risk, 1)]);
        for _ in 0..n {
            a = Area::right(0.5, Area::tabs(vec![Pane::new(PaneKind::Pnl, 2)]), a);
        }
        serde_json::to_string(&Layout::docked(a)).unwrap()
    };
    for text in [
        "".to_string(),
        "{".into(),
        "null".into(),
        // A kind that no longer exists.
        r#"{"dock":{"Tabs":{"panes":[{"kind":"Telex","id":1}],"active":0}},"windows":[]}"#.into(),
        // A tree that would take all the memory: egui_dock stores whole levels.
        deep(20),
        deep(60),
    ] {
        let mut store = Store::default();
        store.0.insert(DOCK_KEY.into(), text);
        falls_back(load(&store), "layout");
    }
}

#[track_caller]
fn falls_back(saved: Saved, why: &str) {
    assert!(saved.layout.is_none());
    assert!(saved.notices.iter().any(|n| n.contains(why)), "{why}");
    let h = desk_of(
        DeskApp::restored(open(11, JournalTo::Off), saved),
        [1600.0, 950.0],
    );
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(
        error && text.contains(why) && text.contains("default"),
        "{text}"
    );
    let names = |h: &Desk| panes(h).iter().map(|p| p.kind.name()).collect::<Vec<_>>();
    assert_eq!(names(&h), names(&desk()));
}

// Odd but readable layouts are repaired, and drawn.
#[test]
fn a_layout_with_odd_values_is_repaired() {
    let one = |id| Pane::new(PaneKind::Risk, id);
    let layout = Layout::docked(Area::right(
        9.0,
        Area::Tabs {
            panes: vec![one(1), one(1)],
            active: 12,
        },
        Area::below(f32::NAN, Area::tabs(vec![]), Area::tabs(vec![one(1)])),
    ));
    let layout = layout.repaired().unwrap();
    let mut a = app();
    a.arrange(layout);
    let mut h = desk_of(a, [1280.0, 800.0]);
    h.run_steps(3);
    let mut ids: Vec<u32> = panes(&h).iter().map(|p| p.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    let odd = PaneKind::Idb { pillar: 9_999 };
    let mut a = app();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(odd, 1)])));
    desk_of(a, [1280.0, 800.0]).run_steps(2);
    // Nothing at all is a layout too.
    let mut a = app();
    a.arrange(Layout::default());
    desk_of(a, [1280.0, 800.0]).run_steps(2);
}
