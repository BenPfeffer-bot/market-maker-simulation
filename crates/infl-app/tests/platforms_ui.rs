//! Headless tests of the auction platforms: invitation, live window, panel, keys, replay.

mod common;

use common::{assert_replays, open_prefs, play, tmp};
use egui::{Event as Input, Key};
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, SessionPrefs};
use infl_core::{Instrument, Party, PlatformLine, Side, SimTime, Tenor};
use infl_sim::{PlatformPhase, PlatformRow, PlatformStatus, PlatformView};

type Desk = Harness<'static, DeskApp>;

/// Wall seconds per frame; one sim step every four frames at ×1.
const DT: f32 = 0.25;

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn prefs() -> SessionPrefs {
    SessionPrefs {
        platforms: true,
        ..SessionPrefs::default()
    }
}

fn desk_with(t: SimTime, journal: JournalTo, dock: Option<DockState<Pane>>) -> Desk {
    let mut s = open_prefs(42, journal, prefs());
    play(&mut s, t, false);
    s.submit("x1").unwrap();
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(DT)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), DeskApp::new(s, dock));
    DeskApp::setup_style(&h.ctx);
    h.step();
    h.step();
    h
}

/// A desk at `t` or just after.
fn desk_at(t: SimTime) -> Desk {
    desk_with(t, JournalTo::Off, None)
}

fn run_to(h: &mut Desk, t: SimTime) {
    for _ in 0..6_000 {
        if h.state().session.sim().time() >= t {
            h.step();
            return;
        }
        h.step();
    }
    panic!("never reached {t}");
}

fn type_line(h: &mut Desk, line: &str) {
    h.event(Input::Text(line.into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

#[track_caller]
fn click(h: &mut Desk, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
    h.step();
}

fn shows(h: &Desk, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

fn window(h: &Desk, title: &str) -> bool {
    h.query_by_role_and_label(egui::accesskit::Role::Window, title)
        .is_some()
}

fn platform(h: &Desk, id: u64) -> PlatformView {
    let all = h.state().session.sim().platforms();
    all.into_iter().find(|p| p.id == id).unwrap()
}

fn row(h: &Desk, id: u64, line: &str) -> PlatformRow {
    let line: PlatformLine = line.parse().unwrap();
    let rows = platform(h, id).window.unwrap();
    *rows.iter().find(|r| r.line == line).unwrap()
}

// ---------- invitation ----------

#[test]
fn the_invitation_pops_up_and_accepting_opens_the_window_in_time() {
    let mut h = desk_at(at(7, 39, 30));
    assert!(!window(&h, "INVITATION"));
    run_to(&mut h, at(7, 40, 1));
    assert!(window(&h, "INVITATION"));
    assert!(shows(&h, "Swaps · swaps flash · BRK1"));
    click(&mut h, "accept #1");
    assert_eq!(platform(&h, 1).status, PlatformStatus::Joined);
    assert!(!window(&h, "INVITATION") && !window(&h, "PLATFORM #1 Swaps"));
    // Slowed down from ten seconds before, only because it has joined.
    h.state_mut().session.submit("x60").unwrap();
    run_to(&mut h, at(7, 45, 0));
    assert!(window(&h, "PLATFORM #1 Swaps"));
    let s = &h.state().session;
    assert_eq!(s.pacer().effective_accel(s.pacer().released()), 2);
}

#[test]
fn declined_or_ignored_it_shows_nothing_and_slows_nothing() {
    let mut h = desk_at(at(7, 40, 1));
    click(&mut h, "decline #1");
    assert_eq!(platform(&h, 1).status, PlatformStatus::Declined);
    assert!(!window(&h, "INVITATION"));
    h.state_mut().session.submit("x60").unwrap();
    run_to(&mut h, at(7, 45, 1));
    assert!(!window(&h, "PLATFORM #1 Swaps"));
    let s = &h.state().session;
    assert_eq!(s.pacer().effective_accel(s.pacer().released()), 60);
    assert_eq!(platform(&h, 1).phase, PlatformPhase::Open);
    // Accepting late, from the bar.
    type_line(&mut h, "join 1");
    assert!(window(&h, "PLATFORM #1 Swaps"));
    let s = &h.state().session;
    assert_eq!(s.pacer().effective_accel(s.pacer().released()), 2);
}

#[test]
fn remind_me_brings_it_back_before_the_opening() {
    let mut h = desk_at(at(7, 40, 1));
    click(&mut h, "remind #1");
    assert!(!window(&h, "INVITATION"));
    assert_eq!(platform(&h, 1).status, PlatformStatus::None);
    h.state_mut().session.submit("x10").unwrap();
    run_to(&mut h, at(7, 44, 15));
    assert!(!window(&h, "INVITATION"));
    run_to(&mut h, at(7, 44, 31));
    assert!(window(&h, "INVITATION"));
}

#[test]
fn the_keys_that_answer_a_broker_answer_an_invitation() {
    for (key, status) in [
        (Key::F2, PlatformStatus::Joined),
        (Key::F3, PlatformStatus::Declined),
    ] {
        let mut h = desk_at(at(7, 40, 1));
        for _ in 0..4 {
            h.step();
        }
        assert!(h.state().session.sim().player_checks().is_empty());
        h.key_press(key);
        h.step();
        assert_eq!(platform(&h, 1).status, status, "{key:?}");
    }
}

// ---------- live window ----------

#[test]
fn the_live_window_posts_and_pulls_and_shows_the_flash() {
    let mut h = desk_at(at(7, 44, 50));
    type_line(&mut h, "join 1");
    run_to(&mut h, at(7, 45, 0));
    let frozen = row(&h, 1, "2y").mid;
    assert!(shows(&h, &frozen.to_string()));
    click(&mut h, "buy 2y");
    assert_eq!(row(&h, 1, "2y").own, Some((Side::Buy, 10)));
    assert!(row(&h, 1, "2y").flashing);
    assert!(shows(&h, "» "));
    // A refusal is said in the bar.
    click(&mut h, "pull 2y");
    let (text, bad) = h.state().bar.message.clone().unwrap();
    assert!(bad && text.contains("rests until"), "{text}");
    run_to(&mut h, at(7, 45, 14));
    click(&mut h, "pull 2y");
    assert_eq!(row(&h, 1, "2y").own, None);
    // The size typed over, the keyboard staying in its field.
    click(&mut h, "size 3y");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.step();
    h.event(Input::Text("40".into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    click(&mut h, "sell 3y");
    let own = row(&h, 1, "3y").own;
    assert!(own.is_none_or(|(s, _)| s == Side::Sell), "{own:?}");
    let sold = -h
        .state()
        .session
        .sim()
        .player_book()
        .position(Instrument::HicpZc(Tenor::years(3).unwrap()));
    assert_eq!(own.map_or(0, |(_, mm)| mm) + sold, 40);
    click(&mut h, "leave #1");
    assert_eq!(platform(&h, 1).status, PlatformStatus::Left);
    assert!(!window(&h, "PLATFORM #1 Swaps"));
}

#[test]
fn the_window_minimises_to_the_status_line() {
    let mut h = desk_at(at(7, 44, 50));
    type_line(&mut h, "join 1");
    run_to(&mut h, at(7, 45, 5));
    click(&mut h, "minimise");
    assert!(!window(&h, "PLATFORM #1 Swaps"));
    assert!(shows(&h, "Swaps 4:5"), "the countdown stays in sight");
}

#[test]
fn a_spread_platform_posts_on_spreads() {
    let mut h = desk_at(at(7, 44, 50));
    type_line(&mut h, "join 1");
    run_to(&mut h, at(7, 45, 1));
    click(&mut h, "sell 5s10s");
    let own = row(&h, 1, "5s10s").own;
    let traded = !h.state().session.sim().player_book().trades().is_empty();
    assert!(own == Some((Side::Sell, 10)) || traded, "{own:?}");
}

// ---------- panel ----------

fn panel() -> Option<DockState<Pane>> {
    Some(DockState::new(vec![Pane::new(PaneKind::Auctions, 1)]))
}

#[test]
fn the_panel_lists_the_day_and_joins() {
    let mut h = desk_with(at(8, 26, 0), JournalTo::Off, panel());
    for text in [
        "07:45 – 07:50",
        "17:15 – 17:20",
        "swaps dark",
        "swaps flash",
        "BOARD",
    ] {
        assert!(shows(&h, text), "{text}");
    }
    click(&mut h, "list join 2");
    assert_eq!(platform(&h, 2).status, PlatformStatus::Joined);
    click(&mut h, "list leave 2");
    assert_eq!(platform(&h, 2).status, PlatformStatus::None);
}

#[test]
fn without_platforms_the_panel_says_so() {
    let without = SessionPrefs {
        platforms: false,
        ..SessionPrefs::default()
    };
    let s = open_prefs(42, JournalTo::Off, without);
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, app: &mut DeskApp| app.show(ui),
            DeskApp::new(s, panel()),
        );
    h.step();
    assert!(shows(&h, "without auction platforms"));
}

#[test]
fn an_axe_is_shown_on_the_board_and_taken_down() {
    let mut h = desk_with(at(8, 0, 0), JournalTo::Off, panel());
    type_line(&mut h, "axe 10y buy 25");
    assert!(shows(&h, "10y buyer of 25mm"));
    click(&mut h, "take down axe 1");
    assert!(h.state().session.sim().axes().is_empty());
}

// ---------- replay ----------

#[test]
fn a_session_with_platforms_is_journaled_and_replays_and_debriefs() {
    let path = tmp("platforms_ui.jsonl");
    let hash = {
        let mut s = open_prefs(42, JournalTo::At(path.clone()), prefs());
        for (t, line) in [
            (at(7, 41, 0), "join 1"),
            (at(7, 45, 30), "int 2y buy 25"),
            (at(8, 0, 0), "axe 10y sell 25"),
            (at(13, 26, 0), "join 6"),
            (at(13, 31, 0), "int #6 5s10s sell 20"),
        ] {
            play(&mut s, t, false);
            s.submit(line).unwrap();
        }
        play(&mut s, at(19, 0, 0), false);
        assert!(s.is_over());
        let mine = |t: &infl_risk::TradeRecord| t.counterparty != Party::Player;
        assert!(s.sim().player_book().trades().iter().all(mine));
        s.debrief().unwrap();
        s.finish().unwrap().1
    };
    assert!(infl_journal::read(&path).unwrap().header.platforms);
    assert_eq!(assert_replays(&path, hash), 5);
    infl_app::debrief::debrief_journal(&path, &common::scenarios(), &common::fixings()).unwrap();
}

// ---------- pictures ----------

/// Writes `target/infl-app-platform-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test platforms_ui -- --ignored`.
#[test]
#[ignore]
fn render_platforms() {
    let save = |h: &mut Desk, name: &str| {
        let out = common::root().join(format!("target/infl-app-platform-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = desk_at(at(7, 40, 1));
    save(&mut h, "invitation");
    type_line(&mut h, "join 1");
    run_to(&mut h, at(7, 45, 1));
    type_line(&mut h, "int 2y buy 25");
    type_line(&mut h, "int 5y sell 40");
    run_to(&mut h, at(7, 46, 0));
    save(&mut h, "window");
    let mut h = desk_with(at(8, 31, 0), JournalTo::Off, panel());
    type_line(&mut h, "axe 10y buy 25 @209");
    type_line(&mut h, "axe 30y sell 25");
    h.step();
    save(&mut h, "panel");
}
