//! News wire, instrument sheets, matrix and the cards of the macro calendar: what they show at
//! a time, and that a source opens on a click only. Pictures go to `target/`.

mod common;

use common::{DAY, fixings, open, open_prefs, play, scenarios};
use egui::OutputCommand;
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::app::DeskApp;
use infl_app::panels::matrix::{Against, Figure, MatrixView, Step, Window};
use infl_app::panels::news::NewsView;
use infl_app::panels::sheet::SheetView;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session, SessionPrefs};
use infl_core::SimTime;
use infl_data::wire::Lang;
use infl_sim::hash_events;

type Desk = Harness<'static, DeskApp>;

fn at(time: &str) -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, time.parse().unwrap(), false);
    s
}

fn panel(session: Session, kind: PaneKind) -> Desk {
    sized(session, kind, [900.0, 760.0])
}

fn sized(session: Session, kind: PaneKind, size: [f32; 2]) -> Desk {
    let app = DeskApp::new(session, Some(DockState::new(vec![Pane::new(kind, 1)])));
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut DeskApp| app.show(ui), app);
    DeskApp::setup_style(&h.ctx);
    h.state_mut().session.submit("pause").unwrap();
    h.run_steps(2);
    h
}

fn count(h: &Desk, text: &str) -> usize {
    h.query_all_by_label_contains(text).count()
}

fn click(h: &mut Desk, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(2);
}

/// The addresses the browser was asked for in the last frame.
fn opened(h: &Desk) -> Vec<String> {
    let commands = &h.output().platform_output.commands;
    let url = |c: &OutputCommand| match c {
        OutputCommand::OpenUrl(o) => Some(o.url.clone()),
        _ => None,
    };
    commands.iter().filter_map(url).collect()
}

/// The whole label of the only widget whose label has `text`.
fn label_of(h: &Desk, text: &str) -> String {
    let mut all = h
        .query_all_by_label_contains(text)
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()));
    all.next().unwrap_or_else(|| panic!("no `{text}`"))
}

/// Presses a button and returns what it opened, over the frames that follow.
fn press(h: &mut Desk, name: &str) -> Vec<String> {
    h.get_by_label(name).click();
    let mut out = Vec::new();
    for _ in 0..3 {
        h.step();
        out.extend(opened(h));
    }
    out
}

/// With the window taken as it is drawn.
fn picture(h: &mut Desk, name: &str) {
    let image = h.render().unwrap();
    let path = common::root().join(format!("target/infl-app-{name}.png"));
    image.save(path).unwrap();
}

#[test]
fn an_item_is_not_there_before_its_time() {
    let h = panel(at("08:00"), PaneKind::news());
    assert_eq!(count(&h, "Crude up for a third session"), 0, "08:26");
    assert!(count(&h, "US embassy in Kuwait") >= 1, "07:29");
    assert_eq!(count(&h, "EA HICP flash 1.9%"), 0, "the figure of 11:00");

    let h = panel(at("10:59"), PaneKind::news());
    assert_eq!(count(&h, "EA HICP flash 1.9%"), 0);
    assert_eq!(count(&h, "Italy HICP"), 0);

    let h = panel(at("11:01"), PaneKind::news());
    assert_eq!(count(&h, "EA HICP flash 1.9%"), 1);
}

#[test]
fn a_source_opens_on_a_click_after_its_address_was_shown() {
    let mut h = panel(at("11:01"), PaneKind::news());
    assert!(opened(&h).is_empty(), "nothing opens by itself");
    let line = "11:00  *** EA HICP flash 1.9% y/y in February, from 1.7%  [Eurostat]";
    let label = label_of(&h, "EA HICP flash 1.9%");
    assert_eq!(label, line);
    assert!(press(&mut h, &label).is_empty(), "the card only");
    let url = "https://ec.europa.eu/eurostat/web/products-euro-indicators/w/2-03032026-ap";
    assert_eq!(count(&h, url), 1, "shown in full");
    assert!(count(&h, "Eurostat, from the source itself, time stated") >= 1);
    assert_eq!(press(&mut h, "open the source in the browser"), [url]);

    // A tenor of the item leads to its line.
    click(&mut h, "IDB 2y");
    assert!(count(&h, "IDB 2y") >= 1);
}

#[test]
fn synthetic_colour_is_marked_and_has_no_source() {
    let mut h = panel(at("08:50"), PaneKind::news());
    let label = label_of(&h, "pump prices stay up");
    assert!(label.contains("[SYNTHETIC]"), "{label}");
    click(&mut h, &label);
    assert!(count(&h, "synthetic, written for the game") >= 1);
    assert_eq!(count(&h, "open the source"), 0);
}

#[test]
fn filters_and_alerts() {
    let view = NewsView {
        words: "qatarenergy".into(),
        ..NewsView::default()
    };
    let mut h = panel(at("12:40"), PaneKind::News(view.clone()));
    assert_eq!(count(&h, "ALERT"), 0);
    assert_eq!(count(&h, "NEWS ("), 0);
    drop(h);

    h = panel(at("13:00"), PaneKind::News(view));
    assert_eq!(count(&h, "ALERT (1)"), 1);
    assert!(count(&h, "NEWS (1)") >= 1, "the tab says it");
    click(&mut h, "mark the alerts read");
    assert_eq!(count(&h, "ALERT"), 0);

    assert!(count(&h, "[Eurostat]") >= 1);
    click(&mut h, "show inflation");
    assert_eq!(count(&h, "[Eurostat]"), 0);
    click(&mut h, "importance 3 and more");
    assert_eq!(count(&h, "US embassy"), 0);
}

#[test]
fn macro_cards_hide_the_actual_and_open_on_a_click() {
    let mut h = panel(at("10:30"), PaneKind::Macro);
    let row = |h: &Desk| {
        h.query_all_by_label_contains("11:00 EA HICP flash y/y (Feb)")
            .filter_map(|n| n.accesskit_node().label())
            .find(|l| !l.contains("NEXT"))
            .unwrap()
    };
    let label = row(&h);
    assert!(press(&mut h, &label).is_empty());
    assert_eq!(count(&h, "consensus 1.7%, prior 1.7%, actual not out"), 1);
    assert_eq!(count(&h, "2025-12 2.0%"), 1, "as restated in February");
    assert_eq!(count(&h, "2026-02 1.9%"), 0, "not out");
    assert_eq!(count(&h, "2025-11 2.2 -> 2.1 (final, 2025-12-17)"), 1);
    assert_eq!(count(&h, "bp per +0.1 of surprise: 1y +7.0  2y +3.5"), 1);
    let url = "https://ec.europa.eu/eurostat/web/products-euro-indicators/w/2-03032026-ap";
    assert_eq!(press(&mut h, "open the source in the browser"), [url]);
    click(&mut h, "close the card");
    assert_eq!(count(&h, "open the source"), 0);

    let mut h = panel(at("11:05"), PaneKind::Macro);
    let label = row(&h);
    press(&mut h, &label);
    assert_eq!(count(&h, "actual 1.9%"), 1);
    assert_eq!(count(&h, "surprise +0.2"), 1);
    assert_eq!(count(&h, "2026-02 1.9%"), 1);
}

#[test]
fn a_sheet_for_the_index_and_for_each_listed_instrument() {
    let mut h = panel(at("08:00"), PaneKind::sheet());
    assert!(count(&h, "all items without tobacco") >= 1);
    assert!(count(&h, "18 MAR") >= 1, "the next final");
    click(&mut h, "10y");
    assert!(count(&h, "Thu 5 Mar 2026 (T+2 TARGET)") >= 1);
    assert!(count(&h, "2035-12: not published") >= 1);
    click(&mut h, "5s10s");
    assert!(count(&h, "Buying it is a steepener") >= 1);
    // A page that is not listed any more is the index.
    let view = SheetView { page: "99y".into() };
    let h = panel(at("08:00"), PaneKind::Sheet(view));
    assert!(count(&h, "all items without tobacco") >= 1);
}

#[test]
fn the_matrix_counts_its_observations_and_warns() {
    let early = panel(at("07:10"), PaneKind::matrix());
    assert_eq!(count(&early, "SMALL SAMPLE"), 1);

    let mut h = sized(at("12:00"), PaneKind::matrix(), [1000.0, 1050.0]);
    assert_eq!(count(&h, "SMALL SAMPLE"), 0);
    // Five hours at one change a minute; a few holes at most.
    let note = label_of(&h, "changes over 1m, day window, up to");
    let n: usize = note
        .split("up to ")
        .nth(1)
        .and_then(|x| x.split(' ').next())
        .and_then(|x| x.parse().ok())
        .unwrap();
    assert!((250..=300).contains(&n), "{n}");
    assert!(count(&h, "print 11:00") >= 1);
    assert_eq!(
        count(&h, "has not moved in this window: risk off, €STR 5y"),
        1
    );
    // Headline and core both +0.2: the fair 1y jumps by 14.0 + 2.0 bp, plus what else moved.
    let samples = &h.state().session.reference().samples;
    let eleven = "11:00".parse().unwrap();
    let one_year = samples.around(samples.mid(0), eleven, 5 * SimTime::MINUTE);
    assert!((8.0..24.0).contains(&one_year.unwrap()), "{one_year:?}");
    // The helper: one line per tenor and chosen line, with the beta used.
    assert!(count(&h, "bp   beta") >= 12);
    click(&mut h, "15m");
    assert_eq!(count(&h, "SMALL SAMPLE"), 1, "15 changes at most");
    click(&mut h, "tenors");
    assert_eq!(count(&h, "print 11:00"), 0);
    click(&mut h, "correlation");
}

#[test]
fn a_matrix_keeps_its_choices_and_reads_what_it_is_given() {
    let view = MatrixView {
        window: Window::H1,
        step: Step::M5,
        against: Against::Tenors,
        figure: Figure::Corr,
        also: "2s5s nonsense 3s99s".into(),
        brent_pct: -2.5,
    };
    let text = serde_json::to_string(&view).unwrap();
    assert_eq!(serde_json::from_str::<MatrixView>(&text).unwrap(), view);
    let old: MatrixView = serde_json::from_str("{}").unwrap();
    assert_eq!(old, MatrixView::default());
    let h = panel(at("09:00"), PaneKind::Matrix(view));
    assert_eq!(count(&h, "not a line of these tenors: nonsense 3s99s"), 1);
}

/// The wire, the calendar and the sheets are read by the desk alone: the stream of a session
/// with all of it is the one of a scenario without those files.
#[test]
fn the_event_stream_does_not_change() {
    let dir = common::tmp("no_news");
    let to = dir.join(DAY);
    std::fs::create_dir_all(&to).unwrap();
    for f in ["scenario.toml", "drivers.csv", "platforms.toml"] {
        std::fs::copy(scenarios().join(DAY).join(f), to.join(f)).unwrap();
    }
    let end: SimTime = "11:10".parse().unwrap();
    let hash = |scenarios: &std::path::Path| {
        let journal = common::tmp("no_news_journal.jsonl");
        let mut s = common::open_with(scenarios, &fixings(), 11, JournalTo::At(journal.clone()));
        play(&mut s, end, false);
        s.finish();
        drop(s);
        hash_events(&infl_journal::read(&journal).unwrap().events)
    };
    assert_eq!(hash(&dir), hash(&scenarios()));
}

/// Writes `target/infl-app-{news,macro-card,sheet-index,sheet-10y,matrix,matrix-tenors}.png`.
/// Needs a GPU adapter. Run: `cargo test -p infl-app --test news_panels -- --ignored`.
#[test]
#[ignore = "needs a GPU adapter"]
fn pictures() {
    let mut h = panel(
        at("12:55"),
        PaneKind::News(NewsView {
            words: "qatarenergy".into(),
            ..NewsView::default()
        }),
    );
    let label = label_of(&h, "EA HICP flash 1.9%");
    press(&mut h, &label);
    picture(&mut h, "news");
    let mut h = panel(at("11:05"), PaneKind::Macro);
    let label = h
        .query_all_by_label_contains("11:00 EA HICP flash y/y (Feb)")
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| !l.contains("NEXT"))
        .unwrap();
    press(&mut h, &label);
    picture(&mut h, "macro-card");
    let mut h = panel(at("08:00"), PaneKind::sheet());
    picture(&mut h, "sheet-index");
    click(&mut h, "10y");
    picture(&mut h, "sheet-10y");
    let mut h = sized(at("12:00"), PaneKind::matrix(), [1000.0, 1050.0]);
    picture(&mut h, "matrix");
    click(&mut h, "tenors");
    click(&mut h, "correlation");
    picture(&mut h, "matrix-tenors");
    let mut h = sized(at("12:55"), PaneKind::news(), [420.0, 500.0]);
    picture(&mut h, "news-narrow");
}

/// Seed 11 with the macro prints on and the generated wire in `lang`, played to `time`.
fn with_macro(lang: Lang, time: &str) -> Session {
    let prefs = SessionPrefs {
        macro_prints: true,
        wire_lang: lang,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, JournalTo::Off, prefs);
    play(&mut s, time.parse().unwrap(), false);
    s
}

/// The labels of the generated lines that have every word of `words`.
fn generated(h: &Desk, words: &[&str]) -> Vec<String> {
    h.query_all_by_label_contains("[SYNTHETIC]")
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| words.iter().all(|w| l.contains(w)))
        .collect()
}

#[test]
fn off_there_is_no_generated_wire() {
    let s = at("11:01");
    assert!(s.wire_seen(SimTime(i64::MAX)).is_empty());
    let h = panel(s, PaneKind::news());
    assert!(generated(&h, &["1.7% expected"]).is_empty());
}

/// The whole day is generated at the open; the panel shows an item only from its time.
#[test]
fn a_generated_item_is_not_shown_before_its_time() {
    let s = with_macro(Lang::En, "10:59");
    assert!(s.wire_seen(SimTime(i64::MAX)).len() > s.wire_seen(s.sim().time()).len());
    let h = panel(s, PaneKind::news());
    assert_eq!(
        generated(&h, &["10:45", "EA HICP flash", "1.7%"]).len(),
        1,
        "the T−15 preview"
    );
    let early = generated(&h, &["EA HICP flash", "1.9%"]);
    assert!(early.is_empty(), "the actual of 11:00: {early:?}");
    for line in generated(&h, &[]) {
        assert!(line[..5] <= *"10:59", "{line}");
    }
}

#[test]
fn on_the_generated_wire_is_in_the_panel_in_its_language() {
    let s = with_macro(Lang::En, "11:01");
    let now = s.sim().time();
    let wire = s.wire_seen(now);
    assert!(wire.iter().all(|i| i.time <= now && i.page.is_none()));
    assert!(
        wire.iter().any(|i| i.time == "10:45".parse().unwrap()),
        "the T−15 preview"
    );
    let h = panel(s, PaneKind::news());
    let result = generated(&h, &["11:00", "1.9%", "1.7% expected", "2.4%"]);
    assert_eq!(result.len(), 1, "{result:?}");
    // The real Eurostat item is still there, unchanged.
    assert_eq!(
        count(
            &h,
            "EA HICP flash 1.9% y/y in February, from 1.7%  [Eurostat]"
        ),
        1
    );

    let h = panel(with_macro(Lang::Fr, "11:01"), PaneKind::news());
    assert_eq!(
        generated(&h, &["11:00", "1,9 %", "1,7 %", "attendu"]).len(),
        1
    );
    assert!(generated(&h, &["1.7% expected"]).is_empty());
}

/// Writes `target/infl-app-wire-{en,fr}-{1600x950,900x600}.png`. Needs a GPU adapter. Run:
/// `cargo test -p infl-app --test news_panels -- --ignored wire_pictures`.
#[test]
#[ignore = "needs a GPU adapter"]
fn wire_pictures() {
    for (lang, name) in [(Lang::En, "en"), (Lang::Fr, "fr")] {
        for size in [[1600.0, 950.0], [900.0, 600.0]] {
            let mut h = sized(with_macro(lang, "11:20"), PaneKind::news(), size);
            let [w, ht] = size;
            picture(&mut h, &format!("wire-{name}-{w}x{ht}"));
        }
    }
}
