//! The maths panel: lessons, calculator, exercises, and the scores it keeps.

mod common;

use common::ui::{Desk, app, app_to, click, desk_of, painted, press, shows, type_text};
use common::{Store, open, play_out, root, tmp};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::{Pane, PaneKind};
use infl_app::prefs::{Density, Theme as Colours};
use infl_app::session::JournalTo;
use infl_app::store::{MATHS_KEY, Saved};
use infl_guide::maths::{Answer, Exercise, MathsText, Theme};
use infl_sim::player_commands;

const SIZE: [f32; 2] = [1000.0, 1400.0];

fn panel(a: DeskApp) -> Desk {
    panel_of(a, SIZE)
}

fn panel_of(mut a: DeskApp, size: [f32; 2]) -> Desk {
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Maths,
        1,
    )])));
    let mut h = desk_of(a, size);
    h.run_steps(3);
    h
}

fn text_fields(h: &Desk) -> usize {
    h.query_all_by_role(Role::TextInput).count()
}

/// Types into the field called `label`, and leaves it with Enter.
fn fill(h: &mut Desk, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    h.run_steps(2);
    type_text(h, text);
    press(h, Key::Enter);
}

fn texts(h: &Desk) -> String {
    painted(h).join(" ")
}

#[test]
fn the_lessons_use_the_live_market() {
    let h = &mut panel(app());
    assert!(shows(h, "LEÇONS") && texts(h).contains("L'inflation et l'indice"));
    click(h, "Taux zéro-coupon");
    assert!(texts(h).contains("Le taux zéro-coupon"));
    // The market is live: no example, and the 10y it shows is the one of the screen.
    assert!(!texts(h).contains("chiffres d'exemple"));
    let mid = h.state_mut().session.with_tutor(|_, v| {
        let ten = infl_core::Instrument::HicpZc("10y".parse().unwrap());
        let (b, o) = v.touch[&ten];
        (b.as_bp() + o.as_bp()) / 2.0
    });
    click(h, "étape suivante");
    assert!(texts(h).contains(&format!("{mid:.3}")), "{mid}");
    click(h, "Spread");
    assert!(texts(h).contains("taux du 30y moins celui du 10y"));
    click(h, "étape suivante");
    assert!(texts(h).contains("30y acheté, 10y vendu"));
    for _ in 0..2 {
        click(h, "étape suivante");
    }
    assert!(texts(h).contains("millions sont entiers"));
    click(h, "étape précédente");
    assert!(texts(h).contains("même DV01"));
}

#[test]
fn an_empty_screen_shows_an_example_and_says_so() {
    let mut s = open(11, JournalTo::Off);
    s.submit("x1").unwrap();
    let h = panel(DeskApp::new(s, None));
    assert!(texts(&h).contains("chiffres d'exemple"));
}

#[test]
fn the_calculator_shows_what_two_prices_imply() {
    let h = &mut panel(app());
    click(h, "CALCULATEUR");
    fill(h, "premier prix", "10y 210/212");
    fill(h, "second prix", "10s30s 13/15");
    let all = texts(h);
    for part in ["30y", "223.000", "227.000", "vends 10s30s à 13.000"] {
        assert!(all.contains(part), "`{part}` not in {all}");
    }
    fill(h, "second prix", "10s30s 1x");
    assert!(texts(h).contains("illisible"), "{}", texts(h));
}

/// The answer, typed or pressed, is counted once and kept with the settings.
#[test]
fn a_right_answer_is_counted_and_kept() {
    let h = &mut panel(app());
    click(h, "EXERCICES");
    let theme = Theme::Implied;
    click(h, "Implicite");
    let e = Exercise::draw(theme, 1, 0, &MathsText::french());
    assert!(texts(h).contains(&e.question), "{}", e.question);
    assert!(!texts(h).contains(&e.solution) && !texts(h).contains(&e.hint));
    fill(h, "ta réponse", &e.shown());
    assert!(texts(h).contains("juste"), "{}", texts(h));
    let score = h.state().maths.score(theme);
    assert_eq!((score.seen, score.right, score.run), (1, 1, 1));
    // Enter again counts nothing more.
    press(h, Key::Enter);
    assert_eq!(h.state().maths.score(theme).seen, 1);
    let mut s = Store::default();
    h.state().store(&mut s);
    assert!(s.0.contains_key(MATHS_KEY));
    let again = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&s));
    assert_eq!(again.maths, h.state().maths);
}

#[test]
fn a_wrong_answer_shows_the_hint_and_the_second_try_is_not_a_first_one() {
    let h = &mut panel(app());
    click(h, "EXERCICES");
    let theme = Theme::Spread;
    click(h, "Spread");
    let e = Exercise::draw(theme, 1, 0, &MathsText::french());
    fill(h, "ta réponse", "9999");
    assert!(texts(h).contains(&e.hint));
    let score = h.state().maths.score(theme);
    assert_eq!((score.seen, score.right, score.run), (1, 0, 0));
    fill(h, "ta réponse", &e.shown());
    assert!(texts(h).contains("juste"));
    assert_eq!(h.state().maths.score(theme).run, 0, "not a first try");
    assert_eq!(h.state().maths.score(theme).seen, 1);
    click(h, "exercice suivant");
    let next = Exercise::draw(theme, 1, 1, &MathsText::french());
    assert!(texts(h).contains(&next.question));
}

#[test]
fn the_solution_is_there_to_read_and_costs_the_row() {
    let h = &mut panel(app());
    click(h, "EXERCICES");
    let theme = Theme::Zc;
    click(h, "Taux zéro-coupon");
    let e = Exercise::draw(theme, 1, 0, &MathsText::french());
    click(h, "solution");
    assert!(texts(h).contains(&e.solution));
    fill(h, "ta réponse", &e.shown());
    let score = h.state().maths.score(theme);
    assert_eq!((score.seen, score.right, score.run), (1, 1, 0), "helped");
}

/// Choices are buttons, and the five themes are mastered without a hint.
#[test]
fn a_theme_is_mastered_by_five_first_tries_in_a_row() {
    let h = &mut panel(app());
    click(h, "EXERCICES");
    click(h, "Côtés");
    let theme = Theme::Sides;
    let text = MathsText::french();
    for n in 0..5 {
        let e = Exercise::draw(theme, 1, n, &text);
        let Answer::Choice { options, right } = &e.answer else {
            panic!()
        };
        click(h, &options[*right]);
        assert!(texts(h).contains("juste"), "{n}");
        if n < 4 {
            click(h, "exercice suivant");
        }
    }
    assert!(h.state().maths.mastered(theme) && texts(h).contains("maîtrisé"));
}

/// Every lesson and every theme is in sight in a narrow panel.
#[test]
fn the_lists_wrap_in_a_narrow_panel() {
    let mut a = app();
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Maths,
        1,
    )])));
    let h = &mut desk_of(a, [480.0, 1000.0]);
    h.run_steps(3);
    let text = MathsText::french();
    for tab in ["LEÇONS", "EXERCICES"] {
        click(h, tab);
        for theme in Theme::ALL {
            let label = &text.lesson(theme).short;
            let r = h.get_by_role_and_label(Role::Button, label).rect();
            assert!(r.right() <= 480.0 && r.height() < 60.0, "{label}: {r:?}");
        }
    }
}

/// The command bar keeps the keyboard for the rest: the field takes it only while it is used.
#[test]
fn the_fields_take_the_keyboard_only_while_they_are_in_use() {
    let h = &mut panel(app());
    click(h, "CALCULATEUR");
    assert_eq!(text_fields(h), 3, "the bar and two fields");
    type_text(h, "x");
    assert_eq!(h.state().bar.input, "x");
}

/// The panel gives no command: the journal has none of the player's.
#[test]
fn the_panel_writes_nothing() {
    let path = tmp("maths_panel.jsonl");
    let h = &mut panel(app_to(JournalTo::At(path.clone())));
    click(h, "EXERCICES");
    click(h, "Côtés");
    click(h, "indice");
    click(h, "CALCULATEUR");
    fill(h, "premier prix", "10y 210");
    play_out(&mut h.state_mut().session, false);
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(player_commands(&j.events).is_empty());
}

/// Pictures to look at: `target/maths-{lesson,calc,exercise}-<w>x<h>.png`, at the desk's two
/// reference sizes (renders on wgpu).
#[test]
#[ignore = "writes pictures"]
fn pictures() {
    let dir = root().join("target");
    for size in [[1600.0, 950.0], [900.0, 600.0]] {
        for (name, theme, tab, themes) in [
            ("lesson", Colours::Dark, "LEÇONS", "Spread"),
            ("calc", Colours::Light, "CALCULATEUR", ""),
            ("exercise", Colours::Dark, "EXERCICES", "Implicite"),
        ] {
            let mut a = app();
            a.prefs.theme = theme;
            a.prefs.density = Density::Normal;
            let h = &mut panel_of(a, size);
            click(h, tab);
            if !themes.is_empty() {
                click(h, themes);
            }
            if name == "lesson" {
                // The list names the lesson short; its page carries the title.
                h.get_by_label("Le spread et ses deux jambes");
            }
            if name == "calc" {
                fill(h, "premier prix", "10y 210/212");
                fill(h, "second prix", "10s30s 13/15");
            }
            h.run_steps(3);
            let file = format!("maths-{name}-{}x{}.png", size[0], size[1]);
            h.render().unwrap().save(dir.join(file)).unwrap();
        }
    }
}

/// The lesson list by part, four lessons and two exercises of the book, at the desk's two
/// reference sizes. Writes `target/maths-{book,exercise}-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test maths_panel book_lessons -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn book_lessons_at_two_sizes() {
    let dir = root().join("target");
    for size in [[1600.0, 950.0], [900.0, 600.0]] {
        for (lesson, steps) in [
            ("Réel", 3),
            ("Carry indexée", 2),
            ("Zéro/pair", 1),
            ("Saison", 2),
        ] {
            let mut a = app();
            a.prefs.density = Density::Normal;
            a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
                PaneKind::Maths,
                1,
            )])));
            let h = &mut desk_of(a, size);
            h.run_steps(3);
            click(h, lesson);
            for _ in 0..steps {
                click(h, "étape suivante");
            }
            h.run_steps(3);
            let file = lesson.replace('/', "-");
            let name = format!("maths-book-{file}-{}x{}.png", size[0], size[1]);
            h.render().unwrap().save(dir.join(name)).unwrap();
        }
        // Two exercises of the book, their solution open.
        for theme in ["Carry indexée", "Saison"] {
            let mut a = app();
            a.prefs.density = Density::Normal;
            a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
                PaneKind::Maths,
                1,
            )])));
            let h = &mut desk_of(a, size);
            h.run_steps(3);
            click(h, "EXERCICES");
            h.run_steps(2);
            click(h, theme);
            h.run_steps(2);
            click(h, "solution");
            h.run_steps(3);
            let name = format!("maths-exercise-{theme}-{}x{}.png", size[0], size[1]);
            h.render().unwrap().save(dir.join(name)).unwrap();
        }
    }
}
