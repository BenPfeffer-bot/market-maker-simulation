//! The prices given to brokers, from the event stream: who gave them, whose order was checked,
//! what became of it.

use std::collections::BTreeMap;

use infl_core::{
    Bp8, BrokerId, CheckEnd, Event, EventRecord, Instrument, Party, ShowEnd, Side, SimTime,
};

/// The check of an order for a price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckLine {
    pub t: SimTime,
    pub owner: Party,
    pub order_id: u64,
    /// `None` if the session stopped before.
    pub end: Option<(SimTime, CheckEnd)>,
}

/// A price given to a broker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerLine {
    pub show_id: u64,
    pub t: SimTime,
    pub broker: BrokerId,
    pub by: Party,
    pub instr: Instrument,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub check: Option<CheckLine>,
    /// What was dealt on the check, EUR mm.
    pub dealt_mm: i64,
    /// `None` if the session stopped before.
    pub end: Option<(SimTime, ShowEnd)>,
}

impl BrokerLine {
    /// Did the player give it, or was its order checked?
    pub fn is_players(&self) -> bool {
        let owner = self.check.map(|c| c.owner);
        self.by == Party::Player || owner == Some(Party::Player)
    }
}

/// One line per price given, in time order.
pub fn broker_lines(events: &[EventRecord]) -> Vec<BrokerLine> {
    let mut lines: BTreeMap<u64, BrokerLine> = BTreeMap::new();
    // The show whose check has just ended in a deal: its trade comes next.
    let mut dealt: Option<u64> = None;
    for r in events {
        match &r.event {
            Event::BrokerShow {
                show_id,
                broker,
                by,
                instr,
                side,
                px,
                size_mm,
            } => {
                let line = BrokerLine {
                    show_id: *show_id,
                    t: r.t,
                    broker: *broker,
                    by: *by,
                    instr: *instr,
                    side: *side,
                    px: *px,
                    size_mm: *size_mm,
                    check: None,
                    dealt_mm: 0,
                    end: None,
                };
                lines.insert(*show_id, line);
            }
            Event::BrokerCheck {
                show_id,
                owner,
                order_id,
                ..
            } => {
                if let Some(l) = lines.get_mut(show_id) {
                    l.check = Some(CheckLine {
                        t: r.t,
                        owner: *owner,
                        order_id: *order_id,
                        end: None,
                    });
                }
            }
            Event::BrokerCheckEnd { show_id, end, .. } => {
                let check = lines.get_mut(show_id).and_then(|l| l.check.as_mut());
                if let Some(c) = check {
                    c.end = Some((r.t, *end));
                }
                dealt = (*end == CheckEnd::Dealt).then_some(*show_id);
            }
            Event::IdbTrade { size_mm, .. } => {
                if let Some(l) = dealt.take().and_then(|id| lines.get_mut(&id)) {
                    l.dealt_mm = *size_mm;
                }
            }
            Event::BrokerShowEnd { show_id, end, .. } => {
                if let Some(l) = lines.get_mut(show_id) {
                    l.end = Some((r.t, end.clone()));
                }
            }
            _ => {}
        }
    }
    lines.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Moot, Tenor};

    fn instr() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    fn rec(s: i64, event: Event) -> EventRecord {
        EventRecord {
            seq: s as u64,
            t: SimTime(s * 1000),
            event,
        }
    }

    fn show(s: i64, show_id: u64, by: Party) -> EventRecord {
        rec(
            s,
            Event::BrokerShow {
                show_id,
                broker: BrokerId(2),
                by,
                instr: instr(),
                side: Side::Buy,
                px: Bp8(1600),
                size_mm: 25,
            },
        )
    }

    fn check(s: i64, show_id: u64, owner: Party) -> EventRecord {
        rec(
            s,
            Event::BrokerCheck {
                show_id,
                broker: BrokerId(2),
                owner,
                order_id: 9,
                instr: instr(),
                side: Side::Buy,
                px: Bp8(1600),
                size_mm: 25,
                deadline: SimTime((s + 10) * 1000),
            },
        )
    }

    fn check_end(s: i64, show_id: u64, owner: Party, end: CheckEnd) -> EventRecord {
        rec(
            s,
            Event::BrokerCheckEnd {
                show_id,
                owner,
                end,
            },
        )
    }

    fn trade(s: i64, size_mm: i64) -> EventRecord {
        rec(
            s,
            Event::IdbTrade {
                trade_id: s as u64,
                instr: instr(),
                aggressor: Party::Player,
                aggressor_side: Side::Sell,
                passive: Party::Dealer(1),
                passive_order: 10,
                px: Bp8(1600),
                size_mm,
            },
        )
    }

    fn end(s: i64, show_id: u64, by: Party, end: ShowEnd) -> EventRecord {
        rec(s, Event::BrokerShowEnd { show_id, by, end })
    }

    #[test]
    fn each_price_is_followed_to_its_end() {
        let (me, d1, d2) = (Party::Player, Party::Dealer(1), Party::Dealer(2));
        let lines = broker_lines(&[
            show(1, 1, d1),
            check(1, 1, me),
            trade(2, 99), // someone else's
            show(3, 2, d2),
            end(3, 2, d2, ShowEnd::Opened { order_id: 11 }),
            check_end(4, 1, me, CheckEnd::Dealt),
            trade(4, 10),
            trade(4, 7), // what the rest crossed
            end(4, 1, d1, ShowEnd::Opened { order_id: 12 }),
            show(5, 3, me),
            check(5, 3, d2),
            check_end(6, 3, d2, CheckEnd::Moot(Moot::Print)),
            trade(6, 3),
            end(6, 3, me, ShowEnd::Moot(Moot::Print)),
            show(7, 4, d1),
            check(7, 4, d2),
        ]);
        let ids: Vec<u64> = lines.iter().map(|l| l.show_id).collect();
        assert_eq!(ids, [1, 2, 3, 4]);
        let [a, b, c, d] = &lines[..] else { panic!() };
        assert_eq!((a.by, a.dealt_mm, a.is_players()), (d1, 10, true));
        let at = |s: i64| SimTime(s * 1000);
        assert_eq!(a.check.unwrap().end, Some((at(4), CheckEnd::Dealt)));
        assert_eq!(a.end, Some((at(4), ShowEnd::Opened { order_id: 12 })));
        assert!(b.check.is_none() && !b.is_players() && b.dealt_mm == 0);
        assert_eq!((c.is_players(), c.dealt_mm), (true, 0));
        assert!(!d.is_players() && d.end.is_none() && d.check.unwrap().end.is_none());
    }
}
