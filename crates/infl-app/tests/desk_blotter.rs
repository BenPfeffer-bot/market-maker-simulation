//! Blotter: RFQs, own orders, own trades; sorted, filtered, cancelled.

mod common;

use common::ui::{Desk, app, app_to, click, desk_of, shows, type_line, type_text};
use common::{assert_replays, open, play, tmp};
use egui_kittest::kittest::Queryable;
use infl_app::layout::{Area, Layout};
use infl_app::panels::blotter::{BlotterView, Row, Tab, arrange, order_rows, rfq_rows, trade_rows};
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_core::{Bp8, Command, Event, Instrument, Side, SimTime, Tenor};

fn ids(rows: &[Row]) -> Vec<u64> {
    rows.iter().map(|r| r.id).collect()
}

/// 10:30 of a morning with client flow: ten RFQs or so.
fn busy() -> Session {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(10, 30, 0), true);
    s.submit("x1").unwrap();
    s
}

fn column(tab: Tab, name: &str) -> usize {
    tab.columns().iter().position(|c| *c == name).unwrap()
}

#[test]
fn rows_sort_by_column_both_ways() {
    let s = busy();
    let rows = rfq_rows(&s);
    assert!(rows.len() > 5, "{}", rows.len());
    let sizes = |rows: &[Row]| -> Vec<i64> {
        let sizes = &s.view().rfqs;
        rows.iter().map(|r| sizes[&r.id].size_mm).collect()
    };
    let by = |name: &str, descending| {
        let view = BlotterView {
            sort: Some((column(Tab::Rfqs, name), descending)),
            ..BlotterView::default()
        };
        arrange(rows.clone(), &view)
    };
    let mut want = sizes(&rows);
    want.sort_unstable();
    // By value, not as texts: 100 is after 25.
    assert_eq!(sizes(&by("size", false)), want);
    want.reverse();
    assert_eq!(sizes(&by("size", true)), want);
    // Tenors in order too: 2y before 10y.
    let years = |rows: &[Row]| -> Vec<u32> {
        rows.iter()
            .map(|r| s.view().rfqs[&r.id].instr.tenor().n_years())
            .collect()
    };
    let mut want = years(&rows);
    want.sort_unstable();
    assert_eq!(years(&by("what", false)), want);
    // Unsorted: the newest first.
    let mut want = ids(&rows);
    want.sort_unstable();
    want.reverse();
    assert_eq!(ids(&arrange(rows.clone(), &BlotterView::default())), want);
    // A column that is not there, from another tab or an older layout.
    let view = BlotterView {
        sort: Some((99, false)),
        ..BlotterView::default()
    };
    assert_eq!(ids(&arrange(rows, &view)).len(), want.len());
}

#[test]
fn rows_are_filtered_by_text_side_and_instrument() {
    let s = busy();
    let rows = rfq_rows(&s);
    let shown = |view: BlotterView| arrange(rows.clone(), &view);
    for side in [Side::Buy, Side::Sell] {
        let got = shown(BlotterView {
            side: Some(side),
            ..BlotterView::default()
        });
        let want = rows
            .iter()
            .filter(|r| s.view().rfqs[&r.id].client_side == side);
        assert_eq!(got.len(), want.count());
    }
    let one = s.view().rfqs.values().next().unwrap().clone();
    let what = one.instr.to_string();
    let got = shown(BlotterView {
        instrument: Some(what.clone()),
        ..BlotterView::default()
    });
    assert!(!got.is_empty());
    assert!(got.iter().all(|r| s.view().rfqs[&r.id].instr == one.instr));
    // Every word, in any case and any column.
    let client = s.sim().client_label(one.client);
    let filter = format!("  {}  {what} ", client.to_uppercase());
    let got = shown(BlotterView {
        filter,
        ..BlotterView::default()
    });
    assert!(ids(&got).contains(&one.id));
    for r in &got {
        let row = &s.view().rfqs[&r.id];
        assert_eq!(s.sim().client_label(row.client), client);
    }
    assert!(
        shown(BlotterView {
            filter: "nothing like it".into(),
            ..BlotterView::default()
        })
        .is_empty()
    );
}

#[test]
fn orders_and_trades_sort_and_filter_too() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    let best = |s: &Session, years: u32, side: Side| {
        let i = Instrument::HicpZc(Tenor::years(years).unwrap());
        let k = s.sim().pillar_of(i).unwrap();
        s.sim().order_book(k).best(side).unwrap().0
    };
    let bid = best(&s, 10, Side::Buy);
    let offer = best(&s, 5, Side::Sell);
    for line in [
        format!("bid 10y {} 100", Bp8(bid.0 - 8)),
        format!("offer 5y {} 25", Bp8(offer.0 + 8)),
        "bid 5s10s -50 10".into(),
        "lift 10y 25".into(),
        "lift 2s5s 5".into(),
        "hit 5y 10".into(),
    ] {
        s.submit(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
    let orders = order_rows(&s);
    assert_eq!(orders.len(), 3);
    let by_size = BlotterView {
        tab: Tab::Orders,
        sort: Some((column(Tab::Orders, "size"), true)),
        ..BlotterView::default()
    };
    let sizes: Vec<String> = arrange(orders.clone(), &by_size)
        .iter()
        .map(|r| r.cells[column(Tab::Orders, "size")].text.clone())
        .collect();
    assert_eq!(sizes, ["100", "25", "10"]);
    let spread = BlotterView {
        tab: Tab::Orders,
        instrument: Some("5s10s".into()),
        ..BlotterView::default()
    };
    assert_eq!(arrange(orders, &spread).len(), 1);
    let trades = trade_rows(&s);
    assert_eq!(trades.len(), 3, "a package is one");
    let sold = BlotterView {
        tab: Tab::Trades,
        side: Some(Side::Sell),
        ..BlotterView::default()
    };
    assert_eq!(arrange(trades.clone(), &sold).len(), 1);
    // The oldest first, by the clock.
    let old = BlotterView {
        tab: Tab::Trades,
        sort: Some((column(Tab::Trades, "time"), false)),
        ..BlotterView::default()
    };
    let texts: Vec<String> = arrange(trades, &old)
        .iter()
        .map(|r| r.cells[column(Tab::Trades, "you")].text.clone())
        .collect();
    assert_eq!(texts, ["BUY 25 10y", "BUY 5 2s5s", "SELL 10 5y"]);
}

fn blotter(a: infl_app::app::DeskApp, view: BlotterView) -> Desk {
    let mut a = a;
    let pane = Pane::new(PaneKind::Blotter(view), 1);
    a.arrange(Layout::docked(Area::tabs(vec![pane])));
    desk_of(a, [900.0, 600.0])
}

fn journaled(path: &std::path::Path) -> Vec<Command> {
    let j = infl_journal::read(path).unwrap();
    let cmds = j.events.into_iter().filter_map(|r| match r.event {
        Event::PlayerCommand { cmd } => Some(cmd),
        _ => None,
    });
    cmds.collect()
}

#[test]
fn cancelling_from_a_row_is_the_command_one_would_type() {
    let play = |name: &str, cancel: &dyn Fn(&mut Desk, u64)| {
        let a = app_to(JournalTo::At(tmp(name)));
        let mut h = blotter(
            a,
            BlotterView {
                tab: Tab::Orders,
                ..BlotterView::default()
            },
        );
        type_line(&mut h, "bid 10y 150 25");
        type_line(&mut h, "bid 5s10s -50 10");
        let sim = h.state().session.sim();
        let outright = sim.player_orders()[0].1.id;
        let spread = sim.player_spread_orders()[0].1.id;
        cancel(&mut h, outright);
        assert_eq!(h.state().session.sim().player_orders().len(), 0);
        cancel(&mut h, spread);
        assert_eq!(h.state().session.sim().player_spread_orders().len(), 0);
        let (path, hash) = h.state_mut().session.finish().unwrap();
        assert_eq!(assert_replays(&path, hash), 4);
        (journaled(&path), hash)
    };
    let typed = play("cancel_typed.jsonl", &|h, id| {
        type_line(h, &format!("cxl {id}"));
    });
    // What is being typed meanwhile stays.
    let clicked = play("cancel_clicked.jsonl", &|h, id| {
        h.state_mut().bar.set("lift 1".into());
        click(h, &format!("cancel {id}"));
        assert_eq!(h.state().bar.input, "lift 1");
        let (text, error) = h.state().bar.message.clone().unwrap();
        assert!(!error && text.contains(&format!("cxl {id}")), "{text}");
        h.state_mut().bar.input.clear();
        h.step();
    });
    assert_eq!(clicked, typed);
}

#[test]
fn a_cancel_is_refused_while_paused_as_when_typed() {
    let mut h = blotter(
        app(),
        BlotterView {
            tab: Tab::Orders,
            ..BlotterView::default()
        },
    );
    type_line(&mut h, "bid 10y 150 25");
    type_line(&mut h, "pause");
    let id = h.state().session.sim().player_orders()[0].1.id;
    click(&mut h, &format!("cancel {id}"));
    let (text, error) = h.state().bar.message.clone().unwrap();
    assert!(error && text.contains("paused"), "{text}");
    assert_eq!(h.state().session.sim().player_orders().len(), 1);
}

#[test]
fn headers_sort_and_filters_are_typed_in_the_panel() {
    let mut a = app();
    a.session = busy();
    let mut h = blotter(a, BlotterView::default());
    let view = |h: &Desk| match &h.state().dock.iter_all_tabs().next().unwrap().1.kind {
        PaneKind::Blotter(v) => v.clone(),
        _ => unreachable!(),
    };
    let size = column(Tab::Rfqs, "size");
    click(&mut h, "sort by size");
    assert_eq!(view(&h).sort, Some((size, false)));
    click(&mut h, "sort by size");
    assert_eq!(view(&h).sort, Some((size, true)));
    click(&mut h, "sort by size");
    assert_eq!(view(&h).sort, None);
    // The field has the keyboard: not the command bar, and Space does not pause.
    h.get_by_label("filter").click();
    h.run_steps(3);
    type_text(&mut h, "zzz");
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert_eq!(view(&h).filter.trim(), "zzz");
    assert_eq!(h.state().bar.input, "");
    assert!(shows(&h, "LIVE") && shows(&h, "nothing matches"));
    click(&mut h, "clear filters");
    assert!(!shows(&h, "nothing matches"));
    // A row prepares the quote of its RFQ if it is open; the keyboard is the bar's again.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    type_text(&mut h, "x1");
    assert_eq!(h.state().bar.input, "x1");
    click(&mut h, "side: all");
    click(&mut h, "side SELL");
    assert_eq!(view(&h).side, Some(Side::Sell));
    click(&mut h, "instrument: all");
    click(&mut h, "instrument 10y");
    assert_eq!(view(&h).instrument.as_deref(), Some("10y"));
}

// The tab changes, its columns too: a sort of another tab is not carried over.
#[test]
fn another_tab_starts_unsorted() {
    let mut a = app();
    a.session = busy();
    let mut h = blotter(a, BlotterView::default());
    click(&mut h, "sort by cover");
    h.get_by_label_contains("my trades (").click();
    h.run_steps(3);
    let kind = &h.state().dock.iter_all_tabs().next().unwrap().1.kind;
    assert!(matches!(kind, PaneKind::Blotter(v) if v.sort.is_none() && v.tab == Tab::Trades));
}
