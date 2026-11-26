//! Prices given to a broker: show, check, repeat, spin.
//!
//! Before opening a price, the broker asks the owner of the best opposite order whether it is
//! still there. The owner deals, repeats (keeps its order), or says nothing and loses it; after
//! a repeat the party that gave the price keeps it private or spins it (opens it to everyone).
//!
//! The desk holds the prices not shown yet and says what to do next ([`BrokerDesk::poll`]); the
//! simulator does it on the books. Mechanics:
//! reference/broker_protocol.md. Magnitudes are placeholders
//! (reference/assumptions.md).

use std::collections::{BTreeMap, VecDeque};

use infl_core::{Bp8, BrokerId, Instrument, Moot, Party, Side, SimTime};

use crate::{OrderBook, VenueError};

/// An opposite order further than this from the price is not checked, eighths (3 bp).
pub const CHECK_BAND_EIGHTHS: i64 = 3 * Bp8::PER_BP;
/// A younger order is not checked: it has just been given.
pub const CHECK_AGE_MS: i64 = 60 * SimTime::SECOND;
/// Time to answer a check.
pub const CHECK_ANSWER_MS: i64 = 10 * SimTime::SECOND;
/// Time to say private or spin after a repeat.
pub const REPEAT_ANSWER_MS: i64 = 10 * SimTime::SECOND;
/// For one party, on one instrument and side, the broker starts a check at most this often: a room
/// does not ask "still there?" all day (placeholder, reference/assumptions.md, to be confirmed by the
/// user). A check that is withdrawn counts, for the party that asked: nobody can spend another's.
pub const CHECK_EVERY_MS: i64 = 5 * SimTime::MINUTE;
/// A price opened after a check stays this long: its owner neither pulls nor worsens it.
pub const FIRM_MS: i64 = 10 * SimTime::SECOND;

/// What becomes of a price not shown yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowState {
    /// Waits for the check before it on the same instrument and side.
    Queued,
    /// The owner of `order_id` is asked, until `deadline`.
    Checking {
        owner: Party,
        order_id: u64,
        deadline: SimTime,
    },
    /// Told "repeat": private or spin, until `deadline`.
    Told { deadline: SimTime },
}

/// A price given to a broker, not shown yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    /// Also the number of its check.
    pub id: u64,
    pub broker: BrokerId,
    pub by: Party,
    pub instr: Instrument,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub state: ShowState,
}

/// The owner's answer to a check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Deal,
    Repeat,
}

/// The answer to a repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Private,
    Spin,
}

/// What the desk needs to know of an instrument.
#[derive(Clone, Copy, Debug)]
pub struct Screen<'a> {
    pub book: &'a OrderBook,
    /// No checks now: a price is opened at once.
    pub no_checks: bool,
    /// A smaller price is not checked, so it asks nobody and kills no order. It is opened at
    /// once like any other: when it improves its side it becomes the best price there, for its
    /// size, trades first, and leaves the order opposite alone.
    pub check_min_mm: i64,
    /// For one party, on one instrument and side, a check starts at least this long after its one
    /// before.
    pub check_every_ms: i64,
}

/// What to do next. Its show has left the desk, but for a check and a repeat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Ask `owner`.
    Check {
        show: Show,
        owner: Party,
        order_id: u64,
        deadline: SimTime,
    },
    /// The owner deals `size_mm` at the shown price; the rest of the price is opened, the rest
    /// of the order stays.
    Deal {
        show: Show,
        owner: Party,
        order_id: u64,
        size_mm: i64,
    },
    /// The owner repeats: tell the party that gave the price, until `deadline`.
    Repeat {
        show: Show,
        owner: Party,
        deadline: SimTime,
    },
    /// No answer: the order is killed and the price opened.
    NoAnswer {
        show: Show,
        owner: Party,
        order_id: u64,
    },
    /// The order checked traded (`filled`) or was pulled: the price is opened.
    OrderGone {
        show: Show,
        owner: Party,
        filled: bool,
    },
    /// Open the price: it deals with what it crosses, the rest is posted.
    Open { show: Show },
    /// After a repeat: nothing is shown.
    Private { show: Show },
    /// Moot: nothing is shown. `owner`: of the order being checked, if any.
    Moot {
        show: Show,
        owner: Option<Party>,
        why: Moot,
    },
}

/// The prices given to the brokers and not shown yet.
#[derive(Clone, Debug, Default)]
pub struct BrokerDesk {
    /// By number, so in order of arrival.
    shows: BTreeMap<u64, Show>,
    last_id: u64,
    out: VecDeque<Act>,
    /// When the last check that a party's price of an instrument and side started, did.
    last_check: BTreeMap<(Party, Instrument, Side), SimTime>,
    /// When a dealer's last order of an instrument and side was killed, until it answers it.
    killed: BTreeMap<(Party, Instrument, Side), SimTime>,
}

/// Where a price goes.
enum Route {
    Open,
    Check { owner: Party, order_id: u64 },
}

impl Show {
    fn route(&self, now: SimTime, screen: Screen) -> Route {
        let book = screen.book;
        let opposite = self.side.opposite();
        let Some(order) = book.first_against(opposite, self.by) else {
            return Route::Open;
        };
        let crosses = !self.side.prefers(self.px, order.px);
        let far = (order.px.0 - self.px.0).abs() > CHECK_BAND_EIGHTHS;
        let young = now.0 - order.t.0 < CHECK_AGE_MS;
        // Behind a price of its side, its own included, it could not trade first: nobody loses
        // an order for it.
        let improves = match book.best(self.side) {
            Some((best, _)) => opposite.prefers(self.px, best),
            None => true,
        };
        let small = self.size_mm < screen.check_min_mm;
        if screen.no_checks || small || crosses || far || young || !improves {
            return Route::Open;
        }
        Route::Check {
            owner: order.owner,
            order_id: order.id,
        }
    }
}

impl BrokerDesk {
    /// A party gives a price to a broker; its number. What becomes of it: see
    /// [`BrokerDesk::poll`].
    pub fn show(
        &mut self,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<u64, VenueError> {
        if size_mm <= 0 {
            return Err(VenueError::BadSize);
        }
        self.last_id += 1;
        let show = Show {
            id: self.last_id,
            broker,
            by,
            instr,
            side,
            px,
            size_mm,
            state: ShowState::Queued,
        };
        self.shows.insert(show.id, show);
        Ok(self.last_id)
    }

    /// The order of `owner` on a side was killed by a check: a dealer may answer it, once, with a
    /// price there that is checked beyond the cap.
    pub fn killed(&mut self, owner: Party, instr: Instrument, side: Side, now: SimTime) {
        if matches!(owner, Party::Dealer(_)) {
            self.killed.insert((owner, instr, side), now);
        }
    }

    /// How many killed orders a dealer may still answer, whatever their age.
    pub fn killed_count(&self) -> usize {
        self.killed.len()
    }

    /// Is a check for this price too soon after the last one that its party had on this instrument
    /// and side? A dealer that answers its own killed order is never too soon.
    fn too_soon(&self, s: &Show, now: SimTime, every_ms: i64) -> bool {
        let within = |t: &SimTime| now.0 - t.0 < every_ms;
        let last = self.last_check.get(&(s.by, s.instr, s.side));
        last.is_some_and(within)
            && !self
                .killed
                .get(&(s.by, s.instr, s.side))
                .is_some_and(within)
    }

    /// The last number given, 0 if none.
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    /// The order being checked under number `id`.
    pub fn checked_order(&self, id: u64) -> Option<u64> {
        match self.shows.get(&id)?.state {
            ShowState::Checking { order_id, .. } => Some(order_id),
            _ => None,
        }
    }

    /// The owner answers its check. `order_mm`: what is left of the order, 0 if it is gone.
    pub fn answer(
        &mut self,
        now: SimTime,
        id: u64,
        by: Party,
        answer: Answer,
        order_mm: i64,
    ) -> Result<(), VenueError> {
        let show = self.shows.get_mut(&id).ok_or(VenueError::NoCheck(id))?;
        let order_id = match show.state {
            ShowState::Checking {
                owner,
                order_id,
                deadline,
            } if owner == by && now < deadline && order_mm > 0 => order_id,
            _ => return Err(VenueError::NoCheck(id)),
        };
        match answer {
            Answer::Repeat => {
                let deadline = now.plus(REPEAT_ANSWER_MS);
                show.state = ShowState::Told { deadline };
                self.out.push_back(Act::Repeat {
                    show: show.clone(),
                    owner: by,
                    deadline,
                });
            }
            Answer::Deal => {
                let show = self.shows.remove(&id).expect("just read");
                let size_mm = show.size_mm.min(order_mm);
                self.out.push_back(Act::Deal {
                    show,
                    owner: by,
                    order_id,
                    size_mm,
                });
            }
        }
        Ok(())
    }

    /// The party that gave the price answers a repeat.
    pub fn reply(
        &mut self,
        now: SimTime,
        id: u64,
        by: Party,
        reply: Reply,
    ) -> Result<(), VenueError> {
        match self.shows.get(&id) {
            Some(Show {
                by: whose,
                state: ShowState::Told { deadline },
                ..
            }) if *whose == by && now < *deadline => {}
            _ => return Err(VenueError::NoReply(id)),
        }
        let show = self.shows.remove(&id).expect("just read");
        self.out.push_back(match reply {
            Reply::Private => Act::Private { show },
            Reply::Spin => Act::Open { show },
        });
        Ok(())
    }

    /// The party that gave a price takes it back.
    pub fn withdraw(&mut self, id: u64, by: Party) -> Result<(), VenueError> {
        if self.shows.get(&id).is_none_or(|s| s.by != by) {
            return Err(VenueError::NoShow(id));
        }
        self.end_where(Moot::Withdrawn, |s| s.id == id);
        Ok(())
    }

    /// Ends the shows that are `which`.
    pub fn end_where(&mut self, why: Moot, which: impl Fn(&Show) -> bool) {
        for show in self.remove_where(which) {
            let owner = match show.state {
                ShowState::Checking { owner, .. } => Some(owner),
                _ => None,
            };
            self.out.push_back(Act::Moot { show, owner, why });
        }
    }

    /// An order has left its book, `filled` or pulled.
    pub fn order_gone(&mut self, order_id: u64, filled: bool) {
        let checked =
            |s: &Show| matches!(s.state, ShowState::Checking { order_id: o, .. } if o == order_id);
        for show in self.remove_where(checked) {
            if let ShowState::Checking { owner, .. } = show.state {
                self.out.push_back(Act::OrderGone {
                    show,
                    owner,
                    filled,
                });
            }
        }
    }

    fn remove_where(&mut self, which: impl Fn(&Show) -> bool) -> Vec<Show> {
        let ids: Vec<u64> = self
            .shows
            .values()
            .filter(|s| which(s))
            .map(|s| s.id)
            .collect();
        ids.iter().filter_map(|id| self.shows.remove(id)).collect()
    }

    /// The next thing to do at `now`, to be done before asking again; `None` when there is
    /// nothing left.
    ///
    /// The order: what was answered or ended, in that order; what is due (an order that has gone,
    /// a deadline), then the prices that wait, both by number, so in order of arrival. Only a
    /// price that needs a check waits for the check before it on its instrument and side. One
    /// that needs none (it crosses, is below [`Screen::check_min_mm`], does not improve its side,
    /// has no old order near) is opened at once, ahead of earlier ones that wait: it asks the
    /// broker for nothing, and a price that crosses must not miss its trade behind a question.
    /// One that comes within [`Screen::check_every_ms`] of the last check its party had on its
    /// instrument and side ([`CHECK_EVERY_MS`]) is too soon to be asked about: it is opened at once
    /// as well, asks nobody, kills nobody and is not firm.
    pub fn poll<'a>(
        &mut self,
        now: SimTime,
        screen: impl Fn(Instrument) -> Screen<'a>,
    ) -> Option<Act> {
        if let Some(act) = self.out.pop_front() {
            return Some(act);
        }
        // What is due, then who was waiting.
        let due = self.shows.values().find_map(|s| match s.state {
            ShowState::Checking { order_id, .. }
                if screen(s.instr).book.get(order_id).is_none() =>
            {
                Some(s.id)
            }
            ShowState::Checking { deadline, .. } | ShowState::Told { deadline }
                if deadline <= now =>
            {
                Some(s.id)
            }
            _ => None,
        });
        if let Some(show) = due.and_then(|id| self.shows.remove(&id)) {
            return Some(match show.state {
                ShowState::Checking {
                    owner, order_id, ..
                } if screen(show.instr).book.get(order_id).is_none() => Act::OrderGone {
                    show,
                    owner,
                    filled: false,
                },
                ShowState::Checking {
                    owner, order_id, ..
                } => Act::NoAnswer {
                    show,
                    owner,
                    order_id,
                },
                _ => Act::Private { show },
            });
        }
        let next = self.shows.values().find_map(|s| {
            if s.state != ShowState::Queued {
                return None;
            }
            let view = screen(s.instr);
            match s.route(now, view) {
                Route::Open => Some((s.id, None)),
                Route::Check { .. } if self.too_soon(s, now, view.check_every_ms) => {
                    Some((s.id, None))
                }
                Route::Check { .. } if self.is_checking(s.instr, s.side) => None,
                Route::Check { owner, order_id } => Some((s.id, Some((owner, order_id)))),
            }
        });
        let (id, check) = next?;
        let Some((owner, order_id)) = check else {
            return self.shows.remove(&id).map(|show| Act::Open { show });
        };
        let deadline = now.plus(CHECK_ANSWER_MS);
        let show = self.shows.get(&id)?;
        let (by, instr, side) = (show.by, show.instr, show.side);
        let last = self.last_check.get(&(by, instr, side));
        let every_ms = screen(instr).check_every_ms;
        if last.is_some_and(|t| now.0 - t.0 < every_ms) {
            // Beyond the cap: the dealer has answered.
            self.killed.remove(&(by, instr, side));
        } else {
            self.last_check.insert((by, instr, side), now);
        }
        let show = self.shows.get_mut(&id)?;
        show.state = ShowState::Checking {
            owner,
            order_id,
            deadline,
        };
        Some(Act::Check {
            show: show.clone(),
            owner,
            order_id,
            deadline,
        })
    }

    fn is_checking(&self, instr: Instrument, side: Side) -> bool {
        self.shows.values().any(|s| {
            (s.instr, s.side) == (instr, side) && matches!(s.state, ShowState::Checking { .. })
        })
    }

    /// The prices not shown yet, in order of arrival.
    pub fn shows(&self) -> impl Iterator<Item = &Show> {
        self.shows.values()
    }

    /// Nothing to do, now or later.
    pub fn is_empty(&self) -> bool {
        self.shows.is_empty() && self.out.is_empty()
    }
}

#[cfg(test)]
mod tests;
