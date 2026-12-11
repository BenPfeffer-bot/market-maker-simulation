//! The SAISONNALITÉ panel: the curve's seasonal factors, the index carry month by month with
//! January's fall, and each linker's breakeven raw and adjusted.

mod common;

use common::ui::{Desk, desk_of, painted, shows};
use common::{open, play, root};
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::saison::TITLE;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_core::SimTime;

fn morning() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(10, 25, 0), false);
    s
}

fn saison_desk(s: Session, size: [f32; 2]) -> Desk {
    let mut a = DeskApp::new(s, None);
    a.tips.show = infl_app::tutor::Show::Off;
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Seasonality,
        1,
    )])));
    let mut h = desk_of(a, size);
    h.run_steps(3);
    h
}

#[test]
fn it_shows_the_factors_the_carry_and_every_linker() {
    let mut s = morning();
    let linkers: Vec<String> = s
        .bond_sheet()
        .unwrap()
        .quotes
        .iter()
        .filter(|q| q.linker.is_some())
        .map(|q| q.code.clone())
        .collect();
    let h = saison_desk(s, [1600.0, 950.0]);
    assert!(shows(&h, TITLE));
    let all = painted(&h);
    for head in ["PORTAGE DE L'INDICE", "BREAKEVEN DES LINKERS"] {
        assert!(all.iter().any(|t| t.starts_with(head)), "{head}");
    }
    // Twelve factors, one per calendar month, and January 2027 among the carry months.
    for m in ["janv ", "févr ", "déc "] {
        assert!(all.iter().any(|t| t.starts_with(m)), "{m}");
    }
    assert!(all.iter().any(|t| t == "janv 2027"), "{all:?}");
    for code in linkers {
        assert!(all.contains(&code), "{code}");
    }
}

/// The monthly changes are log changes and the annualised one compounds the month twelve
/// times: the panel says so, so a reader can redo the figures.
#[test]
fn it_names_the_conventions_of_the_carry_table() {
    let h = saison_desk(morning(), [1600.0, 950.0]);
    let all = painted(&h);
    for head in ["variation log %", "dont saison log %", "tendance log %"] {
        assert!(all.iter().any(|t| t == head), "{head}: {all:?}");
    }
    let note = all.iter().find(|t| t.contains("100 × ln("));
    assert!(
        note.is_some_and(|t| t.contains("exp(12 × variation) − 1")),
        "{all:?}"
    );
}

/// The shipped day: on the curve's own factors, the index falls over January.
#[test]
fn the_index_carry_dips_in_january() {
    let s = morning();
    let sim = s.sim();
    let curve: Vec<_> = sim
        .pillars()
        .iter()
        .map(|t| (*t, sim.mark_bp(infl_core::Instrument::HicpZc(*t)) / 1e4))
        .collect();
    let carry = s.desk_book().carry.as_ref().unwrap();
    let months = carry.accruals(&curve, 12).unwrap();
    let january = months.iter().find(|m| m.month.month() == 1).unwrap();
    assert!(january.change < 0.0, "{january:?}");
    assert!(months.iter().all(|m| m.change >= january.change));
}

/// Writes `target/infl-app-saison-{1600x950,900x600}.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test saison_ui -- --ignored`.
#[test]
#[ignore]
fn render_saison() {
    for size in [[1600.0, 950.0], [900.0, 600.0]] {
        let mut h = saison_desk(morning(), size);
        h.state_mut().session.submit("pause").unwrap();
        h.run_steps(3);
        let name = format!("target/infl-app-saison-{}x{}.png", size[0], size[1]);
        let out = root().join(name);
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    }
}
