//! Work-up: after a trade through a broker, more at the same price.
//!
//! The broker asks the two sides of the trade first, the aggressor before the other, then the
//! others on either side, one at a time and a few seconds each. What one wants is matched at once
//! with what waits on the other side, in order of arrival; the rest waits for those asked after.
//! Who has not been asked yet may ask to be next, and who said no may once ask to be asked again.
//! It ends when nobody is left to ask, or when its time is up.
//!
//! Magnitudes are placeholders (reference/assumptions.md).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use infl_core::{Bp8, BrokerId, Instrument, Party, Side, SimTime};

use crate::VenueError;

/// Time to answer on one's turn.
pub const TURN_MS: i64 = 8 * SimTime::SECOND;
/// A work-up lasts this long at most: six parties asked in full.
pub const WORKUP_MS: i64 = 60 * SimTime::SECOND;
/// On one instrument a work-up opens at most this often, as a check does.
pub const WORKUP_EVERY_MS: i64 = 5 * SimTime::MINUTE;
/// One answer is at most this many clips of the tenor.
pub const WORKUP_MAX_CLIPS: i64 = 4;

/// Whose turn it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    pub who: Party,
    /// The only side it may say, that of its trade; none: either.
    pub side: Option<Side>,
    pub deadline: SimTime,
}

/// What a party still wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    pub who: Party,
    pub side: Side,
    pub size_mm: i64,
}

/// More was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// The one that arrived last, and its side.
    pub arrives: Party,
    pub side: Side,
    pub waited: Party,
    pub size_mm: i64,
}

#[derive(Clone, Debug)]
pub struct Workup {
    pub id: u64,
    pub broker: BrokerId,
    pub instr: Instrument,
    pub px: Bp8,
    pub ends: SimTime,
    /// The most one may say at once, EUR mm.
    pub max_mm: i64,
    /// Done so far, without the trade that opened it.
    pub volume_mm: i64,
    between: [(Party, Side); 2],
    /// Everyone it calls.
    all: BTreeSet<Party>,
    left: VecDeque<Party>,
    turn: Option<Turn>,
    /// In order of arrival.
    wants: Vec<Want>,
    /// The side each is on, once it has traded or said one.
    said: BTreeMap<Party, Side>,
    /// Asked again at its own demand.
    back: BTreeSet<Party>,
}

/// What comes next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Ask.
    Ask(Turn),
    /// No answer in time.
    Silent(Party),
    /// Nobody is left.
    NobodyLeft,
    /// Its time is up.
    Time,
}

impl Workup {
    /// `between`: the two sides of the trade, the aggressor first. `others`: in the order the
    /// broker calls them.
    pub fn open(
        id: u64,
        (broker, instr, px): (BrokerId, Instrument, Bp8),
        now: SimTime,
        between: [(Party, Side); 2],
        others: impl IntoIterator<Item = Party>,
        max_mm: i64,
    ) -> Self {
        let mut left: VecDeque<Party> = between.iter().map(|(who, _)| *who).collect();
        for who in others {
            if !left.contains(&who) {
                left.push_back(who);
            }
        }
        Self {
            id,
            broker,
            instr,
            px,
            ends: now.plus(WORKUP_MS),
            max_mm,
            volume_mm: 0,
            between,
            all: left.iter().copied().collect(),
            left,
            turn: None,
            wants: Vec::new(),
            said: between.into_iter().collect(),
            back: BTreeSet::new(),
        }
    }

    pub fn between(&self) -> [(Party, Side); 2] {
        self.between
    }

    pub fn turn(&self) -> Option<Turn> {
        self.turn
    }

    /// In order of arrival.
    pub fn wants(&self) -> &[Want] {
        &self.wants
    }

    pub fn want_of(&self, who: Party) -> Option<Want> {
        self.wants.iter().find(|w| w.who == who).copied()
    }

    /// The broker's next move, if there is one now.
    pub fn next(&mut self, now: SimTime) -> Option<Next> {
        if now >= self.ends {
            return Some(Next::Time);
        }
        if let Some(turn) = self.turn {
            return (now >= turn.deadline).then(|| {
                self.turn = None;
                Next::Silent(turn.who)
            });
        }
        let Some(who) = self.left.pop_front() else {
            return Some(Next::NobodyLeft);
        };
        let turn = Turn {
            who,
            side: self.said.get(&who).copied(),
            deadline: now.plus(TURN_MS).min(self.ends),
        };
        self.turn = Some(turn);
        Some(Next::Ask(turn))
    }

    /// Why `who` may not say that now; its side if it may.
    pub fn allowed(
        &self,
        now: SimTime,
        who: Party,
        side: Option<Side>,
        size_mm: i64,
    ) -> Result<Side, VenueError> {
        let turn = self.turn.filter(|t| t.who == who && now < t.deadline);
        let turn = turn.ok_or(VenueError::NoTurn(self.id))?;
        if size_mm <= 0 {
            return Err(VenueError::BadSize);
        }
        if size_mm > self.max_mm {
            return Err(VenueError::TooMuch(self.id, self.max_mm));
        }
        match (turn.side, side) {
            (Some(own), Some(side)) if own != side => Err(VenueError::OtherSide(self.id)),
            (own, side) => own.or(side).ok_or(VenueError::WhichSide(self.id)),
        }
    }

    /// `who` wants that much more, on its turn.
    pub fn more(
        &mut self,
        now: SimTime,
        who: Party,
        side: Option<Side>,
        size_mm: i64,
    ) -> Result<Vec<Match>, VenueError> {
        let side = self.allowed(now, who, side, size_mm)?;
        self.turn = None;
        self.said.insert(who, side);
        let mut rest = size_mm;
        let mut matches = Vec::new();
        for w in self.wants.iter_mut().filter(|w| w.side != side) {
            let mm = rest.min(w.size_mm);
            if mm == 0 {
                break;
            }
            rest -= mm;
            w.size_mm -= mm;
            matches.push(Match {
                arrives: who,
                side,
                waited: w.who,
                size_mm: mm,
            });
        }
        self.wants.retain(|w| w.size_mm > 0);
        self.volume_mm += size_mm - rest;
        if rest > 0 {
            self.wants.push(Want {
                who,
                side,
                size_mm: rest,
            });
        }
        Ok(matches)
    }

    /// `who` wants no more: on its turn, or what it still wants is off.
    pub fn no(&mut self, who: Party) -> Result<(), VenueError> {
        let asked = self.turn.is_some_and(|t| t.who == who);
        if !asked && self.want_of(who).is_none() {
            return Err(VenueError::NoTurn(self.id));
        }
        if asked {
            self.turn = None;
        }
        self.wants.retain(|w| w.who != who);
        Ok(())
    }

    /// `who` is out, whatever it had.
    pub fn leave(&mut self, who: Party) -> bool {
        let there = self.left.contains(&who) || self.no(who).is_ok();
        self.left.retain(|p| *p != who);
        self.all.remove(&who);
        there
    }

    /// `who` asks to be the next asked.
    pub fn join(&mut self, who: Party) -> Result<(), VenueError> {
        let asked = self.turn.is_some_and(|t| t.who == who);
        if asked || self.want_of(who).is_some() || !self.all.contains(&who) {
            return Err(VenueError::NoJoin(self.id));
        }
        if self.left.contains(&who) {
            self.left.retain(|p| *p != who);
        } else if !self.back.insert(who) {
            return Err(VenueError::NoJoin(self.id));
        }
        self.left.push_front(who);
        Ok(())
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
    const T: SimTime = SimTime(9 * SimTime::HOUR);

    fn s(n: i64) -> SimTime {
        T.plus(n * SimTime::SECOND)
    }

    /// A lifted B; then the player and C.
    fn workup() -> Workup {
        let instr = Instrument::HicpZc(Tenor::years(10).unwrap());
        let between = [(A, Side::Buy), (B, Side::Sell)];
        let on = (BrokerId(2), instr, Bp8(1680));
        Workup::open(7, on, T, between, [P, C], 100)
    }

    fn asked(w: &mut Workup, now: SimTime) -> Party {
        match w.next(now) {
            Some(Next::Ask(t)) => {
                assert_eq!(t.deadline, now.plus(TURN_MS).min(w.ends));
                assert_eq!(w.turn(), Some(t));
                t.who
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_two_sides_are_asked_first_then_the_others_on_either_side() {
        let mut w = workup();
        assert_eq!(w.ends, T.plus(WORKUP_MS));
        for (who, side) in [
            (A, Some(Side::Buy)),
            (B, Some(Side::Sell)),
            (P, None),
            (C, None),
        ] {
            assert_eq!(asked(&mut w, T), who);
            assert_eq!(w.turn().unwrap().side, side);
            assert_eq!(w.next(T), None, "one at a time");
            w.no(who).unwrap();
        }
        assert_eq!(w.next(T), Some(Next::NobodyLeft));
        assert_eq!(w.volume_mm, 0);
    }

    #[test]
    fn volume_is_matched_in_order_of_arrival() {
        let mut w = workup();
        asked(&mut w, T);
        assert_eq!(w.more(T, A, None, 50).unwrap(), []);
        asked(&mut w, T);
        w.no(B).unwrap();
        asked(&mut w, T);
        // The player buys too, behind A.
        assert_eq!(w.more(T, P, Some(Side::Buy), 30).unwrap(), []);
        asked(&mut w, T);
        // C sells 60: A's 50 first, then 10 of the player's 30.
        let m = |waited, size_mm| Match {
            arrives: C,
            side: Side::Sell,
            waited,
            size_mm,
        };
        let got = w.more(T, C, Some(Side::Sell), 60).unwrap();
        assert_eq!(got, [m(A, 50), m(P, 10)]);
        assert_eq!(w.volume_mm, 60);
        let left = Want {
            who: P,
            side: Side::Buy,
            size_mm: 20,
        };
        assert_eq!(w.wants(), [left]);
        assert_eq!(w.next(T), Some(Next::NobodyLeft));
    }

    #[test]
    fn what_is_not_matched_waits_and_can_be_taken_back() {
        let mut w = workup();
        asked(&mut w, T);
        w.more(T, A, Some(Side::Buy), 50).unwrap();
        assert_eq!(w.want_of(A).unwrap().size_mm, 50);
        w.no(A).unwrap();
        assert_eq!(w.want_of(A), None);
        asked(&mut w, T);
        assert_eq!(w.more(T, B, None, 50).unwrap(), [], "nobody to trade with");
        assert!(w.no(C).is_err(), "neither its turn nor anything there");
    }

    #[test]
    fn only_on_its_turn_on_its_side_and_for_a_sensible_size() {
        let mut w = workup();
        asked(&mut w, T);
        assert!(w.more(T, P, Some(Side::Buy), 10).is_err(), "not its turn");
        assert!(w.more(T, A, Some(Side::Sell), 10).is_err(), "it bought");
        assert!(w.more(T, A, None, 0).is_err());
        assert!(w.more(T, A, None, 101).is_err(), "too much at once");
        assert!(w.more(s(8), A, None, 10).is_err(), "too late");
        assert_eq!(w.allowed(T, A, None, 100), Ok(Side::Buy));
        assert!(w.more(T, A, None, 100).is_ok());
        assert!(w.more(T, A, None, 10).is_err(), "its turn is over");
        asked(&mut w, T);
        w.no(B).unwrap();
        asked(&mut w, T);
        assert!(w.more(T, P, None, 10).is_err(), "either side: which?");
    }

    #[test]
    fn who_does_not_answer_is_passed_over() {
        let mut w = workup();
        asked(&mut w, T);
        assert_eq!(w.next(s(7)), None);
        assert_eq!(w.next(s(8)), Some(Next::Silent(A)));
        assert_eq!(asked(&mut w, s(8)), B);
        assert_eq!(w.next(s(16)), Some(Next::Silent(B)));
    }

    #[test]
    fn it_ends_when_its_time_is_up_whoever_is_left() {
        let mut w = workup();
        asked(&mut w, s(55));
        assert_eq!(w.turn().unwrap().deadline, s(60), "no later than the end");
        assert_eq!(w.next(s(60)), Some(Next::Time));
    }

    #[test]
    fn one_may_ask_to_be_next_and_once_to_be_asked_again() {
        let mut w = workup();
        asked(&mut w, T);
        // C comes before B and the player.
        w.join(C).unwrap();
        w.no(A).unwrap();
        assert_eq!(asked(&mut w, T), C);
        assert!(w.join(C).is_err(), "it is being asked");
        w.no(C).unwrap();
        w.join(C).unwrap();
        assert_eq!(asked(&mut w, T), C);
        assert_eq!(w.turn().unwrap().side, None);
        w.no(C).unwrap();
        assert!(w.join(C).is_err(), "once");
        // A side of the trade stays on its side.
        w.join(A).unwrap();
        assert_eq!(asked(&mut w, T), A);
        assert_eq!(w.turn().unwrap().side, Some(Side::Buy));
        w.more(T, A, None, 10).unwrap();
        assert!(w.join(A).is_err(), "what it wants is there");
        assert!(w.join(Party::Client(1)).is_err(), "not a trader");
    }

    #[test]
    fn who_said_a_side_keeps_it() {
        let mut w = workup();
        asked(&mut w, T);
        w.no(A).unwrap();
        asked(&mut w, T);
        w.more(T, B, None, 10).unwrap();
        asked(&mut w, T);
        w.more(T, P, Some(Side::Buy), 10).unwrap();
        w.join(P).unwrap();
        assert_eq!(asked(&mut w, T), P);
        assert_eq!(w.turn().unwrap().side, Some(Side::Buy));
    }

    #[test]
    fn a_silent_party_may_come_back_too() {
        let mut w = workup();
        asked(&mut w, T);
        assert_eq!(w.next(s(8)), Some(Next::Silent(A)));
        w.join(A).unwrap();
        assert_eq!(asked(&mut w, s(8)), A);
    }

    #[test]
    fn who_leaves_has_neither_turn_nor_want() {
        let mut w = workup();
        assert!(w.leave(P), "before its turn");
        asked(&mut w, T);
        w.more(T, A, None, 10).unwrap();
        assert!(w.leave(A));
        assert_eq!(w.wants(), []);
        asked(&mut w, T);
        assert!(w.leave(B));
        assert_eq!(w.turn(), None);
        assert_eq!(asked(&mut w, T), C);
        assert!(!w.leave(P), "nothing left of it");
    }

    #[test]
    fn nobody_trades_with_himself_and_what_is_matched_is_never_more_than_what_both_want() {
        // Every order of answers of four parties, sizes 10 to 40.
        for code in 0..6_u32.pow(4) {
            let mut w = workup();
            let mut c = code;
            let (mut buys, mut sells, mut done) = (0, 0, 0);
            for k in 0..4 {
                let who = asked(&mut w, T);
                let mm = 10 * (1 + i64::from(c % 3)) + k;
                let side = match w.turn().unwrap().side {
                    Some(side) => side,
                    None if c % 2 == 0 => Side::Buy,
                    None => Side::Sell,
                };
                c /= 6;
                for m in w.more(T, who, Some(side), mm).unwrap() {
                    assert!(m.arrives == who && m.waited != who && m.size_mm > 0);
                    done += m.size_mm;
                }
                match side {
                    Side::Buy => buys += mm,
                    Side::Sell => sells += mm,
                }
            }
            assert_eq!(done, buys.min(sells), "{code}");
            assert_eq!(w.volume_mm, done);
            let rest: i64 = w.wants().iter().map(|x| x.size_mm).sum();
            assert_eq!(rest, buys + sells - 2 * done);
        }
    }
}
