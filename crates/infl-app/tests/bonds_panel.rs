//! The BONDS panel: the sheet at the public mids of the screen, read only, synthetic, with its
//! link to the lessons.

mod common;

use common::ui::{Desk, click, desk_of, painted, shows};
use common::{DAY, fixings, fr_fixings, open, play, root, scenarios};
use infl_app::app::DeskApp;
use infl_app::bonds::{DeskBonds, Drivers, EVERY_MS};
use infl_app::layout::{Area, Layout};
use infl_app::panels::bonds::SYNTHETIC;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_core::SimTime;
use infl_scenario::Scenario;

const SIZE: [f32; 2] = [1600.0, 950.0];

fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

/// After the flash and a morning of Brent.
fn noon() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, at(11, 30), false);
    s
}

/// Priced here, from the scenario, the marks of the session and what it has seen of the drivers.
#[test]
fn the_sheet_is_that_of_the_public_mids_and_the_drivers_out() {
    let mut s = noon();
    let scenario = Scenario::load(&scenarios().join(DAY)).unwrap();
    let mut mine = DeskBonds::load(&scenarios().join(DAY), &scenario, &fixings(), &fr_fixings())
        .unwrap()
        .unwrap();
    let opening = mine.open().unwrap();
    let view = s.view();
    let brent = view.brent.back().map(|(_, b)| *b);
    let drivers = Drivers::of(view.brent_open, brent, &view.calendar);
    assert!(!drivers.surprises.is_empty() && drivers.brent.is_some());
    let sim = s.sim();
    let want = mine
        .sheet(sim.time(), |i| sim.mark_bp(i), &drivers)
        .unwrap()
        .clone();
    let got = s.bond_sheet().unwrap().clone();
    assert_eq!(got, want);
    assert_eq!(got.quotes.len(), 15);
    assert_ne!(got, opening, "the market has moved since the open");
}

#[test]
fn it_is_priced_again_every_thirty_seconds_of_market() {
    let mut s = noon();
    let first = s.bond_sheet().unwrap().clone();
    s.submit("x1").unwrap();
    let t = s.sim().time();
    while s.sim().time().0 < t.0 + EVERY_MS - 1_000 {
        s.tick(0.25);
    }
    assert_eq!(s.bond_sheet().unwrap(), &first, "not yet");
    while s.sim().time().0 < t.0 + EVERY_MS {
        s.tick(0.25);
    }
    let marks: Vec<f64> = s
        .sim()
        .pillars()
        .iter()
        .map(|p| s.sim().mark_bp(infl_core::Instrument::HicpZc(*p)))
        .collect();
    let again = s.bond_sheet().unwrap().clone();
    assert!(again != first || marks.is_empty(), "priced again");
}

fn bonds_desk(s: Session) -> Desk {
    bonds_desk_at(s, SIZE)
}

fn bonds_desk_at(s: Session, size: [f32; 2]) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Bonds,
        1,
    )])));
    let mut h = desk_of(a, size);
    h.run_steps(3);
    h
}

#[test]
fn every_bond_is_on_it_and_it_says_its_levels_are_synthetic() {
    let mut s = noon();
    let codes: Vec<String> = s
        .bond_sheet()
        .unwrap()
        .quotes
        .iter()
        .map(|q| q.code.clone())
        .collect();
    let h = bonds_desk(s);
    assert!(shows(&h, SYNTHETIC));
    let all = painted(&h);
    for code in codes {
        assert!(all.contains(&code), "{code}");
    }
    for head in [
        "NOMINALS",
        "LINKERS",
        "BREAKEVEN FLIES",
        "FORWARD BREAKEVENS",
    ] {
        assert!(all.iter().any(|t| t.starts_with(head)), "{head}");
    }
}

#[test]
fn its_lessons_are_one_click_away() {
    let mut h = bonds_desk(noon());
    click(&mut h, "bond lessons in MATHS");
    let mut tabs = h.state().dock.iter_all_tabs();
    assert!(tabs.any(|(_, p)| p.kind.name() == "MATHS"));
}

/// Writes `target/infl-app-bonds.png` and `target/infl-app-bonds-900x600.png`. Needs a GPU
/// adapter. Run: `cargo test -p infl-app --test bonds_panel -- --ignored`.
#[test]
#[ignore]
fn render_bonds() {
    for (size, name) in [(SIZE, "bonds"), ([900.0, 600.0], "bonds-900x600")] {
        let mut h = bonds_desk_at(noon(), size);
        h.state_mut().session.submit("pause").unwrap();
        h.run_steps(3);
        let out = root().join(format!("target/infl-app-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
    }
}
