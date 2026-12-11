//! The player's trades, and how each was done.

use std::collections::BTreeSet;

use infl_core::{CheckEnd, Event, EventRecord, Party, ShowEnd, Side, SimTime};
use infl_risk::{TradeRecord, TradeRole, TradeVenue};

use crate::LineId;

/// How a trade came to the book.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Channel {
    /// A client's request.
    Rfq,
    /// An outright on the broker's screen.
    Idb,
    /// A price given to a broker by voice, or an order dealt on a check.
    Broker,
    Auction,
    /// A leg of a spread.
    Package,
}

impl Channel {
    pub const ALL: [Channel; 5] = [
        Channel::Rfq,
        Channel::Idb,
        Channel::Broker,
        Channel::Auction,
        Channel::Package,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Channel::Rfq => "RFQ",
            Channel::Idb => "IDB",
            Channel::Broker => "broker",
            Channel::Auction => "auction",
            Channel::Package => "package",
        }
    }
}

/// One trade of the player, or one leg of a package.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Rank among the trades of the book.
    pub n: usize,
    pub line: LineId,
    pub t: SimTime,
    pub side: Side,
    pub mm: i64,
    /// In the unit of its line.
    pub px: f64,
    /// The public mid just before, without the player's orders; the price itself when there
    /// was none.
    pub mid: f64,
    pub channel: Channel,
    /// The player crossed the bid/offer.
    pub taken: bool,
    /// What both legs of a package have in common.
    pub package: Option<u64>,
    /// Who was on the other side, when the player knows it.
    pub with: Option<Party>,
}

impl Fill {
    /// EUR mm, + = long inflation.
    pub fn signed_mm(&self) -> i64 {
        self.side.sign() * self.mm
    }
}

/// What only the events tell of the player's trades: which went through a broker.
#[derive(Clone, Debug, Default)]
pub struct Feed {
    /// Orders opened by a broker for the player.
    opened: BTreeSet<u64>,
    /// An order was dealt on a check: the next IDB trade is that one.
    dealt: bool,
    /// Trades done through a broker.
    trades: BTreeSet<u64>,
}

impl Feed {
    pub fn apply(&mut self, r: &EventRecord) {
        match &r.event {
            Event::BrokerShowEnd {
                by: Party::Player,
                end: ShowEnd::Opened { order_id },
                ..
            } => {
                self.opened.insert(*order_id);
            }
            Event::BrokerCheckEnd { end, .. } => self.dealt = *end == CheckEnd::Dealt,
            Event::IdbTrade {
                trade_id,
                aggressor,
                passive,
                passive_order,
                ..
            } => {
                let dealt = std::mem::take(&mut self.dealt);
                let opened = *passive == Party::Player && self.opened.contains(passive_order);
                let mine = *passive == Party::Player || *aggressor == Party::Player;
                if mine && (dealt || opened) {
                    self.trades.insert(*trade_id);
                }
            }
            _ => {}
        }
    }

    pub fn is_broker(&self, trade_id: u64) -> bool {
        self.trades.contains(&trade_id)
    }
}

/// The trades of a book as fills, in order.
pub fn fills(trades: &[TradeRecord], feed: &Feed) -> Vec<Fill> {
    let of = |(n, t): (usize, &TradeRecord)| {
        let (channel, package) = match t.venue {
            TradeVenue::Rfq(_) => (Channel::Rfq, None),
            TradeVenue::Idb(id) if feed.is_broker(id) => (Channel::Broker, None),
            TradeVenue::Idb(_) => (Channel::Idb, None),
            TradeVenue::Auction(_) => (Channel::Auction, None),
            TradeVenue::Spread(id) | TradeVenue::Fly(id) | TradeVenue::Iota(id) => {
                (Channel::Package, Some(id))
            }
        };
        let px = t.px.as_bp();
        Fill {
            n,
            line: LineId::new(t.instr.to_string()),
            t: t.t,
            side: t.side,
            mm: t.size_mm,
            px,
            // The latent fair is never shown.
            mid: if t.mid_is_fair { px } else { t.mid_bp },
            channel,
            taken: t.role.is_aggressive(),
            package,
            // Only a client gives its name before the debrief.
            with: (t.role == TradeRole::Rfq).then_some(t.counterparty),
        }
    };
    trades.iter().enumerate().map(of).collect()
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;

    /// A trade taken on the screen at its mid.
    pub fn fill(line: &str, side: Side, mm: i64, px: f64) -> Fill {
        Fill {
            n: 0,
            line: LineId::new(line),
            t: SimTime(0),
            side,
            mm,
            px,
            mid: px,
            channel: Channel::Idb,
            taken: true,
            package: None,
            with: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Bp8, Instrument, Tenor};

    fn event(event: Event) -> EventRecord {
        EventRecord {
            seq: 1,
            t: SimTime(0),
            event,
        }
    }

    fn trade(trade_id: u64, aggressor: Party, passive: Party, passive_order: u64) -> EventRecord {
        event(Event::IdbTrade {
            trade_id,
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            aggressor,
            aggressor_side: Side::Buy,
            passive,
            passive_order,
            px: Bp8(1960),
            size_mm: 25,
        })
    }

    fn check(end: CheckEnd) -> EventRecord {
        event(Event::BrokerCheckEnd {
            show_id: 1,
            owner: Party::Player,
            end,
        })
    }

    #[test]
    fn a_trade_is_a_brokers_when_the_order_was_opened_by_one_or_dealt_on_a_check() {
        let (me, other) = (Party::Player, Party::Dealer(1));
        let mut f = Feed::default();
        f.apply(&event(Event::BrokerShowEnd {
            show_id: 1,
            by: me,
            end: ShowEnd::Opened { order_id: 10 },
        }));
        // The order a broker opened, hit; another's order; the player's own order.
        f.apply(&trade(1, other, me, 10));
        f.apply(&trade(2, me, other, 10));
        f.apply(&trade(3, other, me, 11));
        // Dealt on a check, then the next trade is not.
        f.apply(&check(CheckEnd::Dealt));
        f.apply(&trade(4, me, other, 12));
        f.apply(&trade(5, me, other, 13));
        f.apply(&check(CheckEnd::Refused));
        f.apply(&trade(6, me, other, 14));
        // Between others: not the player's.
        f.apply(&check(CheckEnd::Dealt));
        f.apply(&trade(7, other, Party::Dealer(2), 15));
        // The last check is the one that counts.
        f.apply(&check(CheckEnd::Dealt));
        f.apply(&check(CheckEnd::Refused));
        f.apply(&trade(8, me, other, 16));
        let got: Vec<u64> = (1..=8).filter(|id| f.is_broker(*id)).collect();
        assert_eq!(got, [1, 4]);
    }
}
