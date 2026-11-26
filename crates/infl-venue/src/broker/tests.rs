use super::*;
use crate::Order;
use infl_core::Tenor;
use proptest::prelude::*;

const A: Party = Party::Dealer(1);
const B: Party = Party::Dealer(2);
const C: Party = Party::Dealer(3);
const P: Party = Party::Player;
const S: i64 = SimTime::SECOND;

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// Two instruments, 5y and 10y, and what the desk said to do.
struct Room {
    desk: BrokerDesk,
    books: [OrderBook; 2],
    no_checks: bool,
    /// Any size is checked unless a test says otherwise.
    check_min_mm: i64,
    /// As often as it comes unless a test says otherwise: the queue is under test.
    check_every_ms: i64,
    now: SimTime,
    next: u64,
    log: Vec<Act>,
    /// (buyer, seller, px, mm) of the deals made through checks.
    deals: Vec<(Party, Party, i64, i64)>,
}

fn slot(i: Instrument) -> usize {
    usize::from(i == zc(10))
}

impl Room {
    /// Empty books, at 09:00.
    fn new() -> Self {
        Self {
            desk: BrokerDesk::default(),
            books: Default::default(),
            no_checks: false,
            check_min_mm: 1,
            check_every_ms: 0,
            now: SimTime::from_hms(9, 0, 0),
            next: 100,
            log: Vec::new(),
            deals: Vec::new(),
        }
    }

    /// Rests an order of 10y given `age` seconds ago; its number.
    fn rest(&mut self, owner: Party, side: Side, px: i64, mm: i64, age: i64) -> u64 {
        self.next += 1;
        let order = Order {
            id: self.next,
            owner,
            side,
            px: Bp8(px),
            size_mm: mm,
            t: self.now.plus(-age * S),
        };
        self.books[1].add(order).unwrap();
        self.next
    }

    /// The party gives a price of 10y; its number.
    fn show(&mut self, by: Party, side: Side, px: i64, mm: i64) -> u64 {
        let id = self
            .desk
            .show(BrokerId::DEFAULT, by, zc(10), side, Bp8(px), mm)
            .unwrap();
        self.pump();
        id
    }

    /// Does what the desk says until it says nothing.
    fn pump(&mut self) {
        for _ in 0..10_000 {
            let (books, no_checks) = (&self.books, self.no_checks);
            let (check_min_mm, check_every_ms) = (self.check_min_mm, self.check_every_ms);
            let screen = |i| Screen {
                book: &books[slot(i)],
                no_checks,
                check_min_mm,
                check_every_ms,
            };
            let Some(act) = self.desk.poll(self.now, screen) else {
                return;
            };
            self.log.push(act.clone());
            match act {
                Act::Deal {
                    mut show,
                    owner,
                    order_id,
                    size_mm,
                } => {
                    let book = &mut self.books[slot(show.instr)];
                    assert!(book.get(order_id).unwrap().size_mm >= size_mm && size_mm > 0);
                    book.reduce(order_id, size_mm);
                    let (buyer, seller) = match show.side {
                        Side::Buy => (show.by, owner),
                        Side::Sell => (owner, show.by),
                    };
                    self.deals.push((buyer, seller, show.px.0, size_mm));
                    show.size_mm -= size_mm;
                    self.open(show);
                }
                Act::NoAnswer {
                    show,
                    owner,
                    order_id,
                } => {
                    self.books[slot(show.instr)].cancel(order_id).unwrap();
                    self.desk
                        .killed(owner, show.instr, show.side.opposite(), self.now);
                    self.open(show);
                }
                Act::OrderGone { show, .. } | Act::Open { show } => self.open(show),
                _ => {}
            }
        }
        panic!("the desk never stops");
    }

    fn open(&mut self, show: Show) {
        if show.size_mm == 0 {
            return;
        }
        self.next += 1;
        let order = Order {
            id: self.next,
            owner: show.by,
            side: show.side,
            px: show.px,
            size_mm: show.size_mm,
            t: self.now,
        };
        if let Ok((fills, _)) = self.books[slot(show.instr)].add(order) {
            let gone: Vec<u64> = fills
                .iter()
                .map(|f| f.passive_order)
                .filter(|id| self.books.iter().all(|b| b.get(*id).is_none()))
                .collect();
            for id in gone {
                self.desk.order_gone(id, true);
            }
        }
    }

    fn wait(&mut self, s: i64) {
        for _ in 0..s {
            self.now = self.now.plus(S);
            self.pump();
        }
    }

    fn cancel(&mut self, id: u64) {
        self.books[1].cancel(id).unwrap();
        self.desk.order_gone(id, false);
        self.pump();
    }

    fn answer(&mut self, id: u64, by: Party, answer: Answer) -> Result<(), VenueError> {
        let mm = |order| self.books[1].get(order).map_or(0, |o| o.size_mm);
        let mm = self.desk.checked_order(id).map_or(0, mm);
        let r = self.desk.answer(self.now, id, by, answer, mm);
        self.pump();
        r
    }

    fn reply(&mut self, id: u64, by: Party, reply: Reply) -> Result<(), VenueError> {
        let r = self.desk.reply(self.now, id, by, reply);
        self.pump();
        r
    }

    /// The best price of a side of 10y.
    fn best(&self, side: Side) -> Option<(i64, i64)> {
        self.books[1].best(side).map(|(px, mm)| (px.0, mm))
    }

    fn state(&self, id: u64) -> Option<ShowState> {
        self.desk.shows().find(|s| s.id == id).map(|s| s.state)
    }

    fn checking(&self, id: u64) -> bool {
        matches!(self.state(id), Some(ShowState::Checking { .. }))
    }

    fn told(&self, id: u64) -> bool {
        matches!(self.state(id), Some(ShowState::Told { .. }))
    }
}

/// A price of `side` at `bid` as a bid, mirrored around 1960 as an offer.
fn mirror(side: Side, bid: i64) -> i64 {
    match side {
        Side::Buy => bid,
        Side::Sell => 2 * 1960 - bid,
    }
}

const BOTH: [Side; 2] = [Side::Buy, Side::Sell];

/// An order of A opposite to `side`, 25mm given two minutes ago, at 1964 (mirrored), and a
/// price of the player on `side` at 1958, 2 eighths below; its number and the order's.
fn checked(side: Side) -> (Room, u64, u64) {
    let mut r = Room::new();
    let order = r.rest(A, side.opposite(), mirror(side, 1964), 25, 120);
    let id = r.show(P, side, mirror(side, 1958), 25);
    assert!(r.checking(id));
    (r, id, order)
}

// ---------- rule 1 ----------

#[test]
fn a_price_that_crosses_the_best_opposite_price_is_opened_at_once() {
    for side in BOTH {
        let mut r = Room::new();
        r.rest(A, side.opposite(), mirror(side, 1958), 10, 120);
        let id = r.show(P, side, mirror(side, 1958), 25);
        assert!(matches!(&r.log[..], [Act::Open { show }] if show.id == id && show.size_mm == 25));
        // 10mm dealt, 15 shown.
        assert_eq!(r.best(side.opposite()), None);
        assert_eq!(r.best(side), Some((mirror(side, 1958), 15)));
        assert_eq!(r.state(id), None);
    }
}

#[test]
fn a_price_is_opened_at_once_unless_an_old_order_is_near() {
    // (offer, its age in s): what becomes of a bid at 1958. 3 bp are 24 eighths.
    for (offer, age, check) in [
        (None, 0, false),
        (Some(1982), 60, true),
        (Some(1983), 60, false),
        (Some(1982), 59, false),
        (Some(1959), 59, false),
        (Some(1959), 3_600, true),
    ] {
        for side in BOTH {
            let mut r = Room::new();
            if let Some(px) = offer {
                r.rest(A, side.opposite(), mirror(side, px), 25, age);
            }
            let id = r.show(P, side, mirror(side, 1958), 25);
            assert_eq!(r.checking(id), check, "{offer:?} {age} {side}");
            let shown = r.best(side);
            let want = (!check).then(|| (mirror(side, 1958), 25));
            assert_eq!(shown, want, "{offer:?} {age} {side}");
        }
    }
}

#[test]
fn the_order_checked_is_the_best_of_another_party_the_oldest_at_its_price() {
    for side in BOTH {
        let mut r = Room::new();
        r.rest(P, side.opposite(), mirror(side, 1960), 25, 120);
        let second = r.rest(B, side.opposite(), mirror(side, 1962), 25, 120);
        r.rest(A, side.opposite(), mirror(side, 1962), 25, 300);
        r.rest(C, side.opposite(), mirror(side, 1963), 25, 300);
        let id = r.show(P, side, mirror(side, 1958), 25);
        // First in the queue at that price.
        assert!(
            matches!(r.state(id), Some(ShowState::Checking { owner, order_id, .. })
            if owner == B && order_id == second)
        );
    }
}

#[test]
fn a_price_that_does_not_improve_its_side_is_opened_without_a_check() {
    // It could not trade before the prices ahead of it: no reason to kill anyone for it.
    for side in BOTH {
        for (resting, check) in [(1957, true), (1958, false), (1959, false)] {
            for owner in [B, P] {
                let mut r = Room::new();
                r.rest(A, side.opposite(), mirror(side, 1964), 25, 120);
                r.rest(owner, side, mirror(side, resting), 25, 120);
                let id = r.show(P, side, mirror(side, 1958), 25);
                assert_eq!(r.checking(id), check, "{side} {resting} {owner}");
            }
        }
    }
}

#[test]
fn a_price_below_the_smallest_size_checked_is_opened_at_once_and_asks_nobody() {
    for side in BOTH {
        for (mm, check) in [(1, false), (24, false), (25, true), (26, true)] {
            let mut r = Room::new();
            r.check_min_mm = 25;
            let order = r.rest(A, side.opposite(), mirror(side, 1964), 25, 120);
            r.rest(B, side, mirror(side, 1950), 25, 120);
            let id = r.show(P, side, mirror(side, 1958), mm);
            assert_eq!(r.checking(id), check, "{side} {mm}");
            if check {
                continue;
            }
            // It improves its side: it is the best price there, the order opposite stays.
            assert!(matches!(&r.log[..], [Act::Open { show }] if show.id == id));
            assert_eq!(r.best(side), Some((mirror(side, 1958), mm)));
            r.wait(30);
            assert!(r.books[1].get(order).is_some());
            // And it trades like any price on the screen.
            let px = Bp8(mirror(side, 1958));
            let fills = r.books[1].aggress(C, side.opposite(), mm, px).unwrap();
            assert!(fills.len() == 1 && fills[0].passive == P && fills[0].size_mm == mm);
        }
    }
}

#[test]
fn a_small_price_does_not_wait_for_the_check_before_it() {
    let (mut r, id, order) = checked(Side::Buy);
    r.check_min_mm = 25;
    r.show(C, Side::Buy, 1959, 24);
    assert!(r.checking(id));
    assert_eq!(r.best(Side::Buy), Some((1959, 24)));
    assert!(r.books[1].get(order).is_some());
}

#[test]
fn when_there_are_no_checks_the_price_is_opened() {
    let mut r = Room::new();
    r.rest(A, Side::Sell, 1964, 25, 120);
    r.no_checks = true;
    r.show(P, Side::Buy, 1958, 25);
    assert_eq!(r.best(Side::Buy), Some((1958, 25)));
}

// ---------- rules 2 and 3 ----------

#[test]
fn during_the_check_the_price_is_not_on_the_screen() {
    for side in BOTH {
        let (mut r, id, order) = checked(side);
        let deadline = r.now.plus(10 * S);
        assert!(
            matches!(&r.log[..], [Act::Check { show, owner, order_id, deadline: d }]
            if show.id == id && *owner == A && *order_id == order && *d == deadline)
        );
        assert_eq!(r.best(side), None);
        r.wait(9);
        assert!(r.checking(id) && r.best(side).is_none());
    }
}

#[test]
fn no_answer_kills_the_order_and_opens_the_price() {
    for side in BOTH {
        let (mut r, id, order) = checked(side);
        r.wait(10);
        assert!(
            matches!(&r.log[1..], [Act::NoAnswer { owner, order_id, .. }]
            if *owner == A && *order_id == order)
        );
        assert_eq!(r.best(side.opposite()), None);
        assert_eq!(r.best(side), Some((mirror(side, 1958), 25)));
        assert_eq!(r.state(id), None);
        // Too late.
        assert_eq!(r.answer(id, A, Answer::Deal), Err(VenueError::NoCheck(id)));
    }
}

#[test]
fn a_deal_trades_the_smaller_size_at_the_shown_price() {
    // (order, show): left of the order, left of the show.
    for (order_mm, show_mm, order_left, show_left) in [
        (25, 25, 0, 0),
        (40, 25, 15, 0),
        (10, 25, 0, 15),
        (1, 1, 0, 0),
    ] {
        for side in BOTH {
            let mut r = Room::new();
            r.rest(A, side.opposite(), mirror(side, 1964), order_mm, 120);
            let id = r.show(P, side, mirror(side, 1958), show_mm);
            r.wait(9);
            r.answer(id, A, Answer::Deal).unwrap();
            let (buyer, seller) = match side {
                Side::Buy => (P, A),
                Side::Sell => (A, P),
            };
            let done = order_mm.min(show_mm);
            assert_eq!(r.deals, [(buyer, seller, mirror(side, 1958), done)]);
            let left = |px, mm| (mm > 0).then_some((px, mm));
            assert_eq!(
                r.best(side.opposite()),
                left(mirror(side, 1964), order_left)
            );
            assert_eq!(r.best(side), left(mirror(side, 1958), show_left));
            assert_eq!(r.state(id), None);
        }
    }
}

#[test]
fn the_size_dealt_is_what_is_left_of_the_order() {
    let (mut r, id, order) = checked(Side::Buy);
    r.books[1].reduce(order, 20);
    r.answer(id, A, Answer::Deal).unwrap();
    assert_eq!(r.deals, [(P, A, 1958, 5)]);
    assert_eq!(r.best(Side::Buy), Some((1958, 20)));
}

#[test]
fn only_the_owner_answers_and_before_the_deadline() {
    let (mut r, id, _) = checked(Side::Buy);
    for by in [P, B] {
        for a in [Answer::Deal, Answer::Repeat] {
            assert_eq!(r.answer(id, by, a), Err(VenueError::NoCheck(id)));
        }
    }
    assert_eq!(
        r.answer(id + 1, A, Answer::Deal),
        Err(VenueError::NoCheck(id + 1))
    );
    // At the deadline, even before anything is polled.
    r.now = r.now.plus(10 * S);
    let late = r.desk.answer(r.now, id, A, Answer::Repeat, 25);
    assert_eq!(late, Err(VenueError::NoCheck(id)));
}

// ---------- rules 3 and 4: repeat ----------

#[test]
fn a_repeat_keeps_the_order_and_tells_the_party_that_gave_the_price() {
    for side in BOTH {
        let (mut r, id, _) = checked(side);
        r.wait(3);
        r.answer(id, A, Answer::Repeat).unwrap();
        let until = r.now.plus(10 * S);
        assert!(
            matches!(&r.log[1..], [Act::Repeat { show, owner, deadline }]
            if show.by == P && *owner == A && *deadline == until)
        );
        assert!(r.told(id));
        assert_eq!(r.best(side.opposite()), Some((mirror(side, 1964), 25)));
        assert_eq!(r.best(side), None);
        // Only once.
        for a in [Answer::Deal, Answer::Repeat] {
            assert_eq!(r.answer(id, A, a), Err(VenueError::NoCheck(id)));
        }
    }
}

#[test]
fn after_a_repeat_private_shows_nothing_and_spin_opens() {
    for side in BOTH {
        for (reply, shown) in [(Reply::Private, false), (Reply::Spin, true)] {
            let (mut r, id, _) = checked(side);
            assert_eq!(
                r.reply(id, P, reply),
                Err(VenueError::NoReply(id)),
                "not told yet"
            );
            r.answer(id, A, Answer::Repeat).unwrap();
            assert_eq!(r.reply(id, A, reply), Err(VenueError::NoReply(id)));
            r.wait(9);
            r.reply(id, P, reply).unwrap();
            let want = shown.then(|| (mirror(side, 1958), 25));
            assert_eq!(r.best(side), want);
            assert_eq!(r.best(side.opposite()), Some((mirror(side, 1964), 25)));
            assert_eq!(r.state(id), None);
            assert_eq!(r.reply(id, P, reply), Err(VenueError::NoReply(id)));
        }
    }
}

#[test]
fn no_reply_to_a_repeat_is_private() {
    for side in BOTH {
        let (mut r, id, _) = checked(side);
        r.answer(id, A, Answer::Repeat).unwrap();
        r.wait(9);
        assert!(r.told(id));
        r.now = r.now.plus(S);
        let late = r.desk.reply(r.now, id, P, Reply::Spin);
        assert_eq!(late, Err(VenueError::NoReply(id)));
        r.pump();
        assert!(matches!(r.log.last(), Some(Act::Private { show }) if show.id == id));
        assert_eq!((r.state(id), r.best(side)), (None, None));
    }
}

// ---------- rule 5 ----------

#[test]
fn one_check_at_a_time_per_instrument_and_side_in_order_of_arrival() {
    for side in BOTH {
        let mut r = Room::new();
        let order = r.rest(A, side.opposite(), mirror(side, 1964), 25, 120);
        let next = r.rest(B, side.opposite(), mirror(side, 1965), 25, 120);
        let first = r.show(P, side, mirror(side, 1957), 25);
        let second = r.show(C, side, mirror(side, 1958), 25);
        let third = r.show(C, side, mirror(side, 1959), 25);
        assert!(r.checking(first));
        assert_eq!(r.state(second), Some(ShowState::Queued));
        assert_eq!(r.state(third), Some(ShowState::Queued));
        r.wait(4);
        r.answer(first, A, Answer::Repeat).unwrap();
        // The same order again, for the second price.
        assert!(
            matches!(r.state(second), Some(ShowState::Checking { order_id, .. }) if order_id == order)
        );
        assert_eq!(r.state(third), Some(ShowState::Queued));
        r.wait(10);
        // Killed and opened; the third is checked against the next order.
        assert!(
            matches!(r.state(third), Some(ShowState::Checking { order_id, .. }) if order_id == next)
        );
    }
}

#[test]
fn the_other_side_and_the_other_instrument_do_not_wait() {
    let mut r = Room::new();
    r.rest(A, Side::Sell, 1964, 25, 120);
    r.rest(B, Side::Buy, 1950, 25, 120);
    let order = Order {
        id: 7,
        owner: A,
        side: Side::Sell,
        px: Bp8(1964),
        size_mm: 25,
        t: r.now.plus(-120 * S),
    };
    r.books[0].add(order).unwrap();
    let ids = [
        r.show(P, Side::Buy, 1958, 25),
        r.show(C, Side::Sell, 1962, 25),
    ];
    let five = r
        .desk
        .show(BrokerId(2), C, zc(5), Side::Buy, Bp8(1958), 25)
        .unwrap();
    r.pump();
    for id in ids.into_iter().chain([five]) {
        assert!(r.checking(id));
    }
}

#[test]
fn a_price_that_needs_no_check_does_not_wait_for_one() {
    let (mut r, id, _) = checked(Side::Buy);
    r.show(C, Side::Buy, 1900, 10);
    assert_eq!(r.best(Side::Buy), Some((1900, 10)));
    r.show(C, Side::Buy, 1964, 10);
    assert_eq!(r.best(Side::Sell), Some((1964, 15)));
    assert!(r.checking(id));
}

#[test]
fn an_order_filled_or_pulled_during_the_check_opens_the_price_and_says_why() {
    for side in BOTH {
        for fill in [true, false] {
            let (mut r, id, order) = checked(side);
            r.wait(2);
            if fill {
                let px = Bp8(mirror(side, 1964));
                r.books[1].aggress(B, side, 25, px).unwrap();
                r.desk.order_gone(order, true);
                r.pump();
            } else {
                r.cancel(order);
            }
            assert!(
                matches!(r.log.last(), Some(Act::OrderGone { owner, filled, .. })
                if *owner == A && *filled == fill)
            );
            assert_eq!(r.best(side), Some((mirror(side, 1958), 25)));
            assert_eq!(r.state(id), None);
            assert!(r.answer(id, A, Answer::Deal).is_err());
        }
    }
}

#[test]
fn an_order_that_went_unannounced_is_noticed() {
    let (mut r, id, order) = checked(Side::Buy);
    r.books[1].cancel(order).unwrap();
    // Even an answer that arrives then trades nothing.
    assert!(r.answer(id, A, Answer::Deal).is_err());
    r.pump();
    assert_eq!(r.state(id), None);
    assert!(r.deals.is_empty());
}

#[test]
fn a_partly_filled_order_is_still_checked() {
    let (mut r, id, _) = checked(Side::Buy);
    r.books[1].aggress(B, Side::Buy, 20, Bp8(1964)).unwrap();
    r.pump();
    assert!(r.checking(id));
}

#[test]
fn withdrawing_ends_the_show_whatever_its_state_and_kills_nothing() {
    for side in BOTH {
        for state in 0..3 {
            let (mut r, first, order) = checked(side);
            let id = match state {
                0 => first,
                1 => r.show(P, side, mirror(side, 1959), 5),
                _ => {
                    r.answer(first, A, Answer::Repeat).unwrap();
                    first
                }
            };
            assert_eq!(r.desk.withdraw(id, B), Err(VenueError::NoShow(id)));
            r.desk.withdraw(id, P).unwrap();
            r.pump();
            assert!(
                matches!(r.log.last(), Some(Act::Moot { show, owner, why: Moot::Withdrawn })
                if show.id == id && *owner == (state == 0).then_some(A))
            );
            assert_eq!(r.state(id), None);
            assert!(r.books[1].get(order).is_some());
            assert_eq!(r.best(side), None);
            assert_eq!(r.desk.withdraw(id, P), Err(VenueError::NoShow(id)));
        }
    }
}

#[test]
fn withdrawing_lets_the_next_one_in() {
    let (mut r, id, _) = checked(Side::Buy);
    let next = r.show(C, Side::Buy, 1959, 10);
    r.desk.withdraw(id, P).unwrap();
    r.pump();
    assert!(r.checking(next));
}

#[test]
fn what_makes_shows_moot_ends_them_all_with_its_reason() {
    for why in [
        Moot::Print,
        Moot::StoppedOut,
        Moot::Auction,
        Moot::SessionEnd,
    ] {
        let (mut r, first, order) = checked(Side::Buy);
        let second = r.show(C, Side::Buy, 1959, 10);
        let kept = r.show(B, Side::Buy, 1960, 10);
        r.desk.end_where(why, |s| s.by != B);
        r.pump();
        let ended: Vec<u64> = r
            .log
            .iter()
            .filter_map(|a| match a {
                Act::Moot { show, why: w, .. } if *w == why => Some(show.id),
                _ => None,
            })
            .collect();
        assert_eq!(ended, [first, second]);
        assert!(r.books[1].get(order).is_some() && r.checking(kept));
    }
}

#[test]
fn a_size_that_is_not_positive_is_refused() {
    let mut r = Room::new();
    for mm in [0, -5] {
        let shown = r
            .desk
            .show(BrokerId::DEFAULT, P, zc(10), Side::Buy, Bp8(1958), mm);
        assert_eq!(shown, Err(VenueError::BadSize));
    }
    assert_eq!(r.desk.shows().count(), 0);
}

// ---------- how often ----------

/// Five minutes between two checks of an instrument and side; `first` is asked at once.
fn capped(side: Side) -> (Room, u64, u64) {
    let mut r = Room::new();
    r.check_every_ms = CHECK_EVERY_MS;
    let order = r.rest(A, side.opposite(), mirror(side, 1964), 25, 120);
    let id = r.show(P, side, mirror(side, 1958), 25);
    assert!(r.checking(id));
    (r, id, order)
}

#[test]
fn at_most_one_check_every_five_minutes_per_party_instrument_and_side() {
    for side in BOTH {
        for how in 0..4 {
            let (mut r, first, order) = capped(side);
            // However the first ends: killed, repeated, withdrawn, still open.
            match how {
                0 => r.wait(10),
                1 => r.answer(first, A, Answer::Repeat).unwrap(),
                2 => r.desk.withdraw(first, P).unwrap(),
                _ => {}
            }
            r.pump();
            let left = r.books[1].get(order).is_some();
            assert_eq!(left, how != 0);
            let asked = r.rest(A, side.opposite(), mirror(side, 1963), 25, 600);
            // 4 min 59 s after it started, the same party again.
            let start = SimTime::from_hms(9, 0, 0);
            r.wait((start.plus(CHECK_EVERY_MS).0 - r.now.0) / S - 1);
            let id = r.show(P, side, mirror(side, 1959), 25);
            // It asks nobody, waits for nobody, kills nobody: opened at once.
            assert_eq!(r.state(id), None, "{how} {side}");
            assert_eq!(r.best(side), Some((mirror(side, 1959), 25)));
            assert!(r.books[1].get(asked).is_some());
            r.wait(1);
            let id = r.show(P, side, mirror(side, 1962), 25);
            assert!(r.checking(id), "five minutes: {how} {side}");
        }
    }
}

#[test]
fn asking_and_withdrawing_spends_ones_own_cap_and_nobody_elses() {
    for side in BOTH {
        let mut r = Room::new();
        r.check_every_ms = CHECK_EVERY_MS;
        let order = r.rest(A, side.opposite(), mirror(side, 1964), 25, 600);
        // The player asks and withdraws, as often as it likes.
        for k in 0..5 {
            let id = r.show(P, side, mirror(side, 1950 + k), 25);
            assert_eq!(r.checking(id), k == 0, "still capped: {k}");
            let _ = r.desk.withdraw(id, P);
            r.pump();
        }
        // The other dealers are asked about as if it had not.
        for by in [B, C] {
            let id = r.show(by, side, mirror(side, 1958), 25);
            assert!(r.checking(id), "{side} {by}");
            assert!(r.books[1].get(order).is_some());
            r.desk.withdraw(id, by).unwrap();
            r.pump();
        }
    }
}

#[test]
fn the_cap_is_by_instrument_and_side() {
    let (mut r, _, _) = capped(Side::Buy);
    r.rest(B, Side::Buy, 1950, 25, 120);
    let id = r.show(P, Side::Sell, 1961, 25);
    assert!(r.checking(id), "the other side");
    let order = Order {
        id: 7,
        owner: A,
        side: Side::Sell,
        px: Bp8(1964),
        size_mm: 25,
        t: r.now.plus(-120 * S),
    };
    r.books[0].add(order).unwrap();
    let five = r
        .desk
        .show(BrokerId::DEFAULT, P, zc(5), Side::Buy, Bp8(1958), 25)
        .unwrap();
    r.pump();
    assert!(r.checking(five), "the other instrument");
}

#[test]
fn a_price_that_did_not_need_a_check_does_not_use_up_the_cap() {
    let mut r = Room::new();
    r.check_every_ms = CHECK_EVERY_MS;
    r.check_min_mm = 25;
    r.rest(A, Side::Sell, 1964, 25, 120);
    r.show(P, Side::Buy, 1955, 24);
    let id = r.show(P, Side::Buy, 1958, 25);
    assert!(r.checking(id));
}

#[test]
fn a_dealer_answers_its_own_killed_order_beyond_the_cap_once() {
    for side in BOTH {
        let (mut r, _, _) = capped(side);
        r.wait(10); // A's order is killed.
        // An old order on the other side of A's, for what it gives back to be asked against.
        let back = side.opposite();
        r.books[1] = OrderBook::default();
        r.rest(B, side, mirror(side, 1950), 25, 600);
        // Its cap is spent: a price of its own, withdrawn.
        for (by, px) in [(A, 1960), (C, 1961)] {
            let used = r.show(by, back, mirror(side, px), 25);
            assert!(r.checking(used), "{by}");
            r.desk.withdraw(used, by).unwrap();
            r.pump();
        }
        // Another dealer, whose order nobody killed, gets nothing.
        let other = r.show(C, back, mirror(side, 1961), 25);
        assert_eq!(r.state(other), None);
        let id = r.show(A, back, mirror(side, 1959), 25);
        assert!(r.checking(id), "its own killed order, {side}");
        r.desk.withdraw(id, A).unwrap();
        r.pump();
        // Only once.
        let again = r.show(A, back, mirror(side, 1958), 25);
        assert_eq!(r.state(again), None);

        // Too late: the killed order is five minutes old.
        let (mut r, _, _) = capped(side);
        r.wait(10);
        r.books[1] = OrderBook::default();
        r.rest(B, side, mirror(side, 1950), 25, 600);
        r.wait(CHECK_EVERY_MS / S - 11);
        let used = r.show(A, back, mirror(side, 1960), 25);
        assert!(r.checking(used));
        r.desk.withdraw(used, A).unwrap();
        r.wait(11);
        let late = r.show(A, back, mirror(side, 1959), 25);
        assert_eq!(r.state(late), None);
    }
    // The player has no such right.
    let mut r = Room::new();
    r.check_every_ms = CHECK_EVERY_MS;
    r.rest(P, Side::Sell, 1964, 25, 120);
    r.show(B, Side::Buy, 1958, 25);
    r.wait(10);
    r.books[1] = OrderBook::default();
    r.rest(A, Side::Buy, 1950, 25, 600);
    let used = r.show(P, Side::Sell, 1960, 25);
    r.desk.withdraw(used, P).unwrap();
    r.pump();
    let id = r.show(P, Side::Sell, 1959, 25);
    assert_eq!(r.state(id), None);
}

// ---------- review focus ----------

#[test]
fn the_same_party_may_be_on_both_sides_but_never_with_itself() {
    let mut r = Room::new();
    r.rest(A, Side::Sell, 1964, 25, 120);
    r.rest(B, Side::Buy, 1950, 25, 120);
    // A shows a bid: its own offer is not asked, and there is no other: opened.
    r.show(A, Side::Buy, 1955, 25);
    assert_eq!(r.best(Side::Buy), Some((1955, 25)));
    // B bids (A is asked) and offers (A's bid is too young): both live at once.
    let bid = r.show(B, Side::Buy, 1957, 25);
    assert!(r.checking(bid));
    r.show(B, Side::Sell, 1961, 25);
    assert_eq!(r.best(Side::Sell), Some((1961, 25)));
    assert!(r.checking(bid));
}

#[test]
fn two_shows_never_check_one_order_at_once() {
    let (mut r, first, order) = checked(Side::Buy);
    let second = r.show(C, Side::Buy, 1959, 25);
    r.answer(first, A, Answer::Deal).unwrap();
    // The order is gone: nothing to ask for the second.
    assert!(r.books[1].get(order).is_none());
    assert_eq!(r.state(second), None);
    assert_eq!(r.best(Side::Buy), Some((1959, 25)));
}

#[test]
fn numbers_are_never_reused() {
    let mut r = Room::new();
    let mut last = 0;
    for _ in 0..5 {
        let id = r.show(P, Side::Buy, 1958, 1);
        assert!(id > last);
        last = id;
    }
}

// ---------- any sequence ----------

#[derive(Clone, Debug)]
enum Move {
    Rest(u8, bool, i64, i64, i64),
    Show(u8, bool, i64, i64),
    Answer(u64, u8, bool),
    Reply(u64, u8, bool),
    Withdraw(u64, u8),
    Cancel(usize),
    Aggress(u8, bool, i64),
    End(u8),
    Wait(i64),
}

fn moves() -> impl Strategy<Value = Move> {
    let party = 0..4_u8;
    prop_oneof![
        2 => (party.clone(), any::<bool>(), 1940..1980_i64, 1..40_i64, 0..120_i64)
            .prop_map(|(p, s, x, m, a)| Move::Rest(p, s, x, m, a)),
        4 => (party.clone(), any::<bool>(), 1940..1980_i64, 1..40_i64)
            .prop_map(|(p, s, x, m)| Move::Show(p, s, x, m)),
        3 => (0..30_u64, party.clone(), any::<bool>()).prop_map(|(i, p, d)| Move::Answer(i, p, d)),
        2 => (0..30_u64, party.clone(), any::<bool>()).prop_map(|(i, p, d)| Move::Reply(i, p, d)),
        1 => (0..30_u64, party.clone()).prop_map(|(i, p)| Move::Withdraw(i, p)),
        1 => (0..20_usize).prop_map(Move::Cancel),
        1 => (party.clone(), any::<bool>(), 1..40_i64).prop_map(|(p, s, m)| Move::Aggress(p, s, m)),
        1 => party.prop_map(Move::End),
        3 => (1..12_i64).prop_map(Move::Wait),
    ]
}

fn side_of(buy: bool) -> Side {
    if buy { Side::Buy } else { Side::Sell }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn no_sequence_leaves_a_check_past_its_deadline_or_trades_too_much(
        seq in prop::collection::vec(moves(), 1..80),
        check_min_mm in prop_oneof![Just(1), Just(20)],
        check_every_ms in prop_oneof![Just(0), Just(30 * S), Just(CHECK_EVERY_MS)],
    ) {
        let parties = [P, A, B, C];
        let mut r = Room::new();
        r.check_min_mm = check_min_mm;
        r.check_every_ms = check_every_ms;
        for m in seq {
            match m {
                Move::Rest(p, s, px, mm, age) => {
                    let order = Order {
                        id: r.next + 1,
                        owner: parties[p as usize],
                        side: side_of(s),
                        px: Bp8(px),
                        size_mm: mm,
                        t: r.now.plus(-age * S),
                    };
                    if let Ok((fills, _)) = r.books[1].add(order) {
                        for f in fills {
                            if r.books[1].get(f.passive_order).is_none() {
                                r.desk.order_gone(f.passive_order, true);
                            }
                        }
                    }
                    r.next += 1;
                    r.pump();
                }
                Move::Show(p, s, px, mm) => {
                    r.show(parties[p as usize], side_of(s), px, mm);
                }
                Move::Answer(id, p, deal) => {
                    let a = if deal { Answer::Deal } else { Answer::Repeat };
                    let was = r.desk.shows().find(|s| s.id == id).cloned();
                    let before = r.deals.len();
                    let ok = r.answer(id, parties[p as usize], a).is_ok();
                    if ok && deal {
                        // Never more than was shown (the order is checked in `pump`).
                        let was = was.unwrap();
                        prop_assert!(r.deals[before].3 <= was.size_mm);
                        prop_assert_eq!(r.deals[before].2, was.px.0);
                    }
                }
                Move::Reply(id, p, spin) => {
                    let a = if spin { Reply::Spin } else { Reply::Private };
                    let _ = r.reply(id, parties[p as usize], a);
                }
                Move::Withdraw(id, p) => {
                    let _ = r.desk.withdraw(id, parties[p as usize]);
                    r.pump();
                }
                Move::Cancel(k) => {
                    let ids: Vec<u64> = parties
                        .iter()
                        .flat_map(|p| r.books[1].orders_of(*p))
                        .map(|o| o.id)
                        .collect();
                    if let Some(id) = ids.get(k) {
                        r.cancel(*id);
                    }
                }
                Move::Aggress(p, s, mm) => {
                    let side = side_of(s);
                    let any = match side {
                        Side::Buy => Bp8(i64::MAX),
                        Side::Sell => Bp8(i64::MIN),
                    };
                    let fills = r.books[1].aggress(parties[p as usize], side, mm, any);
                    for f in fills.unwrap_or_default() {
                        if r.books[1].get(f.passive_order).is_none() {
                            r.desk.order_gone(f.passive_order, true);
                        }
                    }
                    r.pump();
                }
                Move::End(p) => {
                    let who = parties[p as usize];
                    r.desk.end_where(Moot::StoppedOut, |s| s.by == who);
                    r.pump();
                }
                Move::Wait(s) => r.wait(s),
            }
            let mut slots = std::collections::BTreeMap::new();
            for s in r.desk.shows() {
                prop_assert!(s.size_mm >= check_min_mm, "not checked: never waits");
                match s.state {
                    ShowState::Checking { owner, order_id, deadline } => {
                        prop_assert!(deadline > r.now);
                        prop_assert!(deadline <= r.now.plus(CHECK_ANSWER_MS));
                        prop_assert_ne!(owner, s.by);
                        let order = r.books[1].get(order_id);
                        prop_assert!(order.is_some_and(|o| o.owner == owner));
                        *slots.entry(s.side).or_insert(0) += 1;
                    }
                    ShowState::Told { deadline } => prop_assert!(deadline > r.now),
                    ShowState::Queued => {}
                }
            }
            prop_assert!(slots.values().all(|n| *n == 1));
            for s in r.desk.shows().filter(|s| s.state == ShowState::Queued) {
                prop_assert!(slots.contains_key(&s.side), "waits for nothing");
            }
        }
        // Left alone, everything ends.
        let n = r.desk.shows().count() as i64;
        r.wait(20 * (n + 1));
        prop_assert_eq!(r.desk.shows().count(), 0);
        for (buyer, seller, ..) in &r.deals {
            prop_assert_ne!(buyer, seller);
        }
    }
}
