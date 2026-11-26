//! A press that starts on one row never acts on another: rows move while the button is down.

mod common;

use common::ui::{Desk, app, desk_of, shows, type_line};
use common::{open, play};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use infl_app::layout::{Area, Layout};
use infl_app::panels::blotter::{BlotterView, Tab, rfq_rows, trade_rows};
use infl_app::panels::grid::Group;
use infl_app::panels::{Pane, PaneKind};
use infl_app::session::{JournalTo, Session};
use infl_app::view::RfqStatus;
use infl_core::{Instrument, Side, SimTime, Tenor};

fn only(session: Session, kind: PaneKind) -> Desk {
    let mut a = app();
    a.session = session;
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(kind, 1)])));
    desk_of(a, [1200.0, 900.0])
}

fn blotter(session: Session, tab: Tab) -> Desk {
    let view = BlotterView {
        tab,
        ..BlotterView::default()
    };
    only(session, PaneKind::Blotter(view))
}

fn eight() -> Session {
    app().session
}

fn button(h: &mut Desk, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

fn press(h: &mut Desk, at: Rect) -> Pos2 {
    let at = at.center();
    h.event(Event::PointerMoved(at));
    h.step();
    button(h, at, true);
    at
}

fn release(h: &mut Desk, at: Pos2) {
    h.run_steps(2);
    button(h, at, false);
    h.run_steps(2);
}

fn orders(h: &Desk) -> Vec<u64> {
    let sim = h.state().session.sim();
    let outrights = sim.player_orders().into_iter().map(|(_, o)| o.id);
    let spreads = sim.player_spread_orders().into_iter().map(|(_, o)| o.id);
    let mut ids: Vec<u64> = outrights.chain(spreads).collect();
    ids.sort_unstable();
    ids
}

fn input(h: &Desk) -> &str {
    &h.state().bar.input
}

#[test]
fn a_cancel_never_takes_another_order() {
    let mut h = blotter(eight(), Tab::Orders);
    type_line(&mut h, "bid 10y 150 25");
    type_line(&mut h, "bid 5y 150 25");
    h.run_steps(2);
    let [oldest, newest] = orders(&h)[..] else {
        panic!("two orders");
    };
    // The newest, on top, goes: the other one moves up under the pointer.
    let rect = h.get_by_label(&format!("cancel {newest}")).rect();
    let at = press(&mut h, rect);
    let gone = format!("cxl {newest}");
    h.state_mut().session.submit(&gone).unwrap();
    release(&mut h, at);
    assert_eq!(orders(&h), [oldest]);
    // Another one comes, on top: what was pressed is still what is cancelled.
    let rect = h.get_by_label(&format!("cancel {oldest}")).rect();
    let at = press(&mut h, rect);
    h.state_mut().session.submit("bid 2y 150 25").unwrap();
    release(&mut h, at);
    let left = orders(&h);
    assert!(left.len() == 1 && left[0] > newest, "{left:?}");
    // Held still, it cancels.
    let rect = h.get_by_label(&format!("cancel {}", left[0])).rect();
    let at = press(&mut h, rect);
    release(&mut h, at);
    assert!(orders(&h).is_empty());
}

// Two blotters show the same orders: their buttons are not the same.
#[test]
fn each_blotter_cancels_by_itself() {
    let mut h = blotter(eight(), Tab::Orders);
    h.state_mut().duplicate(1).unwrap();
    let layout = h.state().layout();
    let Some(Area::Tabs { panes, .. }) = layout.dock else {
        panic!("tabs");
    };
    let [a, b] = [0, 1].map(|n| Area::tabs(vec![panes[n].clone()]));
    let side_by_side = Layout::docked(Area::right(0.5, a, b));
    h.state_mut().arrange(side_by_side);
    type_line(&mut h, "bid 10y 150 25");
    type_line(&mut h, "bid 5y 150 25");
    h.run_steps(2);
    let newest = *orders(&h).last().unwrap();
    let label = format!("cancel {newest}");
    let rects: Vec<Rect> = h.get_all_by_label(&label).map(|n| n.rect()).collect();
    assert_eq!(rects.len(), 2);
    // Pressed in one, released there: the other one's button does nothing of its own.
    let at = press(&mut h, rects[1]);
    release(&mut h, at);
    assert_eq!(orders(&h).len(), 1);
}

#[test]
fn a_click_never_quotes_another_rfq() {
    let mut s = open(11, JournalTo::Off);
    let newest = |s: &Session| rfq_rows(s).last().map(|r| r.id);
    let is_open = |s: &Session, id: u64| s.view().rfqs[&id].status == RfqStatus::Open;
    let mut t = SimTime::from_hms(7, 1, 0);
    let mut seen = 0;
    let mut tries = 0;
    // Until one comes while the one before is still on screen.
    while tries < 8 {
        while newest(&s).is_none_or(|id| id == seen || !is_open(&s, id)) {
            play(&mut s, t, false);
            t = t.plus(5 * SimTime::SECOND);
            assert!(!s.is_over());
        }
        seen = newest(&s).unwrap();
        s.submit("x1").unwrap();
        let mut h = blotter(s, Tab::Rfqs);
        let rect = h
            .get_all_by_label(&seen.to_string())
            .map(|n| n.rect())
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .unwrap();
        let at = press(&mut h, rect);
        let session = &mut h.state_mut().session;
        while newest(session) == Some(seen) {
            play(session, t, false);
            t = t.plus(5 * SimTime::SECOND);
        }
        session.submit("x1").unwrap();
        let next = newest(session).unwrap();
        assert!(is_open(session, next));
        release(&mut h, at);
        let same = format!("q {seen} ");
        assert!(
            input(&h).is_empty() || input(&h) == same,
            "pressed on {seen}: {:?}",
            input(&h)
        );
        // Held still, it prepares its own.
        h.state_mut().bar.input.clear();
        h.run_steps(2);
        if is_open(&h.state().session, next) {
            let rect = h
                .get_all_by_label(&next.to_string())
                .map(|n| n.rect())
                .min_by(|a, b| a.left().total_cmp(&b.left()))
                .unwrap();
            let at = press(&mut h, rect);
            release(&mut h, at);
            assert_eq!(input(&h), format!("q {next} "));
            return;
        }
        s = open(11, JournalTo::Off);
        play(&mut s, t, false);
        tries += 1;
    }
    panic!("no RFQ was seen to the end");
}

#[test]
fn a_click_never_opens_the_legs_of_another_trade() {
    let mut s = eight();
    s.submit("lift 5s10s 10").unwrap();
    let mut h = blotter(s, Tab::Trades);
    let first = trade_rows(&h.state().session).remove(0).instrument;
    let rect = h.get_by_label(&format!("legs of {first}")).rect();
    let at = press(&mut h, rect);
    h.state_mut().session.submit("lift 10s30s 10").unwrap();
    release(&mut h, at);
    // The legs of the first: a 5y and a 10y, never a 30y.
    assert!(!shows(&h, " 30y"));
    let rect = h.get_by_label("legs of 10s30s").rect();
    let at = press(&mut h, rect);
    release(&mut h, at);
    assert!(shows(&h, " 30y"));
}

#[test]
fn a_click_never_prepares_the_price_of_another_line() {
    let mut h = only(eight(), PaneKind::grid());
    for years in [2, 3, 5, 10] {
        let bid = price(&h, years, Side::Buy);
        for label in [price(&h, years, Side::Sell), bid, format!("{years}y")] {
            let rect = h.get_by_label(&label).rect();
            let at = press(&mut h, rect);
            // The group above is folded by a click that came late.
            fold(&mut h, true);
            release(&mut h, at);
            assert_eq!(input(&h), "", "{label}");
            // Nor is the depth of another one shown.
            let panels = h.state().dock.iter_all_tabs().count();
            assert_eq!(panels, 1, "{label}");
            fold(&mut h, false);
            h.run_steps(2);
        }
    }
    let label = price(&h, 10, Side::Sell);
    let rect = h.get_by_label(&label).rect();
    let at = press(&mut h, rect);
    release(&mut h, at);
    assert!(input(&h).starts_with("lift 10y "), "{:?}", input(&h));
}

/// What a price of an outright is called.
fn price(h: &Desk, years: u32, side: Side) -> String {
    let sim = h.state().session.sim();
    let instr = Instrument::HicpZc(Tenor::years(years).unwrap());
    let book = sim.order_book(sim.pillar_of(instr).unwrap());
    let name = match side {
        Side::Buy => "bid",
        Side::Sell => "offer",
    };
    format!("{years}y {name} {}", book.best(side).unwrap().0)
}

fn fold(h: &mut Desk, on: bool) {
    let mut layout = h.state().layout();
    if let Some(Area::Tabs { panes, .. }) = &mut layout.dock
        && let PaneKind::Grid(view) = &mut panes[0].kind
    {
        view.collapsed = if on { vec![Group::Outrights] } else { vec![] };
    }
    h.state_mut().arrange(layout);
}

#[test]
fn a_click_never_prepares_the_cancel_of_another_order() {
    let mut s = eight();
    let sim = s.sim();
    let spread = sim.spreads().iter().position(|i| i.to_string() == "5s10s");
    let pillar = sim.pillars().len() + spread.unwrap();
    s.submit("bid 5s10s -50 10").unwrap();
    s.submit("bid 5s10s -51 10").unwrap();
    let mut h = only(s, PaneKind::Idb { pillar });
    let line = |h: &Desk, n: usize| {
        let mut rows: Vec<(String, Rect)> = orders(h)
            .into_iter()
            .map(|id| {
                let label = format!("#{id} ");
                let rect = h.get_by_label_contains(&label).rect();
                (format!("cxl {id}"), rect)
            })
            .collect();
        rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        rows[n].clone()
    };
    let (gone, rect) = line(&h, 0);
    let at = press(&mut h, rect);
    h.state_mut().session.submit(&gone).unwrap();
    release(&mut h, at);
    assert_eq!(input(&h), "", "{gone} was pressed");
    let (cancel, rect) = line(&h, 0);
    let at = press(&mut h, rect);
    release(&mut h, at);
    assert_eq!(input(&h), cancel);
}

// A message that comes while the button is down was not read.
#[test]
fn an_acknowledgement_never_takes_a_message_that_came_later() {
    let mut s = open(11, JournalTo::Off);
    let mut t = SimTime::from_hms(8, 0, 0);
    let more = |s: &mut Session, t: &mut SimTime, n: usize| {
        while s.view().hod.len() < n {
            assert!(!s.is_over(), "{n} messages");
            play(s, *t, true);
            *t = t.plus(60 * SimTime::SECOND);
        }
        s.submit("x1").unwrap();
    };
    more(&mut s, &mut t, 1);
    let mut h = only(s, PaneKind::Hod);
    let rect = h.get_by_label_contains("ack (or").rect();
    let at = press(&mut h, rect);
    let seen = h.state().session.view().hod.len();
    more(&mut h.state_mut().session, &mut t, seen + 1);
    release(&mut h, at);
    assert!(h.state().session.view().unacked_hod() > 0);
    let rect = h.get_by_label_contains("ack (or").rect();
    let at = press(&mut h, rect);
    release(&mut h, at);
    assert_eq!(h.state().session.view().unacked_hod(), 0);
}
