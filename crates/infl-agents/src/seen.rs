//! What a trader sees of what happens: the boundary between the simulation and a belief.
//!
//! [`Eye::see`] turns an event of the journal into what one party may know of it, and nothing
//! else reaches a belief. A trader sees the tape without names, its own trades (with the name
//! of the other side, except in an auction, where it is never given up), the RFQs it was asked
//! for and how they ended for it, and of a work-up its own trades, then the volume of the others. It never sees a position, a limit, an intent, the latent
//! fair, the player's commands, whose a resting order or an interest is, or who won an RFQ.
//!
//! The other way in is the [`Screen`], the prices of others: whole ticks shown to everyone. What
//! values a price is the rest of the screen, without the trader's own orders nor any of whoever
//! shows it, so that nobody can make its own price look stale or fair. Neither holds a float: no
//! level of the latent fair, nor of a dealer's view of it, fits through.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Event, Instrument, Party, PlatformLine, Side, SimTime};

/// One outright leg of a trade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leg {
    pub instr: Instrument,
    pub side: Side,
    pub mm: i64,
}

/// What a trader sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Its own trade, its side of each leg. `with`: none if the name is not given up.
    Own {
        trade_id: u64,
        with: Option<Party>,
        legs: Vec<Leg>,
    },
    /// A trade of others, the aggressor's side of each leg. `traders_only`: in an auction,
    /// where clients do not deal and sides mean nothing.
    Tape {
        trade_id: u64,
        traders_only: bool,
        legs: Vec<Leg>,
    },
    /// A client asked it, and `rivals` others.
    Asked {
        rfq_id: u64,
        instr: Instrument,
        client_side: Side,
        size_mm: i64,
        rivals: usize,
    },
    Won {
        rfq_id: u64,
    },
    /// Done away.
    Lost {
        rfq_id: u64,
    },
    /// No trade.
    Gone {
        rfq_id: u64,
    },
}

/// The best price of others on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Price {
    pub px: Bp8,
    /// (bid, offer) without any order of whoever shows it, if there are both.
    pub rest: Option<(Bp8, Bp8)>,
}

/// One instrument on the screen of others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenLine {
    pub instr: Instrument,
    pub bid: Option<Price>,
    pub offer: Option<Price>,
}

/// The screen of others at a step, as one trader sees it.
#[derive(Clone, Copy, Debug)]
pub struct Screen<'a> {
    pub t: SimTime,
    /// By pillar.
    pub lines: &'a [ScreenLine],
}

/// The best price of each owner on both sides of a book, best first: three are enough. Names stay
/// on this side of the boundary.
#[derive(Clone, Debug, Default)]
pub struct Ladder {
    pub bids: Vec<(Party, Bp8)>,
    pub offers: Vec<(Party, Bp8)>,
}

impl ScreenLine {
    /// What `me` sees of a book.
    pub fn of(instr: Instrument, book: &Ladder, me: Party) -> Self {
        let best = |side: &[(Party, Bp8)], but: Party| {
            let other = |x: &&(Party, Bp8)| x.0 != me && x.0 != but;
            side.iter().find(other).copied()
        };
        let price = |side: &[(Party, Bp8)]| {
            let (owner, px) = best(side, me)?;
            let rest = best(&book.bids, owner).zip(best(&book.offers, owner));
            let rest = rest.map(|(bid, offer)| (bid.1, offer.1));
            Some(Price { px, rest })
        };
        Self {
            instr,
            bid: price(&book.bids),
            offer: price(&book.offers),
        }
    }
}

/// The eyes of one trader.
#[derive(Clone, Debug)]
pub struct Eye {
    me: Party,
    /// The RFQs it was asked for that are still open.
    asked: BTreeSet<u64>,
    /// Of each open work-up, the last trade of others and their volume: told at its end.
    worked: BTreeMap<u64, (u64, i64)>,
}

impl Eye {
    pub fn new(me: Party) -> Self {
        Self {
            me,
            asked: BTreeSet::new(),
            worked: BTreeMap::new(),
        }
    }

    /// What it sees of an event, if anything.
    pub fn see(&mut self, event: &Event) -> Option<Seen> {
        match event {
            Event::IdbTrade {
                trade_id,
                instr,
                aggressor,
                aggressor_side,
                passive,
                size_mm,
                ..
            } => {
                let legs = |side| {
                    let (instr, mm) = (*instr, *size_mm);
                    vec![Leg { instr, side, mm }]
                };
                Some(self.trade(*trade_id, *aggressor, *passive, *aggressor_side, legs))
            }
            Event::SpreadTrade {
                trade_id,
                spread,
                aggressor,
                aggressor_side,
                passive,
                size_mm,
                short_mm,
                ..
            } => {
                let legs = |side| {
                    let sizes = [*short_mm, *size_mm];
                    let legs = spread.legs(side).into_iter().zip(sizes);
                    legs.map(|((instr, side), mm)| Leg { instr, side, mm })
                        .collect()
                };
                Some(self.trade(*trade_id, *aggressor, *passive, *aggressor_side, legs))
            }
            Event::AuctionTrade {
                trade_id,
                instr,
                buyer,
                seller,
                size_mm,
                ..
            } => {
                let (instr, mm, trade_id) = (*instr, *size_mm, *trade_id);
                let legs = |side| vec![Leg { instr, side, mm }];
                let own = |side| Seen::Own {
                    trade_id,
                    with: None,
                    legs: legs(side),
                };
                Some(if *buyer == self.me {
                    own(Side::Buy)
                } else if *seller == self.me {
                    own(Side::Sell)
                } else {
                    Seen::Tape {
                        trade_id,
                        traders_only: true,
                        legs: legs(Side::Buy),
                    }
                })
            }
            // On the tape at the end only, as one line.
            Event::WorkupTrade {
                workup_id,
                trade_id,
                instr,
                buyer,
                seller,
                size_mm,
                ..
            } => {
                let side = if *buyer == self.me {
                    Side::Buy
                } else if *seller == self.me {
                    Side::Sell
                } else {
                    let (last, mm) = self.worked.entry(*workup_id).or_default();
                    (*last, *mm) = (*trade_id, *mm + size_mm);
                    return None;
                };
                let (instr, mm) = (*instr, *size_mm);
                Some(Seen::Own {
                    trade_id: *trade_id,
                    with: None,
                    legs: vec![Leg { instr, side, mm }],
                })
            }
            Event::WorkupEnd {
                workup_id, instr, ..
            } => {
                let (trade_id, mm) = self.worked.remove(workup_id)?;
                let (instr, side) = (*instr, Side::Buy);
                Some(Seen::Tape {
                    trade_id,
                    traders_only: true,
                    legs: vec![Leg { instr, side, mm }],
                })
            }
            // A platform's trades are not on the tape.
            Event::PlatformTrade {
                trade_id,
                line,
                buyer,
                seller,
                size_mm,
                legs,
                ..
            } if *buyer == self.me || *seller == self.me => {
                let side = if *buyer == self.me {
                    Side::Buy
                } else {
                    Side::Sell
                };
                let leg = |(instr, side): (Instrument, Side), mm| Leg { instr, side, mm };
                let legs = match (line, legs) {
                    // As on their own screens, the FR lines and the bonds are not followed.
                    (PlatformLine::Outright(i), _) if !i.is_hicp() => return None,
                    (
                        PlatformLine::Bond(..)
                        | PlatformLine::Fixing(_)
                        | PlatformLine::Roll(_)
                        | PlatformLine::Switch(_),
                        _,
                    ) => {
                        return None;
                    }
                    (PlatformLine::Outright(i), _) => vec![leg((*i, side), *size_mm)],
                    (PlatformLine::Spread(_), None) => return None,
                    (PlatformLine::Spread(s), Some(l)) => {
                        let [short, long] = s.legs(side);
                        vec![leg(short, l.short_mm), leg(long, *size_mm)]
                    }
                    (PlatformLine::Fly(f), Some(l)) => {
                        let long_mm = l.fly.map(|b| b.long_mm)?;
                        let [short, belly, long] = f.legs(side);
                        vec![
                            leg(short, l.short_mm),
                            leg(belly, *size_mm),
                            leg(long, long_mm),
                        ]
                    }
                    (PlatformLine::Fly(_), None) => return None,
                };
                Some(Seen::Own {
                    trade_id: *trade_id,
                    with: None,
                    legs,
                })
            }
            Event::AxeTrade {
                trade_id,
                instr,
                buyer,
                seller,
                size_mm,
                ..
            } if *buyer == self.me || *seller == self.me => {
                let (instr, mm) = (*instr, *size_mm);
                let legs = |side| vec![Leg { instr, side, mm }];
                Some(self.trade(*trade_id, *buyer, *seller, Side::Buy, legs))
            }
            Event::RfqIn {
                rfq_id,
                instr,
                client_side,
                size_mm,
                panel,
                ..
            } if panel.contains(&self.me) => {
                self.asked.insert(*rfq_id);
                Some(Seen::Asked {
                    rfq_id: *rfq_id,
                    instr: *instr,
                    client_side: *client_side,
                    size_mm: *size_mm,
                    rivals: panel.len() - 1,
                })
            }
            Event::RfqDone { rfq_id, winner, .. } if self.asked.remove(rfq_id) => {
                let rfq_id = *rfq_id;
                Some(if *winner == self.me {
                    Seen::Won { rfq_id }
                } else {
                    Seen::Lost { rfq_id }
                })
            }
            Event::RfqNoTrade { rfq_id } if self.asked.remove(rfq_id) => {
                Some(Seen::Gone { rfq_id: *rfq_id })
            }
            // Everything else is either on the screen or hidden.
            _ => None,
        }
    }

    fn trade(
        &self,
        trade_id: u64,
        aggressor: Party,
        passive: Party,
        side: Side,
        legs: impl Fn(Side) -> Vec<Leg>,
    ) -> Seen {
        let (with, side) = if aggressor == self.me {
            (passive, side)
        } else if passive == self.me {
            (aggressor, side.opposite())
        } else {
            return Seen::Tape {
                trade_id,
                traders_only: false,
                legs: legs(side),
            };
        };
        Seen::Own {
            trade_id,
            with: Some(with),
            legs: legs(side),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{
        Bp8, Command, Event, Headline, Instrument, LimitState, Party, Segment, Side, SimTime, Tenor,
    };

    const ME: Party = Party::Dealer(2);

    fn zc(y: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(y).unwrap())
    }

    fn see(e: &Event) -> Option<Seen> {
        Eye::new(ME).see(e)
    }

    fn idb(aggressor: Party, passive: Party) -> Event {
        Event::IdbTrade {
            trade_id: 7,
            instr: zc(10),
            aggressor,
            aggressor_side: Side::Buy,
            passive,
            passive_order: 99,
            px: Bp8(1600),
            size_mm: 25,
        }
    }

    fn package(aggressor: Party, passive: Party) -> Event {
        Event::SpreadTrade {
            trade_id: 8,
            spread: "5s10s".parse().unwrap(),
            aggressor,
            aggressor_side: Side::Buy,
            passive,
            passive_order: 99,
            px: Bp8(80),
            size_mm: 10,
            short_mm: 19,
            short_px: Bp8(1500),
            long_px: Bp8(1580),
        }
    }

    fn auction(buyer: Party, seller: Party) -> Event {
        Event::AuctionTrade {
            session_id: 1,
            trade_id: 9,
            instr: zc(10),
            buyer,
            seller,
            px: Bp8(1600),
            size_mm: 10,
        }
    }

    const OTHERS: [Party; 4] = [
        Party::Player,
        Party::Dealer(1),
        Party::Dealer(5),
        Party::Client(3),
    ];

    #[test]
    fn the_tape_of_others_has_no_names() {
        for trade in [idb, package, auction] {
            let one = see(&trade(OTHERS[0], OTHERS[1]));
            assert!(matches!(one, Some(Seen::Tape { .. })), "{one:?}");
            for a in OTHERS {
                for b in OTHERS {
                    assert_eq!(see(&trade(a, b)), one, "{a} {b}");
                }
            }
        }
    }

    #[test]
    fn its_own_trade_names_the_other_side_and_is_not_on_its_tape() {
        let leg = |side| {
            vec![Leg {
                instr: zc(10),
                side,
                mm: 25,
            }]
        };
        assert_eq!(
            see(&idb(ME, Party::Player)),
            Some(Seen::Own {
                trade_id: 7,
                with: Some(Party::Player),
                legs: leg(Side::Buy)
            })
        );
        assert_eq!(
            see(&idb(Party::Client(5), ME)),
            Some(Seen::Own {
                trade_id: 7,
                with: Some(Party::Client(5)),
                legs: leg(Side::Sell)
            })
        );
        // A package is one trade of two legs, from its side: it sold the steepener.
        let legs = vec![
            Leg {
                instr: zc(5),
                side: Side::Buy,
                mm: 19,
            },
            Leg {
                instr: zc(10),
                side: Side::Sell,
                mm: 10,
            },
        ];
        assert_eq!(
            see(&package(Party::Player, ME)),
            Some(Seen::Own {
                trade_id: 8,
                with: Some(Party::Player),
                legs
            })
        );
    }

    #[test]
    fn an_auction_never_gives_up_the_other_side() {
        let legs = vec![Leg {
            instr: zc(10),
            side: Side::Sell,
            mm: 10,
        }];
        let want = Seen::Own {
            trade_id: 9,
            with: None,
            legs,
        };
        for other in OTHERS {
            assert_eq!(see(&auction(other, ME)), Some(want.clone()));
        }
    }

    fn rfq_in(panel: &[Party]) -> Event {
        Event::RfqIn {
            rfq_id: 4,
            client: Party::Client(1),
            instr: zc(30),
            client_side: Side::Buy,
            size_mm: 50,
            deadline: SimTime(9),
            panel: panel.to_vec(),
        }
    }

    fn done(winner: Party) -> Event {
        Event::RfqDone {
            rfq_id: 4,
            winner,
            px: Bp8(1600),
            cover: Some(Bp8(1601)),
        }
    }

    #[test]
    fn of_an_rfq_it_was_asked_for_it_sees_how_many_others_and_whether_it_won() {
        let mut eye = Eye::new(ME);
        let panel = [Party::Player, ME, Party::Dealer(4)];
        let asked = Seen::Asked {
            rfq_id: 4,
            instr: zc(30),
            client_side: Side::Buy,
            size_mm: 50,
            rivals: 2,
        };
        assert_eq!(eye.see(&rfq_in(&panel)), Some(asked.clone()));
        let mut twin = Eye::new(ME);
        // Who the others are does not show.
        let other_panel = [ME, Party::Dealer(1), Party::Dealer(3)];
        assert_eq!(twin.see(&rfq_in(&other_panel)), Some(asked));
        assert_eq!(
            eye.see(&done(Party::Player)),
            Some(Seen::Lost { rfq_id: 4 })
        );
        assert_eq!(
            twin.see(&done(Party::Dealer(3))),
            Some(Seen::Lost { rfq_id: 4 })
        );
        // Once only.
        assert_eq!(eye.see(&done(Party::Player)), None);
        let mut won = Eye::new(ME);
        won.see(&rfq_in(&panel));
        assert_eq!(won.see(&done(ME)), Some(Seen::Won { rfq_id: 4 }));
        let mut none = Eye::new(ME);
        none.see(&rfq_in(&panel));
        assert_eq!(
            none.see(&Event::RfqNoTrade { rfq_id: 4 }),
            Some(Seen::Gone { rfq_id: 4 })
        );
    }

    #[test]
    fn an_rfq_it_was_not_asked_for_does_not_exist() {
        let mut eye = Eye::new(ME);
        assert_eq!(eye.see(&rfq_in(&[Party::Player, Party::Dealer(1)])), None);
        assert_eq!(eye.see(&done(Party::Player)), None);
        assert_eq!(eye.see(&Event::RfqNoTrade { rfq_id: 4 }), None);
        let quote = |by| Event::RfqQuote {
            rfq_id: 4,
            by,
            px: Bp8(1),
        };
        assert_eq!(eye.see(&quote(Party::Player)), None);
    }

    fn line(bids: &[(Party, i64)], offers: &[(Party, i64)]) -> ScreenLine {
        let side = |x: &[(Party, i64)]| x.iter().map(|(p, px)| (*p, Bp8(*px))).collect();
        let book = Ladder {
            bids: side(bids),
            offers: side(offers),
        };
        ScreenLine::of(zc(10), &book, ME)
    }

    /// The player's offer at 1590 against bids at 1588, the next offer at 1600: it is judged by
    /// 1588 / 1600, without its own bid at 1589.
    #[test]
    fn a_price_is_judged_by_the_rest_of_the_screen() {
        let (p, a, b) = (Party::Player, Party::Dealer(1), Party::Dealer(5));
        let l = line(
            &[(p, 1589), (a, 1588), (ME, 1587)],
            &[(p, 1590), (ME, 1595), (b, 1600)],
        );
        let offer = l.offer.unwrap();
        assert_eq!(
            (offer.px, offer.rest),
            (Bp8(1590), Some((Bp8(1588), Bp8(1600))))
        );
        // Without its own orders, and nobody else on one side: nothing judges it.
        let l = line(&[(p, 1589), (ME, 1587)], &[(p, 1590), (b, 1600)]);
        assert_eq!(l.offer.unwrap().rest, None);
        assert!(line(&[], &[(ME, 1590)]).offer.is_none());
    }

    #[test]
    fn the_screen_has_no_names() {
        let see = |x: Party, y: Party, z: Party| {
            line(
                &[(x, 1588), (y, 1587), (z, 1586)],
                &[(y, 1600), (z, 1601), (x, 1602)],
            )
        };
        let one = see(OTHERS[0], OTHERS[1], OTHERS[2]);
        assert_eq!(one, see(OTHERS[2], OTHERS[0], OTHERS[1]));
        assert_eq!(one, see(OTHERS[1], OTHERS[2], OTHERS[0]));
    }

    /// A platform gives up no name either, and its trades are not on the tape.
    fn worked(buyer: Party, seller: Party, trade_id: u64, size_mm: i64) -> Event {
        Event::WorkupTrade {
            workup_id: 3,
            trade_id,
            instr: zc(10),
            buyer,
            seller,
            px: Bp8(1600),
            size_mm,
        }
    }

    fn worked_up(volume_mm: i64) -> Event {
        Event::WorkupEnd {
            workup_id: 3,
            broker: infl_core::BrokerId(1),
            instr: zc(10),
            px: Bp8(1600),
            volume_mm,
            why: infl_core::WorkupOver::NobodyLeft,
        }
    }

    /// Its own side at once, without the other name; the volume of the others on the tape at the
    /// end, as one line without sides.
    #[test]
    fn of_a_work_up_it_sees_its_own_trades_then_the_volume_of_the_others() {
        let leg = |side, mm| {
            vec![Leg {
                instr: zc(10),
                side,
                mm,
            }]
        };
        let own = |trade_id, side, mm| {
            Some(Seen::Own {
                trade_id,
                with: None,
                legs: leg(side, mm),
            })
        };
        let (a, b) = (Party::Player, Party::Dealer(5));
        let mut eye = Eye::new(ME);
        assert_eq!(eye.see(&worked(ME, a, 11, 25)), own(11, Side::Buy, 25));
        assert_eq!(eye.see(&worked(b, ME, 12, 10)), own(12, Side::Sell, 10));
        assert_eq!(eye.see(&worked(a, b, 13, 5)), None, "not on the tape yet");
        assert_eq!(eye.see(&worked(b, a, 14, 20)), None);
        let line = Seen::Tape {
            trade_id: 14,
            traders_only: true,
            legs: leg(Side::Buy, 25),
        };
        assert_eq!(eye.see(&worked_up(60)), Some(line));
        // Nothing of the others, or nothing at all.
        assert_eq!(eye.see(&worked_up(0)), None);
        eye.see(&worked(ME, a, 21, 25));
        assert_eq!(eye.see(&worked_up(25)), None);
    }

    #[test]
    fn of_a_platform_one_sees_ones_own_fills() {
        let trade = |line: &str, buyer, seller, legs| Event::PlatformTrade {
            platform_id: 1,
            trade_id: 9,
            line: line.parse().unwrap(),
            buyer,
            seller,
            px: Bp8(8),
            size_mm: 10,
            legs,
        };
        let own = |legs| {
            Some(Seen::Own {
                trade_id: 9,
                with: None,
                legs,
            })
        };
        let leg = |years, side, mm| Leg {
            instr: zc(years),
            side,
            mm,
        };
        for other in OTHERS {
            assert_eq!(
                see(&trade("10y", other, ME, None)),
                own(vec![leg(10, Side::Sell, 10)])
            );
            let package = infl_core::PackageLegs {
                short_mm: 19,
                short_px: Bp8(1600),
                long_px: Bp8(1608),
                fly: None,
            };
            assert_eq!(
                see(&trade("5s10s", ME, other, Some(package))),
                own(vec![leg(5, Side::Sell, 19), leg(10, Side::Buy, 10)])
            );
        }
        let others = trade("10y", OTHERS[0], OTHERS[1], None);
        assert_eq!(see(&others), None);
    }

    /// An axe trade is done through a broker, who then gives up the names; it is not on the tape.
    #[test]
    fn of_an_axe_one_sees_ones_own_trade() {
        let trade = |buyer, seller| Event::AxeTrade {
            trade_id: 9,
            enquiry_id: 1,
            instr: zc(10),
            buyer,
            seller,
            px: Bp8(1960),
            size_mm: 10,
        };
        let legs = vec![Leg {
            instr: zc(10),
            side: Side::Sell,
            mm: 10,
        }];
        let own = Seen::Own {
            trade_id: 9,
            with: Some(Party::Player),
            legs,
        };
        assert_eq!(see(&trade(Party::Player, ME)), Some(own));
        assert_eq!(see(&trade(OTHERS[0], OTHERS[1])), None);
    }

    #[test]
    fn nothing_hidden_is_seen() {
        let cmd = Command::CancelAll;
        for e in [
            Event::FairCurveSnapshot {
                pillars: vec![(Tenor::years(10).unwrap(), 2.0)],
            },
            Event::AgentIntent {
                agent: Party::Dealer(1),
                archetype: "dealer".into(),
                informed: true,
                text: "hedging".into(),
            },
            Event::PlayerCommand { cmd: cmd.clone() },
            Event::CommandRejected {
                cmd,
                reason: "no".into(),
            },
            Event::LimitStatus {
                limit: "x".into(),
                usage: 0.9,
                state: LimitState::Warn,
            },
            Event::HodMessage { text: "cut".into() },
            Event::IdbOrder {
                order_id: 1,
                by: Party::Player,
                instr: zc(10),
                side: Side::Buy,
                px: Bp8(1),
                size_mm: 1,
            },
            Event::IdbCancel { order_id: 1 },
            Event::AuctionInterest {
                session_id: 1,
                interest_id: 1,
                by: Party::Player,
                instr: zc(10),
                side: Side::Buy,
                size_mm: 1,
            },
            Event::AuctionOpen {
                session_id: 1,
                segment: Segment::Swaps,
                mids: vec![],
                closes_at: SimTime(1),
            },
            Event::Headline(Headline {
                text: "x".into(),
                tags: vec![],
            }),
        ] {
            assert_eq!(see(&e), None, "{e:?}");
        }
    }
}
