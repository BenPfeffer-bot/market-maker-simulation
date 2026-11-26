//! The window of an auction platform: anonymous interests cross at once at a frozen mid.
//!
//! Like [`crate::auction`], over generic lines, and pro-rata: an incoming interest smaller
//! than what rests on the other side is shared in proportion to the resting sizes, each part
//! rounded down to the mm, what is left going mm by mm to the largest remainders, then the
//! oldest. A larger one takes all and its rest stays, which the others may meet until the
//! close: the window is its own work-up, so there is none after it. Conventions (D):
//! reference/assumptions.md ("Platforms").

use std::collections::BTreeMap;

use infl_core::{Bp8, PLATFORM_MIN_MM, Party, PlatformLine, Side, SimTime};

use crate::{Cross, VenueError};

/// An interest is neither pulled nor reduced for this long after it is posted (D): it would
/// only look for who is there. Leaving the platform takes it off at any time.
pub const REST_MS: i64 = 10 * SimTime::SECOND;

/// A resting interest.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Resting {
    id: u64,
    by: Party,
    side: Side,
    size_mm: i64,
    since: SimTime,
}

/// What became of a new interest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformPosted {
    /// The interest it replaced.
    pub replaced: Option<u64>,
    /// With the oldest interest first.
    pub crosses: Vec<Cross>,
    /// Size left resting.
    pub resting_mm: i64,
}

#[derive(Clone, Debug)]
struct Line {
    mid: Bp8,
    /// Oldest first, all on one side.
    resting: Vec<Resting>,
    done_mm: i64,
}

/// What a line has traded in all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineResult {
    pub line: PlatformLine,
    pub px: Bp8,
    pub size_mm: i64,
}

/// The window of one platform.
#[derive(Clone, Debug)]
pub struct PlatformSession {
    lines: BTreeMap<PlatformLine, Line>,
}

impl PlatformSession {
    /// Freezes the mids (bp8 units, rounded to the nearest eighth, ties away from zero). Lines
    /// without a mid are left out; `None` if none is left.
    pub fn freeze(mids_bp8: impl IntoIterator<Item = (PlatformLine, Option<f64>)>) -> Option<Self> {
        let frozen = |(line, mid): (PlatformLine, Option<f64>)| {
            let mid = Bp8(mid?.round() as i64);
            let resting = Vec::new();
            Some((
                line,
                Line {
                    mid,
                    resting,
                    done_mm: 0,
                },
            ))
        };
        let lines: BTreeMap<PlatformLine, Line> = mids_bp8.into_iter().filter_map(frozen).collect();
        (!lines.is_empty()).then_some(Self { lines })
    }

    fn line_mut(&mut self, line: PlatformLine) -> Result<&mut Line, VenueError> {
        let found = self.lines.get_mut(&line);
        found.ok_or(VenueError::NotOnPlatform(line))
    }

    /// Frozen mids, by line.
    pub fn mids(&self) -> Vec<(PlatformLine, Bp8)> {
        self.lines.iter().map(|(l, x)| (*l, x.mid)).collect()
    }

    /// At least one interest rests.
    pub fn has_interest(&self, line: PlatformLine) -> bool {
        self.lines.get(&line).is_some_and(|l| !l.resting.is_empty())
    }

    /// Resting interest of `who`: side and remaining size.
    pub fn interest_of(&self, who: Party, line: PlatformLine) -> Option<(Side, i64)> {
        let mine = |i: &&Resting| i.by == who;
        let i = self.lines.get(&line)?.resting.iter().find(mine)?;
        Some((i.side, i.size_mm))
    }

    /// When `who` may pull or reduce its interest.
    pub fn rests_until(&self, who: Party, line: PlatformLine) -> Option<SimTime> {
        let mine = |i: &&Resting| i.by == who;
        let i = self.lines.get(&line)?.resting.iter().find(mine)?;
        Some(i.since.plus(REST_MS))
    }

    /// Posts an interest, replacing one's own on the same side. An interest opposite to one's
    /// own is refused; a refusal changes nothing.
    pub fn post(
        &mut self,
        id: u64,
        by: Party,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
        t: SimTime,
    ) -> Result<PlatformPosted, VenueError> {
        let l = self.line_mut(line)?;
        if size_mm < PLATFORM_MIN_MM {
            return Err(VenueError::BelowMinimum(PLATFORM_MIN_MM));
        }
        let own = l.resting.iter().position(|i| i.by == by);
        if let Some(k) = own {
            let i = &l.resting[k];
            if i.side != side {
                return Err(VenueError::OppositeOnPlatform(line));
            }
            if size_mm < i.size_mm {
                still_rests(i, line, t)?;
            }
        }
        let replaced = own.map(|k| l.resting.remove(k).id);
        // What rests is all on one side.
        let against = l.resting.first().is_some_and(|i| i.side != side);
        let mut left = size_mm;
        let mut crosses = Vec::new();
        if against {
            let sizes: Vec<i64> = l.resting.iter().map(|i| i.size_mm).collect();
            for (i, mm) in l.resting.iter_mut().zip(pro_rata(size_mm, &sizes)) {
                if mm == 0 {
                    continue;
                }
                i.size_mm -= mm;
                left -= mm;
                let (buyer, seller) = match side {
                    Side::Buy => (by, i.by),
                    Side::Sell => (i.by, by),
                };
                crosses.push(Cross {
                    buyer,
                    seller,
                    px: l.mid,
                    size_mm: mm,
                });
            }
            l.resting.retain(|i| i.size_mm > 0);
            l.done_mm += size_mm - left;
        }
        if left > 0 {
            l.resting.push(Resting {
                id,
                by,
                side,
                size_mm: left,
                since: t,
            });
        }
        Ok(PlatformPosted {
            replaced,
            crosses,
            resting_mm: left,
        })
    }

    /// Withdraws `by`'s interest in `line` and returns its id.
    pub fn pull(&mut self, by: Party, line: PlatformLine, t: SimTime) -> Result<u64, VenueError> {
        let l = self.line_mut(line)?;
        let k = l.resting.iter().position(|i| i.by == by);
        let k = k.ok_or(VenueError::NoInterestOnPlatform(line))?;
        still_rests(&l.resting[k], line, t)?;
        Ok(l.resting.remove(k).id)
    }

    /// Takes all of `by`'s interests off, at any time, and returns their ids.
    pub fn pull_all(&mut self, by: Party) -> Vec<u64> {
        let mut ids = Vec::new();
        for l in self.lines.values_mut() {
            l.resting.retain(|i| {
                if i.by == by {
                    ids.push(i.id);
                }
                i.by != by
            });
        }
        ids
    }

    /// Ends the window: what the lines that traded have done in all.
    pub fn close(self) -> Vec<LineResult> {
        let result = |(line, l): (PlatformLine, Line)| LineResult {
            line,
            px: l.mid,
            size_mm: l.done_mm,
        };
        let results = self.lines.into_iter().map(result);
        results.filter(|r| r.size_mm > 0).collect()
    }
}

fn still_rests(i: &Resting, line: PlatformLine, t: SimTime) -> Result<(), VenueError> {
    let until = i.since.plus(REST_MS);
    if t < until {
        return Err(VenueError::InterestRests(line, until));
    }
    Ok(())
}

/// Shares `size` among `resting` sizes, oldest first (see the module).
pub fn pro_rata(size: i64, resting: &[i64]) -> Vec<i64> {
    let total: i64 = resting.iter().sum();
    if size >= total {
        return resting.to_vec();
    }
    let mut parts: Vec<i64> = resting.iter().map(|r| size * r / total).collect();
    let left = size - parts.iter().sum::<i64>();
    let mut by_remainder: Vec<usize> = (0..resting.len()).collect();
    // Stable: equal remainders stay oldest first.
    by_remainder.sort_by_key(|k| std::cmp::Reverse(size * resting[*k] % total));
    // Fewer mm are left than there are interests.
    for k in by_remainder.into_iter().take(left as usize) {
        parts[k] += 1;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Party = Party::Dealer(1);
    const B: Party = Party::Dealer(2);
    const C: Party = Party::Dealer(3);
    const P: Party = Party::Player;
    const T: SimTime = SimTime(9 * SimTime::HOUR);

    fn line(s: &str) -> PlatformLine {
        s.parse().unwrap()
    }

    /// 5y at 1600, 10y at 1959, 5s10s at -3.5 (so -4); the 30y has no two-sided book.
    fn open() -> PlatformSession {
        PlatformSession::freeze([
            (line("5y"), Some(1600.0)),
            (line("10y"), Some(1959.0)),
            (line("5s10s"), Some(-3.5)),
            (line("30y"), None),
        ])
        .unwrap()
    }

    fn post(s: &mut PlatformSession, id: u64, by: Party, side: Side, mm: i64) -> PlatformPosted {
        s.post(id, by, line("10y"), side, mm, T).unwrap()
    }

    fn cross(buyer: Party, seller: Party, size_mm: i64) -> Cross {
        Cross {
            buyer,
            seller,
            px: Bp8(1959),
            size_mm,
        }
    }

    #[test]
    fn golden_pro_rata() {
        // Enough for all: everyone in full.
        assert_eq!(pro_rata(100, &[50, 25, 25]), [50, 25, 25]);
        assert_eq!(pro_rata(120, &[50, 25]), [50, 25]);
        // 40 over 50/25/25: 20/10/10 exactly.
        assert_eq!(pro_rata(40, &[50, 25, 25]), [20, 10, 10]);
        // 25 over 50/30/20: 12.5/7.5/5.0, floors 12/7/5, one mm left; the remainders of the
        // first two are equal (0.5): the older one has it.
        assert_eq!(pro_rata(25, &[50, 30, 20]), [13, 7, 5]);
        // 10 over 20/25/10: 3.64/4.55/1.82, floors 3/4/1, two mm left: to 0.82 and to 0.64.
        assert_eq!(pro_rata(10, &[20, 25, 10]), [4, 4, 2]);
        // Too small for everyone: 10 over 1/1/98 is 0.1/0.1/9.8, floors 0/0/9, one to 0.8.
        assert_eq!(pro_rata(10, &[1, 1, 98]), [0, 0, 10]);
        assert_eq!(pro_rata(10, &[]), Vec::<i64>::new());
    }

    #[test]
    fn pro_rata_shares_all_there_is_and_never_more_than_is_offered() {
        for size in [1, 7, 10, 33, 99, 500] {
            for resting in [
                &[10, 10, 10][..],
                &[11, 200, 3],
                &[50],
                &[7, 13, 17, 19, 23],
            ] {
                let parts = pro_rata(size, resting);
                let total: i64 = resting.iter().sum();
                assert_eq!(parts.iter().sum::<i64>(), size.min(total));
                assert!(parts.iter().zip(resting).all(|(p, r)| (0..=*r).contains(p)));
            }
        }
        // The largest sizes a command may have do not overflow.
        assert_eq!(pro_rata(10_000, &[10_000, 10_000]), [5_000, 5_000]);
    }

    #[test]
    fn freezes_the_nearest_eighth_and_drops_what_has_no_mid() {
        let mids = [
            (line("5y"), Bp8(1600)),
            (line("10y"), Bp8(1959)),
            (line("5s10s"), Bp8(-4)),
        ];
        assert_eq!(open().mids(), mids);
        assert!(PlatformSession::freeze([(line("10y"), None)]).is_none());
        let e = open().post(1, A, line("30y"), Side::Buy, 25, T);
        assert_eq!(e, Err(VenueError::NotOnPlatform(line("30y"))));
    }

    #[test]
    fn an_incoming_interest_is_shared_and_its_rest_stays() {
        let mut s = open();
        post(&mut s, 1, A, Side::Buy, 50);
        post(&mut s, 2, B, Side::Buy, 25);
        post(&mut s, 3, P, Side::Buy, 25);
        let posted = post(&mut s, 4, C, Side::Sell, 40);
        let shares = [cross(A, C, 20), cross(B, C, 10), cross(P, C, 10)];
        assert_eq!((posted.crosses, posted.resting_mm), (shares.to_vec(), 0));
        assert_eq!(s.interest_of(P, line("10y")), Some((Side::Buy, 15)));
        // 60 left there: a seller of 100 takes it, 40 of his rests.
        let posted = post(&mut s, 5, C, Side::Sell, 100);
        assert_eq!(posted.resting_mm, 40);
        assert_eq!(s.interest_of(C, line("10y")), Some((Side::Sell, 40)));
        assert_eq!(s.interest_of(A, line("10y")), None);
        let result = LineResult {
            line: line("10y"),
            px: Bp8(1959),
            size_mm: 100,
        };
        assert_eq!(s.close(), [result]);
    }

    #[test]
    fn same_side_rests_and_an_opposite_of_ones_own_is_refused() {
        let mut s = open();
        assert!(!s.has_interest(line("10y")));
        post(&mut s, 1, A, Side::Buy, 25);
        assert!(post(&mut s, 2, B, Side::Buy, 25).crosses.is_empty());
        assert!(s.has_interest(line("10y")) && !s.has_interest(line("5y")));
        let e = s.post(3, A, line("10y"), Side::Sell, 25, T);
        assert_eq!(e, Err(VenueError::OppositeOnPlatform(line("10y"))));
        assert_eq!(s.interest_of(A, line("10y")), Some((Side::Buy, 25)));
        assert!(s.post(3, A, line("5s10s"), Side::Sell, 25, T).is_ok());
    }

    #[test]
    fn nothing_below_the_minimum() {
        let mut s = open();
        for mm in [9, 1, 0, -5] {
            let e = s.post(1, A, line("10y"), Side::Buy, mm, T);
            assert_eq!(e, Err(VenueError::BelowMinimum(10)));
        }
        assert!(s.post(1, A, line("10y"), Side::Buy, 10, T).is_ok());
    }

    #[test]
    fn an_interest_rests_ten_seconds_before_it_is_pulled_or_reduced() {
        let mut s = open();
        post(&mut s, 1, A, Side::Buy, 25);
        let until = T.plus(10_000);
        let rests = VenueError::InterestRests(line("10y"), until);
        let early = T.plus(9_999);
        assert_eq!(s.rests_until(A, line("10y")), Some(until));
        assert_eq!(s.pull(A, line("10y"), early), Err(rests.clone()));
        let less = s.post(2, A, line("10y"), Side::Buy, 20, early);
        assert_eq!(less.unwrap_err(), rests);
        // More is fine, and rests again.
        let more = s.post(2, A, line("10y"), Side::Buy, 30, early).unwrap();
        assert_eq!((more.replaced, more.resting_mm), (Some(1), 30));
        assert!(s.pull(A, line("10y"), until).is_err());
        assert_eq!(s.pull(A, line("10y"), early.plus(10_000)), Ok(2));
        assert_eq!(
            s.pull(A, line("10y"), until),
            Err(VenueError::NoInterestOnPlatform(line("10y")))
        );
    }

    #[test]
    fn leaving_takes_everything_off_at_once() {
        let mut s = open();
        post(&mut s, 1, A, Side::Buy, 25);
        post(&mut s, 2, B, Side::Buy, 25);
        s.post(3, A, line("5y"), Side::Sell, 25, T).unwrap();
        assert_eq!(s.pull_all(A), [3, 1], "in line order");
        assert!(s.has_interest(line("10y")) && !s.has_interest(line("5y")));
        assert!(s.close().is_empty(), "nothing traded");
    }
}
