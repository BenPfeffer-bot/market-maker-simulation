//! The start screen: what it proposes, what it remembers, what it opens.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{DAY, Store, fixings, fr_fixings, play, scenarios};
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::game::{GameApp, Screen};
use infl_app::prefs::Prefs;
use infl_app::session::{JournalTo, Pace, Session, Setup};
use infl_app::start::{Choices, DayPlan, Part, StartScreen};
use infl_app::store::{GAME_KEY, Saved};
use infl_app::tutor::Show;
use infl_core::SimTime;
use infl_guide::Tutorial;
use infl_voice::{Lang, Persona};

fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

fn day() -> DayPlan {
    DayPlan::load(&scenarios(), DAY, &fixings(), Some(5)).unwrap()
}

type Opened = Rc<RefCell<Vec<(u64, Setup)>>>;

/// A game whose sessions have no journal, and what they were opened with.
fn opener(opened: &Opened) -> infl_app::game::Opener {
    let opened = opened.clone();
    Box::new(move |seed, mut setup| {
        opened.borrow_mut().push((seed, setup.clone()));
        // As the app's opener (`main.rs`).
        setup.fr_fixings = fr_fixings();
        let persona = Persona::plain(Lang::Fr);
        Session::open_game(
            &scenarios(),
            DAY,
            &fixings(),
            Some(seed),
            JournalTo::Off,
            persona,
            setup,
        )
    })
}

type Game = Harness<'static, GameApp>;

/// These are about normal games: the tutorial was skipped before them (see `tests/tutorial.rs`).
fn screen_of(mut saved: Saved, size: [f32; 2]) -> (Game, Opened) {
    if saved.tutorial == Tutorial::NotStarted {
        saved.tutorial = Tutorial::Skipped;
    }
    let opened = Opened::default();
    let ctx = egui::Context::default();
    let game = GameApp::new(opener(&opened), day(), saved, &ctx);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.001)
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, game: &mut GameApp| {
                game.show(ui);
            },
            game,
        );
    h.run_steps(2);
    (h, opened)
}

fn screen(saved: Saved) -> (Game, Opened) {
    screen_of(saved, [1600.0, 950.0])
}

fn start(h: &Game) -> &StartScreen {
    match &h.state().screen {
        Screen::Start(s) => s,
        Screen::Desk(_) => panic!("on the desk"),
    }
}

fn on_desk(h: &Game) -> bool {
    matches!(h.state().screen, Screen::Desk(_))
}

fn click(h: &mut Game, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(6);
}

fn type_in(h: &mut Game, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
}

#[test]
fn the_parts_of_the_day() {
    let d = day();
    let hours = |p| d.hours(p, false).unwrap();
    assert_eq!(hours(Part::Whole), (at(7, 0), at(18, 30)));
    assert_eq!(hours(Part::Morning), (at(7, 0), at(12, 30)));
    assert_eq!(hours(Part::Flash), (at(10, 30), at(12, 0)));
    assert_eq!(hours(Part::Afternoon), (at(12, 30), at(18, 30)));
    assert_eq!(hours(Part::LastHour), (at(17, 30), at(18, 30)));
    let quiet = DayPlan {
        prints: Vec::new(),
        ..d.clone()
    };
    assert_eq!(quiet.hours(Part::Flash, false), None);

    let own = |from: &str, to: &str| {
        let choices = Choices {
            part: Part::Own,
            own: [from.into(), to.into()],
            ..Choices::default()
        };
        choices.hours(&d, false)
    };
    assert_eq!(own(" 9:15", "10:00"), Ok((at(9, 15), at(10, 0))));
    for (from, to) in [
        ("6:59", "8:00"),
        ("8:00", "18:31"),
        ("9:00", "9:00"),
        ("10:00", "9:00"),
        ("ten", "11:00"),
        ("", ""),
    ] {
        assert!(own(from, to).is_err(), "{from} {to}");
    }
}

/// The whole day at ×60: 15 min at ×2 is 450 s; four auctions of 5:10 at ×2, 620 s; the rest,
/// 690 - 15 - 20:40 = 654:20, 654.33 s: 28.7 min.
#[test]
fn the_pace_is_told_before_it_starts() {
    let d = day();
    let of = |part, pace, auctions| {
        let choices = Choices {
            part,
            pace,
            auctions,
            ..Choices::default()
        };
        choices.estimate(&d, false, false).unwrap()
    };
    let (accel, wall) = of(Part::Whole, Pace::Accel(60), true);
    assert_eq!(accel, 60);
    assert!(
        (wall - (450.0 + 620.0 + 39_260.0 / 60.0)).abs() < 0.01,
        "{wall}"
    );
    // Platforms slow nothing until one is joined: 450 + 40,500 / 60.
    let all = Choices {
        part: Part::Whole,
        pace: Pace::Accel(60),
        ..Choices::default()
    };
    let (_, wall) = all.estimate(&d, true, false).unwrap();
    assert!((wall - 1_125.0).abs() < 0.01, "{wall}");
    // As fast as it goes, and no further.
    assert_eq!(of(Part::Whole, Pace::Wall(5), true).0, 60);
    // Without auctions, 450 + 40,500 / 60.
    let (_, wall) = of(Part::Whole, Pace::Accel(60), false);
    assert!((wall - 1_125.0).abs() < 0.01, "{wall}");
    let (accel, wall) = of(Part::Flash, Pace::Wall(15), true);
    assert_eq!(accel, 10);
    assert!((wall - 900.0).abs() < 0.01, "{wall}");
    // What the session does is what was told.
    let choices = Choices::default();
    let mut setup = choices
        .setup(&d, Saved::default().session, Show::All)
        .unwrap();
    setup.fr_fixings = fr_fixings();
    let persona = Persona::plain(Lang::Fr);
    let s = Session::open_game(
        &scenarios(),
        DAY,
        &fixings(),
        Some(5),
        JournalTo::Off,
        persona,
        setup,
    )
    .unwrap();
    assert_eq!(s.pacer().accel(), 10);
    assert!((s.pacer().wall_s(at(12, 0)) - 900.0).abs() < 0.01);
}

#[test]
fn it_opens_what_was_chosen_and_remembers_it() {
    let (mut h, opened) = screen(Saved::default());
    assert!(h.query_by_label_contains("fictional").is_some());
    type_in(&mut h, "player name", "Ada");
    click(&mut h, "bank");
    click(&mut h, "Nomura");
    h.get_by_label_contains("Last hour").click();
    h.run_steps(2);
    click(&mut h, "ZC spreads on the screen");
    click(&mut h, "none");
    click(&mut h, "5");
    type_in(&mut h, "seed", "77");
    click(&mut h, "START");
    assert!(on_desk(&h));
    let (seed, setup) = opened.borrow()[0].clone();
    assert_eq!(seed, 77);
    assert_eq!(setup.player.as_deref(), Some("Ada"));
    assert_eq!(setup.bank.as_deref(), Some("NOM"));
    assert_eq!((setup.from, setup.to), (Some(at(17, 30)), None));
    assert!(setup.auctions && !setup.spreads && setup.prefs.brokers);
    assert_eq!(setup.pace, Pace::Wall(5));
    assert_eq!(setup.tips.as_deref(), Some("off"));

    let mut store = Store::default();
    h.state().store(&mut store);
    let saved = Saved::load(&store);
    let choices = saved.choices.clone().unwrap();
    assert_eq!(
        (choices.player.as_str(), choices.part),
        ("Ada", Part::LastHour)
    );
    assert_eq!(saved.tips.show, Show::Off);
    let (h, _) = screen(saved);
    assert_eq!(start(&h).choices, choices);
}

#[test]
fn what_cannot_be_played_is_said_and_not_started() {
    let mut saved = Saved::default();
    saved.choices = Some(Choices {
        part: Part::Own,
        own: ["19:00".into(), "20:00".into()],
        bank: Some("ZZZ".into()),
        ..Choices::default()
    });
    let (mut h, opened) = screen(saved);
    assert!(h.query_by_label_contains("at most").is_some());
    assert!(h.query_by_label_contains("no bank ZZZ any more").is_some());
    h.get_by_label("START").click();
    h.run_steps(6);
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(opened.borrow().is_empty() && !on_desk(&h));
    type_in(&mut h, "start", "18:00");
    type_in(&mut h, "end", "18:30");
    h.key_press(Key::Enter);
    h.run_steps(6);
    assert!(on_desk(&h), "Enter starts");
    assert_eq!(opened.borrow()[0].1.bank, None);
}

#[test]
fn after_a_close_another_game_starts_from_the_screen() {
    let mut saved = Saved::default();
    saved.choices = Some(Choices {
        part: Part::Own,
        own: ["18:20".into(), "18:30".into()],
        player: "Ada".into(),
        ..Choices::default()
    });
    saved.prefs = Prefs {
        font_size: 17.0,
        ..Prefs::default()
    };
    let (mut h, opened) = screen(saved);
    click(&mut h, "START");
    assert!(
        h.query_by_label("new game").is_none(),
        "not before the close"
    );
    if let Screen::Desk(desk) = &mut h.state_mut().screen {
        play(&mut desk.session, at(23, 0), false);
        assert!(desk.session.is_over());
    }
    h.run_steps(3);
    click(&mut h, "new game");
    let mut store = Store::default();
    if let Screen::Desk(desk) = &h.state().screen {
        assert!(desk.new_game);
    }
    h.state_mut().start_again(&mut store);
    h.run_steps(2);
    let s = start(&h);
    assert_eq!(s.choices.player, "Ada");
    assert_eq!(s.seed, "6", "another market");
    assert!((s.saved.prefs.font_size - 17.0).abs() < 1e-6);
    click(&mut h, "START");
    assert_eq!(opened.borrow()[1].0, 6);
}

#[test]
fn quick_skips_the_screen() {
    let opened = Opened::default();
    let quick = |saved| GameApp::quick(opener(&opened), day(), saved).unwrap();
    // Nothing remembered: as before there was a screen.
    let game = quick(Saved::default());
    assert!(matches!(game.screen, Screen::Desk(_)));
    let (seed, setup) = opened.borrow()[0].clone();
    let want = Setup {
        tips: Some("all".into()),
        ..Setup::default()
    };
    assert_eq!((seed, setup), (5, want));
    let mut store = Store::default();
    game.store(&mut store);
    assert!(!store.0.contains_key(GAME_KEY), "nothing was chosen");
    // Else as last time.
    let mut saved = Saved::default();
    saved.choices = Some(Choices {
        bank: Some("UBS".into()),
        part: Part::LastHour,
        ..Choices::default()
    });
    quick(saved);
    let setup = opened.borrow()[1].1.clone();
    assert_eq!(setup.bank.as_deref(), Some("UBS"));
    assert_eq!(setup.from, Some(at(17, 30)));
}

#[test]
fn choices_that_cannot_be_read_are_kept_aside() {
    let mut store = Store::default();
    store
        .0
        .insert(GAME_KEY.into(), "{\"part\":\"Night\"}".into());
    let saved = Saved::load(&store);
    assert!(saved.choices.is_none());
    assert!(
        saved.notices.iter().any(|n| n.contains("choices")),
        "{:?}",
        saved.notices
    );
    let (h, _) = screen(saved);
    h.state().store(&mut store);
    let aside = store.0.get(&format!("{GAME_KEY}/unreadable")).unwrap();
    assert_eq!(aside, "{\"part\":\"Night\"}");
    // And the screen writes nothing of the layouts, which it has not changed.
    assert!(
        store
            .0
            .keys()
            .all(|k| !k.contains("dock") && !k.contains("workspaces"))
    );
}

#[test]
fn it_fits_a_small_window() {
    let (h, _) = screen_of(Saved::default(), [500.0, 400.0]);
    assert!(h.query_by_label("player name").is_some());
}

/// Writes `target/infl-app-start-*.png`. Needs a GPU adapter.
#[test]
#[ignore = "writes pictures"]
fn pictures() {
    for (name, size) in [("wide", [1600.0, 950.0]), ("small", [760.0, 620.0])] {
        let mut saved = Saved::default();
        saved.choices = Some(Choices {
            player: "Ada".into(),
            bank: Some("BNP".into()),
            ..Choices::default()
        });
        let (mut h, _) = screen_of(saved, size);
        let image = h.render().unwrap();
        let out = common::root().join(format!("target/infl-app-start-{name}.png"));
        image.save(out).unwrap();
    }
}

/// The whole synthetic macro day at ×60, no auctions. Off: the 11:00 flash, 15 min at ×2, 450 s,
/// and 41,400 − 900 s at ×60, 675 s: 1,125 s. With `macro` ticked, the session's Pacer also slows
/// for the ECB decision (importance 3, 15 min) and six prints of importance 2 (08:00, 09:00, 10:00,
/// 12:30, 15:00, 16:00; 5 min each): 60 min at ×2, 1,800 s, and 37,800 s at ×60, 630 s: 2,430 s.
#[test]
fn the_estimate_slows_for_the_macro_windows_once_ticked() {
    let dir = common::tmp("start_macro_synthetic");
    let day_dir = dir.join(DAY);
    std::fs::create_dir_all(&day_dir).unwrap();
    std::fs::copy(scenarios().join("banks.toml"), dir.join("banks.toml")).unwrap();
    for e in std::fs::read_dir(scenarios().join(DAY)).unwrap() {
        let path = e.unwrap().path();
        std::fs::copy(&path, day_dir.join(path.file_name().unwrap())).unwrap();
    }
    let prints = include_str!("../../infl-sim/tests/fixtures/macro_synthetic.toml");
    std::fs::write(day_dir.join("macro.toml"), prints).unwrap();
    let d = DayPlan::load(&dir, DAY, &fixings(), Some(5)).unwrap();
    let choices = Choices {
        part: Part::Whole,
        pace: Pace::Accel(60),
        auctions: false,
        ..Choices::default()
    };
    let (_, off) = choices.estimate(&d, false, false).unwrap();
    assert!((off - 1_125.0).abs() < 0.01, "{off}");
    let (_, on) = choices.estimate(&d, false, true).unwrap();
    assert!((on - 2_430.0).abs() < 0.01, "{on}");
}
