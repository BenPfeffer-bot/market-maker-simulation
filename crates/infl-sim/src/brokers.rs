//! Prices given to a broker, who checks the other side before opening them: what the desk of
//! `infl_venue::broker` says to do, done on the books.
//! Mechanics: reference/broker_protocol.md ("Check / repeat / spin").
//!
//! A price not shown yet counts in the player's pending sizes, and is held to the limits again
//! when it is dealt or opened. What is dealt on a check is an IDB trade: the owner of the order
//! hits (or lifts) the price shown, which gets an order number for it. Nobody loses an order for
//! a price that would not be opened, nor for one smaller than a clip: that one is opened at once,
//! and if it improves its side it is simply the best price there, the order opposite untouched.
//!
//! For one party, on one instrument and side, a check starts at most every `CHECK_EVERY_MS` (5
//! minutes), over all brokers; a price that comes sooner is opened at once like one below a clip:
//! it asks nobody and kills nobody. A withdrawn check counts, for the party that asked: nobody can
//! spend another's. A dealer whose own order was killed may answer it, once, beyond that.
//!
//! A price opened after a check is firm for `FIRM_MS`, whoever gave it: its owner neither pulls it
//! nor replaces it with a worse or smaller one. It may be dealt, and improved: the better price is
//! then firm as long. A stop-out of its owner, a print window, a mid that has left it behind by
//! more than the 5 bp of the limits, and the end of the session (when nothing is left to do) free it.
//! Neither a headline nor a DV01 breach does.
//!
//! No check is open from a minute before a print to a minute after, nor in an auction of the
//! instrument: what is pending then ends, and a new price is opened at once.

use infl_agents::{CheckSeen, MarketView, ShowSeen};
use infl_core::{Bp8, BrokerId, CheckEnd, Event, Instrument, Moot, Party, ShowEnd, Side, SimTime};
use infl_market::MarketDataSource;
use infl_venue::broker::{CHECK_EVERY_MS, FIRM_MS};
use infl_venue::{Act, Answer, Fill, Order, Reply, Screen, Show, ShowState, VenueError};

use crate::talk::Through;
use crate::{Sim, through_the_mid};

/// No check from this long before a scheduled print (that of the dealers' withdrawal) to this
/// long after (when the last dealer is back), placeholders (reference/assumptions.md).
const PRINT_BEFORE_MS: i64 = infl_agents::params::PRINT_PULL_MS;
const PRINT_AFTER_MS: i64 = SimTime::MINUTE;

/// A check of one of the player's orders: the price, never who gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckView {
    pub id: u64,
    pub broker: BrokerId,
    /// The player's order.
    pub order_id: u64,
    pub instr: Instrument,
    /// Of the price shown: the player would be on the other.
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub deadline: SimTime,
}

/// A price the player gave to a broker, not shown yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowView {
    pub id: u64,
    pub broker: BrokerId,
    pub instr: Instrument,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    /// Told "repeat": private or spin, until then. `None` while the broker checks.
    pub told: Option<SimTime>,
}

/// What waits for the player: checks of its orders, repeats on its prices, its turns in work-ups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerQuestion {
    /// The first that falls due.
    pub next_deadline: SimTime,
    /// The last that does.
    pub last_deadline: SimTime,
}

impl<S: MarketDataSource> Sim<S> {
    /// Prices can be given to brokers, or not (the default). To be called before the session
    /// starts.
    pub fn with_brokers(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.cfg.brokers = on;
        self
    }

    // ---------- read access ----------

    /// The open checks of the player's orders, in order of arrival.
    pub fn player_checks(&self) -> Vec<CheckView> {
        let check = |s: &Show| match s.state {
            ShowState::Checking {
                owner: Party::Player,
                order_id,
                deadline,
            } => Some(CheckView {
                id: s.id,
                broker: s.broker,
                order_id,
                instr: s.instr,
                side: s.side,
                px: s.px,
                size_mm: s.size_mm,
                deadline,
            }),
            _ => None,
        };
        self.brokers.shows().filter_map(check).collect()
    }

    /// The player's prices not shown yet, in order of arrival. Whether one is being checked or
    /// waits for the check of someone else's is not told.
    pub fn player_shows(&self) -> Vec<ShowView> {
        let mine = self.brokers.shows().filter(|s| s.by == Party::Player);
        mine.map(|s| ShowView {
            id: s.id,
            broker: s.broker,
            instr: s.instr,
            side: s.side,
            px: s.px,
            size_mm: s.size_mm,
            told: match s.state {
                ShowState::Told { deadline } => Some(deadline),
                _ => None,
            },
        })
        .collect()
    }

    /// Whether a broker waits for the player's answer, and until when.
    pub fn player_question(&self) -> Option<PlayerQuestion> {
        let due = |s: &Show| match s.state {
            ShowState::Checking {
                owner: Party::Player,
                deadline,
                ..
            } => Some(deadline),
            ShowState::Told { deadline } if s.by == Party::Player => Some(deadline),
            _ => None,
        };
        let due = self.brokers.shows().filter_map(due);
        let deadlines: Vec<SimTime> = due.chain(self.player_turns()).collect();
        Some(PlayerQuestion {
            next_deadline: *deadlines.iter().min()?,
            last_deadline: *deadlines.iter().max()?,
        })
    }

    // ---------- clock ----------

    pub(crate) fn in_print_window(&self) -> bool {
        self.prints.iter().any(|p| {
            let t = self.t.0 - p.0;
            (-PRINT_BEFORE_MS..PRINT_AFTER_MS).contains(&t)
        })
    }

    /// Ends what the time makes moot, and what is due.
    pub(crate) fn broker_clock(&mut self) {
        if self.in_print_window() {
            self.brokers.end_where(Moot::Print, |_| true);
        }
        let (now, owners) = (self.t, &self.order_owner);
        self.firm
            .retain(|id, until| now < *until && owners.contains_key(id));
        self.talk_clock();
        self.pump_brokers();
    }

    /// The dealers act at the brokers, each on the screens as they are then.
    pub(crate) fn voice_step(&mut self) {
        if !self.cfg.brokers {
            return;
        }
        let dealers: Vec<Party> = self.agents.dealers.iter().map(|d| d.party()).collect();
        for who in dealers {
            let (checks, shows) = (self.checks_seen(who), self.shows_seen(who));
            let (fair, best) = self.view_parts();
            let (lines, spreads) = (self.seen_lines(), self.spreads());
            let view = MarketView {
                t: self.t,
                pillars: self.market.pillars(),
                fair_bp: &fair,
                open_bp: &self.open_bp,
                best: &best,
                pv01: &self.pv01,
                brent: self.market.brent(),
                auction: self.auction_seen(&lines),
                spreads: &spreads,
            };
            let dt_ms = self.cfg.step_ms;
            if self.colour() {
                let workups = self.workups_seen(who);
                self.agents.on_workups(who, workups);
            }
            let actions = self.agents.on_voice(who, &view, dt_ms, &checks, &shows);
            self.apply_agent_actions(actions);
            self.pump_brokers();
        }
    }

    /// The checks of `who`'s orders, as it is told of them.
    fn checks_seen(&self, who: Party) -> Vec<CheckSeen> {
        let seen = |s: &Show| {
            let ShowState::Checking {
                owner, order_id, ..
            } = s.state
            else {
                return None;
            };
            let pillar = self.pillar_of(s.instr).filter(|_| owner == who)?;
            let order = self.books[pillar].get(order_id)?;
            Some(CheckSeen {
                id: s.id,
                pillar,
                side: s.side,
                px: s.px,
                size_mm: s.size_mm,
                order_id,
                order_px: order.px,
                order_mm: order.size_mm,
                order_t: order.t,
            })
        };
        self.brokers.shows().filter_map(seen).collect()
    }

    /// The prices `who` gave, not shown yet.
    fn shows_seen(&self, who: Party) -> Vec<ShowSeen> {
        let mine = self.brokers.shows().filter(|s| s.by == who);
        mine.filter_map(|s| {
            Some(ShowSeen {
                id: s.id,
                pillar: self.pillar_of(s.instr)?,
                side: s.side,
                px: s.px,
                told: matches!(s.state, ShowState::Told { .. }),
            })
        })
        .collect()
    }

    /// Does what the desk says until it says nothing.
    pub(crate) fn pump_brokers(&mut self) {
        while let Some(act) = self.next_act() {
            self.act(act);
        }
        self.pump_workups();
    }

    fn next_act(&mut self) -> Option<Act> {
        if self.brokers.is_empty() {
            return None;
        }
        let window = self.in_print_window();
        let frozen: Vec<Instrument> = self
            .auction
            .as_ref()
            .map(|a| a.mids().into_iter().map(|(i, _)| i).collect())
            .unwrap_or_default();
        let (books, pillars) = (&self.books, self.market.pillars());
        let screen = |instr: Instrument| {
            let i = pillars.iter().position(|t| *t == instr.tenor());
            Screen {
                book: &books[i.expect("shown on a pillar")],
                no_checks: window || frozen.contains(&instr),
                check_min_mm: infl_agents::params::check_min_mm(instr.tenor().n_years()),
                check_every_ms: CHECK_EVERY_MS,
            }
        };
        self.brokers.poll(self.t, screen)
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Check {
                show,
                owner,
                order_id,
                deadline,
            } => {
                self.emit(Event::BrokerCheck {
                    show_id: show.id,
                    broker: show.broker,
                    owner,
                    order_id,
                    instr: show.instr,
                    side: show.side,
                    px: show.px,
                    size_mm: show.size_mm,
                    deadline,
                });
            }
            Act::Deal {
                show,
                owner,
                order_id,
                size_mm,
            } => match self.refused(&show, true) {
                Some(reason) => {
                    self.check_end(&show, owner, CheckEnd::Refused);
                    self.show_end(&show, ShowEnd::Refused { reason });
                }
                None => {
                    self.check_end(&show, owner, CheckEnd::Dealt);
                    self.deal(show, owner, order_id, size_mm);
                }
            },
            Act::Repeat {
                show,
                owner,
                deadline,
            } => {
                self.check_end(&show, owner, CheckEnd::Repeated);
                self.emit(Event::BrokerRepeat {
                    show_id: show.id,
                    by: show.by,
                    deadline,
                });
            }
            Act::NoAnswer {
                show,
                owner,
                order_id,
            } => match self.refused(&show, false) {
                Some(reason) => {
                    self.check_end(&show, owner, CheckEnd::Refused);
                    self.show_end(&show, ShowEnd::Refused { reason });
                }
                None => {
                    self.check_end(&show, owner, CheckEnd::NoAnswer);
                    let _ = self.cancel(owner, order_id);
                    let (instr, side) = (show.instr, show.side.opposite());
                    self.brokers.killed(owner, instr, side, self.t);
                    self.open(&show);
                }
            },
            Act::OrderGone {
                show,
                owner,
                filled,
            } => {
                let end = if filled {
                    CheckEnd::Filled
                } else {
                    CheckEnd::Pulled
                };
                self.check_end(&show, owner, end);
                self.open(&show);
            }
            Act::Open { show } => self.open(&show),
            Act::Private { show } => self.show_end(&show, ShowEnd::Private),
            Act::Moot { show, owner, why } => {
                if let Some(owner) = owner {
                    self.check_end(&show, owner, CheckEnd::Moot(why));
                }
                self.show_end(&show, ShowEnd::Moot(why));
            }
        }
    }

    fn check_end(&mut self, show: &Show, owner: Party, end: CheckEnd) {
        self.emit(Event::BrokerCheckEnd {
            show_id: show.id,
            owner,
            end,
        });
    }

    fn show_end(&mut self, show: &Show, end: ShowEnd) {
        self.emit(Event::BrokerShowEnd {
            show_id: show.id,
            by: show.by,
            end,
        });
    }

    /// Why a price that has left the desk may not be dealt on a check (`deal`) or opened now.
    fn refused(&self, show: &Show, deal: bool) -> Option<String> {
        let (instr, side, px) = (show.instr, show.side, show.px);
        if !deal && self.crosses_own(show.by, instr, side, px) {
            return Some(VenueError::SelfCross.to_string());
        }
        // A dealer shows one price on a side: it would replace the firm one.
        if !deal
            && show.by != Party::Player
            && let Some((order, until)) = self.firm_of(show.by, instr, side)
            && !improves(side, &order, px, show.size_mm)
        {
            return Some(VenueError::Firm(order.id, until).to_string());
        }
        // Anyone's price that the mid has left behind is off. The stop-out is the player's.
        let reduces = match show.by {
            Party::Player => {
                let pending = self.pending_mm(instr, side, None, false);
                self.reduce_only(instr, side, show.size_mm, pending)
            }
            _ => Ok(()),
        };
        let limits = reduces.and_then(|()| match deal {
            true => self.check_deal(instr, side, px),
            false => self.check_limit(show.by, instr, side, px),
        });
        limits.err()
    }

    /// Would an order cross one of its owner's own?
    fn crosses_own(&self, by: Party, instr: Instrument, side: Side, px: Bp8) -> bool {
        let Some(i) = self.pillar_of(instr) else {
            return false;
        };
        let own = self.books[i].best_where(side.opposite(), |owner| owner == by);
        own.is_some_and(|own| !side.prefers(px, own))
    }

    /// The fat-finger bound of what trades at once.
    pub(crate) fn check_deal(&self, instr: Instrument, side: Side, px: Bp8) -> Result<(), String> {
        let Some(i) = self.pillar_of(instr) else {
            return Ok(());
        };
        let unseen = self.unseen_since_print[i];
        match through_the_mid(side, px, self.last_mid_bp8[i], Some(px), unseen) {
            Some(off) => Err(self.fat_finger(format!("{side} {instr} at {px} bp"), off, i)),
            None => Ok(()),
        }
    }

    /// Opens a price: it deals with what it crosses, the rest is posted.
    fn open(&mut self, show: &Show) {
        let end = match self.refused(show, false) {
            Some(reason) => ShowEnd::Refused { reason },
            None => match self.post_opened(show) {
                Ok(order_id) => ShowEnd::Opened { order_id },
                Err(e) => ShowEnd::Refused {
                    reason: e.to_string(),
                },
            },
        };
        self.show_end(show, end);
    }

    fn post_opened(&mut self, show: &Show) -> Result<u64, VenueError> {
        let (by, instr, side, px) = (show.by, show.instr, show.side, show.px);
        // Opened at once, without a check: not firm, but for what it takes over.
        let mut until = (show.state != ShowState::Queued).then(|| self.t.plus(FIRM_MS));
        if by != Party::Player
            && let Some((order, old)) = self.firm_of(by, instr, side)
        {
            // Better, or it would have been refused.
            until = until.max(Some(old));
            self.firm.remove(&order.id);
        }
        let first = self.agents.on_opened(by, instr, side, px, self.t);
        self.apply_agent_actions(first);
        let seen = self.out.len();
        let id = self.post(by, instr, side, px, show.size_mm)?;
        self.hold_firm(id, until);
        self.crossed_through(show, seen);
        Ok(id)
    }

    /// What a price crossed when it was opened, after event `seen`, was done through its broker.
    fn crossed_through(&mut self, show: &Show, seen: usize) {
        let fills = self.out[seen..].iter().filter_map(|r| match r.event {
            Event::IdbTrade {
                instr,
                aggressor,
                passive,
                px,
                size_mm,
                ..
            } if instr == show.instr && aggressor == show.by => Some((passive, px, size_mm)),
            _ => None,
        });
        let fills: Vec<(Party, Bp8, i64)> = fills.collect();
        if let Some((passive, px, _)) = fills.last().copied() {
            let side = show.side;
            self.traded_through(Through {
                broker: show.broker,
                instr: show.instr,
                px,
                size_mm: fills.iter().map(|f| f.2).sum(),
                between: [(show.by, side), (passive, side.opposite())],
            });
        }
    }

    // ---------- firm prices ----------

    fn hold_firm(&mut self, order_id: u64, until: Option<SimTime>) {
        if let Some(until) = until
            && self.order_owner.contains_key(&order_id)
        {
            self.firm.insert(order_id, until);
        }
    }

    /// Until when an order is firm, if it is.
    pub fn firm_until(&self, order_id: u64) -> Option<SimTime> {
        let until = *self.firm.get(&order_id).filter(|until| self.t < **until)?;
        let (owner, pillar) = *self.order_owner.get(&order_id)?;
        let order = self.books[pillar].get(order_id)?;
        let instr = Instrument::HicpZc(self.market.pillars()[pillar]);
        let freed = self.ended
            || self.in_print_window()
            || (owner == Party::Player && self.limits.stopped_out())
            || self.check_deal(instr, order.side, order.px).is_err();
        (!freed).then_some(until)
    }

    /// Why a firm order cannot be pulled, in the words of the refusal.
    pub fn firm_reason(&self, order_id: u64) -> Option<String> {
        let until = self.firm_until(order_id)?;
        Some(VenueError::Firm(order_id, until).to_string())
    }

    /// The instrument and side of a live outright order.
    pub(crate) fn order_line(&self, order_id: u64) -> Option<(Instrument, Side)> {
        let (_, pillar) = *self.order_owner.get(&order_id)?;
        let order = self.books[pillar].get(order_id)?;
        Some((
            Instrument::HicpZc(self.market.pillars()[pillar]),
            order.side,
        ))
    }

    /// The firm order of `by` on a side.
    fn firm_of(&self, by: Party, instr: Instrument, side: Side) -> Option<(Order, SimTime)> {
        let orders = self.books[self.pillar_of(instr)?].orders_of(by);
        orders.into_iter().filter(|o| o.side == side).find_map(|o| {
            let until = self.firm_until(o.id)?;
            Some((o, until))
        })
    }

    /// Refuses to let a firm order go, unless another of its owner improves it, which takes its
    /// place.
    pub(crate) fn free_firm(
        &mut self,
        by: Party,
        pillar: usize,
        order_id: u64,
    ) -> Result<(), VenueError> {
        let Some(until) = self.firm_until(order_id) else {
            return Ok(());
        };
        let refused = VenueError::Firm(order_id, until);
        let book = &self.books[pillar];
        let order = book
            .get(order_id)
            .ok_or(VenueError::UnknownOrder(order_id))?;
        let mut others = book.orders_of(by).into_iter();
        let better = others
            .find(|o| o.side == order.side && improves(o.side, order, o.px, o.size_mm))
            .ok_or(refused)?;
        let until = Some(until).max(self.firm.get(&better.id).copied());
        self.hold_firm(better.id, until);
        Ok(())
    }

    /// A dealer's new price on the side of its firm order: in its place if it improves it, else
    /// nothing changes.
    pub(crate) fn improve_firm(
        &mut self,
        order_id: u64,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) {
        let (Some(until), Some(pillar)) = (self.firm_until(order_id), self.pillar_of(instr)) else {
            return;
        };
        let order = self.books[pillar].get(order_id);
        if order.is_some_and(|o| improves(side, o, px, size_mm))
            && !self.crosses_own(by, instr, side, px)
        {
            self.remove_order(by, pillar, order_id);
            if let Ok(id) = self.post(by, instr, side, px, size_mm) {
                self.hold_firm(id, Some(until));
            }
        }
    }

    /// The owner of an order deals at the price shown: the price becomes an order it hits (or
    /// lifts). Then the rest of the price is opened.
    fn deal(&mut self, mut show: Show, owner: Party, order_id: u64, size_mm: i64) {
        let pillar = self.pillar_of(show.instr).expect("shown on a pillar");
        let pre = self.pre_trade(show.instr, pillar);
        self.next_order_id += 1;
        let passive_order = self.next_order_id;
        self.emit(Event::IdbOrder {
            order_id: passive_order,
            by: show.by,
            instr: show.instr,
            side: show.side,
            px: show.px,
            size_mm,
        });
        self.books[pillar].reduce(order_id, size_mm);
        let gone = self.books[pillar].get(order_id).is_none();
        let fill = Fill {
            passive_order,
            passive: show.by,
            aggressor: owner,
            aggressor_side: show.side.opposite(),
            px: show.px,
            size_mm,
        };
        self.record_fills(show.instr, pillar, pre, std::slice::from_ref(&fill));
        if gone && self.order_owner.remove(&order_id).is_some() {
            self.agents.on_order_closed(owner, order_id);
        }
        // A fill of the owner's resting order too.
        let of_order = Fill {
            passive_order: order_id,
            passive: owner,
            aggressor: show.by,
            aggressor_side: show.side,
            ..fill
        };
        let instr = show.instr;
        self.linked_orders(&[of_order], |_, side, mm| [(instr, side, mm)]);
        let trade = Through {
            broker: show.broker,
            instr,
            px: show.px,
            size_mm,
            between: [(owner, show.side.opposite()), (show.by, show.side)],
        };
        show.size_mm -= size_mm;
        if show.size_mm > 0 {
            self.open(&show);
        } else {
            self.show_end(&show, ShowEnd::Dealt);
        }
        self.traded_through(trade);
    }

    // ---------- anyone's ----------

    /// Gives a price to a broker; its number. The caller pumps.
    pub(crate) fn show_price(
        &mut self,
        broker: BrokerId,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<u64, VenueError> {
        if self.pillar_of(instr).is_none() {
            return Err(VenueError::NoLiquidity);
        }
        if self.crosses_own(by, instr, side, px) {
            return Err(VenueError::SelfCross);
        }
        let show_id = self.brokers.show(broker, by, instr, side, px, size_mm)?;
        self.emit(Event::BrokerShow {
            show_id,
            broker,
            by,
            instr,
            side,
            px,
            size_mm,
        });
        Ok(show_id)
    }

    pub(crate) fn answer_check(
        &mut self,
        by: Party,
        id: u64,
        answer: Answer,
    ) -> Result<(), VenueError> {
        let order_mm = self.checked_mm(id);
        self.brokers.answer(self.t, id, by, answer, order_mm)
    }

    /// What is left of the order being checked under number `id`.
    fn checked_mm(&self, id: u64) -> i64 {
        let order: Option<&Order> = self.brokers.checked_order(id).and_then(|order_id| {
            let (_, pillar) = self.order_owner.get(&order_id)?;
            self.books[*pillar].get(order_id)
        });
        order.map_or(0, |o| o.size_mm)
    }

    pub(crate) fn reply_show(
        &mut self,
        by: Party,
        id: u64,
        reply: Reply,
    ) -> Result<(), VenueError> {
        self.brokers.reply(self.t, id, by, reply)
    }

    // ---------- the player's ----------

    /// What the player's prices not shown yet, and what it still wants in work-ups, could trade
    /// on `side`, EUR mm.
    pub(crate) fn pending_shows_mm(&self, instr: Instrument, side: Side) -> i64 {
        let mine = self.brokers.shows().filter(|s| s.by == Party::Player);
        mine.filter(|s| (s.instr, s.side) == (instr, side))
            .map(|s| s.size_mm)
            .sum::<i64>()
            + self.pending_workups_mm(instr, side)
    }

    fn brokers_on(&self) -> Result<(), String> {
        if self.cfg.brokers {
            Ok(())
        } else {
            Err("no brokers in this session".into())
        }
    }

    pub(crate) fn player_show(
        &mut self,
        broker: BrokerId,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        self.brokers_on()?;
        let pending = self.pending_mm(instr, side, None, false);
        self.reduce_only(instr, side, size_mm, pending)?;
        self.check_limit(Party::Player, instr, side, px)?;
        self.show_price(broker, Party::Player, instr, side, px, size_mm)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The player deals on a check: at the price shown, held to its limits.
    pub(crate) fn player_deal(&mut self, id: u64) -> Result<(), String> {
        self.brokers_on()?;
        let check = self.player_checks().into_iter().find(|c| c.id == id);
        let check = check.ok_or_else(|| VenueError::NoCheck(id).to_string())?;
        let side = check.side.opposite();
        let size_mm = check.size_mm.min(self.checked_mm(id));
        // The order is one of those pending.
        let pending = self.pending_mm(check.instr, side, None, false) - size_mm;
        self.reduce_only(check.instr, side, size_mm, pending)?;
        self.check_deal(check.instr, side, check.px)?;
        self.answer_check(Party::Player, id, Answer::Deal)
            .map_err(|e| e.to_string())
    }

    /// The player says mine (`Buy`) or yours without saying on what.
    pub(crate) fn player_deal_only(&mut self, side: Side) -> Result<(), String> {
        self.brokers_on()?;
        let checks = self.player_checks().into_iter();
        let ids: Vec<u64> = checks
            .filter(|c| c.side.opposite() == side)
            .map(|c| c.id)
            .collect();
        match ids[..] {
            [id] => self.player_deal(id),
            [] => Err(format!("no open check to {side} on")),
            _ => Err(format!(
                "{} open checks to {side} on: deal {}",
                ids.len(),
                ids.iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(" or ")
            )),
        }
    }

    pub(crate) fn player_repeat(&mut self, id: u64) -> Result<(), String> {
        self.brokers_on()?;
        self.answer_check(Party::Player, id, Answer::Repeat)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn player_reply(&mut self, id: u64, reply: Reply) -> Result<(), String> {
        self.brokers_on()?;
        self.reply_show(Party::Player, id, reply)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn player_withdraw(&mut self, id: u64) -> Result<(), String> {
        self.brokers_on()?;
        self.brokers
            .withdraw(id, Party::Player)
            .map_err(|e| e.to_string())
    }
}

/// Is a price on `side` better for the others than an order there, for as much at least?
fn improves(side: Side, order: &Order, px: Bp8, size_mm: i64) -> bool {
    side.opposite().prefers(px, order.px) && size_mm >= order.size_mm
}

#[cfg(test)]
mod tests;
