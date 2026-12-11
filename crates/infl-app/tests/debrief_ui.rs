//! Headless egui smoke test of the debrief: the four tabs, with and without trades, from
//! the desk and from a saved journal.

mod common;

use common::{fixings, open, open_prefs, play, play_out, root, scenarios, tmp};
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use infl_app::app::{DeskApp, Screen};
use infl_app::debrief::{DebriefApp, DebriefView, Source, Tab, Unit, debrief_journal, eur};
use infl_app::session::{JournalTo, SessionPrefs};
use infl_core::{PrintKind, SimTime};

/// Wall seconds per frame.
const DT: f64 = 0.1;

fn harness<A>(app: A, show: impl FnMut(&mut egui::Ui, &mut A) + 'static) -> Harness<'static, A> {
    let mut h = Harness::builder()
        .with_size([1600.0, 950.0])
        .with_step_dt(DT as f32)
        .with_accessibility_check(false)
        .build_ui_state(show, app);
    DeskApp::setup_style(&h.ctx);
    h.step();
    h
}

fn desk(trading: bool, to_the_close: bool) -> Harness<'static, DeskApp> {
    let mut s = open(11, JournalTo::Off);
    if to_the_close {
        play_out(&mut s, trading);
    } else {
        play(&mut s, SimTime::from_hms(8, 0, 0), trading);
    }
    harness(DeskApp::new(s, None), |ui, app: &mut DeskApp| app.show(ui))
}

fn type_line(h: &mut Harness<'static, DeskApp>, line: &str) {
    h.event(Event::Text(line.into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    h.step();
}

/// Clicks the widget labelled `label` and lets the click land.
fn click<A>(h: &mut Harness<'static, A>, label: &str) {
    h.get_by_label(label).click();
    h.step();
    h.step();
}

fn shows<A>(h: &Harness<'static, A>, label: &str) -> bool {
    h.query_all_by_label_contains(label).next().is_some()
}

#[track_caller]
fn assert_shows<A>(h: &Harness<'static, A>, labels: &[&str]) {
    for l in labels {
        assert!(shows(h, l), "`{l}` missing");
    }
}

fn view<'a>(h: &'a Harness<'static, DeskApp>) -> &'a DebriefView {
    h.state().debrief.as_ref().expect("a debrief")
}

#[test]
fn the_debrief_stays_hidden_until_the_close() {
    let mut h = desk(true, false);
    assert!(!shows(&h, "debrief"), "no button while the session runs");
    type_line(&mut h, "debrief");
    assert!(h.state().bar.message.as_ref().unwrap().1);
    assert_shows(&h, &["the debrief opens after the close", "RUNS / CURVE"]);
    assert!(h.state().debrief.is_none());
    assert_eq!(h.state().screen, Screen::Desk);
}

#[test]
fn four_tabs_after_a_day_with_trades() {
    let mut h = desk(true, true);
    type_line(&mut h, "debrief");
    assert_eq!(h.state().screen, Screen::Debrief);
    assert!(!shows(&h, "RUNS / CURVE"));
    let pnl = h.state().session.sim().player_pnl();
    let exit = h.state().session.sim().player_exit_pnl();
    assert!(exit < pnl - 1.0, "the day ends with a position");
    assert_shows(
        &h,
        &[
            &format!("PnL {} EUR", eur(pnl)),
            &format!("exit PnL {} EUR", eur(exit)),
            "client edge",
            "bid/offer earned",
            "bid/offer paid",
            "auction",
            "own impact",
            "market",
            "carry",
            "basis",
            "BY INSTRUMENT",
            "BY GROUP",
            "BY TRADE",
            "own IDB orders",
        ],
    );
    let d = &view(&h).debrief;
    let l = &d.limits;
    let worst = l.limits.iter().find(|l| l.limit == "dv01_total").unwrap();
    assert_shows(
        &h,
        &[
            "LIMITS AND HOD",
            "30y DV01",
            "total DV01",
            "stop-loss",
            &format!("{:.0}%", worst.worst * 100.0),
            "DV01 held at the prints",
            "flash HICP + core",
        ],
    );
    let raw = h.query_all_by_label_contains("dv01_").next();
    assert!(raw.is_none(), "raw limit key");
    match &l.first_warning {
        Some(w) => assert_shows(
            &h,
            &[
                &format!("first warning {}", w.t),
                &format!("{} from there to the end", eur(w.pnl_since)),
            ],
        ),
        None => assert_shows(&h, &["no warning"]),
    }
    let (trades, flows) = (d.trades.len(), d.flows.len());
    assert!(trades > 3 && flows > 3);

    // Markouts: pick another trade, another unit, then the agents' flows.
    click(&mut h, "MARKOUTS");
    assert_eq!(view(&h).tab, Tab::Markouts);
    assert_shows(&h, &["markout chart", &format!("{trades} trades")]);
    let row = |n: &str| h.query_all_by_label_contains(n).next().unwrap().rect();
    assert!(
        row("#2 ").top() >= row("#1 ").bottom(),
        "one trade per line"
    );
    assert!((row("#2 ").left() - row("#1 ").left()).abs() < 1.0);
    let t = view(&h).debrief.trades[1].trade.clone();
    let row = format!("#2 {} {} {} {}", t.t, t.side, t.size_mm, t.instr);
    h.query_all_by_label_contains(&row).next().unwrap().click();
    h.step();
    h.step();
    assert_eq!(view(&h).trade, 1);
    click(&mut h, "EUR");
    assert_eq!(view(&h).unit, Unit::Eur);
    click(&mut h, "all flows");
    assert_eq!(view(&h).source, Source::AllFlows);
    assert_shows(&h, &["markout chart"]);

    // Reveal: the filter keeps the informed flows only.
    click(&mut h, "REVEAL");
    let informed = view(&h)
        .debrief
        .flows
        .iter()
        .filter(|f| f.flow.informed)
        .count();
    assert!(0 < informed && informed < flows);
    // Auction interests that never traded are counted, and listed on request.
    let untraded = view(&h)
        .debrief
        .flows
        .iter()
        .filter(|f| f.flow.untraded_auction())
        .count();
    assert!(0 < untraded && untraded < flows);
    let hidden = format!("{untraded} auction lines without a trade hidden");
    let listed = flows - untraded;
    assert_shows(&h, &[&format!("{listed} of {flows} flows"), &hidden]);
    assert!(!shows(&h, "auction, no trade"));
    click(&mut h, "auctions without a trade");
    assert!(view(&h).untraded_auctions);
    assert_shows(
        &h,
        &[&format!("{flows} of {flows} flows"), "auction, no trade"],
    );
    assert!(!shows(&h, "without a trade hidden"));
    click(&mut h, "informed only");
    assert!(view(&h).informed_only);
    assert_shows(&h, &[&format!("{informed} of {flows} flows"), "INFORMED"]);

    // Replay: plays at ×100, pauses with the space bar, scrubs on the chart.
    click(&mut h, "REPLAY");
    let start = view(&h).cursor.time();
    assert_shows(&h, &["replay chart", "10y", "×100"]);
    h.key_press(Key::Space);
    h.step();
    assert!(view(&h).cursor.playing());
    assert_eq!(h.state().bar.input, "");
    let from = view(&h).cursor.time();
    h.run_steps(5);
    let moved = view(&h).cursor.time().0 - from.0;
    assert!(
        (49_000..=51_000).contains(&moved),
        "{moved} ms in 0.5 s at ×100"
    );
    click(&mut h, "pause");
    assert!(!view(&h).cursor.playing());
    h.get_by_label("replay chart").click();
    h.step();
    h.step();
    let c = &view(&h).cursor;
    let (t, mid) = (c.time(), (start.0 + c.end().0) / 2);
    assert!(
        (t.0 - mid).abs() < 2 * SimTime::MINUTE,
        "clicked mid-chart, playhead at {t}"
    );
    let s = view(&h).debrief.recording.timeline.at(t).unwrap().clone();
    let k = view(&h).pillar;
    assert_shows(
        &h,
        &[
            &t.to_string(),
            &format!("position {:+} mm", s.positions[k]),
            &format!("PnL {} EUR", eur(s.pnl)),
        ],
    );

    // Back and forth; the state of the debrief is kept.
    type_line(&mut h, "desk");
    assert_eq!(h.state().screen, Screen::Desk);
    assert_shows(&h, &["RUNS / CURVE"]);
    click(&mut h, "debrief");
    assert_eq!(h.state().screen, Screen::Debrief);
    assert_eq!(view(&h).tab, Tab::Replay);
    assert_eq!(view(&h).cursor.time(), t);
    click(&mut h, "desk");
    assert_eq!(h.state().screen, Screen::Desk);
}

#[test]
fn four_tabs_after_a_day_without_trades() {
    let mut h = desk(false, true);
    type_line(&mut h, "debrief");
    assert_shows(&h, &["PnL 0 EUR", "client edge", "no trades"]);
    assert_shows(&h, &["LIMITS AND HOD", "no warning", "flash HICP + core"]);
    click(&mut h, "MARKOUTS");
    assert_shows(&h, &["no trades"]);
    click(&mut h, "all flows");
    assert_shows(&h, &["markout chart"]);
    click(&mut h, "REVEAL");
    assert_shows(&h, &["INFORMED"]);
    click(&mut h, "REPLAY");
    assert_shows(&h, &["replay chart", "position +0 mm", "PnL 0 EUR"]);
    click(&mut h, "play");
    assert!(view(&h).cursor.playing());
}

#[test]
fn a_saved_journal_opens_without_a_desk() {
    let path = tmp("debrief_ui.jsonl");
    let mut s = open(11, JournalTo::At(path.clone()));
    play(&mut s, SimTime::from_hms(9, 30, 0), true);
    s.finish().unwrap();
    let d = debrief_journal(&path, &scenarios(), &fixings()).unwrap();
    let (pnl, exit) = (d.pnl, s.sim().player_exit_pnl());
    assert!(d.trades.len() > 1 && exit < pnl);
    let mut h = harness(
        DebriefApp::new(DebriefView::new(d)),
        |ui, app: &mut DebriefApp| app.show(ui),
    );
    assert_shows(
        &h,
        &[
            &format!("PnL {} EUR", eur(pnl)),
            &format!("exit PnL {} EUR", eur(exit)),
            "2026-03-03",
            "seed 11",
            "stopped at 09:30:",
        ],
    );
    for tab in Tab::ALL {
        click(&mut h, tab.name());
        assert_eq!(h.state().view.tab, tab);
    }
    // Space plays, and frame time drives the playhead here too.
    h.key_press(Key::Space);
    h.step();
    let from = h.state().view.cursor.time();
    h.run_steps(5);
    let moved = h.state().view.cursor.time().0 - from.0;
    assert!((49_000..=51_000).contains(&moved), "{moved} ms");
}

/// Seed 11 after the close, with 25mm of 10y and 10mm of 5s10s lifted at 8:00.
fn desk_with_a_package() -> Harness<'static, DeskApp> {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    for line in ["lift 10y 25", "lift 5s10s 10"] {
        s.submit(line).unwrap();
    }
    play_out(&mut s, false);
    let mut h = harness(DeskApp::new(s, None), |ui, app: &mut DeskApp| app.show(ui));
    type_line(&mut h, "debrief");
    h
}

/// Scrolls until the widget labelled `label` can be clicked.
fn bring(h: &mut Harness<'static, DeskApp>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    // The scroll is animated.
    h.run_steps(30);
}

#[test]
fn a_package_is_one_line_in_the_debrief_and_its_legs_open() {
    let mut h = desk_with_a_package();
    let d = view(&h).debrief.clone();
    assert_eq!((d.trades.len(), d.lines.len()), (3, 2));
    let l = d.lines[1].clone();
    let px = infl_app::panels::product_px(l.line.what, l.line.px);
    // Attribution: the component, the group, the line.
    assert_shows(&h, &["spread", "own spread orders", "own IDB orders"]);
    h.get_by_label("1 trade, volume 25mm, 1 package, size 10mm");
    h.get_by_label("BUY 10 5s10s");
    assert_shows(&h, &[&px]);
    let total = format!("{:>10}", eur(l.split.total()));
    assert_shows(&h, &[&total]);
    let [short, long] = [1, 2].map(|k| d.trades[k].trade.clone());
    let leg = format!("SELL {} 5y", short.size_mm);
    assert!(!shows(&h, &leg));
    bring(&mut h, "legs of #2");
    click(&mut h, "legs of #2");
    h.get_by_label(&leg);
    h.get_by_label("BUY 10 10y");
    assert_shows(&h, &[&long.px.to_string()]);
    click(&mut h, "legs of #2");
    assert!(!shows(&h, &leg));

    // Markouts: both legs on one bar chart.
    click(&mut h, "MARKOUTS");
    assert_shows(&h, &["1 trade, 1 package"]);
    let row = format!("#2 {} BUY 10 5s10s @ {px}", l.line.t);
    h.query_all_by_label_contains(&row).next().unwrap().click();
    h.step();
    h.step();
    assert_eq!(view(&h).trade, 1);

    // Reveal: what the RV fund wanted, as a spread.
    click(&mut h, "REVEAL");
    let rv = d.flows.iter().find(|f| {
        matches!(
            f.flow.outcome,
            infl_sim::debrief::FlowOutcome::Spread { .. }
        ) && f.flow.archetype == "RV HF"
    });
    let rv = &rv.expect("the RV fund trades 2s10s on this seed").flow;
    let (what, side, mm) = rv.order.unwrap();
    assert_eq!(what.to_string(), "2s10s");
    assert_shows(&h, &[&format!("{side} {mm} 2s10s"), "package", &rv.reason]);

    // Replay: the legs are marks of their own tenors.
    click(&mut h, "REPLAY");
    assert_shows(&h, &["hollow: legs of packages"]);
}

/// Right end of the text `text` as painted, whether or not it is in the window.
fn right_of(h: &Harness<'static, DeskApp>, text: &str) -> f32 {
    fn walk(s: &egui::Shape, text: &str) -> Option<f32> {
        match s {
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, text)),
            egui::Shape::Text(t) if t.galley.job.text == text => {
                Some(t.visual_bounding_rect().right())
            }
            _ => None,
        }
    }
    let mut shapes = h.output().shapes.iter();
    let found = shapes.find_map(|s| walk(&s.shape, text));
    found.unwrap_or_else(|| panic!("`{text}` not painted"))
}

// A long title must not push the charts out of a narrow window.
#[test]
fn the_charts_fit_a_narrow_window() {
    let mut h = desk(false, true);
    type_line(&mut h, "debrief");
    h.set_size(egui::vec2(700.0, 600.0));
    h.run_steps(2);
    click(&mut h, "MARKOUTS");
    click(&mut h, "all flows");
    h.run_steps(2);
    assert!(right_of(&h, "Close") < 700.0);
    click(&mut h, "REPLAY");
    h.run_steps(2);
    assert!(right_of(&h, "18:00") < 700.0);
}

/// Renders the four tabs of a day with a package, at two sizes, to
/// `target/infl-app-debrief-spreads-<tab>-<size>.png`. Needs a GPU adapter.
/// Run: `cargo test -p infl-app --test debrief_ui -- --ignored render_debrief`.
#[test]
#[ignore]
fn render_debrief_with_packages() {
    for (size, name) in [([1600.0, 950.0], "normal"), ([900.0, 600.0], "narrow")] {
        let mut h = desk_with_a_package();
        h.set_size(egui::vec2(size[0], size[1]));
        h.step();
        h.step();
        for tab in Tab::ALL {
            click(&mut h, tab.name());
            if tab == Tab::Attribution {
                // The top of the tab, then its foot with the legs open.
                let img = h.render().expect("wgpu render");
                let out = format!("target/infl-app-debrief-spreads-top-{name}.png");
                img.save(root().join(out)).unwrap();
                bring(&mut h, "legs of #2");
                click(&mut h, "legs of #2");
                bring(&mut h, "BUY 10 10y");
            }
            if tab == Tab::Markouts {
                h.query_all_by_label_contains("#2 ").next().unwrap().click();
                h.step();
                h.step();
            }
            if tab == Tab::Replay {
                h.get_by_label("replay chart").click();
                h.step();
                h.step();
            }
            let img = h.render().expect("wgpu render");
            let tab = tab.name().to_lowercase();
            let out = root().join(format!("target/infl-app-debrief-spreads-{tab}-{name}.png"));
            img.save(&out).unwrap();
            println!("wrote {}", out.display());
        }
    }
}

/// The attribution tab sets the flash against what the curve priced at the open, with the
/// line the CLI prints (`infl_sim::debrief::PricedPrint::text`).
#[test]
fn the_attribution_tells_the_print_against_the_open() {
    let mut h = desk(false, true);
    type_line(&mut h, "debrief");
    click(&mut h, Tab::Attribution.name());
    assert_shows(&h, &["PRICED AT THE OPEN VS THE PRINTS"]);
    let view = h.state().debrief.as_ref().expect("the debrief is open");
    let line = view.debrief.prints[0].text();
    assert_shows(&h, &[line.as_str()]);
    assert!(view.debrief.moves.is_empty());
    assert!(!shows(&h, "MACRO PRINTS"), "macro off: no line per print");
}

/// With `macro` on, the attribution tab has a line per print, the line the CLI prints
/// (`infl_sim::debrief::PrintMove::text`): on 3 March, the EA flash headline and core.
#[test]
fn the_attribution_tells_each_macro_print() {
    let prefs = SessionPrefs {
        macro_prints: true,
        ..SessionPrefs::default()
    };
    let mut s = open_prefs(11, JournalTo::Off, prefs);
    play_out(&mut s, false);
    let mut h = harness(DeskApp::new(s, None), |ui, app: &mut DeskApp| app.show(ui));
    type_line(&mut h, "debrief");
    click(&mut h, Tab::Attribution.name());
    assert_shows(&h, &["MACRO PRINTS: surprise, the model's jump"]);
    let moves = &view(&h).debrief.moves;
    let kinds: Vec<_> = moves.iter().map(|m| m.print.kind).collect();
    assert_eq!(
        kinds,
        [PrintKind::HicpFlashHeadline, PrintKind::HicpFlashCore]
    );
    for m in moves {
        assert_shows(&h, &[m.text().as_str()]);
    }
    assert!(moves[0].text().starts_with("11:00:00 EA HICP flash 1.9 vs 1.7 (eff. 1.70) +0.20pp +2.0sd | model jump 1y +14.0 10y +1.4 | screen 1y "));
}

/// The attribution tab with the print lines at both sizes, macro off and on, to
/// `target/infl-app-debrief-attribution{,-macro}-{1600x950,900x600}.png`. Needs a GPU adapter.
#[test]
#[ignore]
fn render_debrief_prints() {
    for macro_prints in [false, true] {
        let prefs = SessionPrefs {
            macro_prints,
            ..SessionPrefs::default()
        };
        let mut s = open_prefs(11, JournalTo::Off, prefs);
        play_out(&mut s, false);
        let h = harness(DeskApp::new(s, None), |ui, app: &mut DeskApp| app.show(ui));
        render_attribution(h, if macro_prints { "-macro" } else { "" });
    }
}

/// The attribution tab at both sizes, to `target/infl-app-debrief-attribution{tag}-<size>.png`.
fn render_attribution(mut h: Harness<'static, DeskApp>, tag: &str) {
    type_line(&mut h, "debrief");
    click(&mut h, Tab::Attribution.name());
    for size in [[1600.0_f32, 950.0], [900.0, 600.0]] {
        h.set_size(egui::Vec2::from(size));
        h.step();
        h.step();
        let out = root().join(format!(
            "target/infl-app-debrief-attribution{tag}-{}x{}.png",
            size[0], size[1]
        ));
        h.render().expect("wgpu render").save(&out).unwrap();
        println!("wrote {}", out.display());
    }
}

/// Renders the four tabs to `target/infl-app-debrief-<tab>.png` (wgpu, headless).
/// Ignored by default: needs a GPU adapter.
/// Run: `cargo test -p infl-app --test debrief_ui -- --ignored render_debrief`.
#[test]
#[ignore]
fn render_debrief() {
    let mut h = desk(true, true);
    type_line(&mut h, "debrief");
    for tab in Tab::ALL {
        click(&mut h, tab.name());
        if tab == Tab::Replay {
            h.get_by_label("replay chart").click();
            h.step();
            h.step();
        }
        let img = h.render().expect("wgpu render");
        let name = tab.name().to_lowercase();
        let out = root().join(format!("target/infl-app-debrief-{name}.png"));
        img.save(&out).unwrap();
        println!("wrote {}", out.display());
    }
}
