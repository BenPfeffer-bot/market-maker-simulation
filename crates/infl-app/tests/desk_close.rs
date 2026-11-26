//! What the desk says once the session is closed: nothing is open any more.

mod common;

use common::ui::{Desk, app, click, desk_of, painted, shows, type_line};
use common::{open, play, play_out};
use egui_kittest::kittest::Queryable;
use infl_app::app::DeskApp;
use infl_app::layout::{Area, Layout};
use infl_app::panels::blotter::{BlotterView, Tab, order_rows, rfq_rows};
use infl_app::panels::{Pane, PaneKind, spread_px};
use infl_app::session::JournalTo;
use infl_app::view::{DeskView, RfqStatus};
use infl_core::{
    Bp8, Event, EventRecord, Instrument, Party, Side, SimTime, SpreadId, Tenor, spread_px_text,
};
use infl_venue::OrderBook;

fn rec(t: SimTime, event: Event) -> EventRecord {
    EventRecord { seq: 0, t, event }
}

fn asked(id: u64, t: SimTime, deadline: SimTime) -> EventRecord {
    rec(
        t,
        Event::RfqIn {
            rfq_id: id,
            client: Party::Client(1),
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            client_side: Side::Buy,
            size_mm: 25,
            deadline,
            panel: vec![Party::Player, Party::Dealer(1)],
        },
    )
}

#[test]
fn an_rfq_is_no_longer_open_once_the_session_is_closed() {
    let close = SimTime::from_hms(18, 30, 0);
    let mut v = DeskView::default();
    let t = close.plus(-10 * SimTime::SECOND);
    let deadline = close.plus(35 * SimTime::SECOND);
    v.apply(&asked(7, t, deadline));
    v.apply(&asked(8, t, deadline));
    let passed = Event::RfqPass {
        rfq_id: 8,
        by: Party::Player,
    };
    v.apply(&rec(t, passed));
    v.apply(&rec(close, Event::SessionEnd));
    assert_eq!(v.rfqs[&7].status, RfqStatus::NoTrade);
    assert_eq!(v.rfqs[&7].seconds_left(close), 0);
    // What was settled stays.
    assert_eq!(v.rfqs[&8].status, RfqStatus::Passed);
}

fn only(a: DeskApp, kind: PaneKind) -> Desk {
    let mut a = a;
    a.arrange(Layout::docked(Area::tabs(vec![Pane::new(kind, 1)])));
    desk_of(a, [1200.0, 900.0])
}

// A row that the close left: no countdown, and a click prepares nothing.
#[test]
fn after_the_close_no_rfq_can_be_quoted() {
    let mut s = open(11, JournalTo::Off);
    play_out(&mut s, false);
    for r in rfq_rows(&s) {
        assert!(!r.open, "#{}", r.id);
        let left = Tab::Rfqs.columns().iter().position(|c| *c == "left");
        assert_eq!(r.cells[left.unwrap()].text, "");
    }
}

fn closed() -> DeskApp {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(8, 0, 0), false);
    s.submit("x1").unwrap();
    s.submit("bid 10y 150 25").unwrap();
    s.submit("bid 5s10s -50 10").unwrap();
    play_out(&mut s, false);
    let mut a = app();
    a.session = s;
    a
}

#[test]
fn own_orders_are_ended_at_the_close() {
    let a = closed();
    assert!(a.session.is_over());
    let rows = order_rows(&a.session);
    assert_eq!(rows.len(), 2, "they were still resting");
    assert!(rows.iter().all(|r| !r.open));
    // The blotter says so, and nothing can be cancelled.
    let tab = BlotterView {
        tab: Tab::Orders,
        ..BlotterView::default()
    };
    let h = only(a, PaneKind::Blotter(tab));
    assert_eq!(h.query_all_by_label("ended").count(), 2);
    assert!(!shows(&h, "cancel"));
}

// Nowhere else do they look live.
#[test]
fn the_other_panels_drop_them_at_the_close() {
    for kind in [PaneKind::grid(), PaneKind::Runs, PaneKind::Spreads] {
        let name = kind.name();
        let h = only(closed(), kind);
        for gone in ["10y*", "5s10s*", "my order bid"] {
            assert!(!shows(&h, gone), "{name}: {gone}");
        }
    }
    let ten = closed()
        .session
        .sim()
        .pillar_of(Instrument::HicpZc(Tenor::years(10).unwrap()))
        .unwrap();
    let h = only(closed(), PaneKind::Idb { pillar: ten });
    assert!(shows(&h, "last trades") && !shows(&h, "your orders"));
}

/// Own bids alone at the top of the 10y and of 5s10s at the close, and their prices.
fn closed_at_the_top() -> (DeskApp, Bp8, Bp8) {
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let spread: SpreadId = "5s10s".parse().unwrap();
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(18, 29, 30), false);
    s.submit("x1").unwrap();
    let pillar = s.sim().pillar_of(ten).unwrap();
    let inside = |book: &OrderBook| {
        let [bid, offer] = [Side::Buy, Side::Sell].map(|s| book.best(s).unwrap().0);
        assert!(bid.0 + 1 < offer.0);
        Bp8(bid.0 + 1)
    };
    let px = inside(s.sim().order_book(pillar));
    let wide = inside(s.sim().spread_book(spread).unwrap());
    s.submit(&format!("bid 10y {px} 7")).unwrap();
    s.submit(&format!("bid 5s10s {} 7", spread_px_text(wide)))
        .unwrap();
    play_out(&mut s, false);
    let sim = s.sim();
    assert_eq!(sim.order_book(pillar).best(Side::Buy).unwrap().0, px);
    let book = sim.spread_book(spread).unwrap();
    assert_eq!(book.best(Side::Buy).unwrap().0, wide);
    let mut a = app();
    a.session = s;
    (a, px, wide)
}

// Nothing can trade then: what the player left is nobody's price.
#[test]
fn own_orders_are_not_the_markets_after_the_close() {
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let spread: SpreadId = "5s10s".parse().unwrap();
    let (a, px, wide) = closed_at_the_top();
    let s = &a.session;
    let pillar = s.sim().pillar_of(ten).unwrap();
    let books = [
        s.sim().order_book(pillar),
        s.sim().spread_book(spread).unwrap(),
    ];
    let others = books.map(|b| b.best_against(Side::Buy, Party::Player).unwrap());
    for (book, other) in books.into_iter().zip(others) {
        assert_eq!(s.best(book, Side::Buy).unwrap().0, other);
        assert_eq!(s.best(book, Side::Sell), book.best(Side::Sell));
        assert!(s.levels(book, Side::Buy).iter().all(|(_, mm)| *mm > 0));
    }
    let first = s.sim().pillars().len();
    let listed = s.sim().spreads().iter().position(|i| *i == spread).unwrap();
    let mut h = only(a, PaneKind::grid());
    let mut show = |kind| {
        let layout = Layout::docked(Area::tabs(vec![Pane::new(kind, 1)]));
        h.state_mut().arrange(layout);
        h.run_steps(3);
        painted(&h)
    };
    // Every price of the row, whatever the panel writes around them.
    let row = |texts: Vec<String>, name: &str| -> Vec<String> {
        let texts: Vec<&str> = texts.iter().map(|t| t.trim()).collect();
        let at = texts.iter().position(|t| *t == name);
        let at = at.unwrap_or_else(|| panic!("{name}: {texts:?}"));
        texts[at..at + 8].iter().map(|t| t.to_string()).collect()
    };
    let [ten_bid, spread_bid] = [others[0].to_string(), spread_px(others[1])];
    let [own_ten, own_spread] = [px.to_string(), spread_px(wide)];
    for (kind, name, theirs, own) in [
        (PaneKind::grid(), "10y", &ten_bid, &own_ten),
        (PaneKind::grid(), "5s10s", &spread_bid, &own_spread),
        (PaneKind::Runs, "10y", &ten_bid, &own_ten),
        (PaneKind::Spreads, "5s10s", &spread_bid, &own_spread),
    ] {
        let panel = kind.name();
        let cells = row(show(kind), name);
        assert!(cells.contains(theirs), "{panel} {name}: {cells:?}");
        assert!(!cells.contains(own), "{panel} {name}: {cells:?}");
    }
    for (pillar, own) in [(pillar, &own_ten), (first + listed, &own_spread)] {
        let texts = show(PaneKind::Idb { pillar });
        assert!(texts.iter().any(|t| t == "last trades"));
        assert!(texts.iter().all(|t| t.trim() != own), "{own}");
    }
}

// A price that others share is theirs, without the player's size.
#[test]
fn after_the_close_a_shared_price_has_the_size_of_the_others() {
    let mut s = open(11, JournalTo::Off);
    play(&mut s, SimTime::from_hms(18, 29, 30), false);
    s.submit("x1").unwrap();
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let pillar = s.sim().pillar_of(ten).unwrap();
    let (px, _) = s.sim().order_book(pillar).best(Side::Buy).unwrap();
    s.submit(&format!("bid 10y {px} 7")).unwrap();
    let book = s.sim().order_book(pillar);
    // Before, the whole of it.
    assert_eq!(s.best(book, Side::Buy), book.best(Side::Buy));
    assert_eq!(s.levels(book, Side::Buy), book.levels(Side::Buy));
    play_out(&mut s, false);
    let book = s.sim().order_book(pillar);
    let all = book.levels(Side::Buy);
    let at = all.iter().position(|(p, _)| *p == px).unwrap();
    assert_eq!(s.levels(book, Side::Buy)[at], (px, all[at].1 - 7));
}

// Before it they are there: the test above looks in the right place.
#[test]
fn before_the_close_they_are_shown_and_cancelled() {
    let tab = BlotterView {
        tab: Tab::Orders,
        ..BlotterView::default()
    };
    let mut h = only(app(), PaneKind::Blotter(tab));
    type_line(&mut h, "bid 10y 150 25");
    assert!(!shows(&h, "ended"));
    let id = h.state().session.sim().player_orders()[0].1.id;
    click(&mut h, &format!("cancel {id}"));
    assert!(h.state().session.sim().player_orders().is_empty());
}
