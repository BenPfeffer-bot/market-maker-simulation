//! Trader policies in the app: the option on the start screen and in Settings > SESSION, the
//! journal header, the replay and the debrief.
//!
//! No trained weights ship yet: a copy of `scenarios/` gives KDM and HLB weights files of
//! seeded random numbers (the format of `infl_agents::policy::Mlp::to_toml`).

mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use common::ui::{click, desk_of, shows, type_line};
use common::{DAY, Store, fixings, fr_fixings, root, scenarios, tmp};
use eframe::Storage;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::game::{GameApp, Screen};
use infl_app::session::{JournalTo, Pace, Session, SessionPrefs, Setup};
use infl_app::start::DayPlan;
use infl_app::store::{SESSION_KEY, Saved};
use infl_core::SimTime;
use infl_guide::Tutorial;
use infl_sim::{Inputs, hash_events, player_commands, replay_commands};
use infl_voice::{Lang, Persona};

/// A weights file of `hidden` tanh units, numbers from a fixed LCG in [-1.5, 1.5].
fn random_policy(name: &str, hidden: usize, seed: u64) -> String {
    let mut s = seed;
    let mut next = || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((s >> 11) as f64 / (1u64 << 53) as f64) * 3.0 - 1.5
    };
    let mut row = |n: usize| {
        let xs: Vec<String> = (0..n).map(|_| format!("{:?}", next())).collect();
        format!("[{}]", xs.join(", "))
    };
    let (w1, b1, w2, b2) = (row(hidden * 35), row(hidden), row(15 * hidden), row(15));
    format!(
        "name = {name:?}\nfeatures = 35\nknobs = 15\nhidden = {hidden}\n\
         w1 = {w1}\nb1 = {b1}\nw2 = {w2}\nb2 = {b2}\n"
    )
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// A copy of `scenarios/` where KDM and HLB name a random policy each.
fn scenarios_with_policies(name: &str) -> PathBuf {
    let dir = tmp(name);
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&root().join("scenarios"), &dir);
    let banks = std::fs::read_to_string(dir.join("banks.toml")).unwrap();
    let banks = banks
        .replace(
            "code = \"KDM\"\n",
            "code = \"KDM\"\npolicy = \"policies/kdm.toml\"\n",
        )
        .replace(
            "code = \"HLB\"\n",
            "code = \"HLB\"\npolicy = \"policies/hlb.toml\"\n",
        );
    std::fs::write(dir.join("banks.toml"), banks).unwrap();
    std::fs::create_dir_all(dir.join("policies")).unwrap();
    let kdm = random_policy("rand-kdm", 4, 7);
    std::fs::write(dir.join("policies/kdm.toml"), kdm).unwrap();
    let hlb = random_policy("rand-hlb", 3, 11);
    std::fs::write(dir.join("policies/hlb.toml"), hlb).unwrap();
    dir
}

fn at(h: i64, m: i64) -> SimTime {
    SimTime::from_hms(h, m, 0)
}

/// For BTV, the morning to noon at ×60, policies on or off.
fn setup(policies: bool) -> Setup {
    Setup {
        prefs: SessionPrefs {
            policies,
            ..SessionPrefs::default()
        },
        bank: Some("BTV".into()),
        to: Some(at(12, 0)),
        pace: Pace::Accel(60),
        ..Setup::default()
    }
}

fn open_game(dir: &Path, journal: JournalTo, mut setup: Setup) -> Session {
    setup.fr_fixings = fr_fixings();
    let persona = Persona::plain(Lang::Fr);
    Session::open_game(dir, DAY, &fixings(), Some(42), journal, persona, setup).unwrap()
}

/// Plays by commands to the close: a lift at 07:45, a hit at 10:00.
fn play_morning(s: &mut Session) {
    let mut done = [false; 2];
    while !s.is_over() {
        s.tick(0.25);
        let t = s.sim().time();
        if !done[0] && t >= at(7, 45) && !s.is_over() {
            s.submit("lift 10y 25").unwrap();
            done[0] = true;
        }
        if !done[1] && t >= at(10, 0) && !s.is_over() {
            s.submit("hit 10y 25").unwrap();
            done[1] = true;
        }
    }
}

#[test]
fn a_morning_with_policies_is_journaled_replayed_and_debriefed() {
    let dir = scenarios_with_policies("policies_ui_morning");
    let path = tmp("policies_ui_morning.jsonl");
    let s = open_game(&dir, JournalTo::At(path.clone()), setup(true));
    assert!(s.prefs().policies);
    let mut h = desk_of(DeskApp::new(s, None), [1600.0, 950.0]);
    // Hidden during the day.
    {
        let s = &mut h.state_mut().session;
        play_until(s, at(9, 0));
    }
    h.run_steps(3);
    assert!(!shows(&h, "rand-kdm") && !shows(&h, "policy"));
    play_morning(&mut h.state_mut().session);
    h.run_steps(3);
    let (written, hash) = h.state_mut().session.finish().unwrap();
    assert_eq!(written, path);

    // The header, and the replay.
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.policies);
    let inputs = Inputs::load(&dir, DAY, &fixings())
        .and_then(|i| i.with_bank(&dir, j.header.bank.as_deref()))
        .and_then(|i| i.with_policies(&dir, j.header.policies))
        .and_then(|i| i.with_hours(j.header.game.from, j.header.game.to))
        .and_then(|i| i.with_platforms(&dir, j.header.platforms))
        .unwrap();
    assert_eq!(j.header.inputs.as_deref(), Some(inputs.fingerprint()));
    let (_, _, sim) = inputs
        .session(Some(j.header.seed), j.header.auctions)
        .unwrap();
    let mut sim = sim
        .with_spreads(j.header.spreads)
        .with_brokers(j.header.brokers)
        .with_colour(j.header.colour)
        .with_quotes(j.header.quotes);
    let end_t = j.trailer.as_ref().unwrap().end_t;
    let again = replay_commands(&mut sim, &player_commands(&j.events), end_t).unwrap();
    assert_eq!(hash_events(&again), hash);
    assert!(again == j.events, "identical event stream");

    // The debrief, from the desk and from the journal.
    type_line(&mut h, "debrief");
    let d = h
        .state()
        .debrief
        .as_ref()
        .expect("a debrief")
        .debrief
        .clone();
    for bank in ["KDM", "HLB"] {
        assert!(d.policies.iter().any(|l| l.bank == bank), "{bank}");
    }
    click(&mut h, "REVEAL");
    assert!(shows(&h, "KDM runs rand-kdm"));
    assert!(shows(&h, "HLB runs rand-hlb"));
    let from_file = infl_app::debrief::debrief_journal(&path, &dir, &fixings()).unwrap();
    assert_eq!(&from_file.policies, &d.policies);
}

fn play_until(s: &mut Session, t: SimTime) {
    while !s.is_over() && s.sim().time() < t {
        s.tick(0.25);
    }
}

#[test]
fn without_policies_nothing_changes_and_nothing_is_told() {
    let dir = scenarios_with_policies("policies_ui_off");
    let path = tmp("policies_ui_off.jsonl");
    let mut s = open_game(&dir, JournalTo::At(path.clone()), setup(false));
    play_morning(&mut s);
    s.finish().unwrap();
    let first = std::fs::read_to_string(&path).unwrap();
    assert!(!first.lines().next().unwrap().contains("policies"));
    assert!(s.debrief().unwrap().policies.is_empty());
}

#[test]
fn policies_need_a_bank() {
    let mut no_bank = setup(true);
    no_bank.bank = None;
    let s = open_game(&scenarios(), JournalTo::Off, no_bank);
    assert!(!s.prefs().policies);
}

// The start screen.

type Opened = Rc<RefCell<Vec<Setup>>>;

/// Past the tutorial: these are about normal games (see tests/tutorial.rs).
fn start_screen(mut saved: Saved) -> (Harness<'static, GameApp>, Opened) {
    if saved.tutorial == Tutorial::NotStarted {
        saved.tutorial = Tutorial::Skipped;
    }
    let opened = Opened::default();
    let o = opened.clone();
    let opener: infl_app::game::Opener = Box::new(move |seed, mut setup| {
        o.borrow_mut().push(setup.clone());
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
    });
    let day = DayPlan::load(&scenarios(), DAY, &fixings(), Some(5)).unwrap();
    let ctx = egui::Context::default();
    let game = GameApp::new(opener, day, saved, &ctx);
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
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

const OPTION: &str = "trader policies (";

#[test]
fn the_start_screen_offers_policies_with_a_bank_only_and_remembers_them() {
    let (mut h, opened) = start_screen(Saved::default());
    let saved_on = |h: &Harness<'static, GameApp>| match &h.state().screen {
        Screen::Start(s) => s.saved.session.policies,
        Screen::Desk(_) => panic!("on the desk"),
    };
    // No bank: the option does not take a click.
    h.get_by_label_contains(OPTION).click();
    h.run_steps(6);
    assert!(!saved_on(&h), "no bank: disabled");
    h.get_by_label("bank").click();
    h.run_steps(6);
    h.get_by_label("Nomura").click();
    h.run_steps(6);
    h.get_by_label_contains(OPTION).click();
    h.run_steps(6);
    assert!(saved_on(&h));
    h.get_by_label("START").click();
    h.run_steps(6);
    assert!(matches!(h.state().screen, Screen::Desk(_)));
    let setup = opened.borrow()[0].clone();
    assert_eq!(setup.bank.as_deref(), Some("NOM"));
    assert!(setup.prefs.policies);

    let mut store = Store::default();
    h.state().store(&mut store);
    assert!(Saved::load(&store).session.policies);
}

#[test]
fn settings_of_before_policies_still_load() {
    let mut store = Store::default();
    let old = "{\"brokers\":false,\"platforms\":true,\"quotes\":false}";
    store.set_string(SESSION_KEY, old.into());
    let saved = Saved::load(&store);
    assert!(saved.notices.is_empty(), "{:?}", saved.notices);
    assert!(!saved.session.brokers && !saved.session.policies);
}

#[test]
fn settings_session_has_the_option_for_the_next_session() {
    let dir = scenarios_with_policies("policies_ui_settings");
    let s = open_game(&dir, JournalTo::Off, setup(false));
    let mut h = desk_of(DeskApp::new(s, None), [1600.0, 950.0]);
    click(&mut h, "Settings");
    click(&mut h, "SESSION");
    assert!(shows(&h, "this session is without trader policies"));
    h.get_by_label_contains(OPTION).click();
    h.run_steps(3);
    assert!(shows(&h, "the next session will be with trader policies"));
    assert!(h.state().next_session.policies);
    assert!(!h.state().session.prefs().policies, "this one goes on");
}
