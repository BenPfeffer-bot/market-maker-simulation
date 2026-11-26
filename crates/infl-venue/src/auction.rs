//! Broker's matching session: anonymous interests cross at once at a frozen mid.
//!
//! Mechanics: reference/assumptions.md. One interest per
//! party and instrument; a new one on the same side replaces it and loses its time
//! priority. An incoming interest trades against resting opposite interests, oldest first,
//! and its remainder rests, so what rests on an instrument is always on one side. Reducing
//! one's interest is a replacement too.

use std::collections::BTreeMap;

use infl_core::{Bp8, Instrument, Party, Segment, Side, SimTime};

use crate::VenueError;

/// A resting interest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interest {
    pub id: u64,
    pub by: Party,
    pub side: Side,
    pub size_mm: i64,
}

/// Two interests crossed at the frozen mid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cross {
    pub buyer: Party,
    pub seller: Party,
    pub px: Bp8,
    pub size_mm: i64,
}

/// What became of a new interest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Posted {
    /// The interest it replaced.
    pub replaced: Option<u64>,
    pub crosses: Vec<Cross>,
    /// Size left resting.
    pub resting_mm: i64,
}

#[derive(Clone, Debug)]
struct Line {
    mid: Bp8,
    /// Oldest first, all on one side.
    resting: Vec<Interest>,
}

/// One open auction.
#[derive(Clone, Debug)]
pub struct MatchSession {
    pub id: u64,
    pub segment: Segment,
    pub closes_at: SimTime,
    lines: BTreeMap<Instrument, Line>,
}

impl MatchSession {
    /// Freezes the mids (bp8 units, rounded to the nearest eighth, ties away from zero).
    /// Instruments without a mid are left out; `None` if none is left.
    pub fn freeze(
        id: u64,
        segment: Segment,
        closes_at: SimTime,
        mids_bp8: impl IntoIterator<Item = (Instrument, Option<f64>)>,
    ) -> Option<Self> {
        let lines: BTreeMap<Instrument, Line> = mids_bp8
            .into_iter()
            .filter_map(|(instr, mid)| {
                let line = Line {
                    mid: Bp8(mid?.round() as i64),
                    resting: Vec::new(),
                };
                Some((instr, line))
            })
            .collect();
        (!lines.is_empty()).then_some(Self {
            id,
            segment,
            closes_at,
            lines,
        })
    }

    fn line_mut(&mut self, instr: Instrument) -> Result<&mut Line, VenueError> {
        self.lines
            .get_mut(&instr)
            .ok_or(VenueError::NotInAuction(instr))
    }

    /// Frozen mids, by instrument.
    pub fn mids(&self) -> Vec<(Instrument, Bp8)> {
        self.lines.iter().map(|(i, l)| (*i, l.mid)).collect()
    }

    /// The instrument flashes: at least one interest rests.
    pub fn has_interest(&self, instr: Instrument) -> bool {
        self.lines
            .get(&instr)
            .is_some_and(|l| !l.resting.is_empty())
    }

    /// Resting interest of `who`: side and remaining size.
    pub fn interest_of(&self, who: Party, instr: Instrument) -> Option<(Side, i64)> {
        let mine = |i: &&Interest| i.by == who;
        let i = self.lines.get(&instr)?.resting.iter().find(mine)?;
        Some((i.side, i.size_mm))
    }

    /// Posts an interest, replacing one's own on the same side. An interest opposite to
    /// one's own is refused; a refusal changes nothing.
    pub fn post(
        &mut self,
        id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    ) -> Result<Posted, VenueError> {
        let line = self.line_mut(instr)?;
        if size_mm <= 0 {
            return Err(VenueError::BadSize);
        }
        let own = line.resting.iter().position(|i| i.by == by);
        if own.is_some_and(|k| line.resting[k].side != side) {
            return Err(VenueError::OppositeInterest(instr));
        }
        let replaced = own.map(|k| line.resting.remove(k).id);
        let mut left = size_mm;
        let mut crosses = Vec::new();
        for i in line.resting.iter_mut().filter(|i| i.side != side) {
            if left == 0 {
                break;
            }
            let q = left.min(i.size_mm);
            i.size_mm -= q;
            left -= q;
            let (buyer, seller) = match side {
                Side::Buy => (by, i.by),
                Side::Sell => (i.by, by),
            };
            crosses.push(Cross {
                buyer,
                seller,
                px: line.mid,
                size_mm: q,
            });
        }
        line.resting.retain(|i| i.size_mm > 0);
        if left > 0 {
            line.resting.push(Interest {
                id,
                by,
                side,
                size_mm: left,
            });
        }
        Ok(Posted {
            replaced,
            crosses,
            resting_mm: left,
        })
    }

    /// Withdraws `by`'s interest in `instr` and returns its id.
    pub fn pull(&mut self, by: Party, instr: Instrument) -> Result<u64, VenueError> {
        let line = self.line_mut(instr)?;
        let k = line
            .resting
            .iter()
            .position(|i| i.by == by)
            .ok_or(VenueError::NoInterest(instr))?;
        Ok(line.resting.remove(k).id)
    }

    /// Withdraws all of `by`'s interests and returns their ids.
    pub fn pull_all(&mut self, by: Party) -> Vec<u64> {
        let mut ids = Vec::new();
        for line in self.lines.values_mut() {
            line.resting.retain(|i| {
                if i.by == by {
                    ids.push(i.id);
                }
                i.by != by
            });
        }
        ids
    }

    /// Ends the session: the interests still resting, which are cancelled.
    pub fn close(self) -> Vec<Interest> {
        self.lines.into_values().flat_map(|l| l.resting).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;

    const A: Party = Party::Dealer(1);
    const B: Party = Party::Dealer(2);
    const C: Party = Party::Dealer(3);
    const P: Party = Party::Player;

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    /// 5y frozen at 1600, 10y at 1959; the 30y has no two-sided book.
    fn open() -> MatchSession {
        MatchSession::freeze(
            1,
            Segment::Swaps,
            SimTime::from_hms(8, 50, 0),
            [
                (zc(5), Some(1600.0)),
                (zc(10), Some(1959.0)),
                (zc(30), None),
            ],
        )
        .unwrap()
    }

    fn cross(buyer: Party, seller: Party, size_mm: i64) -> Cross {
        Cross {
            buyer,
            seller,
            px: Bp8(1959),
            size_mm,
        }
    }

    fn rested(size_mm: i64) -> Posted {
        Posted {
            replaced: None,
            crosses: vec![],
            resting_mm: size_mm,
        }
    }

    #[test]
    fn freezes_the_mid_on_the_nearest_eighth_and_drops_one_sided_books() {
        let mid = |m: f64| {
            let s = MatchSession::freeze(1, Segment::Swaps, SimTime(0), [(zc(10), Some(m))]);
            s.unwrap().mids()
        };
        // Mids of two eighths are whole or half eighths; a half goes away from zero.
        assert_eq!(mid(1959.0), [(zc(10), Bp8(1959))]);
        assert_eq!(mid(1959.5), [(zc(10), Bp8(1960))]);
        assert_eq!(mid(-3.5), [(zc(10), Bp8(-4))]);
        assert_eq!(open().mids(), [(zc(5), Bp8(1600)), (zc(10), Bp8(1959))]);
        let none = MatchSession::freeze(1, Segment::Swaps, SimTime(0), [(zc(10), None)]);
        assert!(none.is_none());
        assert!(MatchSession::freeze(1, Segment::Nominals, SimTime(0), []).is_none());
    }

    #[test]
    fn a_lone_interest_rests_and_flashes() {
        let mut s = open();
        assert!(!s.has_interest(zc(10)));
        assert_eq!(s.post(1, A, zc(10), Side::Buy, 25), Ok(rested(25)));
        assert!(s.has_interest(zc(10)));
        assert!(!s.has_interest(zc(5)));
        assert!(!s.has_interest(zc(30)));
        assert_eq!(s.interest_of(A, zc(10)), Some((Side::Buy, 25)));
        assert_eq!(s.interest_of(B, zc(10)), None);
    }

    #[test]
    fn an_equal_opposite_interest_trades_in_full_and_stops_the_flash() {
        for (first, buyer, seller) in [(Side::Buy, A, B), (Side::Sell, B, A)] {
            let mut s = open();
            s.post(1, A, zc(10), first, 25).unwrap();
            let posted = s.post(2, B, zc(10), first.opposite(), 25).unwrap();
            assert_eq!(posted.crosses, [cross(buyer, seller, 25)]);
            assert_eq!(posted.resting_mm, 0);
            assert!(!s.has_interest(zc(10)));
            assert_eq!(s.interest_of(A, zc(10)), None);
        }
    }

    #[test]
    fn a_smaller_taker_leaves_the_rest_of_the_resting_interest() {
        let mut s = open();
        s.post(1, A, zc(10), Side::Buy, 25).unwrap();
        let posted = s.post(2, B, zc(10), Side::Sell, 10).unwrap();
        assert_eq!(
            (posted.crosses, posted.resting_mm),
            (vec![cross(A, B, 10)], 0)
        );
        assert_eq!(s.interest_of(A, zc(10)), Some((Side::Buy, 15)));
        assert_eq!(s.interest_of(B, zc(10)), None);
    }

    #[test]
    fn the_rest_of_a_larger_taker_rests_on_its_side() {
        let mut s = open();
        s.post(1, A, zc(10), Side::Buy, 25).unwrap();
        let posted = s.post(2, B, zc(10), Side::Sell, 40).unwrap();
        assert_eq!(
            (posted.crosses, posted.resting_mm),
            (vec![cross(A, B, 25)], 15)
        );
        assert_eq!(s.interest_of(B, zc(10)), Some((Side::Sell, 15)));
        // The next buyer meets it.
        let posted = s.post(3, A, zc(10), Side::Buy, 15).unwrap();
        assert_eq!(posted.crosses, [cross(A, B, 15)]);
    }

    #[test]
    fn the_oldest_interest_trades_first() {
        let mut s = open();
        s.post(1, B, zc(10), Side::Buy, 10).unwrap();
        s.post(2, A, zc(10), Side::Buy, 20).unwrap();
        s.post(3, P, zc(10), Side::Buy, 30).unwrap();
        let posted = s.post(4, C, zc(10), Side::Sell, 35).unwrap();
        assert_eq!(
            posted.crosses,
            [cross(B, C, 10), cross(A, C, 20), cross(P, C, 5)]
        );
        assert_eq!(s.interest_of(P, zc(10)), Some((Side::Buy, 25)));
    }

    #[test]
    fn a_replacement_loses_its_time_priority() {
        let mut s = open();
        s.post(1, A, zc(10), Side::Buy, 10).unwrap();
        s.post(2, B, zc(10), Side::Buy, 10).unwrap();
        let posted = s.post(3, A, zc(10), Side::Buy, 25).unwrap();
        assert_eq!(
            posted,
            Posted {
                replaced: Some(1),
                ..rested(25)
            }
        );
        assert_eq!(s.interest_of(A, zc(10)), Some((Side::Buy, 25)));
        let posted = s.post(4, C, zc(10), Side::Sell, 15).unwrap();
        assert_eq!(posted.crosses, [cross(B, C, 10), cross(A, C, 5)]);
    }

    #[test]
    fn a_pulled_interest_is_gone() {
        let mut s = open();
        s.post(1, A, zc(10), Side::Buy, 25).unwrap();
        assert_eq!(
            s.pull(B, zc(10)),
            Err(VenueError::NoInterest(zc(10))),
            "only one's own"
        );
        assert_eq!(s.pull(A, zc(10)), Ok(1));
        assert!(!s.has_interest(zc(10)));
        assert_eq!(s.pull(A, zc(10)), Err(VenueError::NoInterest(zc(10))));
        assert_eq!(s.post(2, B, zc(10), Side::Sell, 25), Ok(rested(25)));
    }

    #[test]
    fn pull_all_takes_every_instrument_of_one_party() {
        let mut s = open();
        s.post(1, P, zc(10), Side::Buy, 25).unwrap();
        s.post(2, A, zc(10), Side::Buy, 25).unwrap();
        s.post(3, P, zc(5), Side::Sell, 25).unwrap();
        assert_eq!(s.pull_all(P), [3, 1], "in instrument order");
        assert!(s.has_interest(zc(10)) && !s.has_interest(zc(5)));
        assert!(s.pull_all(P).is_empty());
    }

    #[test]
    fn an_interest_opposite_to_ones_own_is_refused() {
        let mut s = open();
        s.post(1, B, zc(10), Side::Buy, 10).unwrap();
        s.post(2, A, zc(10), Side::Buy, 25).unwrap();
        // Even though B's could trade: no self-trade, and nothing changes.
        assert_eq!(
            s.post(3, A, zc(10), Side::Sell, 5),
            Err(VenueError::OppositeInterest(zc(10)))
        );
        assert_eq!(s.interest_of(A, zc(10)), Some((Side::Buy, 25)));
        assert_eq!(s.interest_of(B, zc(10)), Some((Side::Buy, 10)));
        // On another instrument, or after a pull, it is fine.
        assert!(s.post(3, A, zc(5), Side::Sell, 5).is_ok());
        s.pull(A, zc(10)).unwrap();
        let posted = s.post(4, A, zc(10), Side::Sell, 5).unwrap();
        assert_eq!(posted.crosses, [cross(B, A, 5)]);
    }

    #[test]
    fn unknown_instruments_and_bad_sizes_are_refused() {
        let mut s = open();
        assert_eq!(
            s.post(1, A, zc(30), Side::Buy, 25),
            Err(VenueError::NotInAuction(zc(30)))
        );
        assert_eq!(s.pull(A, zc(30)), Err(VenueError::NotInAuction(zc(30))));
        s.post(2, A, zc(10), Side::Buy, 25).unwrap();
        for size in [0, -5] {
            assert_eq!(
                s.post(3, A, zc(10), Side::Buy, size),
                Err(VenueError::BadSize)
            );
        }
        assert_eq!(s.interest_of(A, zc(10)), Some((Side::Buy, 25)));
    }

    #[test]
    fn closing_cancels_what_rests() {
        let mut s = open();
        s.post(1, A, zc(10), Side::Buy, 25).unwrap();
        s.post(2, B, zc(10), Side::Sell, 10).unwrap();
        s.post(3, P, zc(5), Side::Sell, 25).unwrap();
        let left: Vec<_> = s
            .close()
            .iter()
            .map(|i| (i.id, i.by, i.side, i.size_mm))
            .collect();
        assert_eq!(left, [(3, P, Side::Sell, 25), (1, A, Side::Buy, 15)]);
    }
}
