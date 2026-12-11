//! Risk: the ladder by tenor, the buckets with their limits, the stop-loss.

mod common;

use common::ui::{Desk, app, desk_of, painted, shows, type_line};
use common::{open, play};
use egui_kittest::kittest::Queryable;
use infl_app::layout::{Area, Layout};
use infl_app::panels::risk::{Limit, Status, ladder, limits, stop_loss};
use infl_app::panels::{Pane, PaneKind, eur_k};
use infl_app::session::{JournalTo, Session};
use infl_core::{Instrument, SimTime, Tenor};
use infl_risk::BUCKETS;

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} vs {b}");
}

fn traded() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(10, 30, 0), true);
    s
}

#[test]
fn the_ladder_sums_to_the_totals() {
    let mut s = traded();
    for k in 0..12 {
        let sim = s.sim();
        let book = sim.player_book();
        let rows = ladder(sim);
        assert_eq!(rows.len(), sim.pillars().len());
        near(rows.iter().map(|r| r.dv01).sum(), book.total_dv01());
        near(rows.iter().map(|r| r.pnl).sum(), sim.player_pnl());
        // The buckets share the same DV01 out.
        near(
            rows.iter().map(|r| r.dv01).sum(),
            book.dv01_buckets().iter().sum(),
        );
        for r in &rows {
            let i = r.instr;
            assert_eq!(r.position, book.position(i));
            near(r.dv01, book.dv01(i));
        }
        assert!(k > 0 || rows.iter().any(|r| r.pnl.abs() > 1.0), "traded");
        for line in ["lift 5s10s 10", "hit 30y 5"] {
            let _ = s.submit(line);
        }
        let later = SimTime(sim_time(&s).0 + 5 * SimTime::MINUTE);
        play(&mut s, later, false);
    }
}

fn sim_time(s: &Session) -> SimTime {
    s.sim().time()
}

// A tenor bought and sold back has no position left, and a PnL.
#[test]
fn a_closed_position_keeps_its_pnl() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s.submit("lift 10y 25").unwrap();
    s.submit("hit 10y 25").unwrap();
    let rows = ladder(s.sim());
    let ten = Tenor::years(10).unwrap();
    let r = rows
        .iter()
        .find(|r| r.instr == Instrument::HicpZc(ten))
        .unwrap();
    assert_eq!(r.position, 0);
    near(r.dv01, 0.0);
    assert!(r.pnl < -100.0, "the bid/offer was paid: {}", r.pnl);
}

#[test]
fn limits_are_said_in_words() {
    let at = |used: f64| Limit::new("10y".into(), used, 100.0, 0.8).status();
    assert_eq!(at(79.9), Status::Ok);
    assert_eq!(at(-80.0), Status::Warn);
    assert_eq!(at(100.0), Status::Breach);
    assert_eq!(at(-250.0), Status::Breach);
    let l = Limit::new("10y".into(), -90.0, 100.0, 0.8);
    near(l.usage(), 0.9);
    near(l.left(), 10.0);
    near(Limit::new("10y".into(), 130.0, 100.0, 0.8).left(), -30.0);
    assert_eq!(
        [Status::Ok, Status::Warn, Status::Breach].map(Status::word),
        ["ok", "WARN", "BREACH"]
    );
    let s = traded();
    let rows = limits(s.sim());
    let names: Vec<String> = BUCKETS.iter().map(|b| format!("{b}y")).collect();
    assert_eq!(
        rows[..6].iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        names
    );
    assert_eq!((rows[6].name.as_str(), rows.len()), ("total", 7));
    near(rows[6].used, s.sim().player_book().total_dv01());
}

#[test]
fn the_distance_to_the_stop_loss() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    let cfg = s.sim().limits().cfg.clone();
    // Flat: all of it is left.
    near(stop_loss(s.sim(), 0.0).left(), cfg.stop_loss);
    near(
        stop_loss(s.sim(), -0.25 * cfg.stop_loss).left(),
        0.75 * cfg.stop_loss,
    );
    // A gain puts it further.
    near(
        stop_loss(s.sim(), 40_000.0).left(),
        cfg.stop_loss + 40_000.0,
    );
    near(stop_loss(s.sim(), 40_000.0).usage(), 0.0);
    assert_eq!(
        stop_loss(s.sim(), -2.0 * cfg.stop_loss).status(),
        Status::Breach
    );
}

fn risk() -> Desk {
    let mut a = app();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Risk,
        1,
    )])));
    desk_of(a, [1000.0, 900.0])
}

#[test]
fn the_panel_shows_them_with_signs_and_words() {
    let mut h = risk();
    assert!(shows(&h, "no position"));
    type_line(&mut h, "lift 10y 25");
    type_line(&mut h, "hit 5y 10");
    assert!(!shows(&h, "no position"));
    let sim = h.state().session.sim();
    let rows = ladder(sim);
    for (years, position) in [(10, "+25"), (5, "-10")] {
        let tenor = Tenor::years(years).unwrap();
        let r = rows
            .iter()
            .find(|r| r.instr == Instrument::HicpZc(tenor))
            .unwrap();
        let text = format!(
            "{years}y {position} DV01 {:+.1}k PnL {}",
            r.dv01 / 1e3,
            eur_k(r.pnl)
        );
        h.get_by_label(&text);
    }
    let total = sim.player_book().total_dv01();
    h.get_by_label(&format!(
        "total DV01 {:+.1}k PnL {}",
        total / 1e3,
        eur_k(sim.player_pnl())
    ));
    assert!(shows(&h, "ok"));
    assert!(shows(
        &h,
        &format!("exit PnL {}", eur_k(sim.player_exit_pnl()))
    ));
    let left = stop_loss(sim, sim.player_pnl()).left();
    assert!(shows(&h, &format!("{} to the stop-loss", eur_k(left))));
    assert!(!shows(&h, "STOPPED OUT"));
}

/// Trades until the stop-loss is hit: buys and sells a size that the bid/offer alone ruins.
fn stopped_out() -> Desk {
    let mut h = risk();
    for _ in 0..400 {
        if h.state().session.sim().limits().stopped_out() {
            break;
        }
        for line in ["lift 30y 100", "hit 30y 100"] {
            let _ = h.state_mut().session.submit(line);
        }
        let s = &mut h.state_mut().session;
        let t = sim_time(s);
        play(s, SimTime(t.0 + SimTime::MINUTE), false);
        s.submit("x1").unwrap();
    }
    h.run_steps(3);
    h
}

#[test]
fn a_stop_out_is_stated() {
    let h = stopped_out();
    assert!(h.state().session.sim().limits().stopped_out());
    assert!(shows(&h, "STOPPED OUT: reduce only"));
    let texts = painted(&h);
    assert!(texts.iter().any(|t| t.contains("BREACH")), "{texts:?}");
}
