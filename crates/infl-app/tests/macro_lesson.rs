//! The lesson `macro` on the training day of synthetic prints (`scenarios/2026-03-03-training`),
//! with `macro` ticked, played in the desk as a player would: the card and the preview of the DE
//! flash at 10:00, the front cut, the print, the EA flash read across, the debrief.

mod common;

use common::ui::{Desk, click, desk_of, shows, type_line};
use common::{assert_replays, fixings, play, play_out, root, scenarios, tmp};
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::game::{GameApp, Opener, Screen};
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_app::start::DayPlan;
use infl_app::store::Saved;
use infl_app::tutor::Show;
use infl_guide::Tutorial;
use infl_voice::{Lang, Persona};

const TRAINING: &str = "2026-03-03-training";
const NOTE: &str = "training day, synthetic prints";

fn training(journal: JournalTo) -> Session {
    session(TRAINING, true, journal)
}

/// `day` opened with `macro` ticked or not.
fn session(day: &str, macro_prints: bool, journal: JournalTo) -> Session {
    let prefs = SessionPrefs {
        macro_prints,
        ..SessionPrefs::default()
    };
    let persona = Persona::plain(Lang::Fr);
    let fixings = fixings();
    Session::open_with(
        &scenarios(),
        day,
        &fixings,
        Some(11),
        journal,
        persona,
        prefs,
    )
    .unwrap()
}

fn now(h: &Desk) -> Option<&'static str> {
    h.state().session.tutor().guide().step().map(|s| s.id)
}

/// The market played to `t` at ×60, then held at ×1 for the frames of the desk.
fn to(h: &mut Desk, t: &str) {
    let s = &mut h.state_mut().session;
    play(s, t.parse().unwrap(), false);
    s.submit("x1").unwrap();
    h.run_steps(3);
}

/// Puts the panel of `kind` in front, as a click on its tab, or opens it.
fn front(h: &mut Desk, kind: PaneKind) {
    let name = kind.name();
    let app = h.state_mut();
    match app.dock.find_tab_from(|p| p.kind.name() == name) {
        Some(path) => drop(app.dock.set_active_tab(path)),
        None => drop(app.open(kind)),
    }
    h.run_steps(3);
}

/// Opens the card of the macro panel's row whose label starts with `row`, the panel in front
/// and the card open before closed, as it hides the list.
fn open_card(h: &mut Desk, row: &str) {
    if shows(h, "close the card") {
        click(h, "close the card");
    }
    front(h, PaneKind::Macro);
    let label = h
        .query_all_by_label_contains(row)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with(row))
        .unwrap_or_else(|| panic!("no row `{row}`"));
    // A player clicks a still screen: the panel just put in front may still settle a frame.
    for _ in 0..10 {
        let before = h.get_by_label(&label).rect();
        h.step();
        if h.get_by_label(&label).rect() == before {
            break;
        }
    }
    h.get_by_label(&label).click();
    h.run_steps(3);
}

/// The lesson from 09:40 to the debrief, `shot` called on each step with what it talks about on
/// screen, then the journal.
fn walk(size: [f32; 2], journal: JournalTo, mut shot: impl FnMut(&mut Desk, &str)) -> Desk {
    let mut s = training(journal);
    play(&mut s, "09:40".parse().unwrap(), false);
    s.submit("x1").unwrap();
    // Long the front, over what the head of desk accepts before a print.
    s.submit("lift 5y 25").unwrap();
    s.submit("lift 5y 25").unwrap();
    let mut a = DeskApp::new(s, None);
    a.tips.show = Show::Off;
    // Where the lessons are listed. In a small window its dock leaves the macro panel three
    // lines, too few for a card: there the player keeps the lesson's panels as tabs.
    a.switch_workspace("Tutorial");
    if size[1] < 900.0 {
        let kinds = [
            PaneKind::Guide,
            PaneKind::Macro,
            PaneKind::news(),
            PaneKind::Risk,
            PaneKind::Runs,
        ];
        let panes = (1..).zip(kinds).map(|(id, k)| Pane::new(k, id)).collect();
        a.arrange(Layout::docked(Area::tabs(panes)));
    }
    let mut h = desk_of(a, size);
    front(&mut h, PaneKind::Guide);
    click(&mut h, "commencer Un chiffre macro et le marché");
    assert!(shows(&h, NOTE), "the header names a training day");

    assert_eq!(now(&h), Some("macro.carte"));
    // The card of a later print is not the one the step asks for.
    open_card(&mut h, "11:00 EA HICP flash");
    assert_eq!(now(&h), Some("macro.carte"), "not the next print's card");
    click(&mut h, "close the card");
    shot(&mut h, "1-carte");
    open_card(&mut h, "10:00 DE");
    assert!(shows(&h, "move per +1 sd: 1y"), "the card before the print");
    shot(&mut h, "1b-carte-ouverte");

    assert_eq!(now(&h), Some("macro.fil"), "the next print's card read");
    front(&mut h, PaneKind::news());
    shot(&mut h, "2-fil");
    click(&mut h, "ouvrir NEWS");

    assert_eq!(now(&h), Some("macro.couper"));
    front(&mut h, PaneKind::Risk);
    shot(&mut h, "3-couper");
    h.state_mut().session.submit("hit 5y 25").unwrap();
    h.state_mut().session.submit("hit 5y 25").unwrap();
    h.run_steps(3);

    assert_eq!(now(&h), Some("macro.sortie"));
    to(&mut h, "09:59:50");
    front(&mut h, PaneKind::Runs);
    shot(&mut h, "4-sortie");
    to(&mut h, "10:01");

    assert_eq!(now(&h), Some("macro.lire"));
    open_card(&mut h, "10:00 DE");
    assert!(shows(&h, " sd"), "the surprise in sd once out");
    shot(&mut h, "5-lire");
    click(&mut h, "suite");

    assert_eq!(now(&h), Some("macro.read_across"));
    to(&mut h, "11:01");
    open_card(&mut h, "11:00 EA HICP flash");
    assert!(
        shows(&h, "effective consensus"),
        "the DE and IT flashes read across"
    );
    shot(&mut h, "6-read_across");
    click(&mut h, "suite");

    assert_eq!(now(&h), Some("macro.debrief"));
    shot(&mut h, "7-debrief");
    play_out(&mut h.state_mut().session, false);
    h.run_steps(3);
    type_line(&mut h, "debrief");
    assert_eq!(now(&h), None, "the lesson is over");
    assert!(shows(&h, "MACRO PRINTS"));
    // The flash of the day is made up: its line against the open does not say it printed.
    assert!(
        shows(&h, "synthetic HICP all items"),
        "the flash is said synthetic"
    );
    assert!(!shows(&h, "printed"), "no synthetic figure said printed");
    shot(&mut h, "8-bilan");
    h
}

type Game = egui_kittest::Harness<'static, GameApp>;

/// The game on the training day, as `infl-app 2026-03-03-training` opens it.
fn game(saved: Saved) -> Game {
    let opener: Opener = Box::new(|seed, mut setup| {
        // As the app's opener (`main.rs`).
        setup.fr_fixings = common::fr_fixings();
        let persona = Persona::plain(Lang::Fr);
        let to = JournalTo::Off;
        Session::open_game(
            &scenarios(),
            TRAINING,
            &fixings(),
            Some(seed),
            to,
            persona,
            setup,
        )
    });
    let day = DayPlan::load(&scenarios(), TRAINING, &fixings(), Some(5)).unwrap();
    let g = GameApp::new(opener, day, saved, &egui::Context::default());
    let mut h = egui_kittest::Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(0.001)
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, g: &mut GameApp| {
                g.show(ui);
            },
            g,
        );
    h.run_steps(2);
    h
}

/// The first-run tutorial has a chapter on the EA flash, which the training day has only in its
/// macro prints: it is played on its own day, 3 March, whatever day the game was opened on.
#[test]
fn the_tutorial_opened_on_the_training_day_is_played_on_its_own_day() {
    let mut h = game(Saved::default());
    h.get_by_label("START THE TUTORIAL").click();
    h.run_steps(8);
    let Screen::Desk(desk) = &h.state().screen else {
        panic!("not on the desk")
    };
    assert_eq!(desk.session.scenario().id, common::DAY);
    assert!(!desk.session.scenario().prints.is_empty(), "its flash");
}

/// With « macro prints » ticked the training day has its EA flash at 11:00: the start screen
/// offers the part around it, not around the first macro print (the 08:00 PMI).
#[test]
fn the_flash_of_the_training_day_is_offered_with_its_macro_prints() {
    for (ticked, offered) in [(true, Some("The flash  10:30 - 12:00")), (false, None)] {
        let mut saved = Saved::default();
        saved.tutorial = Tutorial::Skipped;
        saved.session.macro_prints = ticked;
        let h = game(saved);
        let flash = h
            .query_all_by_label_contains("The flash")
            .filter_map(|n| n.accesskit_node().label())
            .next();
        assert_eq!(flash.as_deref(), offered, "ticked: {ticked}");
    }
}

#[test]
fn the_training_day_is_named_one_before_it_is_played() {
    let d = DayPlan::load(&scenarios(), TRAINING, &fixings(), Some(11)).unwrap();
    assert_eq!(d.note, format!("  {NOTE}"));
    let shipped = DayPlan::load(&scenarios(), common::DAY, &fixings(), Some(11)).unwrap();
    assert_eq!(shipped.note, "");
}

/// Without the macro prints of the training day there is nothing for the lesson to watch (3 March's
/// `macro.toml` has none): the GUIDE says where it is played and does not begin it.
#[test]
fn the_macro_lesson_is_not_begun_without_the_macro_prints() {
    for (day, macro_prints) in [(TRAINING, false), (common::DAY, false), (common::DAY, true)] {
        let mut a = DeskApp::new(session(day, macro_prints, JournalTo::Off), None);
        a.tips.show = Show::Off;
        a.switch_workspace("Tutorial");
        let mut h = desk_of(a, [1600.0, 950.0]);
        front(&mut h, PaneKind::Guide);
        assert!(
            shows(&h, &format!("à jouer sur la journée {TRAINING}")),
            "{day}: the GUIDE names the day and the option"
        );
        click(&mut h, "commencer Un chiffre macro et le marché");
        assert_eq!(now(&h), None, "{day}: the lesson is not begun");
        click(&mut h, "commencer Lire l'écran");
        assert!(now(&h).is_some(), "{day}: another lesson still begins");
    }
}

/// The training day with `macro` ticked, played to `t`, on the Tutorial workspace with its GUIDE
/// in front.
fn guide_at(t: &str) -> Desk {
    let mut s = training(JournalTo::Off);
    play(&mut s, t.parse().unwrap(), false);
    s.submit("x1").unwrap();
    let mut a = DeskApp::new(s, None);
    a.tips.show = Show::Off;
    a.switch_workspace("Tutorial");
    let mut h = desk_of(a, [1600.0, 950.0]);
    front(&mut h, PaneKind::Guide);
    h
}

/// After the last print (17:00) there is no card to open: the GUIDE says it is too late and
/// does not begin the lesson.
#[test]
fn the_macro_lesson_is_not_begun_after_the_last_print() {
    let mut h = guide_at("17:30");
    assert!(
        shows(&h, "trop tard dans la journée pour cette leçon"),
        "the GUIDE says why"
    );
    click(&mut h, "commencer Un chiffre macro et le marché");
    assert_eq!(now(&h), None, "the lesson is not begun");
}

/// Begun at 15:30 the next print is EIA crude stocks, whose card moves the Brent, not the curve
/// itself: the steps that read the card say so.
#[test]
fn the_card_steps_hold_for_a_print_that_moves_oil() {
    let mut h = guide_at("15:30");
    click(&mut h, "commencer Un chiffre macro et le marché");
    assert_eq!(now(&h), Some("macro.carte"));
    assert!(
        shows(&h, "Pour les stocks de brut, c'est le Brent"),
        "the step"
    );
    open_card(&mut h, "16:00 US");
    assert!(shows(&h, "move per +1 sd: Brent"), "the card");
    assert_eq!(now(&h), Some("macro.fil"));
    click(&mut h, "ouvrir NEWS");
    // Flat: the front is within what the head of desk accepts.
    assert_eq!(now(&h), Some("macro.sortie"));
    to(&mut h, "16:01");
    assert_eq!(now(&h), Some("macro.lire"));
    assert!(
        shows(&h, "pour les stocks de brut, celui du Brent"),
        "the step"
    );
}

/// The print the card step asked for, let pass: what was for before it is too late, and the
/// lesson goes on with that print, as the flash lesson does.
#[test]
fn a_print_let_pass_on_the_card_step_moves_the_lesson_on() {
    let mut h = guide_at("09:40");
    click(&mut h, "commencer Un chiffre macro et le marché");
    assert_eq!(now(&h), Some("macro.carte"));
    to(&mut h, "10:01");
    assert_eq!(now(&h), Some("macro.lire"), "not stuck on the card");
}

#[test]
fn the_macro_lesson_is_played_on_the_training_day_and_replays() {
    let path = tmp("macro_lesson.jsonl");
    let mut h = walk([1600.0, 950.0], JournalTo::At(path), |_, _| {});
    let (path, hash) = h.state_mut().session.finish().expect("journaled");
    assert!(assert_replays(&path, hash) >= 2);
}

/// Writes `target/infl-app-macro-lesson-<step>-<size>.png`, one per step at 1600x950 and
/// 900x600. Needs a GPU adapter. Run:
/// `cargo test -p infl-app --test macro_lesson -- --ignored macro_lesson_pictures`.
#[test]
#[ignore = "needs a GPU adapter"]
fn macro_lesson_pictures() {
    for size in [[1600.0_f32, 950.0], [900.0, 600.0]] {
        walk(size, JournalTo::Off, |h, step| {
            let out = root().join(format!(
                "target/infl-app-macro-lesson-{step}-{}x{}.png",
                size[0], size[1]
            ));
            h.render().expect("wgpu render").save(&out).unwrap();
            println!("wrote {}", out.display());
        });
    }
}
