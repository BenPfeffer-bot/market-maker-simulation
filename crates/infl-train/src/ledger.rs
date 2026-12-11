//! The book of one dealer bank, rebuilt from the events of its session: every trade it did, on
//! every venue, at its price. The session keeps a book for the player only.

use std::collections::BTreeMap;

use infl_core::{Event, EventRecord, Instrument, Party, Side};
use infl_risk::{Book, Pv01Table, TradeRecord, TradeRole, TradeVenue};

/// The trades of `me`.
pub struct Ledger {
    me: Party,
    book: Book,
    /// RFQs asked: instrument, the client's side, size.
    rfqs: BTreeMap<u64, (Instrument, Side, i64)>,
}

impl Ledger {
    pub fn new(me: Party, pv01: Pv01Table) -> Self {
        Self {
            me,
            book: Book::new(pv01),
            rfqs: BTreeMap::new(),
        }
    }

    pub fn book(&self) -> &Book {
        &self.book
    }

    /// Adds the trades of `me` among these events, in their order.
    pub fn record(&mut self, events: &[EventRecord]) {
        for r in events {
            self.on(r);
        }
    }

    fn on(&mut self, r: &EventRecord) {
        let me = self.me;
        // A buyer and a seller, one of them perhaps `me`.
        let between = |buyer: Party, seller: Party| {
            (buyer == me)
                .then_some(Side::Buy)
                .or((seller == me).then_some(Side::Sell))
        };
        match &r.event {
            Event::RfqIn {
                rfq_id,
                instr,
                client_side,
                size_mm,
                ..
            } => {
                self.rfqs.insert(*rfq_id, (*instr, *client_side, *size_mm));
            }
            Event::RfqDone {
                rfq_id, winner, px, ..
            } if *winner == me => {
                if let Some((instr, client_side, size_mm)) = self.rfqs.get(rfq_id).copied() {
                    let venue = TradeVenue::Rfq(*rfq_id);
                    self.add(r, instr, client_side.opposite(), *px, size_mm, venue);
                }
            }
            Event::IdbTrade {
                trade_id,
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let side = (*aggressor == me)
                    .then_some(*aggressor_side)
                    .or((*passive == me).then(|| aggressor_side.opposite()));
                if let Some(side) = side {
                    self.add(r, *instr, side, *px, *size_mm, TradeVenue::Idb(*trade_id));
                }
            }
            Event::SpreadTrade {
                trade_id,
                spread,
                aggressor,
                aggressor_side,
                passive,
                size_mm,
                short_mm,
                short_px,
                long_px,
                ..
            } => {
                let side = (*aggressor == me)
                    .then_some(*aggressor_side)
                    .or((*passive == me).then(|| aggressor_side.opposite()));
                if let Some(side) = side {
                    let venue = TradeVenue::Spread(*trade_id);
                    self.add(r, spread.long_leg(), side, *long_px, *size_mm, venue);
                    let short = side.opposite();
                    self.add(r, spread.short_leg(), short, *short_px, *short_mm, venue);
                }
            }
            Event::AuctionTrade {
                trade_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            }
            | Event::AxeTrade {
                trade_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            }
            | Event::WorkupTrade {
                trade_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } => {
                if let Some(side) = between(*buyer, *seller) {
                    let venue = TradeVenue::Auction(*trade_id);
                    self.add(r, *instr, side, *px, *size_mm, venue);
                }
            }
            Event::PlatformTrade {
                trade_id,
                line,
                buyer,
                seller,
                px,
                size_mm,
                legs,
                ..
            } => {
                let Some(side) = between(*buyer, *seller) else {
                    return;
                };
                let venue = TradeVenue::Auction(*trade_id);
                match (line, legs) {
                    (infl_core::PlatformLine::Outright(instr), _) if instr.is_hicp() => {
                        self.add(r, *instr, side, *px, *size_mm, venue);
                    }
                    // As on their own screens, the FR lines, the bonds and the rate lines are not
                    // followed.
                    (
                        infl_core::PlatformLine::Outright(_)
                        | infl_core::PlatformLine::Bond(..)
                        | infl_core::PlatformLine::Fixing(_)
                        | infl_core::PlatformLine::Roll(_)
                        | infl_core::PlatformLine::Switch(_),
                        _,
                    ) => {}
                    (infl_core::PlatformLine::Spread(spread), Some(legs)) => {
                        self.add(r, spread.long_leg(), side, legs.long_px, *size_mm, venue);
                        let short = side.opposite();
                        self.add(
                            r,
                            spread.short_leg(),
                            short,
                            legs.short_px,
                            legs.short_mm,
                            venue,
                        );
                    }
                    (infl_core::PlatformLine::Fly(fly), Some(legs)) => {
                        let Some(belly) = legs.fly else { return };
                        let [short, middle, long] = fly.legs(side);
                        let px_mm = [
                            (legs.short_px, legs.short_mm),
                            (belly.belly_px, *size_mm),
                            (legs.long_px, belly.long_mm),
                        ];
                        for ((instr, side), (px, mm)) in
                            [short, middle, long].into_iter().zip(px_mm)
                        {
                            self.add(r, instr, side, px, mm, venue);
                        }
                    }
                    (
                        infl_core::PlatformLine::Spread(_) | infl_core::PlatformLine::Fly(_),
                        None,
                    ) => {}
                }
            }
            _ => {}
        }
    }

    fn add(
        &mut self,
        r: &EventRecord,
        instr: Instrument,
        side: Side,
        px: infl_core::Bp8,
        size_mm: i64,
        venue: TradeVenue,
    ) {
        // Only the fields the PnL and the risk read are meaningful here.
        self.book.add_trade(TradeRecord {
            t: r.t,
            instr,
            side,
            px,
            size_mm,
            counterparty: Party::Player,
            venue,
            role: TradeRole::Rfq,
            mid_bp: px.as_bp(),
            fair_bp: px.as_bp(),
            mid_is_fair: false,
            order_seq: r.seq,
            impact_dv01: 0.0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Bp8, SimTime, Tenor};

    fn zc(y: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(y).unwrap())
    }

    fn at(seq: u64, event: Event) -> EventRecord {
        EventRecord {
            seq,
            t: SimTime(seq as i64),
            event,
        }
    }

    #[test]
    fn a_hand_computed_book() {
        let me = Party::Dealer(2);
        let pv01 = Pv01Table::from_map(BTreeMap::from([
            (Tenor::years(5).unwrap(), 4800.0),
            (Tenor::years(10).unwrap(), 9000.0),
        ]));
        let events = [
            // Lifts 10mm 10y at 250 bp.
            Event::IdbTrade {
                trade_id: 1,
                instr: zc(10),
                aggressor: me,
                aggressor_side: Side::Buy,
                passive: Party::Player,
                passive_order: 1,
                px: Bp8(2000),
                size_mm: 10,
            },
            // A client buys 20mm 5y from it at 200 bp.
            Event::RfqIn {
                rfq_id: 7,
                client: Party::Client(3),
                instr: zc(5),
                client_side: Side::Buy,
                size_mm: 20,
                deadline: SimTime(100),
                panel: vec![me, Party::Player],
            },
            Event::RfqDone {
                rfq_id: 7,
                winner: me,
                px: Bp8(1600),
                cover: None,
            },
            // Its bid is hit: buys 5mm 10y at 251 bp.
            Event::IdbTrade {
                trade_id: 2,
                instr: zc(10),
                aggressor: Party::Dealer(1),
                aggressor_side: Side::Sell,
                passive: me,
                passive_order: 2,
                px: Bp8(2008),
                size_mm: 5,
            },
            // Pays 5s10s: buys 4mm 10y at 252 bp, sells 8mm 5y at 201 bp.
            Event::SpreadTrade {
                trade_id: 3,
                spread: "5s10s".parse().unwrap(),
                aggressor: me,
                aggressor_side: Side::Buy,
                passive: Party::Dealer(4),
                passive_order: 3,
                px: Bp8(408),
                size_mm: 4,
                short_mm: 8,
                short_px: Bp8(1608),
                long_px: Bp8(2016),
            },
            // Sells 2mm 5y at 200 bp in an auction.
            Event::AuctionTrade {
                session_id: 1,
                trade_id: 4,
                instr: zc(5),
                buyer: Party::Dealer(3),
                seller: me,
                px: Bp8(1600),
                size_mm: 2,
            },
            // Not its trade.
            Event::IdbTrade {
                trade_id: 5,
                instr: zc(10),
                aggressor: Party::Dealer(1),
                aggressor_side: Side::Buy,
                passive: Party::Player,
                passive_order: 4,
                px: Bp8(2000),
                size_mm: 50,
            },
        ];
        let events: Vec<EventRecord> = events
            .into_iter()
            .enumerate()
            .map(|(i, e)| at(i as u64, e))
            .collect();
        let mut ledger = Ledger::new(me, pv01);
        ledger.record(&events);
        let book = ledger.book();
        assert_eq!(book.position(zc(10)), 10 + 5 + 4);
        assert_eq!(book.position(zc(5)), -20 - 8 - 2);
        // Marks 10y 252, 5y 199:
        // 10y: 10·9000·(252-250) + 5·9000·(252-251) + 4·9000·0 = 225 000
        // 5y: -20·4800·(199-200) - 8·4800·(199-201) - 2·4800·(199-200) = 182 400
        let pnl = book.pnl(|i| if i == zc(10) { 252.0 } else { 199.0 });
        assert!((pnl - 407_400.0).abs() < 1e-6, "{pnl}");
    }
}
