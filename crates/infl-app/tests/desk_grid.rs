//! Broker grid: outrights, spreads, and what only the outrights imply.

mod common;

use common::ui::{Desk, app, click, desk_of, painted, shows, type_line};
use egui_kittest::kittest::{NodeT, Queryable};
use infl_app::layout::{Area, Layout};
use infl_app::panels::grid::{Column, GridView, Group};
use infl_app::panels::{Pane, PaneKind};
use infl_core::{Bp8, Event, Instrument, Party, Side, SpreadId, Tenor};

const SIZE: [f32; 2] = [1100.0, 1000.0];

fn grid_with(view: GridView) -> Desk {
    let mut a = app();
    let pane = Pane::new(PaneKind::Grid(view), 1);
    a.arrange(Layout::docked(Area::tabs(vec![pane])));
    desk_of(a, SIZE)
}

fn grid() -> Desk {
    grid_with(GridView::default())
}

fn sim(h: &Desk) -> &infl_sim::Sim<infl_data::ReplaySource> {
    h.state().session.sim()
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn best(h: &Desk, years: u32, side: Side) -> (Bp8, i64) {
    let k = sim(h).pillar_of(zc(years)).unwrap();
    sim(h).order_book(k).best(side).unwrap()
}

fn best_spread(h: &Desk, id: &str, side: Side) -> (Bp8, i64) {
    let id: SpreadId = id.parse().unwrap();
    sim(h).spread_book(id).unwrap().best(side).unwrap()
}

fn input(h: &Desk) -> &str {
    &h.state().bar.input
}

fn press(h: &mut Desk, label: &str) {
    click(h, label);
}

#[test]
fn a_click_on_a_price_prepares_the_trade() {
    let mut h = grid();
    for years in [2, 10, 30] {
        for (side, name, verb) in [(Side::Buy, "bid", "hit"), (Side::Sell, "offer", "lift")] {
            let (px, mm) = best(&h, years, side);
            press(&mut h, &format!("{years}y {name} {px}"));
            assert_eq!(input(&h), format!("{verb} {years}y {mm}"));
        }
    }
    for (side, name, verb) in [(Side::Buy, "bid", "hit"), (Side::Sell, "offer", "lift")] {
        let (px, mm) = best_spread(&h, "5s10s", side);
        press(&mut h, &format!("5s10s {name} {:+.3}", px.as_bp()));
        assert_eq!(input(&h), format!("{verb} 5s10s {mm}"));
    }
    // Nothing was sent.
    assert!(sim(&h).player_book().trades().is_empty());
}

// The line is one that the command bar takes.
#[test]
fn a_prepared_trade_trades() {
    let mut h = grid();
    let (px, mm) = best(&h, 10, Side::Sell);
    press(&mut h, &format!("10y offer {px}"));
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(sim(&h).player_book().position(zc(10)), mm);
}

#[test]
fn a_click_on_an_empty_side_prepares_a_price() {
    let mut h = grid();
    // Nobody on the offer of the 10y: all of it lifted, level after level.
    for _ in 0..40 {
        let k = sim(&h).pillar_of(zc(10)).unwrap();
        let Some((_, mm)) = sim(&h).order_book(k).best(Side::Sell) else {
            break;
        };
        type_line(&mut h, &format!("lift 10y {mm}"));
    }
    let k = sim(&h).pillar_of(zc(10)).unwrap();
    assert!(sim(&h).order_book(k).best(Side::Sell).is_none());
    press(&mut h, "10y offer -");
    assert_eq!(input(&h), "offer 10y ");
}

#[test]
fn own_orders_stand_out_and_are_not_a_price_to_trade() {
    let mut h = grid();
    let (bid, _) = best(&h, 10, Side::Buy);
    let better = Bp8(bid.0 + 1);
    let offer = best(&h, 10, Side::Sell).0;
    assert!(better < offer);
    type_line(&mut h, &format!("bid 10y {better} 25"));
    // In its column, with the side in a word, and the instrument marked.
    h.get_by_label("10y*");
    let own = format!("bid 25 {better}");
    h.get_by_label(&format!("10y my order {own}"));
    let mine = h.state().prefs.palette().mine;
    let coloured = texts_in(&h, mine);
    assert!(coloured.iter().any(|t| t.trim() == own), "{coloured:?}");
    // The top is the player's own: nothing to trade there.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    press(&mut h, &format!("10y bid {better}"));
    assert_eq!(input(&h), "");
    // Beside others, their size only.
    type_line(&mut h, "cxl all");
    let (bid, mm) = best(&h, 10, Side::Buy);
    type_line(&mut h, &format!("bid 10y {bid} 25"));
    assert_eq!(best(&h, 10, Side::Buy), (bid, mm + 25));
    press(&mut h, &format!("10y bid {bid}"));
    assert_eq!(input(&h), format!("hit 10y {mm}"));
    // Two of them: the best, and how many more.
    let low = Bp8(bid.0 - 8);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    type_line(&mut h, &format!("bid 10y {low} 10"));
    h.get_by_label(&format!("10y my order bid 25 {bid} +1"));
}

fn texts_in(h: &Desk, colour: egui::Color32) -> Vec<String> {
    use egui::Shape;
    fn walk(s: &Shape, colour: egui::Color32, out: &mut Vec<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, colour, out)),
            Shape::Text(t) => {
                let sections = &t.galley.job.sections;
                if sections.iter().any(|s| s.format.color == colour) || t.fallback_color == colour {
                    out.push(t.galley.job.text.clone());
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &h.output().shapes {
        walk(&s.shape, colour, &mut out);
    }
    out
}

#[test]
fn implied_lines_are_marked_and_cannot_be_traded() {
    let mut h = grid();
    for name in ["2s5s10s", "5s10s30s", "5Y5Y FWD", "10Y10Y FWD"] {
        assert!(shows(&h, &format!("{name} implied")), "{name}");
        for side in ["bid", "offer"] {
            let label: Vec<String> = h
                .get_all_by_label_contains(&format!("{name} {side} "))
                .filter_map(|n| n.accesskit_node().label())
                .collect();
            assert_eq!(label.len(), 1, "{label:?}");
            press(&mut h, &label[0]);
            assert_eq!(input(&h), "", "{name} {side}");
        }
    }
}

// Its DV01 is of 1mm, the long leg's for a spread: the book's own table.
#[test]
fn the_dv01_is_of_one_million() {
    let h = grid();
    let table = sim(&h).player_book().pv01_table().clone();
    let want = table.get(Tenor::years(10).unwrap());
    h.get_by_label(&format!("10y DV01 {want:.0}"));
    let ten = want;
    h.get_by_label(&format!("5s10s DV01 {ten:.0}"));
}

#[test]
fn groups_collapse_and_columns_hide() {
    let mut h = grid();
    assert!(shows(&h, "2s5s10s implied"));
    click(&mut h, "FLIES");
    assert!(!shows(&h, "2s5s10s implied"));
    assert!(shows(&h, "5s10s bid") && shows(&h, "5Y5Y FWD implied"));
    click(&mut h, "FLIES");
    assert!(shows(&h, "2s5s10s implied"));
    assert!(shows(&h, "10y DV01 "));
    click(&mut h, "Columns");
    click(&mut h, "column DV01");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!shows(&h, "10y DV01 "));
    // The instrument stays, whatever is hidden.
    let view = GridView {
        hidden: Column::ALL.to_vec(),
        collapsed: vec![Group::Outrights, Group::Forwards],
        ..GridView::default()
    };
    let h = grid_with(view);
    assert!(shows(&h, "5s10s") && !shows(&h, "5s10s bid"));
    assert!(!shows(&h, "5Y5Y FWD"));
}

#[test]
fn two_grids_hide_their_own_columns() {
    let view = GridView {
        hidden: vec![Column::Dv01],
        ..GridView::default()
    };
    let mut a = app();
    let pane = |id, view| Area::tabs(vec![Pane::new(PaneKind::Grid(view), id)]);
    a.arrange(Layout::docked(Area::right(
        0.5,
        pane(1, view),
        pane(2, GridView::default()),
    )));
    let h = desk_of(a, [1600.0, 950.0]);
    assert_eq!(h.query_all_by_label_contains("10y DV01 ").count(), 1);
    assert_eq!(h.query_all_by_label_contains("10y bid ").count(), 2);
}

/// Every accessible text.
fn said(h: &Desk) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| n.accesskit_node().label().or(n.accesskit_node().value()))
        .collect()
}

#[test]
fn no_owner_of_another_order_is_said_nor_painted() {
    let path = common::tmp("grid_owners.jsonl");
    let mut a = common::ui::app_to(infl_app::session::JournalTo::At(path.clone()));
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(
        PaneKind::Grid(GridView::default()),
        1,
    )])));
    let mut h = desk_of(a, SIZE);
    type_line(&mut h, "lift 10y 25");
    for _ in 0..10 {
        h.state_mut().session.submit("x60").unwrap();
        for _ in 0..20 {
            h.state_mut().session.tick(0.25);
        }
        h.state_mut().session.submit("x1").unwrap();
        h.step();
        for text in said(&h).into_iter().chain(painted(&h)) {
            assert!(!text.contains("DLR") && !text.contains("CLI"), "{text}");
        }
    }
    // There was something to say.
    let (jpath, _) = h.state_mut().session.finish().unwrap();
    let j = infl_journal::read(&jpath).unwrap();
    let dealers = j.events.iter().filter(|r| {
        matches!(
            r.event,
            Event::IdbOrder {
                by: Party::Dealer(_),
                ..
            }
        )
    });
    assert!(dealers.count() > 10);
}
