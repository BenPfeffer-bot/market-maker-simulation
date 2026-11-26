//! What each broker says of its part of the curve as it happens: trades, an offer lifted and
//! refreshed, an order being worked, a price that is locked in a work-up, a quiet spell.
//!
//! Folded from what everyone sees (the tape, the screen, the public side of the work-ups), never
//! from who is behind it. Every line carries the numbers of the events it rests on.

use std::collections::BTreeMap;

use infl_core::{Bp8, BrokerId, Event, EventRecord, Instrument, Side, SimTime};

use crate::brokers::word;

/// A price that comes back within this after it traded is refreshed.
const REFRESH_MS: i64 = 30 * SimTime::SECOND;
/// From the second time within this, an order is being worked.
const WORKING_MS: i64 = 15 * SimTime::MINUTE;
/// A part of the curve where nothing trades for this long is quiet.
const QUIET_MS: i64 = 30 * SimTime::MINUTE;

/// A line of a broker's talk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub broker: BrokerId,
    pub text: String,
    /// The events behind it, by number.
    pub behind: Vec<u64>,
    /// For the squawk too: what the screen does not say by itself.
    pub aloud: bool,
}

/// The broker that looks after a tenor (placeholder, reference/assumptions.md): up to 5y, up to 12y,
/// beyond.
pub fn looks_after(instr: Instrument) -> BrokerId {
    match instr.tenor().n_years() {
        ..=5 => BrokerId(1),
        6..=12 => BrokerId(2),
        _ => BrokerId(3),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Chatter {
    /// The last trade against each side of each tenor: price, time, number.
    hit: BTreeMap<(Instrument, Side), (Bp8, SimTime, u64)>,
    /// How often a price came back, since when, and the events.
    worked: BTreeMap<(Instrument, Side, Bp8), (SimTime, Vec<u64>)>,
    /// Per broker, the last thing done: when, its number, and whether it has been called quiet.
    last: BTreeMap<BrokerId, (SimTime, u64, bool)>,
    /// The price of each work-up, and its opening.
    workups: BTreeMap<u64, u64>,
}

impl Chatter {
    /// Folds one event in: what is said of it.
    pub fn apply(&mut self, r: &EventRecord) -> Vec<Line> {
        let mut out = self.quiet(r);
        match &r.event {
            Event::SessionStart { .. } => {
                for b in crate::brokers::all() {
                    self.last.insert(b, (r.t, r.seq, false));
                }
            }
            Event::IdbTrade {
                instr,
                aggressor_side,
                px,
                size_mm,
                ..
            } => {
                let side = aggressor_side.opposite();
                self.hit.insert((*instr, side), (*px, r.t, r.seq));
                let broker = looks_after(*instr);
                self.last.insert(broker, (r.t, r.seq, false));
                let what = match aggressor_side {
                    Side::Buy => "lifted",
                    Side::Sell => "hit",
                };
                out.push(Line {
                    broker,
                    text: format!("{instr} {what} at {px}, {size_mm}"),
                    behind: vec![r.seq],
                    aloud: false,
                });
            }
            Event::IdbOrder {
                instr, side, px, ..
            } => out.extend(self.refreshed(r, *instr, *side, *px)),
            Event::WorkupOpen {
                workup_id,
                broker,
                instr,
                px,
                ..
            } => {
                self.workups.insert(*workup_id, r.seq);
                out.push(Line {
                    broker: *broker,
                    text: format!(
                        "{instr} locked at {px}, working it up (#{workup_id}): choice, who wants \
                         more?"
                    ),
                    behind: vec![r.seq],
                    aloud: true,
                });
            }
            Event::WorkupEnd {
                workup_id,
                broker,
                instr,
                px,
                volume_mm,
                ..
            } => {
                let opened = self.workups.remove(workup_id);
                let what = match volume_mm {
                    0 => "nobody for more".to_string(),
                    mm => format!("{mm} more done, over"),
                };
                out.push(Line {
                    broker: *broker,
                    text: format!("{instr} {px}: {what}"),
                    behind: opened.into_iter().chain([r.seq]).collect(),
                    aloud: true,
                });
            }
            _ => {}
        }
        out
    }

    /// A price is back where it has just traded.
    fn refreshed(
        &mut self,
        r: &EventRecord,
        instr: Instrument,
        side: Side,
        px: Bp8,
    ) -> Option<Line> {
        let (at, t, seq) = *self.hit.get(&(instr, side))?;
        if at != px || r.t.0 - t.0 > REFRESH_MS {
            return None;
        }
        // Once for each trade.
        self.hit.remove(&(instr, side));
        let (since, behind) = self
            .worked
            .entry((instr, side, px))
            .or_insert((t, Vec::new()));
        if r.t.0 - since.0 > WORKING_MS {
            (*since, *behind) = (t, Vec::new());
        }
        behind.extend([seq, r.seq]);
        let word = word(side);
        let text = match behind.len() {
            2 => format!("{instr} {word} refreshed at {px}"),
            _ => format!("{instr} {word} refreshed again at {px}: somebody is working an order"),
        };
        Some(Line {
            broker: looks_after(instr),
            text,
            behind: behind.clone(),
            aloud: true,
        })
    }

    /// The brokers whose part has been quiet for long enough, once.
    fn quiet(&mut self, r: &EventRecord) -> Vec<Line> {
        let mut out = Vec::new();
        for (broker, (t, seq, told)) in &mut self.last {
            if !*told && r.t.0 - t.0 >= QUIET_MS {
                *told = true;
                out.push(Line {
                    broker: *broker,
                    text: format!("quiet here: nothing done since {t}"),
                    behind: vec![*seq],
                    aloud: false,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Party, Tenor, WorkupOver};

    const A: Party = Party::Dealer(1);
    const B: Party = Party::Dealer(2);
    const T: SimTime = SimTime(9 * SimTime::HOUR);

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    fn rec(seq: u64, s: i64, event: Event) -> EventRecord {
        EventRecord {
            seq,
            t: T.plus(s * SimTime::SECOND),
            event,
        }
    }

    fn trade(years: u32, side: Side, px: i64) -> Event {
        Event::IdbTrade {
            trade_id: 1,
            instr: zc(years),
            aggressor: A,
            aggressor_side: side,
            passive: B,
            passive_order: 1,
            px: Bp8(px),
            size_mm: 25,
        }
    }

    fn order(years: u32, side: Side, px: i64) -> Event {
        Event::IdbOrder {
            order_id: 9,
            by: B,
            instr: zc(years),
            side,
            px: Bp8(px),
            size_mm: 25,
        }
    }

    fn said(c: &mut Chatter, r: EventRecord) -> Vec<(u8, String, Vec<u64>)> {
        let lines = c.apply(&r).into_iter();
        lines.map(|l| (l.broker.0, l.text, l.behind)).collect()
    }

    fn one(b: u8, text: &str, behind: &[u64]) -> Vec<(u8, String, Vec<u64>)> {
        vec![(b, text.to_string(), behind.to_vec())]
    }

    #[test]
    fn a_trade_is_told_by_the_broker_of_that_part_of_the_curve() {
        let mut c = Chatter::default();
        for (years, b) in [(2, 1), (5, 1), (7, 2), (10, 2), (15, 3), (30, 3)] {
            let t = format!("{years}y lifted at 210.250, 25");
            assert_eq!(
                said(&mut c, rec(years.into(), 0, trade(years, Side::Buy, 1682))),
                one(b, &t, &[years.into()])
            );
        }
        let t = rec(40, 1, trade(10, Side::Sell, 1680));
        assert_eq!(said(&mut c, t), one(2, "10y hit at 210.000, 25", &[40]));
    }

    #[test]
    fn a_price_that_comes_back_is_refreshed_then_worked() {
        for (side, word) in [(Side::Buy, "offer"), (Side::Sell, "bid")] {
            let mut c = Chatter::default();
            let back = side.opposite();
            said(&mut c, rec(1, 0, trade(10, side, 1682)));
            // Another price, another side, another tenor: no.
            assert!(said(&mut c, rec(2, 1, order(10, back, 1683))).is_empty());
            assert!(said(&mut c, rec(3, 1, order(10, side, 1682))).is_empty());
            assert!(said(&mut c, rec(4, 1, order(7, back, 1682))).is_empty());
            assert_eq!(
                said(&mut c, rec(5, 20, order(10, back, 1682))),
                one(2, &format!("10y {word} refreshed at 210.250"), &[1, 5])
            );
            assert!(
                said(&mut c, rec(6, 21, order(10, back, 1682))).is_empty(),
                "once"
            );
            said(&mut c, rec(7, 60, trade(10, side, 1682)));
            let text =
                format!("10y {word} refreshed again at 210.250: somebody is working an order");
            assert_eq!(
                said(&mut c, rec(8, 61, order(10, back, 1682))),
                one(2, &text, &[1, 5, 7, 8])
            );
            // Too late.
            said(&mut c, rec(9, 100, trade(10, side, 1682)));
            assert!(said(&mut c, rec(10, 131, order(10, back, 1682))).is_empty());
            // A long time after, it starts again.
            said(&mut c, rec(11, 2000, trade(10, side, 1682)));
            let text = format!("10y {word} refreshed at 210.250");
            assert_eq!(
                said(&mut c, rec(12, 2001, order(10, back, 1682))),
                one(2, &text, &[11, 12])
            );
        }
    }

    #[test]
    fn a_work_up_is_a_locked_price_and_a_choice() {
        let mut c = Chatter::default();
        let open = Event::WorkupOpen {
            workup_id: 3,
            broker: BrokerId(3),
            instr: zc(10),
            px: Bp8(1682),
            ends: T,
            between: [(A, Side::Buy), (B, Side::Sell)],
        };
        let end = |volume_mm| Event::WorkupEnd {
            workup_id: 3,
            broker: BrokerId(3),
            instr: zc(10),
            px: Bp8(1682),
            volume_mm,
            why: WorkupOver::NobodyLeft,
        };
        let text = "10y locked at 210.250, working it up (#3): choice, who wants more?";
        assert_eq!(said(&mut c, rec(7, 0, open.clone())), one(3, text, &[7]));
        let text = "10y 210.250: 75 more done, over";
        assert_eq!(said(&mut c, rec(9, 30, end(75))), one(3, text, &[7, 9]));
        said(&mut c, rec(10, 400, open));
        let text = "10y 210.250: nobody for more";
        assert_eq!(said(&mut c, rec(12, 430, end(0))), one(3, text, &[10, 12]));
    }

    #[test]
    fn a_quiet_spell_is_told_once() {
        let mut c = Chatter::default();
        let start = Event::SessionStart {
            scenario_id: "x".into(),
            seed: 1,
        };
        said(&mut c, rec(0, 0, start));
        said(&mut c, rec(1, 60, trade(10, Side::Buy, 1682)));
        let tick = |seq, s| rec(seq, s, Event::HodMessage { text: "x".into() });
        assert!(said(&mut c, tick(2, 1799)).is_empty());
        let quiet = |from| format!("quiet here: nothing done since {from}");
        let at_open: Vec<_> = [1, 3]
            .map(|b| (b, quiet("09:00:00"), vec![0]))
            .into_iter()
            .collect();
        assert_eq!(said(&mut c, tick(3, 1800)), at_open);
        assert_eq!(
            said(&mut c, tick(4, 1860)),
            one(2, &quiet("09:01:00"), &[1])
        );
        assert!(said(&mut c, tick(5, 9000)).is_empty());
        said(&mut c, rec(6, 9001, trade(2, Side::Buy, 1682)));
        assert!(said(&mut c, tick(7, 9002)).is_empty());
        assert_eq!(
            said(&mut c, tick(8, 10_801)),
            one(1, &quiet("11:30:01"), &[6])
        );
    }

    #[test]
    fn who_is_behind_changes_nothing() {
        let run = |a: Party, b: Party| {
            let mut c = Chatter::default();
            let mut t = trade(10, Side::Buy, 1682);
            if let Event::IdbTrade {
                aggressor, passive, ..
            } = &mut t
            {
                (*aggressor, *passive) = (a, b);
            }
            let mut o = order(10, Side::Sell, 1682);
            if let Event::IdbOrder { by, .. } = &mut o {
                *by = b;
            }
            let mut out = said(&mut c, rec(1, 0, t));
            out.extend(said(&mut c, rec(2, 1, o)));
            out
        };
        assert_eq!(run(A, B), run(Party::Player, Party::Client(3)));
    }
}
