//! The BOOK panel: it adds up to the official numbers, prepares and never sends, and keeps notes.

mod common;

use common::ui::{Desk, app, click, desk_of, shows, type_line};
use common::{Store, open, play, root};
use egui::Key;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::blotter::{BlotterView, Tab as BlotterTab};
use infl_app::panels::book::{BookView, Note, Snapshot, Tab, session_name, targets};
use infl_app::panels::{Pane, PaneKind};
use infl_app::prefs::Theme;
use infl_app::session::{JournalTo, Session};
use infl_app::store::{NOTES_KEY, Saved};
use infl_book::{Channel, hedges, suggest};
use infl_core::{Instrument, SimTime};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * (1.0 + a.abs()), "{a} vs {b}");
}

/// 10:30 of a trading morning, with RFQs, packages and crossings.
fn morning() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(10, 30, 0), true);
    s.submit("x1").unwrap();
    for line in ["lift 10y 25", "hit 5y 10", "lift 5s10s 10", "hit 30y 5"] {
        let _ = s.submit(line);
    }
    s
}

fn only(session: Session, kinds: Vec<PaneKind>, size: [f32; 2]) -> Desk {
    let mut a = DeskApp::new(session, None);
    let panes = kinds.into_iter().zip(1..).map(|(k, n)| Pane::new(k, n));
    a.arrange(Layout::docked(Area::tabs(panes.collect())));
    desk_of(a, size)
}

fn at(tab: Tab) -> PaneKind {
    PaneKind::Book(BookView {
        tab,
        ..BookView::default()
    })
}

#[test]
fn the_book_adds_up_to_the_official_numbers() {
    let s = morning();
    let snap = Snapshot::of(&s);
    let sim = s.sim();
    let book = sim.player_book();
    assert!(snap.fills.len() > 8, "{}", snap.fills.len());
    let (mut pnl, mut by_origin) = (0.0, 0.0);
    for p in &snap.positions {
        let i = Instrument::HicpZc(p.line.as_str().parse().unwrap());
        assert_eq!(p.net_mm, book.position(i));
        let (realised, open) = snap.pnl(p);
        near(realised + open, snap.origins[&p.line].total());
        pnl += realised + open;
        by_origin += snap.origins[&p.line].total();
        let net: i64 = p.channels.values().map(|c| c.0).sum();
        let gross: i64 = p.channels.values().map(|c| c.1).sum();
        assert_eq!((net, gross), (p.net_mm, p.gross_mm()));
    }
    near(pnl, sim.player_pnl());
    near(by_origin, sim.player_pnl());
    let ladder = snap.ladder();
    near(ladder.iter().map(|l| l.1).sum(), book.total_dv01());
    for (a, b) in infl_book::ladder_buckets(&ladder)
        .into_iter()
        .zip(book.dv01_buckets())
    {
        near(a, b);
    }
    let open: f64 = hedges(&snap.fills, &snap.lines)
        .open()
        .map(|l| l.free)
        .sum();
    near(open, book.total_dv01());
    // Every way of trading was seen but the auction and the brokers.
    let seen = |c| snap.fills.iter().any(|f| f.channel == c);
    assert!(seen(Channel::Rfq) && seen(Channel::Idb) && seen(Channel::Package));
    assert!(
        snap.fills
            .iter()
            .all(|f| f.with.is_some() == (f.channel == Channel::Rfq))
    );
    // The carry is there for every line.
    assert_eq!(snap.carry.len(), snap.lines.len());
}

#[test]
fn every_suggestion_reduces_its_target() {
    let s = morning();
    let snap = Snapshot::of(&s);
    let lines: Vec<_> = snap.lines.iter().map(Box::as_ref).collect();
    let held = snap
        .positions
        .iter()
        .map(|p| (p.line.clone(), p.net_mm))
        .collect();
    let mut done = 0;
    for (name, t) in targets(&snap) {
        if let Some(x) = suggest(&t, &lines, &held) {
            // Whole EUR mm: at most half of one per trade is left, 1.2k of a 30y.
            assert!(x.after.abs() < x.before.abs().max(1_300.0), "{name}: {x:?}");
            done += 1;
        }
    }
    assert!(done >= 6, "{done}");
}

#[test]
fn a_suggestion_is_prepared_and_not_sent() {
    let mut h = only(morning(), vec![at(Tab::WhatIf)], [900.0, 1400.0]);
    let trades = |h: &Desk| h.state().session.sim().player_book().trades().len();
    let before = trades(&h);
    let button = h.get_all_by_label_contains("prepare ").next().unwrap();
    button.click();
    h.run_steps(3);
    let line = h.state().bar.input.clone();
    assert!(
        line.starts_with("hit ") || line.starts_with("lift "),
        "{line}"
    );
    assert_eq!(trades(&h), before);
}

#[test]
fn a_move_is_typed_in_the_panel() {
    let mut h = only(morning(), vec![at(Tab::WhatIf)], [900.0, 1400.0]);
    h.get_by_label("what if parallel").click();
    h.run_steps(2);
    common::ui::type_text(&mut h, "2x");
    h.run_steps(2);
    assert!(shows(&h, "parallel: `2x` is not a number"));
    assert!(h.state().bar.input.is_empty(), "{}", h.state().bar.input);
}

#[test]
fn a_trade_of_the_blotter_opens_its_line() {
    let blotter = PaneKind::Blotter(BlotterView {
        tab: BlotterTab::Trades,
        ..BlotterView::default()
    });
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s.submit("lift 5s10s 10").unwrap();
    s.submit("lift 7y 10").unwrap();
    let mut h = only(s, vec![blotter], [900.0, 700.0]);
    for (what, line) in [("10 5s10s", "10y"), ("10 7y", "7y")] {
        h.get_by_label_contains(what).click();
        h.run_steps(3);
        let of = |p: &Pane| match &p.kind {
            PaneKind::Book(v) => Some((v.tab, v.line.clone())),
            _ => None,
        };
        let open: Vec<_> = h
            .state()
            .dock
            .iter_all_tabs()
            .filter_map(|(_, p)| of(p))
            .collect();
        assert_eq!(open, [(Tab::History, Some(line.to_string()))]);
        // Back to the blotter.
        h.get_by_label("BLOTTER").click();
        h.run_steps(3);
    }
    h.state_mut().open_book("10y".into());
    h.run_steps(3);
    assert!(shows(&h, "10y HICPxT ZC: net +10mm"));
}

#[test]
fn notes_are_kept_with_the_settings_and_reach_no_journal() {
    let path = root().join("target/infl-app-book-notes.jsonl");
    let mut s = open(11, JournalTo::At(path));
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s.submit("lift 10y 10").unwrap();
    let mut h = only(s, vec![at(Tab::History)], [900.0, 900.0]);
    h.get_by_label("note").click();
    h.run_steps(2);
    common::ui::type_text(&mut h, "ahead of the print");
    common::ui::press(&mut h, Key::Enter);
    h.run_steps(2);
    assert!(shows(&h, "ahead of the print"));
    let notes = h.state().notes.clone();
    assert_eq!(notes.list.len(), 1);
    assert_eq!(notes.list[0].line, "10y");
    assert_eq!(notes.list[0].session, session_name(&h.state().session));
    assert_eq!(notes.list[0].session, "infl-app-book-notes");
    let mut store = Store::default();
    h.state().store(&mut store);
    let again = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&store));
    assert_eq!(again.notes, notes);
    // Typed in the note, nothing went to the sim.
    let (jpath, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(common::assert_replays(&jpath, hash), 1);
    click(&mut h, "remove note 0");
    assert!(h.state().notes.list.is_empty());
}

#[test]
fn unreadable_notes_cost_only_themselves() {
    use eframe::Storage;
    let mut store = Store::default();
    store.set_string(NOTES_KEY, "{oops".into());
    let a = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&store));
    assert!(a.notes.list.is_empty());
    assert!(
        a.bar
            .message
            .clone()
            .unwrap()
            .0
            .contains("notes unreadable")
    );
    a.store(&mut store);
    let aside = store.get_string(&format!("{NOTES_KEY}/unreadable"));
    assert_eq!(aside.as_deref(), Some("{oops"));
}

#[test]
fn a_price_opened_by_a_broker_and_hit_is_the_brokers() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    let broker = |s: &Session| {
        let snap = Snapshot::of(s);
        snap.fills.iter().any(|f| f.channel == Channel::Broker)
    };
    // Prices inside the screen, for less than a clip (opened at once, without a check), until
    // one is traded against.
    let mut until = SimTime::from_hms(8, 5, 0);
    while !broker(&s) && until < SimTime::from_hms(10, 30, 0) {
        for (tenor, side) in [
            ("5y", "bid"),
            ("10y", "offer"),
            ("7y", "bid"),
            ("2y", "offer"),
        ] {
            let i = Instrument::HicpZc(tenor.parse().unwrap());
            let book = s.sim().order_book(s.sim().pillar_of(i).unwrap());
            let best = |side| book.best(side).map(|(p, _)| p.0);
            let (Some(bid), Some(offer)) =
                (best(infl_core::Side::Buy), best(infl_core::Side::Sell))
            else {
                continue;
            };
            let px = infl_core::Bp8(if side == "bid" { offer - 1 } else { bid + 1 });
            let _ = s.submit(&format!("show {tenor} {px} {side} 2"));
        }
        play(&mut s, until, false);
        s.submit("x1").unwrap();
        until = SimTime(until.0 + 5 * SimTime::MINUTE);
    }
    assert!(broker(&s), "nobody traded against the price");
}

#[test]
fn every_tab_is_drawn_flat_and_in_position() {
    for (session, traded) in [(open(11, JournalTo::Off), false), (morning(), true)] {
        let mut h = only(session, vec![PaneKind::book()], [900.0, 900.0]);
        for tab in ["POSITIONS", "EXPOSURE", "WHAT IF", "HISTORY"] {
            h.get_by_label(tab).click();
            h.run_steps(3);
            assert_eq!(shows(&h, "no trade yet"), !traded, "{tab}");
        }
    }
    // Over, by the keyboard too: the desk still draws it.
    let mut h = desk_of(app(), [1600.0, 950.0]);
    type_line(&mut h, "lift 10y 10");
    h.state_mut().open(PaneKind::book());
    h.run_steps(3);
    assert!(shows(&h, "book line 10y"));
}

/// Writes `target/infl-app-book-<tab>-<theme>.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test book_panel -- --ignored`.
#[test]
#[ignore]
fn render_the_book() {
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        for tab in [Tab::Positions, Tab::Risk, Tab::WhatIf, Tab::History] {
            let view = BookView {
                tab,
                line: Some("10y".into()),
                parallel: "2".into(),
                surprise: "0.1".into(),
                typed: "5y +1, 10y -1".into(),
                ..BookView::default()
            };
            let mut h = only(morning(), vec![PaneKind::Book(view)], [1000.0, 1100.0]);
            let session = session_name(&h.state().session);
            h.state_mut().notes.add(Note {
                session,
                line: "10y".into(),
                t: SimTime::from_hms(9, 12, 0),
                text: "LDI buyer came back, stay short until the print".into(),
            });
            h.state_mut().prefs.theme = theme;
            h.run_steps(3);
            let out = root().join(format!("target/infl-app-book-{tab:?}-{name}.png"));
            h.render().expect("wgpu render").save(&out).unwrap();
        }
    }
}
