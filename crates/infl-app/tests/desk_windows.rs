//! Panels in their own OS windows. Headless, egui embeds those windows in the main one
//! (`Context::embed_viewports`): what is tested here is who is where, and what is remembered.

mod common;

use common::ui::{Desk, app, click, desk, desk_of, shows, type_text};
use common::{Store, open};
use egui::{Pos2, Rect, Vec2, ViewportCommand, ViewportId};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::Saved;
use infl_app::windows::{Detached, MAX_SIZE, MIN_SIZE, Seen, Windows};

fn docked(h: &Desk, name: &str) -> Option<u32> {
    let mut tabs = h.state().dock.iter_all_tabs();
    tabs.find(|(_, p)| p.kind.name() == name).map(|(_, p)| p.id)
}

fn detached(h: &Desk, name: &str) -> Option<u32> {
    let list = h.state().windows.list().iter();
    list.map(|w| &w.pane)
        .find(|p| p.kind.name() == name)
        .map(|p| p.id)
}

fn detach(h: &mut Desk, name: &str) -> u32 {
    let id = docked(h, name).unwrap();
    h.state_mut().detach(id);
    h.run_steps(3);
    id
}

/// Plays a few frames: did one of them ask for the main window?
fn focuses_main(h: &mut Desk) -> bool {
    (0..4)
        .filter(|_| {
            h.step();
            let root = &h.output().viewport_output[&ViewportId::ROOT];
            root.commands.contains(&ViewportCommand::Focus)
        })
        .count()
        > 0
}

#[test]
fn a_panel_leaves_the_dock_and_comes_back() {
    let mut h = desk();
    let id = detach(&mut h, "SQUAWK");
    assert_eq!(
        (docked(&h, "SQUAWK"), detached(&h, "SQUAWK")),
        (None, Some(id))
    );
    assert!(shows(&h, "SQUAWK"), "it is drawn in its window");
    click(&mut h, "attach SQUAWK");
    assert_eq!(
        (docked(&h, "SQUAWK"), detached(&h, "SQUAWK")),
        (Some(id), None)
    );
    // A second time, and an id that is nowhere.
    h.state_mut().attach(id);
    h.state_mut().detach(9_999);
    h.run_steps(2);
    assert_eq!(
        (docked(&h, "SQUAWK"), detached(&h, "SQUAWK")),
        (Some(id), None)
    );
}

#[test]
fn closing_the_window_attaches_the_panel() {
    let mut w = Windows::new(vec![Detached::new(Pane::new(PaneKind::Risk, 3))]);
    let seen = Seen {
        close: true,
        ..Seen::default()
    };
    assert_eq!(w.seen(3, &seen).map(|p| p.id), Some(3));
    assert!(w.list().is_empty());
    assert_eq!(w.seen(3, &seen), None, "only once");
}

// The state that a panel holds goes with it.
#[test]
fn a_detached_panel_keeps_its_choices() {
    let mut h = desk();
    click(&mut h, "my trades (0)");
    detach(&mut h, "BLOTTER");
    assert!(shows(&h, "no trades"));
    click(&mut h, "attach BLOTTER");
    assert!(shows(&h, "no trades"));
}

#[test]
fn a_detached_panel_can_be_duplicated_and_the_last_docked_one_detached() {
    let mut a = app();
    let dock = egui_dock::DockState::new(vec![Pane::new(PaneKind::Pnl, 1)]);
    a.dock = dock;
    let mut h = desk_of(a, [1280.0, 800.0]);
    detach(&mut h, "PnL");
    assert!(shows(&h, "no panel is open"));
    let copy = h.state_mut().duplicate(1).unwrap();
    h.run_steps(2);
    assert_eq!(
        (docked(&h, "PnL"), detached(&h, "PnL")),
        (Some(copy), Some(1))
    );
    assert_ne!(copy, 1);
    h.state_mut().close(1);
    h.run_steps(2);
    assert_eq!(detached(&h, "PnL"), None);
}

#[test]
fn position_and_size_persist() {
    let mut a = app();
    a.arrange(infl_app::layout::Layout {
        dock: None,
        windows: vec![Detached::new(Pane::new(PaneKind::Risk, 3))],
    });
    let seen = Seen {
        outer: Some(Rect::from_min_size(
            Pos2::new(-1_200.0, 40.0),
            Vec2::new(640.0, 500.0),
        )),
        inner: Some(Rect::from_min_size(
            Pos2::new(-1_200.0, 68.0),
            Vec2::new(640.0, 472.0),
        )),
        on_screen: true,
        ..Seen::default()
    };
    a.windows.seen(3, &seen);
    let mut store = Store::default();
    a.store(&mut store);
    let again = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&store));
    let w = &again.windows.list()[0];
    assert_eq!((w.pos, w.size), (Some([-1_200.0, 40.0]), [640.0, 472.0]));
    assert_eq!(w.pane, Pane::new(PaneKind::Risk, 3));
}

// A minimised window says nothing of where it belongs.
#[test]
fn a_hidden_window_keeps_the_position_it_had() {
    let mut w = Windows::new(vec![Detached::new(Pane::new(PaneKind::Risk, 3))]);
    let at = |x: f32| Seen {
        outer: Some(Rect::from_min_size(Pos2::new(x, 0.0), Vec2::splat(300.0))),
        on_screen: true,
        ..Seen::default()
    };
    w.seen(3, &at(50.0));
    let hidden = Seen {
        minimized: true,
        ..at(-32_000.0)
    };
    w.seen(3, &hidden);
    assert_eq!(w.list()[0].pos, Some([50.0, 0.0]));
    // Nothing known this frame changes nothing.
    w.seen(3, &Seen::default());
    assert_eq!(w.list()[0].pos, Some([50.0, 0.0]));
}

// The screen it was on is gone: winit gives no monitor for it. It is brought beside the main
// window, once it has had time to be on one.
#[test]
fn a_window_on_a_screen_that_is_gone_is_brought_back() {
    let mut w = Windows::new(vec![Detached {
        pos: Some([9_000.0, 40.0]),
        ..Detached::new(Pane::new(PaneKind::Risk, 3))
    }]);
    let lost = Seen {
        outer: Some(Rect::from_min_size(
            Pos2::new(9_000.0, 40.0),
            Vec2::splat(300.0),
        )),
        on_screen: false,
        ..Seen::default()
    };
    let main = Some(Pos2::new(100.0, 80.0));
    let mut moved = None;
    for _ in 0..120 {
        w.seen(3, &lost);
        if let Some(to) = w.rescue(3, main) {
            moved = Some(to);
            break;
        }
    }
    let to = moved.expect("brought back");
    assert!(to.x > 100.0 && to.x < 400.0 && to.y > 80.0 && to.y < 400.0);
    assert_eq!(w.rescue(3, main), None, "once");
    // Not while it is on a screen, nor minimised.
    let mut w = Windows::new(vec![Detached::new(Pane::new(PaneKind::Risk, 3))]);
    for k in 0..300 {
        let fine = Seen {
            on_screen: k % 2 == 0,
            minimized: k % 2 == 1,
            ..lost.clone()
        };
        w.seen(3, &fine);
        assert_eq!(w.rescue(3, main), None);
    }
}

#[test]
fn a_saved_window_out_of_range_is_repaired() {
    let odd = |pos, size| {
        Detached {
            pane: Pane::new(PaneKind::Risk, 1),
            pos,
            size,
        }
        .repaired()
    };
    let w = odd(Some([f32::INFINITY, 0.0]), [0.0, f32::NAN]);
    assert_eq!((w.pos, w.size), (None, MIN_SIZE));
    let w = odd(Some([1e30, 0.0]), [1e9, 300.0]);
    assert_eq!((w.pos, w.size), (None, [MAX_SIZE[0], 300.0]));
    // A screen on the left of the main one is at negative positions.
    assert_eq!(
        odd(Some([-1_900.0, -40.0]), [300.0, 300.0]).pos,
        Some([-1_900.0, -40.0])
    );
}

// The command bar stays in the main window: what a detached panel prepares calls it.
#[test]
fn a_detached_panel_fills_the_command_bar_and_focuses_the_main_window() {
    let mut h = desk();
    detach(&mut h, "SPREADS / FWD");
    assert!(!focuses_main(&mut h));
    h.get_by_label_contains("5s10s offer ").click();
    assert!(focuses_main(&mut h));
    assert!(h.state().bar.input.starts_with("lift 5s10s "));
    assert!(!focuses_main(&mut h), "once");
    // And the line is still typed in the main window.
    h.key_press(egui::Key::Escape);
    h.step();
    type_text(&mut h, "x5");
    assert_eq!(h.state().bar.input, "x5");
    // A docked panel needs nothing of the kind.
    click(&mut h, "attach SPREADS / FWD");
    h.get_by_label_contains("5s10s offer ").click();
    assert!(!focuses_main(&mut h));
    assert!(h.state().bar.input.starts_with("lift 5s10s "));
}

#[test]
fn all_windows_come_back_at_once() {
    let mut h = desk();
    detach(&mut h, "RISK");
    detach(&mut h, "SQUAWK");
    // Embedded, the windows lie over the menu bar: its entry is only looked for below.
    h.state_mut().attach_all();
    h.run_steps(2);
    assert!(h.state().windows.list().is_empty());
    assert!(docked(&h, "RISK").is_some() && docked(&h, "SQUAWK").is_some());
    click(&mut h, "Panels");
    assert!(shows(&h, "attach all windows"));
}

// The debrief takes the main window: the panels in theirs stay, and are not lost.
#[test]
fn detached_windows_survive_the_debrief_screen() {
    let mut h = desk();
    detach(&mut h, "RISK");
    h.state_mut().screen = infl_app::app::Screen::Debrief;
    h.run_steps(2);
    h.state_mut().screen = infl_app::app::Screen::Desk;
    h.run_steps(2);
    assert!(detached(&h, "RISK").is_some());
}

// Without a right click too: the panel last used is in the menu.
#[test]
fn the_menu_detaches_and_duplicates_the_panel_last_used() {
    let mut h = desk();
    click(&mut h, "Panels");
    assert!(!shows(&h, "Detach "), "none was used");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    click(&mut h, "SQUAWK");
    click(&mut h, "Panels");
    click(&mut h, "Duplicate SQUAWK");
    let squawks = |h: &Desk| {
        let tabs = h.state().dock.iter_all_tabs();
        tabs.filter(|(_, p)| p.kind.name() == "SQUAWK").count()
    };
    assert_eq!(squawks(&h), 2);
    click(&mut h, "Panels");
    click(&mut h, "Detach SQUAWK");
    assert_eq!(squawks(&h), 1);
    assert!(detached(&h, "SQUAWK").is_some());
}

// macOS does not leave a window where there is no screen: it pushes it to the edge of one, a
// few points visible (seen: asked at x 9000, put at 1472 of 1512).
#[test]
fn a_window_pushed_to_the_edge_of_another_screen_is_brought_back() {
    let main = Some(Pos2::new(100.0, 80.0));
    let opened_then = |asked: [f32; 2], got: [f32; 2]| {
        let mut w = Windows::new(vec![Detached {
            pos: Some(asked),
            ..Detached::new(Pane::new(PaneKind::Risk, 3))
        }]);
        w.open(3);
        let put = Seen {
            outer: Some(Rect::from_min_size(got.into(), Vec2::splat(300.0))),
            on_screen: true,
            ..Seen::default()
        };
        let mut moved = None;
        for _ in 0..120 {
            w.seen(3, &put);
            moved = moved.or(w.rescue(3, main));
        }
        moved
    };
    assert!(opened_then([9_000.0, 300.0], [1_472.0, 300.0]).is_some());
    // Where it was asked to be, or nudged below a menu bar.
    assert!(opened_then([200.0, 150.0], [200.0, 150.0]).is_none());
    assert!(opened_then([200.0, 10.0], [200.0, 33.0]).is_none());
    // The player moves it later: theirs.
    let mut w = Windows::new(vec![Detached {
        pos: Some([200.0, 150.0]),
        ..Detached::new(Pane::new(PaneKind::Risk, 3))
    }]);
    w.open(3);
    for k in 0..120u8 {
        let x = 200.0 + 10.0 * f32::from(k);
        let seen = Seen {
            outer: Some(Rect::from_min_size(Pos2::new(x, 150.0), Vec2::splat(300.0))),
            on_screen: true,
            ..Seen::default()
        };
        w.seen(3, &seen);
        assert_eq!(w.rescue(3, main), None);
    }
}
