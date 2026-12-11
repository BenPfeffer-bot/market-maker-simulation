//! FR ZC, FR–EA, linkers and breakevens on the app desk: with both options off, the journals are
//! byte for byte those of the desk before them; with both on, the lines trade from the command
//! bar and the journal replays.

mod common;

use common::{DAY, fixings, fr_fixings, play, scenarios, tmp};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::session::{JournalTo, Session, SessionPrefs, Setup};
use infl_core::{Instrument, SimTime, Tenor};
use infl_voice::{Lang, Persona};

type Desk = Harness<'static, DeskApp>;

/// Both options on, as the tutorial sets them.
fn both() -> Setup {
    Setup {
        prefs: SessionPrefs {
            frcpi: true,
            bonds: true,
            ..SessionPrefs::default()
        },
        ..Setup::default()
    }
}

/// Seed 11 with FR lines and bonds, played to `until` and paused between two steps.
fn desk(journal: JournalTo, until: SimTime) -> Desk {
    let mut s = open_game(11, journal, both());
    play(&mut s, until, false);
    s.submit("x1").unwrap();
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(0.001)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, None));
    DeskApp::setup_style(&h.ctx);
    h.step();
    h.step();
    h
}

fn fr(years: u32) -> Instrument {
    Instrument::FrZc(Tenor::years(years).unwrap())
}

fn open_game(seed: u64, journal: JournalTo, mut setup: Setup) -> Session {
    let persona = Persona::plain(Lang::Fr);
    setup.fr_fixings = fr_fixings();
    Session::open_game(
        &scenarios(),
        DAY,
        &fixings(),
        Some(seed),
        journal,
        persona,
        setup,
    )
    .unwrap()
}

/// FNV-1a of the bytes of the journal a session set up as `setup` writes, trading until 10:30.
fn journal_bytes_hash(name: &str, seed: u64, setup: Setup) -> u64 {
    let path = tmp(name);
    let mut s = open_game(seed, JournalTo::At(path.clone()), setup);
    play(&mut s, SimTime::from_hms(10, 30, 0), true);
    s.finish().expect("journal written");
    drop(s);
    infl_core::rng::fnv1a64(&std::fs::read(&path).unwrap())
}

/// Pinned on `main` 6c592c7 and checked again on a93b92f, before the desk had FR lines and bonds:
/// the same seeds and commands must keep writing these very bytes with both options off. The
/// plain one, with platforms, pinned again on 2026-12-09 when every platform came to list every
/// line, then when two of them became linker platforms and two nominals ones, not held without
/// the bonds and the nominal book, then when the 09:30 one became the fixings platform and the
/// 16:30 one the rolls platform, not held without them.
#[test]
fn with_frcpi_and_bonds_off_the_journals_are_the_pinned_ones() {
    let plain = journal_bytes_hash("pin_plain.jsonl", 7, Setup::default());
    let banked = journal_bytes_hash(
        "pin_banked.jsonl",
        11,
        Setup {
            prefs: SessionPrefs {
                platforms: false,
                flies: true,
                ..SessionPrefs::default()
            },
            bank: Some("BNP".into()),
            ..Setup::default()
        },
    );
    assert_eq!(
        [plain, banked],
        [18_329_487_771_835_763_975, 12_528_719_255_971_495_212],
        "journals differ from main 6c592c7"
    );
}

#[test]
fn the_runs_show_the_fr_lines_and_a_click_on_a_price_trades_it() {
    let mut h = desk(JournalTo::Off, SimTime::from_hms(9, 0, 0));
    let book = h.state().session.sim().fr_book(fr(10)).unwrap();
    let (_, mm) = book.best(infl_core::Side::Sell).expect("an FR 10y offer");
    h.get_by_label_contains("fr10y lift ").click();
    h.step();
    h.step();
    assert_eq!(h.state().bar.input, format!("lift fr10y {mm}"));
    h.key_press(Key::Enter);
    h.step();
    h.step();
    let pos = h.state().session.sim().player_book().position(fr(10));
    assert_eq!(pos, mm);
    // The FR–EA spread is in the runs too.
    h.get_by_label_contains("frea10y hit ");
}

#[test]
fn the_idb_panel_lists_the_fr_lines_after_the_pillars() {
    let s = open_game(11, JournalTo::Off, both());
    let n = s.sim().pillars().len();
    let fr_lines = s.sim().fr_lines();
    assert!(!fr_lines.is_empty());
    for (k, instr) in fr_lines.iter().enumerate() {
        let line = infl_app::panels::idb_line(&s, n + k);
        assert_eq!(line, Some((*instr).into()));
    }
}

/// The four lines typed in the command bar, with the blotter, the risk, the PnL and the BONDS
/// screens on the desk; the journal of the session replays and debriefs.
#[test]
fn fr_lines_linkers_and_breakevens_trade_from_the_command_bar_and_replay() {
    use common::ui::{painted, type_line};

    let path = tmp("frcpi_bonds_ui.jsonl");
    let mut h = desk(JournalTo::At(path.clone()), SimTime::from_hms(9, 0, 0));
    four_panels(&mut h);
    for line in [
        "lift fr10y 10",
        "lift frea10y 10",
        "lift dbri33 10",
        "lift oatei29be 10",
    ] {
        type_line(&mut h, line);
        assert_eq!(h.state().bar.message, Some((format!("{line}: ok"), false)));
    }
    h.run_steps(3);

    let s = &h.state().session;
    let sim = s.sim();
    let book = sim.player_book();
    let ten = Tenor::years(10).unwrap();
    assert_eq!(
        book.position(fr(10)),
        20,
        "fr10y, then the FR leg of frea10y"
    );
    assert_eq!(book.position(Instrument::HicpZc(ten)), -10, "the EA leg");
    let face = |code: &str| {
        let r = sim.player_bond_risk();
        r.positions
            .iter()
            .find(|p| p.code == code)
            .map_or(0, |p| p.face_mm)
    };
    assert_eq!(face("DBRI33"), 10);
    assert_eq!(face("OATEI29"), 10, "the breakeven's linker");
    assert!(face("OAT29") < 0, "short its comparator");

    // The blotter, a row each.
    let rows = infl_app::panels::blotter::trade_rows(s);
    let names: Vec<&str> = rows.iter().map(|r| r.instrument.as_str()).collect();
    assert_eq!(names, ["fr10y", "frea10y", "DBRI33", "OATEI29BE"]);
    let texts = painted(&h);
    for you in [
        "BUY 10 fr10y",
        "BUY 10 frea10y",
        "BUY 10 DBRI33",
        "BUY 10 OATEI29BE",
    ] {
        assert!(texts.iter().any(|t| t == you), "blotter {you}");
    }
    // The risk: the FR index beside the HICP, the bonds held; the PnL counts the bonds.
    let shows = |label: &str| common::ui::shows(&h, label);
    assert!(shows("FRCPIxT DV01 total"), "FR index row");
    assert!(shows("DBRI33 +10mm DV01"), "DBRI33 in the risk");
    assert!(shows("OATEI29 +10mm DV01"), "OATEI29 in the risk");
    assert!(texts.iter().any(|t| t.starts_with("bond trades 2")), "PnL");
    let total = sim.player_pnl() + sim.player_bond_pnl();
    assert!((h.state().session.pnl() - total).abs() < 1e-6);

    let mut s = h.into_state().session;
    play(&mut s, SimTime::from_hms(9, 30, 0), false);
    let (jpath, hash) = s.finish().expect("journal written");
    drop(s);
    let j = infl_journal::read(&jpath).unwrap();
    assert!(j.header.frcpi && j.header.bonds);
    assert_eq!(common::assert_replays(&jpath, hash), 4);
    let d =
        infl_app::debrief::DebriefView::of_journal(&jpath, &scenarios(), &fixings(), &fr_fixings());
    assert!(d.is_ok(), "{:?}", d.err());
}

/// The desk with BONDS, the blotter's trades, RISK and PNL side by side.
fn four_panels(h: &mut Desk) {
    use infl_app::layout::{Area, Layout};
    use infl_app::panels::blotter::{BlotterView, Tab};
    use infl_app::panels::{Pane, PaneKind};
    let blotter = PaneKind::Blotter(BlotterView {
        tab: Tab::Trades,
        ..BlotterView::default()
    });
    let pane = |k, id| Area::tabs(vec![Pane::new(k, id)]);
    let left = Area::below(0.5, pane(PaneKind::Bonds, 1), pane(blotter, 2));
    let right = Area::below(0.5, pane(PaneKind::Risk, 3), pane(PaneKind::Pnl, 4));
    h.state_mut().tips.show = infl_app::tutor::Show::Off;
    h.state_mut()
        .arrange(Layout::docked(Area::right(0.5, left, right)));
    h.run_steps(3);
}

#[test]
fn a_click_on_a_bond_screen_prepares_the_trade() {
    let mut h = desk(JournalTo::Off, SimTime::from_hms(9, 0, 0));
    four_panels(&mut h);
    let screen = h.state().session.sim().bond_screen("DBRI33").unwrap();
    let (_, mm) = screen.linker_offer.expect("an offer of the linker");
    h.get_by_label_contains("DBRI33 lift ").click();
    h.run_steps(3);
    assert_eq!(h.state().bar.input, format!("lift DBRI33 {mm}"));
    let (_, mm) = screen.be_bid.expect("a bid of the breakeven");
    h.get_by_label_contains("DBRI33BE hit ").click();
    h.run_steps(3);
    assert_eq!(h.state().bar.input, format!("hit DBRI33BE {mm}"));
}

/// Writes `target/infl-app-frcpi-bonds.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test frcpi_bonds_ui -- --ignored`.
#[test]
#[ignore]
fn render_frcpi_bonds() {
    use common::ui::type_line;
    let mut h = desk(JournalTo::Off, SimTime::from_hms(9, 0, 0));
    four_panels(&mut h);
    for line in [
        "lift fr10y 10",
        "lift frea10y 10",
        "lift dbri33 10",
        "lift oatei29be 10",
    ] {
        type_line(&mut h, line);
    }
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(3);
    let out = common::root().join("target/infl-app-frcpi-bonds.png");
    h.render().expect("wgpu render").save(&out).unwrap();
}

/// The runs with the FR section. Writes `target/infl-app-frcpi-runs.png`. Needs a GPU adapter.
#[test]
#[ignore]
fn render_frcpi_runs() {
    use infl_app::layout::{Area, Layout};
    use infl_app::panels::{Pane, PaneKind};
    let mut h = desk(JournalTo::Off, SimTime::from_hms(9, 0, 0));
    h.state_mut().tips.show = infl_app::tutor::Show::Off;
    let runs = Area::tabs(vec![Pane::new(PaneKind::Runs, 1)]);
    let idb = Area::tabs(vec![Pane::new(PaneKind::Idb { pillar: 12 }, 2)]);
    h.state_mut()
        .arrange(Layout::docked(Area::right(0.6, runs, idb)));
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(3);
    let out = common::root().join("target/infl-app-frcpi-runs.png");
    h.render().expect("wgpu render").save(&out).unwrap();
}

#[test]
fn the_command_bar_completes_the_fr_lines_and_the_bonds() {
    use infl_app::autofill::complete;
    let mut s = open_game(11, JournalTo::Off, both());
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    let ctx = s.autofill();
    let words =
        |line: &str| -> Vec<String> { complete(line, &ctx).into_iter().map(|c| c.label).collect() };
    assert!(words("lift fr1").iter().any(|w| w == "fr10y"));
    assert!(words("lift frea1").iter().any(|w| w == "frea10y"));
    assert_eq!(
        words("lift DBRI3"),
        ["DBRI30", "DBRI30BE", "DBRI33", "DBRI33BE"]
    );
    assert!(words("hit oatei29").iter().any(|w| w == "OATEI29BE"));
    let screen = s.sim().bond_screen("DBRI33").unwrap();
    let bid = screen.linker_bid.unwrap().0.to_string();
    assert_eq!(
        words("bid DBRI33 "),
        std::slice::from_ref(&bid),
        "the screen's bid"
    );
    // What the bar proposes, the session takes.
    s.submit(&format!("bid DBRI33 {bid} 10")).unwrap();
    s.submit("lift fr10y 10").unwrap();

    let mut off = open_game(11, JournalTo::Off, Setup::default());
    play(&mut off, SimTime::from_hms(9, 0, 0), false);
    let names: Vec<String> = off.autofill().lines.into_iter().map(|l| l.name).collect();
    assert!(
        !names
            .iter()
            .any(|n| n.starts_with("fr") || n.starts_with("DBRI"))
    );
}

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} vs {b}");
}

/// Seed 11 with both options, paused at 09:00, after `lines`.
fn traded(lines: &[&str]) -> Session {
    let mut s = open_game(11, JournalTo::Off, both());
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    for line in lines {
        s.submit(line).unwrap();
    }
    s.submit("pause").unwrap();
    s
}

/// BOOK and RISK hold the same swaps: the FR ZC and both legs of an FR–EA package are lines of
/// the book, at their own marks and DV01.
#[test]
fn the_book_counts_the_fr_lines_as_risk_does() {
    use infl_app::panels::book::Snapshot;
    let s = traded(&["lift fr10y 10", "lift frea10y 10"]);
    let snap = Snapshot::of(&s);
    let net = |id: &str| {
        let p = snap.positions.iter().find(|p| p.line.as_str() == id);
        p.map_or(0, |p| p.net_mm)
    };
    assert_eq!((net("fr10y"), net("10y")), (20, -10));
    let book = s.sim().player_book();
    near(snap.ladder().iter().map(|l| l.1).sum(), book.total_dv01());
    let pnl = snap.positions.iter().map(|p| {
        let (realised, open) = snap.pnl(p);
        realised + open
    });
    near(pnl.sum(), s.sim().player_pnl());
}

/// A day of one linker: the PnL the desk showed at the close is the debrief's, and the replayed
/// curve ends on it.
#[test]
fn the_debrief_keeps_the_bond_pnl_of_the_desk() {
    use infl_app::debrief::DebriefView;
    let path = tmp("bonds_only_debrief.jsonl");
    let mut s = open_game(11, JournalTo::At(path), both());
    play(&mut s, SimTime::from_hms(9, 0, 0), false);
    s.submit("lift DBRI33 10").unwrap();
    common::play_out(&mut s, false);
    let desk = s.pnl();
    assert!(desk.abs() > 1.0, "{desk}");
    near(s.sim().player_pnl(), 0.0);
    near(s.debrief().unwrap().pnl, desk);
    let (jpath, _) = s.finish().expect("journal written");
    drop(s);
    let d = DebriefView::of_journal(&jpath, &scenarios(), &fixings(), &fr_fixings()).unwrap();
    near(d.debrief.pnl, desk);
    let last = d.debrief.recording.timeline.samples.last().unwrap();
    near(last.pnl, desk);
}

/// The French fixings the session is given price the BONDS sheet too, wherever they are.
#[test]
fn the_bonds_sheet_reads_the_fr_fixings_it_is_given() {
    let dir = tmp("hicp_alone");
    std::fs::create_dir_all(&dir).unwrap();
    let hicp = dir.join(fixings().file_name().unwrap());
    std::fs::copy(fixings(), &hicp).unwrap();
    let setup = Setup {
        fr_fixings: fr_fixings(),
        ..both()
    };
    let persona = Persona::plain(Lang::Fr);
    let s = Session::open_game(
        &scenarios(),
        DAY,
        &hicp,
        Some(11),
        JournalTo::Off,
        persona,
        setup,
    );
    assert!(s.is_ok(), "{:?}", s.err());
}

/// With bonds on, the exit PnL says it leaves them out, on RISK and on PNL.
#[test]
fn the_exit_pnl_says_it_is_the_swaps_only() {
    use common::ui::{painted, type_line};
    let mut h = desk(JournalTo::Off, SimTime::from_hms(9, 0, 0));
    four_panels(&mut h);
    type_line(&mut h, "lift DBRI33 10");
    h.run_steps(3);
    let exits: Vec<String> = painted(&h)
        .into_iter()
        .filter(|t| t.starts_with("exit"))
        .collect();
    assert_eq!(exits.len(), 2, "{exits:?}");
    assert!(exits.iter().all(|t| t.contains("swaps only")), "{exits:?}");
}

/// What the bar proposes on a bond is what the parser takes: one side at a time.
#[test]
fn the_command_bar_proposes_no_two_way_on_a_bond() {
    use infl_app::autofill::complete;
    let s = traded(&[]);
    let ctx = s.autofill();
    let words =
        |line: &str| -> Vec<String> { complete(line, &ctx).into_iter().map(|c| c.label).collect() };
    for line in ["DBRI33 ", "DBRI33BE ", "dbri33 "] {
        assert!(words(line).is_empty(), "{line}: {:?}", words(line));
    }
    assert!(words("DBRI").is_empty(), "{:?}", words("DBRI"));
    // The FR lines take the two-way price.
    assert_eq!(words("fr10y ").len(), 1);
    assert!(words("fr").iter().any(|w| w == "fr10y"));
}

/// BONDS in a narrow pane on the right: the screens scroll, so the breakeven's prices come into
/// sight and take a click.
#[test]
fn the_bond_screens_scroll_in_a_narrow_pane() {
    use infl_app::layout::{Area, Layout};
    use infl_app::panels::{Pane, PaneKind};
    let s = traded(&[]);
    let mut h = common::ui::desk_of(DeskApp::new(s, None), [900.0, 600.0]);
    h.state_mut().tips.show = infl_app::tutor::Show::Off;
    let pane = |k, id| Area::tabs(vec![Pane::new(k, id)]);
    h.state_mut().arrange(Layout::docked(Area::right(
        0.7,
        pane(PaneKind::Risk, 1),
        pane(PaneKind::Bonds, 2),
    )));
    h.run_steps(3);
    let screen = h.state().session.sim().bond_screen("DBRI33").unwrap();
    let (_, mm) = screen.be_bid.expect("a bid of the breakeven");
    let before = h.get_by_label_contains("DBRI33BE hit ").rect();
    assert!(before.right() > 900.0, "starts out of sight: {before:?}");
    h.get_by_label_contains("DBRI33BE hit ").scroll_to_me();
    h.run_steps(3);
    let at = h.get_by_label_contains("DBRI33BE hit ").rect();
    assert!(at.right() <= 900.0, "out of sight: {at:?}");
    h.get_by_label_contains("DBRI33BE hit ").click();
    h.run_steps(3);
    assert_eq!(h.state().bar.input, format!("hit DBRI33BE {mm}"));
}

/// The blotter alone: a click on a trade puts its line before the player, the FR swap's in
/// BOOK and the linker's in BONDS.
#[test]
fn a_click_on_an_fr_or_bond_trade_opens_its_line() {
    use infl_app::layout::{Area, Layout};
    use infl_app::panels::blotter::{BlotterView, Tab};
    use infl_app::panels::{Pane, PaneKind};
    let s = traded(&["lift fr10y 10", "lift DBRI33 10"]);
    let mut h = common::ui::desk_of(DeskApp::new(s, None), [900.0, 700.0]);
    h.state_mut().tips.show = infl_app::tutor::Show::Off;
    let blotter = PaneKind::Blotter(BlotterView {
        tab: Tab::Trades,
        ..BlotterView::default()
    });
    h.state_mut()
        .arrange(Layout::docked(Area::tabs(vec![Pane::new(blotter, 1)])));
    h.run_steps(3);
    h.get_by_label_contains("BUY 10 fr10y").click();
    h.run_steps(3);
    let book_line = |h: &Desk| {
        let mut tabs = h.state().dock.iter_all_tabs();
        tabs.find_map(|(_, p)| match &p.kind {
            PaneKind::Book(v) => Some(v.line.clone()),
            _ => None,
        })
    };
    assert_eq!(book_line(&h), Some(Some("fr10y".into())));
    assert!(common::ui::shows(&h, "fr10y FRCPIxT ZC: net +10mm"));
    h.get_by_label("BLOTTER").click();
    h.run_steps(3);
    h.get_by_label_contains("BUY 10 DBRI33").click();
    h.run_steps(3);
    let mut tabs = h.state().dock.iter_all_tabs();
    assert!(tabs.any(|(_, p)| matches!(p.kind, PaneKind::Bonds)));
}

/// The blotter's instrument filter lists every line of the session.
#[test]
fn the_blotter_filters_the_fr_lines_and_the_bonds() {
    use infl_app::layout::{Area, Layout};
    use infl_app::panels::blotter::{BlotterView, Tab};
    use infl_app::panels::{Pane, PaneKind};
    let s = traded(&["lift fr10y 10", "lift DBRI33 10"]);
    let mut h = common::ui::desk_of(DeskApp::new(s, None), [1200.0, 800.0]);
    h.state_mut().tips.show = infl_app::tutor::Show::Off;
    let blotter = PaneKind::Blotter(BlotterView {
        tab: Tab::Trades,
        ..BlotterView::default()
    });
    h.state_mut()
        .arrange(Layout::docked(Area::tabs(vec![Pane::new(blotter, 1)])));
    h.run_steps(3);
    h.get_by_label("instrument: all").click();
    h.run_steps(3);
    for name in ["10y", "5s10s", "fr10y", "frea10y", "DBRI33", "DBRI33BE"] {
        let item = format!("instrument {name}");
        assert!(common::ui::shows(&h, &item), "{item}");
    }
    h.get_by_label("instrument DBRI33").scroll_to_me();
    h.run_steps(3);
    let at = h.get_by_label("instrument DBRI33").rect();
    assert!(at.bottom() <= 800.0, "out of sight: {at:?}");
    h.get_by_label("instrument DBRI33").click();
    h.run_steps(3);
    let texts = common::ui::painted(&h);
    assert!(texts.iter().any(|t| t == "BUY 10 DBRI33"));
    assert!(!texts.iter().any(|t| t == "BUY 10 fr10y"), "{texts:?}");
}

/// A fixing's resting order is in the blotter and cancels from it; a fill is said (review C3).
#[test]
fn a_fixing_order_is_in_the_blotter_and_its_fill_is_said() {
    let setup = Setup {
        prefs: SessionPrefs {
            fixings: true,
            ..SessionPrefs::default()
        },
        ..Setup::default()
    };
    let mut s = open_game(11, JournalTo::Off, setup);
    play(&mut s, SimTime::from_hms(9, 5, 0), false);
    let jun = s.sim().rate_screens().into_iter().next().unwrap();
    let below = infl_core::Bp8(jun.bid.unwrap().0.0 - 4);
    let line = jun.line;
    s.submit(&format!(
        "bid {line} {} 25",
        infl_core::spread_px_text(below)
    ))
    .unwrap();
    let rows = infl_app::panels::blotter::order_rows(&s);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instrument, line.to_string());
    s.submit(&format!("cxl {}", rows[0].id)).unwrap();
    assert!(s.sim().player_rate_orders().is_empty());
    s.submit(&format!("lift {line} 25")).unwrap();
    play(&mut s, SimTime::from_hms(9, 5, 2), false);
    let said = s.view().squawk.iter().any(|l| {
        l.kind == infl_app::view::SquawkKind::Mine && l.text.starts_with(&format!("{line} DONE"))
    });
    assert!(said);
}
