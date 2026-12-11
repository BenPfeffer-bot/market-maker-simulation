//! The macro panel on its own: tabs, filters, hidden actuals, no calendar, narrow dock.

mod common;

use std::path::Path;

use common::{DAY, fixings, open, open_in, play, root, scenarios, tmp};
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session, SessionPrefs};

fn panel(session: Session, width: f32) -> Harness<'static, DeskApp> {
    sized(session, [width, 700.0])
}

fn sized(session: Session, size: [f32; 2]) -> Harness<'static, DeskApp> {
    docked(session, PaneKind::Macro, size)
}

fn docked(session: Session, kind: PaneKind, size: [f32; 2]) -> Harness<'static, DeskApp> {
    let app = DeskApp::new(session, Some(DockState::new(vec![Pane::new(kind, 1)])));
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    DeskApp::setup_style(&h.ctx);
    h.state_mut().session.submit("pause").unwrap();
    h.step();
    h
}

fn count(h: &Harness<'static, DeskApp>, text: &str) -> usize {
    h.query_all_by_label_contains(text).count()
}

/// Rows only, without the NEXT line.
fn rows(h: &Harness<'static, DeskApp>, text: &str) -> usize {
    let next = h
        .query_all_by_label_contains("NEXT")
        .map(|n| n.rect())
        .collect::<Vec<_>>();
    h.query_all_by_label_contains(text)
        .filter(|n| !next.contains(&n.rect()))
        .count()
}

fn tab(h: &mut Harness<'static, DeskApp>, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(2);
}

fn at(time: &str) -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, time.parse().unwrap(), false);
    s
}

#[test]
fn day_tab_shows_each_print_once_and_hides_actuals() {
    let h = panel(at("10:30"), 700.0);
    for title in ["EA HICP flash y/y (Feb)", "EA HICP core flash y/y (Feb)"] {
        assert_eq!(rows(&h, title), 1, "{title}");
    }
    assert_eq!(rows(&h, "IT HICP flash y/y (Feb)"), 1);
    assert_eq!(count(&h, "act 1.6%"), 0, "Italy is out at 11:00");
    assert_eq!(count(&h, "act 1.9%"), 0);
    assert_eq!(
        count(&h, "NEXT 11:00 EA HICP flash y/y (Feb), in 30 min"),
        1
    );

    let h = panel(at("11:05"), 700.0);
    assert_eq!(count(&h, "act 1.6%"), 1);
    assert_eq!(count(&h, "act 1.9%"), 1);
    assert_eq!(count(&h, "act 2.4%"), 1);
}

#[test]
fn week_and_auction_tabs_hide_what_came_later() {
    let mut h = panel(at("08:00"), 700.0);
    assert_eq!(count(&h, "GDP q/q"), 0);
    tab(&mut h, "WEEK AHEAD");
    assert_eq!(count(&h, "FRI 6 MAR"), 1);
    assert_eq!(count(&h, "EA GDP q/q (Q4, update)"), 1);
    assert_eq!(rows(&h, "EA HICP flash"), 0, "today is on its own tab");

    tab(&mut h, "AUCTIONS");
    assert_eq!(count(&h, "ES Bonos, Obligaciones"), 1);
    assert_eq!(
        count(&h, "first sale of the month"),
        1,
        "known since January"
    );
    assert_eq!(count(&h, "US 3y note auction"), 1);
    assert_eq!(count(&h, "USD 58bn"), 0, "announced on 5 March");
    assert_eq!(count(&h, "GDP q/q"), 0);
}

#[test]
fn filters_narrow_the_list_and_clear() {
    let mut h = panel(at("08:00"), 700.0);
    assert_eq!(count(&h, "speech"), 0, "chips are folded");
    tab(&mut h, "filter: all");
    tab(&mut h, "IT");
    assert_eq!(count(&h, "filter: IT"), 1);
    assert_eq!(rows(&h, "IT HICP flash"), 1);
    assert_eq!(rows(&h, "EA HICP flash"), 0);
    tab(&mut h, "auction");
    assert_eq!(count(&h, "IT HICP flash"), 0);
    tab(&mut h, "IT");
    assert_eq!(count(&h, "DE 5y Bobl tap"), 1);
    tab(&mut h, "auction");
    assert_eq!(rows(&h, "EA HICP flash"), 1);
}

#[test]
fn headlines_tab() {
    let mut h = panel(at("08:00"), 700.0);
    assert_eq!(count(&h, "Oil extends gains"), 0);
    tab(&mut h, "HEADLINES");
    assert_eq!(count(&h, "Oil extends gains"), 1);
}

#[test]
fn without_a_calendar_the_prints_stay() {
    let dir = tmp("macro_no_calendar");
    let day = dir.join(DAY);
    std::fs::create_dir_all(&day).unwrap();
    for f in ["scenario.toml", "drivers.csv"] {
        std::fs::copy(scenarios().join(DAY).join(f), day.join(f)).unwrap();
    }
    let mut h = panel(open_in(Path::new(&dir), 11, JournalTo::Off), 700.0);
    assert_eq!(rows(&h, "EA HICP flash y/y"), 1);
    assert_eq!(rows(&h, "EA HICP core flash y/y"), 1);
    for name in ["WEEK AHEAD", "AUCTIONS"] {
        tab(&mut h, name);
        assert_eq!(count(&h, "no calendar for this scenario"), 1, "{name}");
    }
}

#[test]
fn an_invalid_calendar_is_an_error() {
    let dir = tmp("macro_bad_calendar");
    let day = dir.join(DAY);
    std::fs::create_dir_all(&day).unwrap();
    for f in ["scenario.toml", "drivers.csv"] {
        std::fs::copy(scenarios().join(DAY).join(f), day.join(f)).unwrap();
    }
    std::fs::write(day.join("calendar.toml"), "[[entries]]\n").unwrap();
    let err = Session::open(
        &dir,
        DAY,
        &common::fixings(),
        Some(11),
        JournalTo::Off,
        infl_voice::Persona::plain(infl_voice::Lang::Fr),
    )
    .err()
    .unwrap();
    assert!(err.contains("calendar.toml"), "{err}");
}

/// Top of the first panel under a status line of one line.
const STATUS: f32 = 44.0;
/// The line of the brokers' questions.
const QUESTIONS: f32 = 28.0;

/// At the default dock size the released prints and the next ones are in view all day.
#[test]
fn the_current_time_stays_in_view() {
    for (time, row) in [
        ("10:50", "EA HICP flash y/y"),
        ("11:05", "act 1.9%"),
        ("12:00", "act 2.4%"),
    ] {
        let mut h = sized(at(time), [290.0, 320.0]);
        // The status line takes several lines in a window that narrow: the panel keeps its size.
        let below = h.get_by_label("MACRO").rect().top() - STATUS;
        h.set_size(egui::Vec2::new(290.0, 250.0 + below + QUESTIONS));
        h.run_steps(4);
        // Not the NEXT line above the list: the row itself is inside the window.
        let seen = h
            .query_all_by_label_contains(row)
            .any(|n| n.rect().top() > 110.0 + below && n.rect().bottom() < 222.0 + below);
        assert!(seen, "{time} {row}");
    }
}

/// Same rows in a narrow dock: nothing spills over the panel.
#[test]
fn narrow_panel_keeps_rows_inside() {
    for name in ["DAY", "WEEK AHEAD", "AUCTIONS", "HEADLINES"] {
        let mut h = panel(at("11:05"), 300.0);
        tab(&mut h, name);
        let rows: Vec<_> = h
            .query_all_by_label_contains(" ")
            .map(|n| n.rect())
            .filter(|r| r.height() < 200.0 && r.top() > 60.0 && r.bottom() < 640.0)
            .collect();
        assert!(!rows.is_empty(), "{name}");
        for r in rows {
            assert!(r.left() >= 0.0 && r.right() <= 300.5, "{name}: {r:?}");
        }
    }
}

/// The 3 March scenario with the synthetic prints of `infl-sim`'s macro tests (made-up figures,
/// actuals drawn per seed), `macro` on, played to `time`. `label` keeps each test's copy apart.
fn synthetic_at(label: &str, time: &str) -> Session {
    let dir = tmp(&format!("macro_synthetic_{label}"));
    let day = dir.join(DAY);
    std::fs::create_dir_all(&day).unwrap();
    std::fs::copy(scenarios().join("banks.toml"), dir.join("banks.toml")).unwrap();
    for e in std::fs::read_dir(scenarios().join(DAY)).unwrap() {
        let path = e.unwrap().path();
        std::fs::copy(&path, day.join(path.file_name().unwrap())).unwrap();
    }
    let prints = include_str!("../../infl-sim/tests/fixtures/macro_synthetic.toml");
    std::fs::write(day.join("macro.toml"), prints).unwrap();
    let prefs = SessionPrefs {
        macro_prints: true,
        ..SessionPrefs::default()
    };
    let persona = infl_voice::Persona::plain(infl_voice::Lang::Fr);
    let mut s = Session::open_with(
        &dir,
        DAY,
        &fixings(),
        Some(11),
        JournalTo::Off,
        persona,
        prefs,
    )
    .unwrap();
    play(&mut s, time.parse().unwrap(), false);
    s
}

/// Opens the card of the row whose label starts with `row`.
fn open_card(h: &mut Harness<'static, DeskApp>, row: &str) {
    let label = h
        .query_all_by_label_contains(row)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with(row))
        .unwrap_or_else(|| panic!("no row `{row}`"));
    h.get_by_label(&label).click();
    h.run_steps(2);
}

#[test]
fn a_macro_card_shows_the_move_per_sd() {
    let mut h = sized(synthetic_at("card", "08:05"), [700.0, 900.0]);
    // A macro print is a row with its own figures, in its unit: the PMI flash, out, in points.
    assert_eq!(rows(&h, "08:00 EA PMI composite flash act "), 1);
    assert_eq!(count(&h, "cons 50.5 prior 50.2"), 1);
    // Before its print: negotiated wages, L(tau) = 0.6 e^(-tau/8) + 0.1 bp per sd of 0.3 pp:
    // 1y 0.6 x 0.882497 + 0.1 = 0.63, 10y 0.6 x 0.286505 + 0.1 = 0.27. Importance 2.
    open_card(&mut h, "12:30 EA Negotiated wages");
    let per_sd = "sd of the surprise 0.3 pp (D); move per +1 sd: 1y +0.6 bp, 10y +0.3 bp";
    assert_eq!(count(&h, per_sd), 1);
    assert_eq!(
        count(&h, "window (importance 2): dealers pull their quotes 20 s"),
        1
    );
    assert_eq!(count(&h, "surprise +"), 0, "not out: no surprise yet");
    // Once out, the surprise in sd of its kind.
    open_card(&mut h, "08:00 EA PMI composite flash");
    assert_eq!(count(&h, " pt = "), 1);
    assert_eq!(count(&h, "move per +1 sd: 1y +0.3 bp, 10y +0.1 bp"), 1);
}

#[test]
fn macro_off_cards_are_unchanged() {
    let mut h = sized(at("11:05"), [700.0, 900.0]);
    open_card(&mut h, "11:00 EA HICP flash y/y (Feb)");
    assert_eq!(count(&h, "surprise +0.2"), 1);
    assert_eq!(
        count(&h, "in this game, bp per +0.1 of surprise: 1y +7.0"),
        1
    );
    for on_only in [
        "sd of the surprise",
        "window (importance",
        "effective consensus",
    ] {
        assert_eq!(count(&h, on_only), 0, "{on_only}");
    }
}

/// The macro panel with a card, the Brent chart and the bonds panel at 1600x950 and 900x600, on
/// the synthetic day after its EIA print and on 3 March after the flash, to
/// `target/infl-app-macro-<what>-<size>.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test macro_panel -- --ignored macro_pictures`.
#[test]
#[ignore = "needs a GPU adapter"]
fn macro_pictures() {
    let days = [
        ("synthetic", "16:05", "16:00 US EIA crude stocks"),
        ("0303", "11:05", "11:00 EA HICP flash y/y (Feb)"),
    ];
    for (name, time, card) in days {
        for kind in [PaneKind::Macro, PaneKind::Brent, PaneKind::Bonds] {
            let session = match name {
                "synthetic" => synthetic_at("pictures", time),
                _ => {
                    let prefs = SessionPrefs {
                        macro_prints: true,
                        bonds: true,
                        ..SessionPrefs::default()
                    };
                    let mut s = common::open_prefs(11, JournalTo::Off, prefs);
                    play(&mut s, time.parse().unwrap(), false);
                    s
                }
            };
            let what = format!("{kind:?}").to_lowercase();
            let mut h = docked(session, kind, [1600.0, 950.0]);
            if what == "macro" {
                open_card(&mut h, card);
            }
            for size in [[1600.0_f32, 950.0], [900.0, 600.0]] {
                h.set_size(egui::Vec2::from(size));
                h.run_steps(3);
                let out = root().join(format!(
                    "target/infl-app-macro-{name}-{what}-{}x{}.png",
                    size[0], size[1]
                ));
                h.render().expect("wgpu render").save(&out).unwrap();
                println!("wrote {}", out.display());
            }
        }
    }
}
