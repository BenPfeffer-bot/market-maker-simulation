//! What the figures look like: none cut, one format by kind, aligned; bars; columns.

mod common;

use common::ui::{Desk, app, desk_of, old_app_to, painted, type_line};
use common::{Store, open, play};
use egui::{Pos2, Rect, Shape};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout, Preset};
use infl_app::panels::blotter::{BlotterView, Tab};
use infl_app::panels::grid::GridView;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::JournalTo;
use infl_app::store::Saved;
use infl_core::{SimTime, Tenor};

const SIZE: [f32; 2] = [1600.0, 950.0];

/// 10:30 of a trading morning: positions, orders, won RFQs.
fn morning() -> DeskApp {
    let mut a = old_app_to(JournalTo::Off);
    play(&mut a.session, SimTime::from_hms(10, 30, 0), true);
    for line in [
        "lift 10y 25",
        "lift 5s10s 10",
        "bid 10y 205 25",
        "offer 5s10s 20 10",
        "bid 2s10s -40 10",
    ] {
        let _ = a.session.submit(line);
    }
    a.session.submit("x1").unwrap();
    a
}

fn only(a: DeskApp, kind: PaneKind, size: [f32; 2]) -> Desk {
    let mut a = a;
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(kind, 1)])));
    desk_of(a, size)
}

fn blotter(tab: Tab) -> PaneKind {
    PaneKind::Blotter(BlotterView {
        tab,
        ..BlotterView::default()
    })
}

struct Text {
    text: String,
    rect: Rect,
    clip: Rect,
    elided: bool,
}

/// Every text painted inside its panel vertically.
fn texts(h: &Desk) -> Vec<Text> {
    fn walk(s: &Shape, clip: Rect, out: &mut Vec<Text>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                if clip.y_range().contains(rect.center().y) {
                    out.push(Text {
                        text: t.galley.job.text.clone(),
                        rect,
                        clip,
                        elided: t.galley.elided,
                    });
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

fn is_number(text: &str) -> bool {
    let t = text.trim().trim_end_matches(['k', '%']);
    t.chars().any(|c| c.is_ascii_digit()) && t.parse::<f64>().is_ok()
}

// A figure cut in half reads as another figure: +26 as +2.
#[test]
fn no_number_is_cut_in_the_built_in_workspaces() {
    let mut h = desk_of(morning(), SIZE);
    for p in Preset::ALL {
        h.state_mut().switch_workspace(p.name());
        h.run_steps(4);
        let all = texts(&h);
        let numbers: Vec<&Text> = all.iter().filter(|t| is_number(&t.text)).collect();
        assert!(numbers.len() > 60, "{}", numbers.len());
        for t in numbers {
            let cut = t.rect.left() < t.clip.left() - 1.0 || t.rect.right() > t.clip.right() + 1.0;
            assert!(
                !cut && !t.elided,
                "{}: {:?} at {:?} in {:?}",
                p.name(),
                t.text,
                t.rect,
                t.clip
            );
        }
        // Nor hidden: the last columns of the runs and of the blotter are there.
        let seen = |head: &str| {
            all.iter()
                .any(|t| t.text.trim() == head && t.clip.contains_rect(t.rect.shrink(1.0)))
        };
        if p == Preset::Broker {
            assert!(seen("DV01 EUR/mm"));
        }
        if p != Preset::Broker {
            // Every limit, the total and the stop-loss.
            let states = ["ok", "WARN", "BREACH"];
            let bars = all.iter().filter(|t| {
                states.iter().any(|w| t.text.ends_with(&format!("% {w}")))
                    && t.clip.contains_rect(t.rect.shrink(1.0))
            });
            assert_eq!(bars.count(), 8, "{}", p.name());
        }
        if p == Preset::MarketMaking {
            for head in ["result", "cover", "chg bp"] {
                assert!(seen(head), "{head}");
            }
        }
    }
}

#[test]
fn positions_stay_in_sight_in_a_narrow_runs_panel() {
    let mut a = app();
    a.session.submit("lift 10y 25").unwrap();
    let h = only(a, PaneKind::Runs, [260.0, 600.0]);
    let all = texts(&h);
    let t = all.iter().find(|t| t.text.trim() == "+25").unwrap();
    assert!(t.clip.contains_rect(t.rect.shrink(1.0)));
}

#[test]
fn forwards_are_headed_in_bp() {
    let h = only(app(), PaneKind::Spreads, [700.0, 700.0]);
    let all = painted(&h);
    assert!(all.iter().any(|t| t.trim() == "FORWARDS bp"));
    assert!(!all.iter().any(|t| t.contains("FORWARDS %")));
}

// Signed, three decimals, wherever a spread price is shown.
#[test]
fn spread_prices_have_one_format() {
    let mut h = only(morning(), blotter(Tab::Orders), SIZE);
    for want in ["+20.000", "-40.000", "205.000"] {
        assert!(painted(&h).iter().any(|t| t.trim() == want), "{want}");
    }
    let trades = h.state().session.sim().player_book().trades().to_vec();
    let n = trades.len();
    let px = trades[n - 1].px.as_bp() - trades[n - 2].px.as_bp();
    let want = format!("{px:+.3}");
    h.get_by_label_contains("my trades (").click();
    h.run_steps(3);
    assert!(painted(&h).iter().any(|t| t.trim() == want), "{want}");
    let squawk = h.state().session.view().squawk.iter();
    let line = squawk.rev().find(|l| l.legs.is_some()).unwrap();
    assert!(line.text.ends_with(&format!("at {want}")), "{}", line.text);
    let said = h.state().session.view().activity.lines();
    assert!(
        said.into_iter()
            .any(|l| l.text.ends_with(&format!("at {want}")))
    );
    h.state_mut().bar.set("offer 5s10s 20 10".into());
    h.state_mut().open(PaneKind::Squawk);
    h.run_steps(3);
    for t in painted(&h) {
        let t = t.trim();
        assert!(!t.ends_with(" +") && !t.ends_with(" bp"), "{t}");
    }
    assert!(painted(&h).iter().any(|t| t.ends_with("[+ legs]")));
}

#[test]
fn the_stop_loss_bar_is_drawn_once() {
    let mut h = desk_of(morning(), SIZE);
    for name in ["Risk", "Market making"] {
        h.state_mut().switch_workspace(name);
        h.run_steps(3);
        // The status line has it in figures, without a bar.
        let bars = h
            .query_all_by_role(egui::accesskit::Role::ProgressIndicator)
            .filter(|n| {
                n.accesskit_label()
                    .is_some_and(|l| l.contains("stop-loss "))
            });
        assert_eq!(bars.count(), 1, "{name}");
    }
}

trait Labelled {
    fn accesskit_label(&self) -> Option<String>;
}

impl Labelled for egui_kittest::Node<'_> {
    fn accesskit_label(&self) -> Option<String> {
        use egui_kittest::kittest::NodeT;
        let n = self.accesskit_node();
        n.label().or(n.value())
    }
}

fn fills(h: &Desk, area: Rect) -> Vec<egui::epaint::RectShape> {
    fn walk(s: &Shape, area: Rect, out: &mut Vec<egui::epaint::RectShape>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, area, out)),
            Shape::Rect(r) if area.expand(1.0).contains_rect(r.rect) => out.push(r.clone()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, area, &mut out);
    }
    out
}

#[test]
fn bars_are_square_and_empty_at_zero() {
    let mut h = only(app(), PaneKind::Risk, [800.0, 800.0]);
    let up = h.state().prefs.palette().up.gamma_multiply(0.6);
    let bar = |h: &Desk, label: &str| h.get_by_label(label).rect();
    let r = bar(&h, "limit 10y 0% ok");
    assert!(fills(&h, r).iter().all(|f| f.fill != up), "nothing at 0%");
    type_line(&mut h, "lift 10y 25");
    let sim = h.state().session.sim();
    let dv01 = sim.player_book().dv01_buckets()[2];
    let usage = dv01 / sim.limits().cfg.bucket_dv01;
    let r = bar(&h, &format!("limit 10y {:.0}% ok", usage * 100.0));
    let used = fills(&h, r).into_iter().find(|f| f.fill == up).unwrap();
    assert_eq!(used.corner_radius, egui::CornerRadius::ZERO);
    let want = r.width() * usage as f32;
    assert!(
        (used.rect.width() - want).abs() < 1.0,
        "{} {want}",
        used.rect.width()
    );
}

/// Right ends of the numbers of a column, by its header.
fn right_ends(h: &Desk, texts_: &[&str]) -> Vec<f32> {
    let all = texts(h);
    texts_
        .iter()
        .map(|want| {
            all.iter()
                .find(|t| t.text.trim() == *want)
                .unwrap()
                .rect
                .right()
        })
        .collect()
}

#[test]
fn numbers_are_right_aligned() {
    // Prices of 7 and of 8 characters in one column.
    let h = only(morning(), blotter(Tab::Orders), SIZE);
    let ends = right_ends(&h, &["205.000", "+20.000", "price"]);
    assert!(
        (ends[0] - ends[1]).abs() < 1.0 && (ends[0] - ends[2]).abs() < 12.0,
        "{ends:?}"
    );
    let sizes = |h: &Desk| {
        let all = texts(h);
        let of = |s: &str| all.iter().find(|t| t.text.trim() == s).unwrap().rect;
        (of("98").right(), of("2427").right())
    };
    let h = only(app(), PaneKind::grid(), [1100.0, 1000.0]);
    let (a, b) = sizes(&h);
    assert!((a - b).abs() < 1.0, "DV01 {a} {b}");
}

#[test]
fn the_dv01_says_its_unit_and_size() {
    let h = only(app(), PaneKind::grid(), [1100.0, 1000.0]);
    assert!(painted(&h).iter().any(|t| t.trim() == "DV01 EUR/mm"));
    let h = only(app(), PaneKind::Risk, [800.0, 800.0]);
    assert!(painted(&h).iter().any(|t| t.trim() == "DV01 EUR/bp"));
}

/// Where the header of a column starts, and where the next one does.
fn head(h: &Desk, name: &str) -> Rect {
    let all = texts(h);
    all.iter().find(|t| t.text.trim() == name).unwrap().rect
}

#[test]
fn columns_are_as_wide_as_what_is_in_them() {
    let mut h = only(app(), PaneKind::grid(), [1100.0, 1000.0]);
    let empty = head(&h, "bid").right();
    type_line(&mut h, "bid 10y 205 25");
    type_line(&mut h, "offer 10y 260 25");
    let full = head(&h, "bid").right();
    assert!(full > empty + 60.0, "the orders make room: {empty} {full}");
    let all = texts(&h);
    let own = all
        .iter()
        .find(|t| t.text.contains("25 205.000 / 260.000 25"))
        .unwrap();
    assert!(!own.elided && own.clip.contains_rect(own.rect.shrink(1.0)));
    type_line(&mut h, "cxl all");
    assert!((head(&h, "bid").right() - empty).abs() < 1.0);
}

fn drag(h: &mut Desk, label: &str, by: f32) {
    let at: Pos2 = h.get_by_label(label).rect().center();
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    for k in 1..=4 {
        h.hover_at(Pos2::new(at.x + by * k as f32 / 4.0, at.y));
        h.step();
    }
    h.drop_at(Pos2::new(at.x + by, at.y));
    h.run_steps(2);
}

#[test]
fn columns_are_resized_and_the_layout_keeps_it() {
    for (kind, name) in [(PaneKind::grid(), "MID"), (blotter(Tab::Rfqs), "client")] {
        let mut h = only(morning(), kind, [1300.0, 900.0]);
        let label = format!("resize {name}");
        let before = h.get_by_label(&label).rect().center().x;
        drag(&mut h, &label, 80.0);
        let after = h.get_by_label(&label).rect().center().x;
        assert!(
            (after - before - 80.0).abs() < 12.0,
            "{name} {before} {after}"
        );
        // Through the storage.
        let mut store = Store::default();
        h.state_mut().store(&mut store);
        let saved = Saved::load(&store);
        assert_eq!(saved.notices, [""; 0]);
        let mut again = DeskApp::restored(open(11, JournalTo::Off), saved);
        std::mem::swap(&mut again.session, &mut h.state_mut().session);
        let mut h = desk_of(again, [1300.0, 900.0]);
        let kept = h.get_by_label(&label).rect().center().x;
        assert!((kept - after).abs() < 2.0, "{name} {after} {kept}");
        // Not narrower than what can be grabbed, and back to its content.
        drag(&mut h, &label, -900.0);
        assert!(h.get_by_label(&label).rect().center().x > 10.0);
        for _ in 0..2 {
            let at = h.get_by_label(&label).rect().center();
            h.drag_at(at);
            h.step();
            h.drop_at(at);
            h.step();
        }
        h.run_steps(3);
        let back = h.get_by_label(&label).rect().center().x;
        assert!((back - before).abs() < 2.0, "{name} {before} {back}");
    }
}

#[test]
fn saved_widths_out_of_range_are_harmless() {
    let mut view = GridView::default();
    for (k, w) in [("MID", -5.0), ("bid", 1e30), ("no such", 4.0)] {
        view.widths.insert(k.into(), w);
    }
    let mut h = only(app(), PaneKind::Grid(view), [1100.0, 1000.0]);
    h.run_steps(2);
    assert!(Tenor::years(10).is_some() && !painted(&h).is_empty());
}

// The cells of a row are on one line, left and right aligned alike.
#[test]
fn rows_are_level() {
    let h = only(morning(), blotter(Tab::Trades), SIZE);
    let all = texts(&h);
    let time = all.iter().find(|t| t.text == "10:30:05").unwrap();
    let on = |t: &&Text| (t.rect.center().y - time.rect.center().y).abs() < 10.0;
    let row: Vec<&Text> = all
        .iter()
        .filter(|t| t.text != "10:30:05")
        .filter(on)
        .collect();
    assert!(row.len() >= 3);
    for t in row.iter().filter(|t| t.text != "+") {
        let off = (t.rect.center().y - time.rect.center().y).abs();
        assert!(off < 1.0, "{} {off}", t.text);
        // And apart from each other.
        assert!(
            !t.rect
                .expand2(egui::Vec2::new(3.0, 0.0))
                .intersects(time.rect),
            "{}",
            t.text
        );
    }
}
