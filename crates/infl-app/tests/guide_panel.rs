//! The guide panel and its workspace.

mod common;

use common::ui::{Desk, app_to, click, desk_of, painted, press, shows, type_line, type_text};
use common::{Store, open, open_prefs, play, play_out, root, tmp};
use egui::{Key, Rect, Shape, Vec2};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout, Preset};
use infl_app::panels::{Pane, PaneKind};
use infl_app::prefs::Theme;
use infl_app::session::{JournalTo, SessionPrefs};
use infl_app::store::{DOCK_KEY, Saved};
use infl_app::tutor::Show;
use infl_core::SimTime;
use infl_guide::LESSONS;

const SIZE: [f32; 2] = [1600.0, 950.0];

fn kinds(l: &Layout) -> Vec<&'static str> {
    let (dock, _) = l.build();
    dock.iter_all_tabs().map(|(_, p)| p.kind.name()).collect()
}

/// The Tutorial workspace at 08:00, without tips.
fn tutorial() -> DeskApp {
    let mut a = app_to(JournalTo::Off);
    a.tips.show = Show::Off;
    a.switch_workspace("Tutorial");
    a
}

/// The guide alone, tall enough for all of it.
fn alone(mut a: DeskApp) -> Desk {
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Guide,
        1,
    )])));
    desk_of(a, [1000.0, 4000.0])
}

#[test]
fn it_is_open_in_the_tutorial_workspace_only() {
    for p in Preset::ALL {
        let guides = kinds(&p.layout(5)).into_iter().filter(|k| *k == "GUIDE");
        assert_eq!(
            guides.count(),
            usize::from(p == Preset::Tutorial),
            "{}",
            p.name()
        );
    }
    let a = DeskApp::new(open(11, JournalTo::Off), None);
    assert!(!kinds(&a.layout()).contains(&"GUIDE"), "nor at the start");
    let mut h = desk_of(tutorial(), SIZE);
    h.run_steps(2);
    assert!(shows(&h, "LEÇONS") || painted(&h).iter().any(|t| t == "LEÇONS"));
}

// The numbers of the shortcuts were given to the player's own before the tutorial came.
#[test]
fn the_shortcuts_of_the_workspaces_go_where_they_went() {
    let mut a = DeskApp::new(open(11, JournalTo::Off), None);
    a.save_workspace_as("Morning").unwrap();
    assert_eq!(
        a.workspaces.names(),
        ["Market making", "Risk", "Broker", "Tutorial", "Morning"]
    );
    assert_eq!(
        a.workspaces.numbered(),
        ["Market making", "Risk", "Broker", "Morning"]
    );
}

#[test]
fn old_layouts_still_load_and_one_with_a_guide_comes_back() {
    // As the version before wrote it.
    let old = r#"{"dock":{"Split":{"dir":"Right","fraction":0.6,"first":{"Tabs":{"panes":[{"kind":"Runs","id":1},{"kind":{"Idb":{"pillar":4}},"id":2}],"active":1}},"second":{"Tabs":{"panes":[{"kind":"Risk","id":3}],"active":0}}}},"windows":[]}"#;
    let mut s = Store::default();
    s.0.insert(DOCK_KEY.into(), old.into());
    let a = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&s));
    assert!(a.bar.message.is_none(), "{:?}", a.bar.message);
    assert_eq!(kinds(&a.layout()), ["RUNS / CURVE", "IDB", "RISK"]);
    assert_eq!(a.tips.show, Show::All);
    let a = tutorial();
    let mut s = Store::default();
    a.store(&mut s);
    let again = DeskApp::restored(open(11, JournalTo::Off), Saved::load(&s));
    assert!(again.bar.message.is_none());
    assert_eq!(again.workspaces.current(), "Tutorial");
    assert_eq!(again.layout(), a.layout());
}

#[test]
fn a_lesson_is_played_with_the_buttons() {
    let mut h = alone(tutorial());
    assert!(shows(&h, "Aucune leçon en cours"));
    click(&mut h, "commencer Lire l'écran");
    assert!(shows(&h, "étape 1 sur 5") && shows(&h, "Mots :"));
    click(&mut h, "suite");
    assert!(shows(&h, "étape 2 sur 5"));
    // A view to open: the panel comes, and the step is done.
    let runs = |h: &Desk| kinds(&h.state().layout()).contains(&"RUNS / CURVE");
    assert!(!runs(&h));
    click(&mut h, "ouvrir l'écran");
    assert!(runs(&h));
    let step = h.state().session.tutor().guide().step().unwrap();
    assert_eq!(step.id, "ecran.mine");
    // By a trade.
    h.state_mut()
        .arrange(Layout::docked(Area::tabs(vec![Pane::new(
            PaneKind::Guide,
            1,
        )])));
    h.run_steps(2);
    type_line(&mut h, "mine 10y 10");
    h.run_steps(2);
    assert!(shows(&h, "étape 4 sur 5") && shows(&h, "fait"));
    click(&mut h, "passer");
    assert!(shows(&h, "étape 5 sur 5") && shows(&h, "étape passée"));
    click(&mut h, "suite");
    assert!(shows(&h, "des étapes manquent") && shows(&h, "Aucune leçon en cours"));
    click(&mut h, "commencer Le flash HICP");
    assert!(shows(&h, "étape 1 sur 7"));
    click(&mut h, "quitter");
    assert!(shows(&h, "Leçon quittée : Le flash HICP."));
    assert!(h.state().session.tutor().guide().step().is_none());
}

#[test]
fn a_lesson_done_is_marked_and_can_be_played_again() {
    let mut h = alone(tutorial());
    click(&mut h, "commencer Carry et fixings");
    for _ in 0..3 {
        click(&mut h, "suite");
    }
    assert!(shows(&h, "étape 4 sur 4"));
    click(&mut h, "ouvrir le glossaire");
    assert!(shows(&h, "Leçon terminée : Carry et fixings."));
    assert!(shows(&h, "x Carry et fixings"));
    click(&mut h, "refaire Carry et fixings");
    assert!(shows(&h, "étape 1 sur 4"));
}

#[test]
fn the_list_has_every_lesson_and_says_which_wait_for_the_brokers() {
    let h = alone(tutorial());
    for l in LESSONS {
        let title = &h.state().session.tutor().content().lesson(l).title;
        assert!(shows(&h, title), "{title}");
    }
    assert!(!shows(&h, "quand les courtiers seront actifs"), "they are");
    let prefs = SessionPrefs {
        brokers: false,
        ..SessionPrefs::default()
    };
    let h = alone(DeskApp::new(open_prefs(11, JournalTo::Off, prefs), None));
    assert!(shows(&h, "quand les courtiers seront actifs"));
}

#[test]
fn a_hint_comes_after_a_while() {
    let mut h = alone(tutorial());
    click(&mut h, "commencer Lire l'écran");
    assert!(!shows(&h, "Indice"));
    let s = &mut h.state_mut().session;
    play(s, SimTime::from_hms(8, 3, 0), false);
    s.submit("x1").unwrap();
    h.run_steps(2);
    assert!(shows(&h, "Indice : Lis, puis clique sur « suite »."));
    // Of that step only.
    click(&mut h, "suite");
    assert!(!shows(&h, "Indice"));
}

#[test]
fn the_goals_have_their_points_and_the_score_comes_after_the_close() {
    let mut h = alone(tutorial());
    for name in [
        "Coter juste : 0 points sur 35",
        "Tenir son risque",
        "Gagner par ses prix",
        "Finir dans le vert",
    ] {
        assert!(shows(&h, name), "{name}");
    }
    assert!(shows(&h, "La note vient après la clôture") && !shows(&h, "Note :"));
    play_out(&mut h.state_mut().session, false);
    h.run_steps(3);
    assert!(shows(&h, "Note : 0 sur 100."));
}

#[test]
fn the_glossary_is_searched_without_the_command_bar_losing_its_line() {
    let mut h = alone(tutorial());
    type_text(&mut h, "bid 10y ");
    click(&mut h, "chercher un mot");
    type_text(&mut h, "cover");
    h.run_steps(2);
    assert!(shows(&h, "Le deuxième meilleur prix d'une RFQ"));
    assert!(!shows(&h, "L'indice des prix harmonisé"));
    assert_eq!(h.state().bar.input, "bid 10y ");
    type_text(&mut h, "zzz");
    h.run_steps(2);
    assert!(shows(&h, "Rien pour « coverzzz »."));
    // Escape gives the keyboard back to the bar.
    press(&mut h, Key::Escape);
    h.run_steps(2);
    type_text(&mut h, "190");
    assert_eq!(h.state().bar.input, "bid 10y 190");
}

// A shortcut is not for the one who types a word.
#[test]
fn a_shortcut_pressed_while_searching_does_nothing() {
    let mut h = alone(tutorial());
    click(&mut h, "chercher un mot");
    let paused = |h: &Desk| h.state().session.pacer().paused();
    let before = paused(&h);
    press(&mut h, Key::F8);
    assert_eq!(paused(&h), before);
}

/// The same lines at the same times, with the guide open and used, tips on; or neither.
fn journal(name: &str, tutored: bool) -> (Vec<u8>, u64) {
    let mut a = app_to(JournalTo::At(tmp(name)));
    a.tips.show = if tutored { Show::All } else { Show::Off };
    if tutored {
        a.switch_workspace("Tutorial");
    }
    let mut h = desk_of(a, SIZE);
    let mut t = SimTime::from_hms(8, 0, 0);
    let mut cards = 0;
    for (n, line) in [
        "lift 10y 25",
        "lift 10y 25",
        "bid 5y 190 10",
        "lift 10y 25",
        "hit 5s10s 10",
        "cxl all",
    ]
    .into_iter()
    .enumerate()
    {
        t = t.plus(3 * SimTime::MINUTE);
        let s = &mut h.state_mut().session;
        play(s, t, false);
        s.submit("x1").unwrap();
        h.run_steps(6);
        if tutored {
            if h.state().tip.rect().is_some() {
                cards += 1;
                click(&mut h, ["compris", "plus jamais"][n % 2]);
            }
            let lesson = &LESSONS[n % LESSONS.len()];
            let s = &mut h.state_mut().session;
            s.with_tutor(|t, v| t.begin(lesson, v));
            h.run_steps(2);
            for label in ["suite", "passer", "quitter"] {
                if h.query_by_label(label).is_some() {
                    click(&mut h, label);
                }
            }
        }
        h.state_mut().session.submit(line).unwrap();
    }
    assert!(!tutored || cards > 0, "no card to answer");
    // Frames move the market of one a little more than of the other: to the same time.
    let s = &mut h.state_mut().session;
    play(s, t.plus(SimTime::MINUTE), false);
    let (path, hash) = s.finish().unwrap();
    (std::fs::read(path).unwrap(), hash)
}

#[test]
fn the_journal_is_the_same_with_the_guide_open_and_the_tips_answered() {
    let plain = journal("guide-off.jsonl", false);
    let used = journal("guide-on.jsonl", true);
    // Not assert_eq: never print a journal.
    assert_eq!(plain.1, used.1);
    assert!(plain.0 == used.0);
}

/// Every text painted in `area` across, with its clip.
fn texts(h: &Desk, area: Rect) -> Vec<(String, Rect, Rect, bool)> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<(String, Rect, Rect, bool)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.job.text.clone(), rect, clip, t.galley.elided));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    let mine = |clip: &Rect| area.expand(1.0).contains_rect(*clip);
    out.retain(|(_, r, clip, _)| area.contains(r.center()) && mine(clip));
    out
}

#[test]
fn nothing_of_it_is_cut() {
    let mut h = desk_of(tutorial(), SIZE);
    click(&mut h, "commencer Lire l'écran");
    for size in [[1280.0, 800.0], [1600.0, 950.0]] {
        h.set_size(Vec2::from(size));
        for font in [10.0, 13.0, 22.0] {
            for theme in Theme::ALL {
                let prefs = &mut h.state_mut().prefs;
                (prefs.font_size, prefs.theme) = (font, theme);
                h.run_steps(4);
                let leaves = h.state().dock.main_surface().iter();
                let mut leaves = leaves.filter_map(|n| n.get_leaf());
                let guide = leaves
                    .find(|l| l.tabs[l.active.0].kind == PaneKind::Guide)
                    .unwrap()
                    .viewport;
                let all = texts(&h, guide);
                assert!(all.len() >= 5, "{}", all.len());
                for (text, at, clip, elided) in all {
                    let cut = at.left() < clip.left() - 1.0 || at.right() > clip.right() + 1.0;
                    assert!(
                        !cut && !elided,
                        "{size:?} {font} {theme:?}: {text} {at:?} in {clip:?}"
                    );
                }
            }
        }
    }
}

/// Writes `target/infl-app-guide-*.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test guide_panel -- --ignored`.
#[test]
#[ignore]
fn render_guide() {
    let save = |h: &mut Desk, name: &str| {
        let out = root().join(format!("target/infl-app-guide-{name}.png"));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    };
    let mut h = desk_of(tutorial(), SIZE);
    click(&mut h, "commencer Coter un client");
    click(&mut h, "suite");
    for (theme, name) in [
        (Theme::Dark, "dark"),
        (Theme::Light, "light"),
        (Theme::HighContrast, "contrast"),
    ] {
        h.state_mut().prefs.theme = theme;
        h.run_steps(4);
        save(&mut h, name);
    }
    h.set_size(Vec2::new(1280.0, 800.0));
    for font in [10.0, 22.0] {
        h.state_mut().prefs.font_size = font;
        h.run_steps(4);
        save(&mut h, &format!("font-{font}"));
    }
    let mut h = alone(tutorial());
    h.set_size(Vec2::new(900.0, 1900.0));
    h.run_steps(3);
    save(&mut h, "alone");
}
