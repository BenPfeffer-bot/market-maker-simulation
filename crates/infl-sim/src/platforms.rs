//! The broker's auction platforms: invitations, windows, interests and fills.
//!
//! Every trader is invited; those who join see the frozen mids, and on a flash platform which
//! lines have interest. Conventions (D): reference/assumptions.md ("Platforms").

use std::collections::BTreeSet;

use infl_agents::{MarketView, PlatformSeen, WindowLine};
use infl_core::{
    Bp8, BrokerId, Event, Instrument, PackageLegs, Party, PlatformKind, PlatformLine, Side,
    SimTime, leg_prices, spread_legs,
};
use infl_market::MarketDataSource;
use infl_risk::{TradeRecord, TradeRole, TradeVenue};
use infl_scenario::platforms::PlatformSpec;
use infl_venue::{Cross, LineResult, PlatformSession};

use crate::axes::AxeBoard;
use crate::{PreTrade, Sim};

/// Where a platform is in its day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlatformPhase {
    /// Later today.
    Planned,
    Invited,
    Open,
    Closed,
}

/// What the player answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformStatus {
    /// Nothing (yet).
    None,
    Joined,
    Declined,
    /// During the window: not to come back.
    Left,
}

/// A platform of the day as the player sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformView {
    pub id: u64,
    pub name: String,
    pub kind: PlatformKind,
    pub broker: BrokerId,
    pub invites_at: SimTime,
    pub opens_at: SimTime,
    pub closes_at: SimTime,
    pub lines: Vec<PlatformLine>,
    pub phase: PlatformPhase,
    pub status: PlatformStatus,
    /// The open window; none unless the player has joined.
    pub window: Option<Vec<PlatformRow>>,
    /// Public, after the close.
    pub results: Vec<LineResult>,
}

impl PlatformView {
    /// The player may answer its invitation, and has not.
    pub fn asks_player(&self) -> bool {
        let there = matches!(self.phase, PlatformPhase::Invited | PlatformPhase::Open);
        there && self.status == PlatformStatus::None
    }

    /// The player is in it, and it is not over.
    pub fn has_player(&self) -> bool {
        self.phase < PlatformPhase::Closed && self.status == PlatformStatus::Joined
    }
}

/// What the player can trade at frozen mids now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerAuction {
    pub lines: Vec<Instrument>,
    /// Nothing of the interests is shown.
    pub dark: bool,
}

/// A line of an open window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformRow {
    pub line: PlatformLine,
    /// Frozen mid.
    pub mid: Bp8,
    /// Someone has an interest (possibly the player alone); never on a dark platform.
    pub flashing: bool,
    /// The player's own resting interest: side and remaining size.
    pub own: Option<(Side, i64)>,
}

/// One platform of the day.
#[derive(Clone, Debug)]
struct Run {
    spec: PlatformSpec,
    phase: PlatformPhase,
    session: Option<PlatformSession>,
    joined: BTreeSet<Party>,
    declined: BTreeSet<Party>,
    left: BTreeSet<Party>,
    results: Vec<LineResult>,
}

impl Run {
    /// The window, for who has joined.
    fn window(&self, who: Party) -> Option<&PlatformSession> {
        self.session.as_ref().filter(|_| self.joined.contains(&who))
    }

    fn flashing(&self, s: &PlatformSession, line: PlatformLine) -> bool {
        self.spec.kind.flashes() && s.has_interest(line)
    }
}

/// The platforms of the day and the board of axes; off by default.
#[derive(Clone, Debug, Default)]
pub(crate) struct Platforms {
    pub(crate) on: bool,
    runs: Vec<Run>,
    next_interest_id: u64,
    pub(crate) board: AxeBoard,
}

impl<S: MarketDataSource> Sim<S> {
    /// The broker holds these platforms, instead of the auctions, and has a board of axes. To
    /// be called before the session starts.
    pub fn with_platforms(mut self, specs: Vec<PlatformSpec>) -> Self {
        assert!(!self.started, "the session has started");
        let run = |spec| Run {
            spec,
            phase: PlatformPhase::Planned,
            session: None,
            joined: BTreeSet::new(),
            declined: BTreeSet::new(),
            left: BTreeSet::new(),
            results: Vec::new(),
        };
        self.platforms.on = true;
        self.platforms.runs = specs.into_iter().map(run).collect();
        self
    }

    // ---------- read access ----------

    /// There are platforms and a board in this session.
    pub fn has_platforms(&self) -> bool {
        self.platforms.on
    }

    /// The platforms of the day, in order of time.
    pub fn platforms(&self) -> Vec<PlatformView> {
        let me = Party::Player;
        let view = |r: &Run| PlatformView {
            id: r.spec.id,
            name: r.spec.name.clone(),
            kind: r.spec.kind,
            broker: r.spec.broker,
            invites_at: r.spec.invites_at,
            opens_at: r.spec.opens_at,
            closes_at: r.spec.closes_at,
            lines: r.spec.lines.clone(),
            phase: r.phase,
            status: if r.joined.contains(&me) {
                PlatformStatus::Joined
            } else if r.left.contains(&me) {
                PlatformStatus::Left
            } else if r.declined.contains(&me) {
                PlatformStatus::Declined
            } else {
                PlatformStatus::None
            },
            window: r.window(me).map(|s| {
                let row = |(line, mid)| PlatformRow {
                    line,
                    mid,
                    flashing: r.flashing(s, line),
                    own: s.interest_of(me, line),
                };
                s.mids().into_iter().map(row).collect()
            }),
            results: r.results.clone(),
        };
        self.platforms.runs.iter().map(view).collect()
    }

    /// The open auction, or the open platforms the player is in.
    pub fn player_auction(&self) -> Option<PlayerAuction> {
        if let Some(a) = self.auction() {
            return Some(PlayerAuction {
                lines: a.lines.iter().map(|l| l.instr).collect(),
                dark: false,
            });
        }
        let all = self.platforms();
        let open: Vec<&PlatformView> = all.iter().filter(|p| p.window.is_some()).collect();
        let rows = open.iter().flat_map(|p| p.window.iter().flatten());
        let outright = |r: &PlatformRow| match r.line {
            PlatformLine::Outright(i) => Some(i),
            PlatformLine::Spread(_) => None,
        };
        (!open.is_empty()).then(|| PlayerAuction {
            lines: rows.filter_map(outright).collect(),
            dark: open.iter().all(|p| !p.kind.flashes()),
        })
    }

    /// Opening and closing times of the platforms the player has joined and that are not over.
    pub fn joined_windows(&self) -> Vec<(SimTime, SimTime)> {
        let runs = self.platforms.runs.iter();
        runs.filter(|r| r.phase < PlatformPhase::Closed && r.joined.contains(&Party::Player))
            .map(|r| (r.spec.opens_at, r.spec.closes_at))
            .collect()
    }

    /// What the player's interests could still trade in `instr` on `side`, EUR mm.
    pub(crate) fn pending_platforms_mm(&self, instr: Instrument, side: Side) -> i64 {
        let mut mm = 0;
        for s in self
            .platforms
            .runs
            .iter()
            .filter_map(|r| r.session.as_ref())
        {
            for (line, _) in s.mids() {
                if let Some((own, size)) = s.interest_of(Party::Player, line) {
                    let legs = self.legs_of(line, own, size).into_iter();
                    let same = legs.filter(|l| (l.0, l.1) == (instr, side));
                    mm += same.map(|l| l.2).sum::<i64>();
                }
            }
        }
        mm
    }

    /// What `size_mm` of a line trades: instrument, side, EUR mm.
    fn legs_of(&self, line: PlatformLine, side: Side, mm: i64) -> Vec<(Instrument, Side, i64)> {
        match line {
            PlatformLine::Outright(i) => vec![(i, side, mm)],
            PlatformLine::Spread(s) => {
                let short_mm = self.short_leg_mm(line, mm);
                let [(short, short_side), (long, long_side)] = s.legs(side);
                vec![(short, short_side, short_mm), (long, long_side, mm)]
            }
        }
    }

    fn short_leg_mm(&self, line: PlatformLine, mm: i64) -> i64 {
        let pv01 = |i| self.pillar_of(i).map_or(1.0, |k| self.pv01[k]);
        match line {
            PlatformLine::Outright(_) => 0,
            PlatformLine::Spread(s) => spread_legs(mm, pv01(s.short_leg()), pv01(s.long_leg())),
        }
    }

    // ---------- clock ----------

    /// Closes, opens and sends the invitations that are due.
    pub(crate) fn platform_clock(&mut self) {
        let t = self.t;
        for k in 0..self.platforms.runs.len() {
            let (spec, phase) = (
                self.platforms.runs[k].spec.clone(),
                self.platforms.runs[k].phase,
            );
            if phase == PlatformPhase::Open && t >= spec.closes_at {
                self.close_platform(k);
            }
            // A window the clock stepped over never is.
            if phase < PlatformPhase::Open && t >= spec.closes_at {
                self.platforms.runs[k].phase = PlatformPhase::Closed;
                continue;
            }
            if phase == PlatformPhase::Planned && t >= spec.invites_at {
                self.platforms.runs[k].phase = PlatformPhase::Invited;
                self.emit(Event::PlatformInvite {
                    platform_id: spec.id,
                    name: spec.name.clone(),
                    kind: spec.kind,
                    broker: spec.broker,
                    opens_at: spec.opens_at,
                    closes_at: spec.closes_at,
                });
            }
            if phase < PlatformPhase::Open && t >= spec.opens_at {
                self.open_platform(k);
            }
        }
    }

    /// Freezes the mids of the screen, without the player's own orders; when quotes make the market,
    /// the composite without the player's prices (of a spread, that of its long leg less that of its
    /// short one).
    fn open_platform(&mut self, k: usize) {
        let me = Party::Player;
        let composite = |t: infl_core::Tenor| {
            let bp = self.composite_mark_bp(self.pillar_of(infl_core::Instrument::HicpZc(t))?)?;
            Some(bp * 8.0)
        };
        let mid = |line: &PlatformLine| match line {
            PlatformLine::Outright(i) if self.quotes.is_some() => composite(i.tenor()),
            PlatformLine::Spread(s) if self.quotes.is_some() => {
                Some(composite(s.long())? - composite(s.short())?)
            }
            PlatformLine::Outright(i) => self.books[self.pillar_of(*i)?].mid_excluding_bp8(me),
            PlatformLine::Spread(s) => self.spread_book(*s)?.mid_excluding_bp8(me),
        };
        let spec = &self.platforms.runs[k].spec;
        let (platform_id, closes_at) = (spec.id, spec.closes_at);
        let mids: Vec<_> = spec.lines.iter().map(|l| (*l, mid(l))).collect();
        let Some(session) = PlatformSession::freeze(mids) else {
            // Nothing to freeze: no window.
            self.platforms.runs[k].phase = PlatformPhase::Closed;
            self.emit(Event::PlatformClose { platform_id });
            return;
        };
        let mids = session.mids();
        let run = &mut self.platforms.runs[k];
        (run.phase, run.session) = (PlatformPhase::Open, Some(session));
        self.emit(Event::PlatformOpen {
            platform_id,
            mids,
            closes_at,
        });
    }

    fn close_platform(&mut self, k: usize) {
        let run = &mut self.platforms.runs[k];
        run.phase = PlatformPhase::Closed;
        let platform_id = run.spec.id;
        let results = run.session.take().map(PlatformSession::close);
        run.results = results.unwrap_or_default();
        for r in run.results.clone() {
            self.emit(Event::PlatformResult {
                platform_id,
                line: r.line,
                px: r.px,
                size_mm: r.size_mm,
            });
        }
        self.emit(Event::PlatformClose { platform_id });
    }

    /// The dealers act on the platforms and the board, each on the screens as they are then.
    pub(crate) fn platform_step(&mut self) {
        let live = |r: &Run| matches!(r.phase, PlatformPhase::Invited | PlatformPhase::Open);
        if !self.platforms.runs.iter().any(live) && self.platforms.board.is_empty() {
            return;
        }
        let dealers: Vec<Party> = self.agents.dealers.iter().map(|d| d.party()).collect();
        for who in dealers {
            let platforms = self.platforms_seen(who);
            let axes = self.axes_seen(who);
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
            let agents = &mut self.agents;
            let actions = agents.on_platforms(who, &view, dt_ms, &platforms, &axes);
            self.apply_agent_actions(actions);
        }
    }

    /// The platforms as `who` sees them.
    fn platforms_seen(&self, who: Party) -> Vec<PlatformSeen> {
        let seen = |r: &Run| PlatformSeen {
            id: r.spec.id,
            flashes: r.spec.kind.flashes(),
            invited_at: r.spec.invites_at,
            opens_at: r.spec.opens_at,
            lines: r.spec.lines.clone(),
            window: r.window(who).map(|s| {
                let row = |(line, mid)| WindowLine {
                    line,
                    mid,
                    flashing: r.flashing(s, line),
                    own: s
                        .interest_of(who, line)
                        .zip(s.rests_until(who, line))
                        .map(|((side, mm), until)| (side, mm, until)),
                };
                s.mids().into_iter().map(row).collect()
            }),
            answered: r.joined.contains(&who) || r.left.contains(&who),
        };
        let live = |r: &&Run| matches!(r.phase, PlatformPhase::Invited | PlatformPhase::Open);
        self.platforms.runs.iter().filter(live).map(seen).collect()
    }

    // ---------- anyone's ----------

    fn run_of(&self, platform_id: u64) -> Result<usize, String> {
        if !self.platforms.on {
            return Err("no platforms in this session".into());
        }
        let found = self.platforms.runs.iter();
        let mut found = found.enumerate().filter(|(_, r)| r.spec.id == platform_id);
        let (k, r) = found
            .next()
            .ok_or_else(|| format!("no platform #{platform_id} today"))?;
        match r.phase {
            PlatformPhase::Planned => {
                let at = r.spec.invites_at;
                Err(format!("platform #{platform_id} invites at {at}"))
            }
            PlatformPhase::Closed => Err(format!("platform #{platform_id} is closed")),
            PlatformPhase::Invited | PlatformPhase::Open => Ok(k),
        }
    }

    pub(crate) fn join_platform(&mut self, by: Party, platform_id: u64) -> Result<(), String> {
        let k = self.run_of(platform_id)?;
        let run = &mut self.platforms.runs[k];
        if run.left.contains(&by) {
            return Err(format!("you left platform #{platform_id}: not again today"));
        }
        if !run.joined.insert(by) {
            return Err(format!("you are on platform #{platform_id} already"));
        }
        run.declined.remove(&by);
        self.emit(Event::PlatformJoin { platform_id, by });
        Ok(())
    }

    pub(crate) fn decline_platform(&mut self, by: Party, platform_id: u64) -> Result<(), String> {
        let k = self.run_of(platform_id)?;
        let run = &mut self.platforms.runs[k];
        if run.joined.contains(&by) {
            return Err(format!(
                "you are on platform #{platform_id}: leave {platform_id}"
            ));
        }
        run.declined.insert(by);
        self.emit(Event::PlatformDecline { platform_id, by });
        Ok(())
    }

    /// Before the window one may come back, during it not.
    pub(crate) fn leave_platform(&mut self, by: Party, platform_id: u64) -> Result<(), String> {
        let k = self.run_of(platform_id)?;
        let run = &mut self.platforms.runs[k];
        if !run.joined.remove(&by) {
            return Err(format!("you are not on platform #{platform_id}"));
        }
        let mut pulled = Vec::new();
        if let Some(s) = &mut run.session {
            pulled = s.pull_all(by);
            run.left.insert(by);
        }
        self.pulled(platform_id, pulled);
        self.emit(Event::PlatformLeave { platform_id, by });
        Ok(())
    }

    fn pulled(&mut self, platform_id: u64, interests: Vec<u64>) {
        for interest_id in interests {
            self.emit(Event::PlatformPull {
                platform_id,
                interest_id,
            });
        }
    }

    /// The open window of a platform `by` is on.
    fn open_run(&self, by: Party, platform_id: u64) -> Result<usize, String> {
        let k = self.run_of(platform_id)?;
        let run = &self.platforms.runs[k];
        if !run.joined.contains(&by) {
            return Err(format!("join {platform_id} first"));
        }
        if run.session.is_none() {
            let at = run.spec.opens_at;
            return Err(format!("platform #{platform_id} opens at {at}"));
        }
        Ok(k)
    }

    pub(crate) fn post_on_platform(
        &mut self,
        by: Party,
        platform_id: u64,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.open_run(by, platform_id)?;
        let pre: Vec<PreTrade> = line
            .instruments()
            .into_iter()
            .filter_map(|i| Some(self.pre_trade(i, self.pillar_of(i)?)))
            .collect();
        let interest_id = self.platforms.next_interest_id + 1;
        let t = self.t;
        let session = self.platforms.runs[k].session.as_mut();
        let session = session.ok_or("not open")?;
        let posted = session.post(interest_id, by, line, side, size_mm, t);
        let posted = posted.map_err(|e| e.to_string())?;
        self.platforms.next_interest_id = interest_id;
        self.pulled(platform_id, posted.replaced.into_iter().collect());
        self.emit(Event::PlatformInterest {
            platform_id,
            interest_id,
            by,
            line,
            side,
            size_mm,
        });
        for c in posted.crosses {
            self.record_cross(platform_id, line, c, &pre);
        }
        Ok(())
    }

    /// Two interests crossed: both positions, the player's trade. Buyer and seller offset each
    /// other, so no flow reaches the market. `pre`: of the instruments of the line, in order.
    fn record_cross(&mut self, platform_id: u64, line: PlatformLine, c: Cross, pre: &[PreTrade]) {
        self.next_trade_id += 1;
        let trade_id = self.next_trade_id;
        let legs = match line {
            PlatformLine::Outright(_) => None,
            PlatformLine::Spread(_) => {
                let (short_px, long_px) = leg_prices(pre[0].mid_bp * 8.0, c.px);
                Some(PackageLegs {
                    short_mm: self.short_leg_mm(line, c.size_mm),
                    short_px,
                    long_px,
                })
            }
        };
        self.emit(Event::PlatformTrade {
            platform_id,
            trade_id,
            line,
            buyer: c.buyer,
            seller: c.seller,
            px: c.px,
            size_mm: c.size_mm,
            legs,
        });
        let pxs = legs.map_or(vec![c.px], |l| vec![l.short_px, l.long_px]);
        let venue = match line {
            PlatformLine::Outright(_) => TradeVenue::Auction(trade_id),
            PlatformLine::Spread(_) => TradeVenue::Spread(trade_id),
        };
        for (who, side, counterparty) in [
            (c.buyer, Side::Buy, c.seller),
            (c.seller, Side::Sell, c.buyer),
        ] {
            let legs = self.legs_of(line, side, c.size_mm);
            for (n, (instr, side, mm)) in legs.into_iter().enumerate() {
                let Some(pillar) = self.pillar_of(instr) else {
                    continue;
                };
                self.agents.on_fill(who, pillar, side, mm);
                self.record_trade(
                    who,
                    TradeRecord {
                        t: self.t,
                        instr,
                        side,
                        px: pxs[n],
                        size_mm: mm,
                        counterparty,
                        venue,
                        role: TradeRole::Auction,
                        mid_bp: pre[n].mid_bp,
                        fair_bp: pre[n].fair_bp,
                        mid_is_fair: pre[n].mid_is_fair,
                        order_seq: pre[n].order_seq,
                        impact_dv01: 0.0,
                    },
                );
                if who == Party::Player {
                    self.flows[pillar].silent_trade(side.sign() * mm);
                }
            }
        }
    }

    pub(crate) fn pull_from_platform(
        &mut self,
        by: Party,
        platform_id: u64,
        line: PlatformLine,
    ) -> Result<(), String> {
        let k = self.open_run(by, platform_id)?;
        let t = self.t;
        let session = self.platforms.runs[k].session.as_mut();
        let pulled = session.ok_or("not open")?.pull(by, line, t);
        let interest_id = pulled.map_err(|e| e.to_string())?;
        self.pulled(platform_id, vec![interest_id]);
        Ok(())
    }

    // ---------- the player's ----------

    /// The open platform the player is on that has `line`: at most one.
    fn platform_with(&self, line: PlatformLine) -> Result<u64, String> {
        let has = |r: &&Run| {
            let mids = r.window(Party::Player).map(PlatformSession::mids);
            mids.unwrap_or_default().iter().any(|(l, _)| *l == line)
        };
        let run = self.platforms.runs.iter().find(has);
        let why = || format!("{line} is not on an open platform that you have joined");
        Ok(run.ok_or_else(why)?.spec.id)
    }

    pub(crate) fn player_interest(
        &mut self,
        platform_id: Option<u64>,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let me = Party::Player;
        let id = match platform_id {
            Some(id) => id,
            None => self.platform_with(line)?,
        };
        let k = self.open_run(me, id)?;
        if self.limits.stopped_out() {
            let PlatformLine::Outright(instr) = line else {
                // A partial fill rounds its short leg, which may then be past flat.
                return Err("stopped out: outrights only".into());
            };
            let own = self.platforms.runs[k].session.as_ref();
            let own = own.and_then(|s| s.interest_of(me, line));
            let replaced = own.map_or(0, |(s, mm)| if s == side { mm } else { 0 });
            let pending = self.pending_mm(instr, side, None, false) - replaced;
            self.reduce_only(instr, side, size_mm, pending)?;
        }
        self.post_on_platform(me, id, line, side, size_mm)
    }

    /// Pulls the player's interest on `line`, or all that may be.
    pub(crate) fn player_pull(
        &mut self,
        platform_id: Option<u64>,
        line: Option<PlatformLine>,
    ) -> Result<(), String> {
        let me = Party::Player;
        if let Some(line) = line {
            let id = match platform_id {
                Some(id) => id,
                None => self.platform_with(line)?,
            };
            return self.pull_from_platform(me, id, line);
        }
        let ids: Vec<u64> = match platform_id {
            Some(id) => vec![self.platforms.runs[self.open_run(me, id)?].spec.id],
            None => {
                let runs = self.platforms.runs.iter();
                let on = runs.filter(|r| r.window(me).is_some());
                on.map(|r| r.spec.id).collect()
            }
        };
        if ids.is_empty() {
            return Err("you are on no open platform".into());
        }
        let mut refused = None;
        for id in ids {
            let k = self.open_run(me, id)?;
            let mids = self.platforms.runs[k].window(me).map(PlatformSession::mids);
            for (line, _) in mids.unwrap_or_default() {
                let session = self.platforms.runs[k].session.as_ref();
                if session.is_some_and(|s| s.interest_of(me, line).is_some())
                    && let Err(e) = self.pull_from_platform(me, id, line)
                {
                    refused = Some(e);
                }
            }
        }
        refused.map_or(Ok(()), Err)
    }

    /// Takes off everything the player has there: it is stopped out.
    pub(crate) fn pull_player_from_platforms(&mut self) {
        for k in 0..self.platforms.runs.len() {
            let run = &mut self.platforms.runs[k];
            let id = run.spec.id;
            let pulled = run.session.as_mut().map(|s| s.pull_all(Party::Player));
            self.pulled(id, pulled.unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod tests;
