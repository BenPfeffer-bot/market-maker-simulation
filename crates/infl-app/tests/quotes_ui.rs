//! The quote-driven market on the desk: an option of the session, journaled, and the composite and
//! each broker's curve beside the screen when it is on.

mod common;

use common::ui::{Desk, desk_of, shows};
use common::{assert_replays, open_prefs, play, tmp};
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::grid::GridView;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, SessionPrefs};
use infl_core::SimTime;

fn quoted(on: bool) -> SessionPrefs {
    SessionPrefs {
        quotes: on,
        ..SessionPrefs::default()
    }
}

/// The runs and the grid, side by side, of a session just after 08:00.
fn desk(on: bool) -> Desk {
    let mut s = open_prefs(11, JournalTo::Off, quoted(on));
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    let mut a = DeskApp::new(s, None);
    let panes = [
        Pane::new(PaneKind::Runs, 1),
        Pane::new(PaneKind::Grid(GridView::default()), 2),
    ];
    let [runs, grid] = [&panes[0], &panes[1]].map(|p| Area::tabs(vec![p.clone()]));
    a.arrange(Layout::docked(Area::right(0.4, runs, grid)));
    desk_of(a, [1800.0, 900.0])
}

#[test]
fn the_composite_and_the_brokers_curves_show_only_when_quotes_make_the_market() {
    let on = desk(true);
    let composite = on.state().session.sim().composite_bp().unwrap().to_vec();
    let ten = on
        .state()
        .session
        .sim()
        .pillars()
        .iter()
        .position(|t| t.n_years() == 10);
    let ten = composite[ten.unwrap()];
    assert!(shows(&on, &format!("10y COMPOSITE {ten:.3}")), "the runs");
    for b in ["BRK1", "BRK2", "BRK3"] {
        assert!(shows(&on, &format!("10y {b} ")), "the grid: {b}");
    }
    assert!(shows(&on, "5s10s COMPOSITE"), "a spread");
    let off = desk(false);
    assert!(!shows(&off, "COMPOSITE") && !shows(&off, "BRK1"));
}

#[test]
fn the_option_is_journaled_and_replays() {
    let path = tmp("quotes_option.jsonl");
    let mut s = open_prefs(5, JournalTo::At(path.clone()), quoted(true));
    play(&mut s, SimTime::from_hms(7, 30, 0), false);
    let _ = s.submit("lift 10y 25");
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x60").unwrap();
    common::play_out(&mut s, false);
    let j = infl_journal::read(&path).unwrap();
    assert!(j.header.quotes);
    assert_replays(&path, infl_sim::hash_events(&j.events));
    let d = infl_app::debrief::debrief_journal(&path, &common::scenarios(), &common::fixings());
    assert!(!d.unwrap().composite().is_empty());
}

/// Writes `target/infl-app-quotes.png`. Needs a GPU adapter.
#[test]
#[ignore]
fn render_the_composite() {
    let mut h = desk(true);
    h.run_steps(3);
    let out = common::root().join("target/infl-app-quotes.png");
    h.render().expect("wgpu render").save(&out).unwrap();
}
