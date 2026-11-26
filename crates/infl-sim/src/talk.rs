//! What the brokers say, and more at the same price: colour (`infl_venue::colour`) and work-ups
//! (`infl_venue::workup`), done on the books.
//!
//! Colour is an event with its recipients: nobody else sees it, and it moves no price by itself.
//! Nobody talks in the print window nor of an instrument in an auction.
//!
//! A trade of half a clip at least (a bank shows 0.6 of one) that comes from a price given to a broker (a check dealt, or a price
//! that crossed when it was opened) opens a work-up at its price, one at a time per instrument and
//! one every five minutes there. What is done in it is booked like an IDB trade whose aggressor is
//! the one that arrived last, so the player's moves the fair like any aggression; the tape gets
//! one line, at the end. The player is held to its limits, what it still wants counts in its
//! pending sizes, and cancel-all or a stop-out takes it back. A work-up ends when nobody is left,
//! after a minute, when the mid has left the price by more than the 5 bp of the limits, at the
//! print window, when the instrument goes in an auction, and at the end of the session.

use std::collections::{BTreeMap, BTreeSet};

use infl_agents::{ColourSeen, WorkupSeen};
use infl_core::{Bp8, BrokerId, Event, Instrument, Moot, Party, Side, SimTime, WorkupOver};
use infl_market::MarketDataSource;
use infl_risk::{TradeRole, TradeVenue};
use infl_venue::colour::Deal;
use infl_venue::workup::{Match, Next, WORKUP_EVERY_MS, WORKUP_MAX_CLIPS};
use infl_venue::{ColourDesk, VenueError, Workup};

use crate::{FAT_FINGER_EIGHTHS, Leg, Sim};

/// The brokers' talk.
#[derive(Debug, Default)]
pub(crate) struct Talk {
    on: bool,
    colour: ColourDesk,
    workups: BTreeMap<u64, Workup>,
    /// When the last one opened, per instrument.
    last_workup: BTreeMap<Instrument, SimTime>,
    last_id: u64,
    /// Whom the brokers call.
    parties: Vec<Party>,
}

impl Talk {
    /// What the brokers see of what happens.
    pub(crate) fn on_event(&mut self, t: SimTime, event: &Event) {
        if !self.on {
            return;
        }
        match *event {
            Event::IdbTrade {
                trade_id,
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => self.colour.on_deal(Deal {
                t,
                trade_id,
                instr,
                side: aggressor_side,
                px,
                size_mm,
                aggressor,
                passive,
            }),
            Event::BrokerShow {
                broker,
                by,
                instr,
                side,
                ..
            } => self.colour.on_show(t, broker, by, instr, side),
            _ => {}
        }
    }
}

/// A work-up, as the player sees it: never who is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkupView {
    pub id: u64,
    pub broker: BrokerId,
    pub instr: Instrument,
    pub px: Bp8,
    pub ends: SimTime,
    /// The most one may say at once, EUR mm.
    pub max_mm: i64,
    /// It is the player's turn until then, on that side (none: either).
    pub turn: Option<(SimTime, Option<Side>)>,
    /// What the player still wants there.
    pub wants: Option<(Side, i64)>,
}

/// A trade through a broker.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Through {
    pub broker: BrokerId,
    pub instr: Instrument,
    pub px: Bp8,
    pub size_mm: i64,
    /// The aggressor and its side, then the other.
    pub between: [(Party, Side); 2],
}

impl<S: MarketDataSource> Sim<S> {
    /// The brokers give colour and work trades up, or not (the default); only in a session with
    /// prices given to brokers. To be called before the session starts.
    pub fn with_colour(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.talk = Talk {
            on,
            colour: ColourDesk::new(self.cfg.seed),
            ..Talk::default()
        };
        self
    }

    /// Whether brokers give colour and work trades up in this session.
    pub fn colour(&self) -> bool {
        self.talk.on && self.cfg.brokers
    }

    /// The open work-ups, in order.
    pub fn player_workups(&self) -> Vec<WorkupView> {
        let me = Party::Player;
        let view = |w: &Workup| WorkupView {
            id: w.id,
            broker: w.broker,
            instr: w.instr,
            px: w.px,
            ends: w.ends,
            max_mm: w.max_mm,
            turn: w
                .turn()
                .filter(|t| t.who == me)
                .map(|t| (t.deadline, t.side)),
            wants: w.want_of(me).map(|x| (x.side, x.size_mm)),
        };
        self.talk.workups.values().map(view).collect()
    }
}

impl<S: MarketDataSource> Sim<S> {
    /// The session starts: whom the brokers call, and those who ask them.
    pub(crate) fn start_talking(&mut self) {
        if !self.colour() {
            return;
        }
        let dealers = self.agents.dealers.iter().map(|d| d.party());
        self.talk.parties = std::iter::once(Party::Player).chain(dealers).collect();
        self.agents.start_talking(self.cfg.seed);
    }

    // ---------- clock ----------

    /// Nobody talks of it now.
    fn mute(&self, instr: Instrument) -> bool {
        self.in_print_window() || self.in_auction(instr)
    }

    fn in_auction(&self, instr: Instrument) -> bool {
        let auction = self.auction.as_ref();
        auction.is_some_and(|a| a.mids().iter().any(|(i, _)| *i == instr))
    }

    /// Gives the answers that are due; those due in the print window wait for its end.
    pub(crate) fn talk_clock(&mut self) {
        if !self.colour() || self.in_print_window() {
            return;
        }
        while let Some(r) = self.talk.colour.poll(self.t) {
            let seen = ColourSeen {
                broker: r.broker,
                instr: r.instr,
                said: r.said,
            };
            self.emit(Event::Colour {
                ask_id: r.ask_id,
                broker: r.broker,
                to: vec![r.to],
                instr: r.instr,
                said: r.said,
                trades: r.trades,
            });
            if let Some(pillar) = self.pillar_of(r.instr) {
                self.agents.on_colour(r.to, pillar, &seen);
            }
        }
    }

    /// The work-ups go on until each waits for someone or is over.
    pub(crate) fn pump_workups(&mut self) {
        let ids: Vec<u64> = self.talk.workups.keys().copied().collect();
        for id in ids {
            while self.workup_moves(id) {}
        }
    }

    /// One move of a work-up; whether there may be another.
    fn workup_moves(&mut self, id: u64) -> bool {
        if let Some(why) = self.workup_over(id) {
            self.end_workup(id, why);
            return false;
        }
        let now = self.t;
        let Some(next) = self.talk.workups.get_mut(&id).and_then(|w| w.next(now)) else {
            return false;
        };
        match next {
            Next::Ask(turn) => self.emit(Event::WorkupAsk {
                workup_id: id,
                who: turn.who,
                side: turn.side,
                deadline: turn.deadline,
            }),
            Next::Silent(who) => self.emit(Event::WorkupSaid {
                workup_id: id,
                who,
                want: None,
            }),
            Next::NobodyLeft => self.end_workup(id, WorkupOver::NobodyLeft),
            Next::Time => self.end_workup(id, WorkupOver::Time),
        }
        true
    }

    /// Why it cannot go on.
    fn workup_over(&self, id: u64) -> Option<WorkupOver> {
        let w = self.talk.workups.get(&id)?;
        if self.ended {
            return Some(WorkupOver::Moot(Moot::SessionEnd));
        }
        if self.in_print_window() {
            return Some(WorkupOver::Moot(Moot::Print));
        }
        if self.in_auction(w.instr) {
            return Some(WorkupOver::Moot(Moot::Auction));
        }
        let mid = self.last_mid_bp8[self.pillar_of(w.instr)?];
        let off = (w.px.0 as f64 - mid).abs();
        (off > FAT_FINGER_EIGHTHS).then_some(WorkupOver::Moved)
    }

    fn end_workup(&mut self, id: u64, why: WorkupOver) {
        if let Some(w) = self.talk.workups.remove(&id) {
            self.emit(Event::WorkupEnd {
                workup_id: id,
                broker: w.broker,
                instr: w.instr,
                px: w.px,
                volume_mm: w.volume_mm,
                why,
            });
        }
    }

    // ---------- work-ups ----------

    /// A trade was done through a broker, which works it up if it is worth a round.
    pub(crate) fn traded_through(&mut self, trade: Through) {
        if !self.colour() {
            return;
        }
        let Through {
            broker,
            instr,
            px,
            size_mm,
            between,
        } = trade;
        for (who, _) in between {
            self.talk.colour.on_business(who, broker, instr, size_mm);
        }
        let years = instr.tenor().n_years();
        let last = self.talk.last_workup.get(&instr);
        let soon = last.is_some_and(|t| self.t.0 - t.0 < WORKUP_EVERY_MS);
        let small = 2 * size_mm < infl_agents::params::idb_clip_mm(years);
        if small || soon || self.ended || self.mute(instr) {
            return;
        }
        let mut others = self.talk.parties.clone();
        self.talk.colour.call_order(broker, &mut others);
        self.talk.last_id += 1;
        let id = self.talk.last_id;
        let max_mm = WORKUP_MAX_CLIPS * infl_agents::params::idb_clip_mm(years);
        let on = (broker, instr, px);
        let w = Workup::open(id, on, self.t, between, others, max_mm);
        self.emit(Event::WorkupOpen {
            workup_id: id,
            broker,
            instr,
            px,
            ends: w.ends,
            between,
        });
        self.talk.workups.insert(id, w);
        self.talk.last_workup.insert(instr, self.t);
    }

    /// `who` says how much more it wants, or that it does not. The caller pumps.
    pub(crate) fn workup_say(
        &mut self,
        who: Party,
        id: u64,
        want: Option<(Side, i64)>,
    ) -> Result<(), VenueError> {
        let now = self.t;
        let w = self.talk.workups.get_mut(&id);
        let w = w.ok_or(VenueError::NoTurn(id))?;
        let matches = match want {
            Some((side, mm)) => w.more(now, who, Some(side), mm)?,
            None => {
                w.no(who)?;
                Vec::new()
            }
        };
        let (broker, instr, px) = (w.broker, w.instr, w.px);
        self.emit(Event::WorkupSaid {
            workup_id: id,
            who,
            want,
        });
        for m in matches {
            for who in [m.arrives, m.waited] {
                self.talk.colour.on_business(who, broker, instr, m.size_mm);
            }
            self.workup_fill(id, instr, px, m);
        }
        Ok(())
    }

    fn workup_fill(&mut self, workup_id: u64, instr: Instrument, px: Bp8, m: Match) {
        let pillar = self.pillar_of(instr).expect("shown on a pillar");
        let pre = self.pre_trade(instr, pillar);
        self.next_trade_id += 1;
        let trade_id = self.next_trade_id;
        let (buyer, seller) = match m.side {
            Side::Buy => (m.arrives, m.waited),
            Side::Sell => (m.waited, m.arrives),
        };
        self.emit(Event::WorkupTrade {
            workup_id,
            trade_id,
            instr,
            buyer,
            seller,
            px,
            size_mm: m.size_mm,
        });
        let leg = Leg {
            instr,
            pillar,
            side: m.side,
            px,
            size_mm: m.size_mm,
            venue: TradeVenue::Idb(trade_id),
            roles: [TradeRole::IdbAggressive, TradeRole::IdbPassive],
            pre,
        };
        let flow_mm = self.book_fill(m.arrives, m.waited, leg);
        self.add_flow(pillar, flow_mm);
    }

    /// What `who` still wants is off; whether there was anything.
    pub(crate) fn wants_off(&mut self, who: Party) -> bool {
        let with = |w: &&Workup| w.want_of(who).is_some();
        let ids: Vec<u64> = self
            .talk
            .workups
            .values()
            .filter(with)
            .map(|w| w.id)
            .collect();
        for id in &ids {
            let _ = self.workup_say(who, *id, None);
        }
        !ids.is_empty()
    }

    /// What the player still wants in work-ups could trade on `side`, EUR mm.
    pub(crate) fn pending_workups_mm(&self, instr: Instrument, side: Side) -> i64 {
        let on = self.talk.workups.values().filter(|w| w.instr == instr);
        on.filter_map(|w| w.want_of(Party::Player))
            .filter(|want| want.side == side)
            .map(|want| want.size_mm)
            .sum()
    }

    /// When the player's turns end.
    pub(crate) fn player_turns(&self) -> impl Iterator<Item = SimTime> + '_ {
        let turns = self.talk.workups.values().filter_map(Workup::turn);
        turns.filter(|t| t.who == Party::Player).map(|t| t.deadline)
    }

    /// The work-ups that call `who`, as it sees them.
    pub(crate) fn workups_seen(&self, who: Party) -> Vec<WorkupSeen> {
        let seen = |w: &Workup| {
            Some(WorkupSeen {
                id: w.id,
                pillar: self.pillar_of(w.instr)?,
                px: w.px,
                max_mm: w.max_mm,
                turn: w.turn().filter(|t| t.who == who).map(|t| t.side),
                wants: w.want_of(who).map(|x| x.side),
            })
        };
        self.talk.workups.values().filter_map(seen).collect()
    }

    // ---------- colour ----------

    /// `by` asks a broker about a tenor.
    pub(crate) fn ask_colour(
        &mut self,
        by: Party,
        broker: BrokerId,
        instr: Instrument,
    ) -> Result<(), VenueError> {
        let pillar = self.pillar_of(instr).ok_or(VenueError::NoLiquidity)?;
        let mut live: BTreeSet<(Party, Side)> = BTreeSet::new();
        for who in &self.talk.parties {
            let orders = self.books[pillar].orders_of(*who);
            live.extend(orders.iter().map(|o| (*who, o.side)));
        }
        let shows = self.brokers.shows();
        let shows = shows.filter(|s| (s.broker, s.instr) == (broker, instr));
        live.extend(shows.map(|s| (s.by, s.side)));
        let workups = self.talk.workups.values();
        let workups = workups.filter(|w| (w.broker, w.instr) == (broker, instr));
        live.extend(workups.flat_map(Workup::wants).map(|w| (w.who, w.side)));
        let (now, mute) = (self.t, self.mute(instr));
        let is_live = |who, side| live.contains(&(who, side));
        let ask_id = self.talk.colour.ask(now, broker, by, instr, mute, is_live);
        self.emit(Event::ColourAsk {
            ask_id,
            broker,
            by,
            instr,
        });
        Ok(())
    }

    // ---------- the player's ----------

    fn colour_on(&self) -> Result<(), String> {
        if self.colour() {
            Ok(())
        } else {
            Err("no colour nor work-ups in this session".into())
        }
    }

    pub(crate) fn player_asks(
        &mut self,
        broker: BrokerId,
        instr: Instrument,
    ) -> Result<(), String> {
        self.colour_on()?;
        self.ask_colour(Party::Player, broker, instr)
            .map_err(|e| e.to_string())
    }

    /// The only work-up that is `which`, when no number is given.
    fn only_workup(
        &self,
        id: Option<u64>,
        which: impl Fn(&WorkupView) -> bool,
        what: &str,
    ) -> Result<WorkupView, String> {
        self.colour_on()?;
        let all = self.player_workups().into_iter();
        let found: Vec<WorkupView> = match id {
            Some(id) => all.filter(|w| w.id == id).collect(),
            None => all.filter(which).collect(),
        };
        match (id, &found[..]) {
            (_, [w]) => Ok(*w),
            (Some(id), _) => Err(format!("no work-up #{id}")),
            (None, []) => Err(format!("no work-up {what}")),
            (None, many) => {
                let ids: Vec<String> = many.iter().map(|w| format!("#{}", w.id)).collect();
                Err(format!(
                    "{} work-ups {what}: {}",
                    many.len(),
                    ids.join(", ")
                ))
            }
        }
    }

    pub(crate) fn player_more(
        &mut self,
        id: Option<u64>,
        size_mm: i64,
        side: Option<Side>,
    ) -> Result<(), String> {
        let w = self.only_workup(id, |w| w.turn.is_some(), "asks you now")?;
        let e = |e: VenueError| e.to_string();
        let workup = self.talk.workups.get(&w.id);
        let workup = workup.ok_or_else(|| e(VenueError::NoTurn(w.id)))?;
        let side = workup
            .allowed(self.t, Party::Player, side, size_mm)
            .map_err(e)?;
        let pending = self.pending_mm(w.instr, side, None, false);
        self.reduce_only(w.instr, side, size_mm, pending)?;
        self.check_deal(w.instr, side, w.px)?;
        self.workup_say(Party::Player, w.id, Some((side, size_mm)))
            .map_err(e)
    }

    pub(crate) fn player_no_more(&mut self, id: Option<u64>) -> Result<(), String> {
        let has = |w: &WorkupView| w.turn.is_some() || w.wants.is_some();
        let w = self.only_workup(id, has, "asks you now nor has anything of yours")?;
        self.workup_say(Party::Player, w.id, None)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn player_joins(&mut self, id: Option<u64>) -> Result<(), String> {
        let w = self.only_workup(id, |_| true, "is open")?;
        let workup = self.talk.workups.get_mut(&w.id);
        let joined = workup.map(|w| w.join(Party::Player));
        joined
            .unwrap_or(Err(VenueError::NoTurn(w.id)))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests;
