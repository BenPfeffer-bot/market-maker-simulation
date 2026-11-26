//! Steps of a lesson and what each waits for.

use std::collections::BTreeSet;

use infl_core::{Instrument, Side};
use infl_risk::{HeadOfDesk, TradeVenue};

use crate::view::{Day, DeskView, Fact};

/// A position worth a lesson, EUR/bp in some bucket.
const AT_RISK: f64 = 5_000.0;
/// Flat: no bucket beyond this, EUR/bp.
const FLAT: f64 = 1_000.0;
/// A hedge removes at least this share of the total DV01.
const HEDGED: f64 = 0.5;

/// A view of the desk the player may open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Look {
    Screen,
    Risk,
    Rfqs,
    Orders,
    Glossary,
    Auction,
    Messages,
    Debrief,
    Brokers,
}

/// What the player does that is not a command: nothing of it is journaled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The text is read.
    Next,
    Look(Look),
}

/// What a step waits for. The first group are the player's actions, the second the state of
/// the desk (may hold already when the step begins), the third events after it began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    Read,
    Look(Look),

    /// Some bucket at risk.
    AtRisk,
    /// Every bucket flat.
    Flat,
    /// 2y + 5y within what the head of desk accepts before a print.
    FlatFront,
    /// Half the total DV01 of the beginning gone, by trading another tenor.
    HedgedElsewhere,
    /// A bid and an offer resting on the same thing.
    TwoWay,
    NoOrders,
    /// An RFQ to answer.
    RfqOpen,
    AuctionOpen,
    /// A platform invites the player.
    Invited,
    /// The player has joined one.
    Joined,

    Take(Side),
    SpreadTrade,
    Quoted,
    /// The end of an RFQ, whatever it is.
    Settled,
    Interest,
    AuctionClose,
    /// An axe of the player on the board.
    Axe,
    Print,
    /// A price given to a broker, and its end.
    Shown,
    ShowOver,
}

/// Why a step cannot be done any more: it is skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Blocked {
    StoppedOut,
    TooLate,
    NothingToDo,
    DayOver,
    /// What the step is about is switched off in this session.
    Off,
}

/// One step of a lesson.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Unique in its lesson.
    pub id: &'static str,
    /// Text (and hint) of the step in the content.
    pub text_key: &'static str,
    pub waits_for: Waits,
    /// Sim time after which the hint is shown, ms.
    pub hint_after: i64,
    /// Pointless once a print is out.
    pub before_print: bool,
}

/// The desk when the step began.
#[derive(Clone, Debug, PartialEq)]
pub struct Baseline {
    total_dv01: f64,
    trades: usize,
    /// The largest position.
    main: Option<Instrument>,
}

impl Baseline {
    pub fn at(v: &DeskView) -> Self {
        let dv01 = |i: &Instrument| v.book.dv01(*i).abs();
        Self {
            total_dv01: v.book.total_dv01(),
            trades: v.book.trades().len(),
            main: v
                .book
                .positions()
                .into_iter()
                .map(|(i, _)| i)
                .max_by(|a, b| dv01(a).total_cmp(&dv01(b))),
        }
    }
}

/// Above this in 2y + 5y the head of desk asks to cut before a print, EUR/bp.
pub fn front_threshold() -> f64 {
    HeadOfDesk::new(Vec::new()).front_threshold
}

impl Waits {
    pub fn by_action(self, a: Action) -> bool {
        match (self, a) {
            (Self::Read, Action::Next) => true,
            (Self::Look(want), Action::Look(got)) => want == got,
            _ => false,
        }
    }

    pub fn by_fact(self, f: &Fact) -> bool {
        match (self, f) {
            (Self::Take(want), Fact::Took(got)) => want == *got,
            (Self::SpreadTrade, Fact::SpreadTraded)
            | (Self::Quoted, Fact::Quoted { .. })
            | (Self::Settled, Fact::Settled { .. })
            | (Self::Interest, Fact::Interest)
            | (Self::AuctionClose, Fact::AuctionClosed)
            | (Self::Axe, Fact::Axed)
            | (Self::Print, Fact::Print { .. })
            | (Self::Shown, Fact::Shown { .. })
            | (Self::ShowOver, Fact::ShowOver { .. }) => true,
            _ => false,
        }
    }

    pub fn by_state(self, v: &DeskView, from: &Baseline) -> bool {
        let buckets = v.book.dv01_buckets();
        match self {
            Self::AtRisk => buckets.iter().any(|d| d.abs() >= AT_RISK),
            Self::Flat => buckets.iter().all(|d| d.abs() <= FLAT),
            Self::FlatFront => (buckets[0] + buckets[1]).abs() <= front_threshold(),
            Self::HedgedElsewhere => {
                let elsewhere = v.book.trades()[from.trades..].iter().any(|t| {
                    Some(t.instr) != from.main && !matches!(t.venue, TradeVenue::Spread(_))
                });
                elsewhere && v.book.total_dv01().abs() <= HEDGED * from.total_dv01.abs()
            }
            Self::TwoWay => v
                .orders
                .iter()
                .any(|a| v.orders.iter().any(|b| b.on == a.on && b.side != a.side)),
            Self::NoOrders => v.orders.is_empty(),
            Self::RfqOpen => !v.rfqs.is_empty(),
            Self::AuctionOpen => v.auction_open,
            Self::Invited => v.invited || v.joined,
            Self::Joined => v.joined,
            Self::Read
            | Self::Look(_)
            | Self::Take(_)
            | Self::SpreadTrade
            | Self::Quoted
            | Self::Settled
            | Self::Interest
            | Self::AuctionClose
            | Self::Axe
            | Self::Print
            | Self::Shown
            | Self::ShowOver => false,
        }
    }

    /// Adds risk, or cannot be told not to: refused once stopped out.
    fn needs_risk(self) -> bool {
        matches!(
            self,
            Self::AtRisk
                | Self::HedgedElsewhere
                | Self::TwoWay
                | Self::Take(_)
                | Self::SpreadTrade
                | Self::Quoted
                | Self::Interest
                | Self::Axe
                | Self::Shown
        )
    }

    /// Why the step cannot be done from here, if so. `quoted`: the RFQs the player quoted that
    /// have not ended.
    pub fn blocked(
        self,
        v: &DeskView,
        from: &Baseline,
        day: &Day,
        quoted: &BTreeSet<u64>,
    ) -> Option<Blocked> {
        if matches!(self, Self::Read | Self::Look(_)) {
            return None;
        }
        if v.over {
            return Some(Blocked::DayOver);
        }
        if self.needs_risk() && v.limits.stopped_out() {
            return Some(Blocked::StoppedOut);
        }
        let (off, why) = match self {
            Self::HedgedElsewhere => (from.total_dv01.abs() < FLAT, Blocked::NothingToDo),
            Self::SpreadTrade => (!day.spreads, Blocked::Off),
            Self::Shown | Self::ShowOver if !day.brokers => (true, Blocked::Off),
            Self::ShowOver => (v.at_brokers == 0, Blocked::NothingToDo),
            Self::Settled => (quoted.is_empty(), Blocked::NothingToDo),
            Self::Axe => (day.platforms.is_empty(), Blocked::Off),
            Self::Invited | Self::Joined if day.platforms.is_empty() => (true, Blocked::Off),
            Self::Invited | Self::Joined => (day.next_platform(v.t).is_none(), Blocked::TooLate),
            Self::AuctionOpen | Self::Interest if day.auctions.is_empty() => (true, Blocked::Off),
            Self::AuctionOpen | Self::Interest => {
                let open = v.auction_open || day.next_auction(v.t).is_some();
                (!open, Blocked::TooLate)
            }
            Self::AuctionClose => (!v.auction_open, Blocked::NothingToDo),
            Self::Print => (day.next_print(v.t).is_none(), Blocked::TooLate),
            _ => (false, Blocked::NothingToDo),
        };
        off.then_some(why)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use infl_core::{Bp8, Event, MacroPrint, Party, PrintKind, Segment, Side};
    use infl_risk::TradeRole;

    use super::*;
    use crate::testkit::{Desk, at, day, resting, ticket, y};
    use crate::view::{Fact, Observer, Target};

    /// Whether `w` holds on `desk` for a step begun now, without any event.
    fn holds(w: Waits, desk: &Desk) -> bool {
        w.by_state(&desk.view(), &Baseline::at(&desk.view()))
    }

    fn blocked(w: Waits, desk: &Desk) -> Option<Blocked> {
        let v = desk.view();
        w.blocked(&v, &Baseline::at(&v), &day(), &BTreeSet::new())
    }

    #[test]
    fn reading_steps_wait_for_the_player() {
        assert!(Waits::Read.by_action(Action::Next));
        assert!(!Waits::Read.by_action(Action::Look(Look::Screen)));
        assert!(Waits::Look(Look::Risk).by_action(Action::Look(Look::Risk)));
        assert!(!Waits::Look(Look::Risk).by_action(Action::Look(Look::Screen)));
        assert!(
            !Waits::Look(Look::Risk).by_action(Action::Next),
            "`suite` does not stand for looking"
        );
        assert!(!holds(Waits::Read, &Desk::new()));
    }

    #[test]
    fn taking_a_price_needs_the_side() {
        assert!(Waits::Take(Side::Buy).by_fact(&Fact::Took(Side::Buy)));
        assert!(!Waits::Take(Side::Buy).by_fact(&Fact::Took(Side::Sell)));
        assert!(!Waits::Take(Side::Buy).by_fact(&Fact::SpreadTraded));
    }

    #[test]
    fn at_risk_and_flat_look_at_every_bucket() {
        let mut d = Desk::new();
        assert!(!holds(Waits::AtRisk, &d));
        assert!(holds(Waits::Flat, &d));
        d.take(y(10), Side::Buy, 10);
        assert!(holds(Waits::AtRisk, &d));
        assert!(!holds(Waits::Flat, &d));
        // Flat in total, 10k long the 10y and short the 20y: not flat.
        d.take(y(20), Side::Sell, 5);
        assert!(d.book.total_dv01().abs() < 1e-9);
        assert!(!holds(Waits::Flat, &d));
        d.take(y(20), Side::Buy, 5);
        d.take(y(10), Side::Sell, 10);
        assert!(holds(Waits::Flat, &d));
    }

    #[test]
    fn flat_in_the_front_end_ignores_the_long_end() {
        let mut d = Desk::new();
        d.take(y(30), Side::Buy, 10);
        assert!(holds(Waits::FlatFront, &d));
        // 10mm of 5y is 5k, 40mm is 20k, beyond the head of desk's 15k.
        d.take(y(5), Side::Buy, 10);
        assert!(holds(Waits::FlatFront, &d));
        d.take(y(5), Side::Buy, 30);
        assert!(!holds(Waits::FlatFront, &d));
    }

    #[test]
    fn a_hedge_is_another_tenor_and_at_least_half_of_the_risk() {
        let mut d = Desk::new();
        d.take(y(10), Side::Buy, 10);
        let v = d.view();
        let from = Baseline::at(&v);
        let done = |d: &Desk| Waits::HedgedElsewhere.by_state(&d.view(), &from);
        assert!(!done(&d), "nothing done yet");
        let mut same = d.book.clone();
        d.take(y(10), Side::Sell, 10);
        assert!(!done(&d), "closed in the same tenor");
        std::mem::swap(&mut d.book, &mut same);
        d.take(y(7), Side::Sell, 5);
        assert!(!done(&d), "3.5k of 10k");
        d.take(y(7), Side::Sell, 5);
        assert!(done(&d));
    }

    #[test]
    fn a_hedge_is_not_the_leg_of_a_spread() {
        let mut d = Desk::new();
        d.take(y(10), Side::Buy, 10);
        let from = Baseline::at(&d.view());
        d.trade(y(5), Side::Sell, 20, 209.0, TradeRole::SpreadAggressive);
        assert!(!Waits::HedgedElsewhere.by_state(&d.view(), &from));
    }

    #[test]
    fn a_price_at_a_broker_needs_the_brokers_and_its_end_a_price_there() {
        let shown = Fact::Shown {
            show_id: 4,
            instr: y(10),
        };
        let over = Fact::ShowOver { show_id: 4 };
        assert!(Waits::Shown.by_fact(&shown) && !Waits::Shown.by_fact(&over));
        assert!(Waits::ShowOver.by_fact(&over) && !Waits::ShowOver.by_fact(&shown));
        let on = Day {
            brokers: true,
            ..day()
        };
        let mut d = Desk::new();
        let why = |w: Waits, d: &Desk, day: &Day| {
            let v = d.view();
            w.blocked(&v, &Baseline::at(&v), day, &BTreeSet::new())
        };
        for w in [Waits::Shown, Waits::ShowOver] {
            assert_eq!(why(w, &d, &day()), Some(Blocked::Off));
        }
        assert_eq!(why(Waits::Shown, &d, &on), None);
        assert_eq!(why(Waits::ShowOver, &d, &on), Some(Blocked::NothingToDo));
        d.at_brokers = 1;
        assert_eq!(why(Waits::ShowOver, &d, &on), None);
        d.stop_out();
        assert_eq!(why(Waits::Shown, &d, &on), Some(Blocked::StoppedOut));
    }

    fn worked(buyer: Party, seller: Party, trade_id: u64, size_mm: i64) -> Event {
        Event::WorkupTrade {
            workup_id: 3,
            trade_id,
            instr: y(10),
            buyer,
            seller,
            px: Bp8(1672),
            size_mm,
        }
    }

    /// As an IDB trade: one the player arrives last in is one it took, on its side; the others are
    /// not its doing, or not its own.
    #[test]
    fn the_observer_sees_a_work_up_like_a_trade_on_the_idb() {
        let (me, a, b) = (Party::Player, Party::Dealer(1), Party::Dealer(2));
        let said = |who, want| Event::WorkupSaid {
            workup_id: 3,
            who,
            want,
        };
        let took = |side| Some(Fact::Took(side));
        let mut o = Observer::default();
        assert_eq!(o.see(&said(me, Some((Side::Buy, 40)))), None);
        assert_eq!(o.see(&worked(me, a, 11, 25)), took(Side::Buy));
        assert_eq!(o.see(&worked(me, b, 12, 15)), took(Side::Buy));
        assert_eq!(o.see(&said(b, Some((Side::Buy, 10)))), None);
        assert_eq!(o.see(&worked(b, me, 13, 10)), None, "it was there first");
        assert_eq!(o.see(&worked(a, b, 14, 10)), None);
        assert_eq!(o.see(&said(me, Some((Side::Sell, 10)))), None);
        assert_eq!(o.see(&worked(a, me, 15, 10)), took(Side::Sell));
        assert_eq!(o.see(&said(me, None)), None);
        assert_eq!(o.see(&worked(a, me, 16, 10)), None);
    }

    #[test]
    fn the_observer_sees_the_players_side_of_the_brokers_only() {
        let mut o = Observer::default();
        let show = |by| Event::BrokerShow {
            show_id: 4,
            broker: infl_core::BrokerId(2),
            by,
            instr: y(10),
            side: Side::Buy,
            px: Bp8(1672),
            size_mm: 25,
        };
        let told = |by| Event::BrokerRepeat {
            show_id: 4,
            by,
            deadline: at(9, 0),
        };
        let over = |by| Event::BrokerShowEnd {
            show_id: 4,
            by,
            end: infl_core::ShowEnd::Private,
        };
        let check = |owner| Event::BrokerCheck {
            show_id: 7,
            broker: infl_core::BrokerId(1),
            owner,
            order_id: 9,
            instr: y(5),
            side: Side::Buy,
            px: Bp8(1672),
            size_mm: 25,
            deadline: at(9, 0),
        };
        let done = |owner| Event::BrokerCheckEnd {
            show_id: 7,
            owner,
            end: infl_core::CheckEnd::Repeated,
        };
        let other = Party::Dealer(2);
        for hidden in [
            show(other),
            told(other),
            over(other),
            check(other),
            done(other),
        ] {
            assert_eq!(o.see(&hidden), None, "{hidden:?}");
        }
        let me = Party::Player;
        let instr = y(10);
        let seen: Vec<Option<Fact>> = [show(me), told(me), over(me), check(me), done(me)]
            .iter()
            .map(|e| o.see(e))
            .collect();
        assert_eq!(
            seen,
            [
                Some(Fact::Shown { show_id: 4, instr }),
                Some(Fact::Told { show_id: 4, instr }),
                Some(Fact::ShowOver { show_id: 4 }),
                Some(Fact::Checked {
                    show_id: 7,
                    instr: y(5)
                }),
                Some(Fact::CheckOver { show_id: 7 }),
            ]
        );
    }

    #[test]
    fn nothing_to_hedge_blocks_the_hedge() {
        let mut d = Desk::new();
        assert_eq!(
            blocked(Waits::HedgedElsewhere, &d),
            Some(Blocked::NothingToDo)
        );
        d.take(y(10), Side::Buy, 10);
        assert_eq!(blocked(Waits::HedgedElsewhere, &d), None);
    }

    #[test]
    fn a_two_way_is_both_sides_of_one_thing() {
        let mut d = Desk::new();
        d.orders = vec![
            resting(Target::Outright(y(10)), Side::Buy),
            resting(Target::Outright(y(5)), Side::Sell),
            resting(Target::Spread("5s10s".parse().unwrap()), Side::Sell),
        ];
        assert!(!holds(Waits::TwoWay, &d));
        d.orders.push(resting(Target::Outright(y(10)), Side::Sell));
        assert!(holds(Waits::TwoWay, &d));
        d.orders = vec![
            resting(Target::Spread("5s10s".parse().unwrap()), Side::Buy),
            resting(Target::Spread("5s10s".parse().unwrap()), Side::Sell),
        ];
        assert!(holds(Waits::TwoWay, &d));
    }

    #[test]
    fn no_orders_means_none_resting() {
        let mut d = Desk::new();
        assert!(holds(Waits::NoOrders, &d));
        d.orders = vec![resting(Target::Outright(y(10)), Side::Buy)];
        assert!(!holds(Waits::NoOrders, &d));
    }

    #[test]
    fn an_rfq_to_answer_is_a_state() {
        let mut d = Desk::new();
        assert!(!holds(Waits::RfqOpen, &d));
        d.rfqs = vec![ticket(12, y(10), Side::Sell, at(9, 1))];
        assert!(holds(Waits::RfqOpen, &d));
    }

    #[test]
    fn quoting_and_settling_are_events() {
        let quoted = Fact::Quoted {
            rfq_id: 3,
            px: Bp8(1672),
        };
        let settled = Fact::Settled {
            rfq_id: 3,
            won: false,
            none: true,
            prices: None,
        };
        assert!(Waits::Quoted.by_fact(&quoted));
        assert!(!Waits::Quoted.by_fact(&Fact::Passed { rfq_id: 3 }));
        assert!(Waits::Settled.by_fact(&settled));
        assert!(!Waits::Settled.by_fact(&quoted));
    }

    #[test]
    fn settling_needs_a_quote_outstanding() {
        let d = Desk::new();
        let v = d.view();
        let b = Baseline::at(&v);
        let block = |quoted: &[u64]| {
            let quoted = quoted.iter().copied().collect();
            Waits::Settled.blocked(&v, &b, &day(), &quoted)
        };
        assert_eq!(block(&[]), Some(Blocked::NothingToDo));
        assert_eq!(block(&[3]), None);
    }

    #[test]
    fn spreads_and_interests_are_events() {
        assert!(Waits::SpreadTrade.by_fact(&Fact::SpreadTraded));
        assert!(!Waits::SpreadTrade.by_fact(&Fact::Took(Side::Buy)));
        assert!(Waits::Interest.by_fact(&Fact::Interest));
        assert!(!Waits::Interest.by_fact(&Fact::AuctionClosed));
        assert!(Waits::AuctionClose.by_fact(&Fact::AuctionClosed));
        assert!(!Waits::AuctionClose.by_fact(&Fact::Interest));
    }

    #[test]
    fn an_auction_must_be_ahead_or_open() {
        let mut d = Desk::new();
        assert!(!holds(Waits::AuctionOpen, &d));
        assert_eq!(blocked(Waits::AuctionOpen, &d), None, "14:00 is ahead");
        assert_eq!(blocked(Waits::AuctionClose, &d), Some(Blocked::NothingToDo));
        d.t = at(14, 2);
        d.auction_open = true;
        assert!(holds(Waits::AuctionOpen, &d));
        assert_eq!(blocked(Waits::Interest, &d), None);
        assert_eq!(blocked(Waits::AuctionClose, &d), None);
        d.t = at(14, 5);
        d.auction_open = false;
        assert_eq!(blocked(Waits::AuctionOpen, &d), Some(Blocked::TooLate));
        assert_eq!(blocked(Waits::Interest, &d), Some(Blocked::TooLate));
    }

    #[test]
    fn a_platform_is_joined_on_an_invitation() {
        let mut d = Desk::new();
        for w in [Waits::Invited, Waits::Joined] {
            assert!(!holds(w, &d), "{w:?}");
            assert_eq!(blocked(w, &d), None, "{w:?}: 14:00 is ahead");
        }
        d.invited = true;
        assert!(holds(Waits::Invited, &d) && !holds(Waits::Joined, &d));
        (d.invited, d.joined) = (false, true);
        // It was joined at once: the invitation is there no more.
        assert!(holds(Waits::Invited, &d) && holds(Waits::Joined, &d));
        (d.joined, d.t) = (false, at(14, 5));
        for w in [Waits::Invited, Waits::Joined] {
            assert_eq!(blocked(w, &d), Some(Blocked::TooLate), "{w:?}");
        }
        // In it until its close.
        (d.joined, d.auction_open, d.t) = (true, false, at(13, 56));
        assert_eq!(blocked(Waits::AuctionOpen, &d), None);
        d.stop_out();
        assert_eq!(blocked(Waits::Joined, &d), None, "to reduce");
        assert_eq!(blocked(Waits::Axe, &d), Some(Blocked::StoppedOut));
    }

    #[test]
    fn an_axe_is_an_event_of_a_day_with_platforms() {
        assert!(Waits::Axe.by_fact(&Fact::Axed) && !Waits::Axe.by_fact(&Fact::Interest));
        let d = Desk::new();
        let v = d.view();
        let old = Day {
            platforms: vec![],
            ..day()
        };
        let b = Baseline::at(&v);
        let block = |w: Waits, day: &Day| w.blocked(&v, &b, day, &BTreeSet::new());
        for w in [Waits::Axe, Waits::Invited, Waits::Joined] {
            assert_eq!(block(w, &old), Some(Blocked::Off), "{w:?}");
            assert_eq!(block(w, &day()), None, "{w:?}");
        }
        // The old auctions are still there.
        assert_eq!(block(Waits::Interest, &old), None);
    }

    /// Only of the player, and only the close of what it has joined.
    #[test]
    fn the_observer_sees_the_platforms_of_the_player() {
        let mut o = Observer::default();
        let line = infl_core::PlatformLine::from(y(10));
        let join = |by| Event::PlatformJoin { platform_id: 1, by };
        let leave = |by| Event::PlatformLeave { platform_id: 1, by };
        let interest = |by| Event::PlatformInterest {
            platform_id: 1,
            interest_id: 1,
            by,
            line,
            side: Side::Buy,
            size_mm: 25,
        };
        let axe = |by| Event::AxePost {
            axe_id: 1,
            by,
            instr: y(10),
            side: Side::Buy,
            size_mm: 25,
            px: None,
        };
        let close = Event::PlatformClose { platform_id: 1 };
        let (me, other) = (Party::Player, Party::Dealer(1));
        for hidden in [join(other), interest(other), axe(other), leave(other)] {
            assert_eq!(o.see(&hidden), None, "{hidden:?}");
        }
        assert_eq!(o.see(&close), None, "not joined");
        assert_eq!(o.see(&join(me)), None, "read from the desk");
        assert_eq!(o.see(&interest(me)), Some(Fact::Interest));
        assert_eq!(o.see(&close), Some(Fact::AuctionClosed));
        assert_eq!(o.see(&close), None, "once");
        o.see(&join(me));
        assert_eq!(o.see(&leave(me)), Some(Fact::AuctionClosed), "pulled");
        assert_eq!(o.see(&close), None);
        assert_eq!(o.see(&axe(me)), Some(Fact::Axed));
    }

    #[test]
    fn what_is_switched_off_is_said_so() {
        let d = Desk::new();
        let v = d.view();
        let off = Day {
            spreads: false,
            auctions: vec![],
            ..day()
        };
        let b = Baseline::at(&v);
        let block = |w: Waits, day: &Day| w.blocked(&v, &b, day, &BTreeSet::new());
        for w in [Waits::SpreadTrade, Waits::AuctionOpen, Waits::Interest] {
            assert_eq!(block(w, &off), Some(Blocked::Off), "{w:?}");
            assert_eq!(block(w, &day()), None, "{w:?}");
        }
    }

    #[test]
    fn a_print_must_be_ahead() {
        let mut d = Desk::new();
        assert!(Waits::Print.by_fact(&Fact::Print { surprise: 0.0 }));
        assert!(!Waits::Print.by_fact(&Fact::AuctionClosed));
        assert_eq!(blocked(Waits::Print, &d), None);
        d.t = at(11, 0);
        assert_eq!(blocked(Waits::Print, &d), Some(Blocked::TooLate));
    }

    #[test]
    fn once_stopped_out_only_reducing_and_reading_remain() {
        let mut d = Desk::new();
        d.take(y(10), Side::Buy, 10);
        d.stop_out();
        for w in [
            Waits::Take(Side::Buy),
            Waits::AtRisk,
            Waits::HedgedElsewhere,
            Waits::SpreadTrade,
            Waits::TwoWay,
            Waits::Quoted,
            Waits::Interest,
        ] {
            assert_eq!(blocked(w, &d), Some(Blocked::StoppedOut), "{w:?}");
        }
        for w in [
            Waits::Read,
            Waits::Look(Look::Risk),
            Waits::Flat,
            Waits::FlatFront,
            Waits::NoOrders,
            Waits::RfqOpen,
            Waits::Print,
            Waits::AuctionOpen,
        ] {
            assert_eq!(blocked(w, &d), None, "{w:?}");
        }
    }

    #[test]
    fn after_the_close_only_reading_remains() {
        let mut d = Desk::new();
        d.over = true;
        d.t = at(18, 30);
        assert_eq!(blocked(Waits::Quoted, &d), Some(Blocked::DayOver));
        assert_eq!(blocked(Waits::Flat, &d), Some(Blocked::DayOver));
        assert_eq!(blocked(Waits::Read, &d), None);
    }

    fn rfq_in(rfq_id: u64, panel: Vec<Party>) -> Event {
        Event::RfqIn {
            rfq_id,
            client: Party::Client(1),
            instr: y(10),
            client_side: Side::Buy,
            size_mm: 25,
            deadline: at(9, 1),
            panel,
        }
    }

    #[test]
    fn the_observer_keeps_the_players_rfqs_only() {
        let mut o = Observer::default();
        assert_eq!(o.see(&rfq_in(1, vec![Party::Dealer(1)])), None);
        assert_eq!(
            o.see(&rfq_in(2, vec![Party::Dealer(1), Party::Player])),
            Some(Fact::Asked {
                rfq_id: 2,
                instr: y(10),
                side: Side::Sell
            })
        );
        let quote = |rfq_id, by| Event::RfqQuote {
            rfq_id,
            by,
            px: Bp8(1672),
        };
        assert_eq!(
            o.see(&quote(2, Party::Dealer(1))),
            None,
            "a competitor's quote"
        );
        assert_eq!(
            o.see(&quote(2, Party::Player)),
            Some(Fact::Quoted {
                rfq_id: 2,
                px: Bp8(1672)
            })
        );
        let done = |rfq_id, winner| Event::RfqDone {
            rfq_id,
            winner,
            px: Bp8(1672),
            cover: None,
        };
        assert_eq!(o.see(&done(1, Party::Dealer(1))), None);
        assert_eq!(
            o.see(&done(2, Party::Dealer(1))),
            Some(Fact::Settled {
                rfq_id: 2,
                won: false,
                none: false,
                prices: None
            })
        );
        o.see(&rfq_in(3, vec![Party::Player]));
        assert_eq!(
            o.see(&Event::RfqNoTrade { rfq_id: 3 }),
            Some(Fact::Settled {
                rfq_id: 3,
                won: false,
                none: true,
                prices: None
            })
        );
    }

    #[test]
    fn the_observer_gives_the_cover_to_the_winner_only() {
        let mut o = Observer::default();
        let mut prices = |winner| {
            o.see(&rfq_in(2, vec![Party::Player]));
            let done = Event::RfqDone {
                rfq_id: 2,
                winner,
                px: Bp8(1680),
                cover: Some(Bp8(1690)),
            };
            match o.see(&done) {
                Some(Fact::Settled { prices, .. }) => prices,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(prices(Party::Player), Some((Bp8(1680), Bp8(1690))));
        assert_eq!(prices(Party::Dealer(1)), None);
    }

    #[test]
    fn the_observer_drops_what_is_debrief_only() {
        let mut o = Observer::default();
        for hidden in [
            Event::AgentIntent {
                agent: Party::Client(1),
                archetype: "macro".into(),
                informed: true,
                text: "buys".into(),
            },
            Event::FairCurveSnapshot { pillars: vec![] },
            Event::AuctionInterest {
                session_id: 1,
                interest_id: 1,
                by: Party::Dealer(2),
                instr: y(10),
                side: Side::Buy,
                size_mm: 25,
            },
            Event::IdbTrade {
                trade_id: 1,
                instr: y(10),
                aggressor: Party::Dealer(1),
                aggressor_side: Side::Buy,
                passive: Party::Dealer(2),
                passive_order: 1,
                px: Bp8(1672),
                size_mm: 25,
            },
        ] {
            assert_eq!(o.see(&hidden), None, "{hidden:?}");
        }
    }

    #[test]
    fn the_observer_reads_the_players_trades_and_the_programme() {
        let mut o = Observer::default();
        let took = Event::IdbTrade {
            trade_id: 1,
            instr: y(10),
            aggressor: Party::Player,
            aggressor_side: Side::Sell,
            passive: Party::Dealer(2),
            passive_order: 1,
            px: Bp8(1672),
            size_mm: 25,
        };
        assert_eq!(o.see(&took), Some(Fact::Took(Side::Sell)));
        let print = Event::MacroRelease(MacroPrint {
            id: "x".into(),
            kind: PrintKind::HicpFlashHeadline,
            actual: 1.0,
            consensus: 1.0,
            prior: 1.0,
        });
        assert_eq!(o.see(&print), Some(Fact::Print { surprise: 0.0 }));
        let open = Event::AuctionOpen {
            session_id: 1,
            segment: Segment::Swaps,
            mids: vec![],
            closes_at: at(8, 50),
        };
        assert_eq!(o.see(&open), None, "read from the desk");
        let close = Event::AuctionClose { session_id: 1 };
        assert_eq!(o.see(&close), Some(Fact::AuctionClosed));
    }
}
