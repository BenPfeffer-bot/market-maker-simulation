//! Competing dealers: quote the IDB two-way around their own view, skewed by the risk they
//! hold; quote client RFQs; hedge on the IDB when they hold too much.
//!
//! Risk is in EUR/bp. The side that adds to the inventory is shaded, by one IDB width at most
//! on the screen and without bound to clients, who get no quote that could take it beyond a
//! cap; the side that reduces it improves to the dealer's own view, never through it. So a
//! hedge rests passively; it crosses the spread only at a price within one half-width of that
//! view, which no dealer offside on the same side shows.
//!
//! Around a scheduled print a dealer leaves the screen and passes on RFQs, then comes back
//! with wider and smaller prices.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use infl_core::{Bp8, Event, FlyId, Instrument, Party, Said, Side, SimTime, SpreadId, Window};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

use crate::auction::Auctioneer;
use crate::bank::{SCREEN_SHARE, Seat};
use crate::belief::Beliefs;
use crate::budget::Budget;
use crate::opinion::{Colour, Opinion};
use crate::params::{
    FLOW_CLIPS, FLOW_EVERY_S, FLOW_KEEP_SHARE, FLOW_PAY, FLOW_WAIT_S, HEDGE_CLIP_DV01,
    HEDGE_EVERY_MS, HEDGE_THRESHOLD_DV01, PRINT_SIZE_DIVISOR, PRINT_WIDTH,
    REQUOTE_TOLERANCE_EIGHTHS, RFQ_CAP_DV01, SKEW_BP_PER_DV01, hedge_clip_mm, idb_clip_mm,
    idb_width_bp, rfq_half_bp,
};
use infl_market::impact::ImpactParams;

use crate::fly::{Flier, FlySeen};
use crate::platform::{AxeSeen, OtherLine, PlatformDesk, PlatformSeen, PlatformTrader};
use crate::policy::{Knobs, Policy};
use crate::seen::Screen;
use crate::spread::{Requote, SpreadView, Spreader};
use crate::trader::Trader;
use crate::voice::{Voice, VoiceView};
use crate::{
    Action, CheckSeen, ColourSeen, MarketView, ShowSeen, SpreadSeen, ceil_tick, floor_tick,
};

/// How a dealer quotes at a time, from the least to the most strict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stance {
    Normal,
    /// Just back after a print.
    Wide,
    /// Out of the market around a print.
    Away,
}

/// Where a named bank's dealer is with the flow hedging of one tenor.
#[derive(Clone, Copy, Debug)]
struct Flow {
    /// A client dealt with it there since it was last within what it keeps.
    armed: bool,
    /// It has started to lay that risk off.
    started: bool,
    /// It hedges no sooner than this.
    next: SimTime,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            armed: false,
            started: false,
            next: SimTime(i64::MIN / 2),
        }
    }
}

/// A competing dealer.
#[derive(Clone, Debug)]
pub struct Dealer {
    id: u8,
    rng: ChaCha8Rng,
    /// Own view vs latent fair, bp (OU).
    bias_bp: f64,
    bias_kappa_per_day: f64,
    bias_sigma_bp: f64,
    inventory_mm: Vec<i64>,
    resting: BTreeMap<(Instrument, Side), (u64, Bp8)>,
    /// What it may still show in a tenor and direction.
    budget: Budget,
    /// The quotes it cut to that: replaced at the next requote.
    shrunk: BTreeSet<(Instrument, Side)>,
    last_hedge: Vec<SimTime>,
    /// By pillar; only used when it trades for a bank.
    flow: Vec<Flow>,
    /// The RFQs it quoted and their pillar, until they end; only when it trades for a bank.
    quoted: BTreeMap<u64, usize>,
    requote_every_ms: i64,
    /// A resting price moves only when its target is at least this far off (eighths).
    requote_tolerance_eighths: i64,
    auction: Auctioneer,
    /// Scheduled prints, when it comes back after each, and the window of each.
    prints: Vec<(SimTime, SimTime, Window)>,
    stance: Stance,
    spreader: Spreader,
    /// Its stance when it last acted on the spreads.
    spread_stance: Stance,
    /// Its trader, if banks have names.
    trader: Option<Trader>,
    /// Only used when there are brokers.
    voice: Option<Voice>,
    /// Only used when there are platforms.
    platforms: Option<PlatformTrader>,
    /// What it thinks the curve is worth, when quotes make the market.
    opinion: Option<Opinion>,
    /// Only used when the broker quotes flies.
    flier: Option<Flier>,
    /// Its stance when it last acted on the flies.
    fly_stance: Stance,
}

impl Dealer {
    /// `auction_rng`: its own stream, so that auctions leave the draws of `rng` alone;
    /// likewise `print_rng`, which draws how long it stays out after each of `prints`, and
    /// `spread_rng`, for what it takes on the spreads.
    pub fn new(
        id: u8,
        n_pillars: usize,
        rng: ChaCha8Rng,
        auction_rng: ChaCha8Rng,
        prints: &[(SimTime, Window)],
        print_rng: &mut ChaCha8Rng,
        spread_rng: ChaCha8Rng,
    ) -> Self {
        let prints = prints
            .iter()
            .map(|(t, w)| {
                let s = print_rng.random_range(w.back_s.0..=w.back_s.1);
                (*t, t.plus(s * SimTime::SECOND), *w)
            })
            .collect();
        Self {
            id,
            rng,
            bias_bp: 0.0,
            bias_kappa_per_day: 50.0,
            bias_sigma_bp: 1.0,
            inventory_mm: vec![0; n_pillars],
            resting: BTreeMap::new(),
            budget: Budget::default(),
            shrunk: BTreeSet::new(),
            last_hedge: vec![SimTime(i64::MIN / 2); n_pillars],
            flow: vec![Flow::default(); n_pillars],
            quoted: BTreeMap::new(),
            requote_every_ms: 10_000,
            requote_tolerance_eighths: REQUOTE_TOLERANCE_EIGHTHS,
            auction: Auctioneer::new(Party::Dealer(id), n_pillars, auction_rng),
            prints,
            stance: Stance::Normal,
            spreader: Spreader::new(Party::Dealer(id), spread_rng),
            spread_stance: Stance::Normal,
            trader: None,
            voice: None,
            platforms: None,
            opinion: None,
            flier: None,
            fly_stance: Stance::Normal,
        }
    }

    /// Quotes make the market: it quotes around its own opinion, which holds its private view.
    pub(crate) fn opine(&mut self, opinion: Opinion) {
        self.bias_bp = 0.0;
        self.bias_sigma_bp = 0.0;
        self.opinion = Some(opinion);
    }

    /// Its opinion, bp by pillar; for the measures, hidden during a session.
    pub fn opinion_bp(&self) -> Option<Vec<f64>> {
        self.opinion.as_ref().map(|o| o.curve_bp().to_vec())
    }

    /// Hidden during a session.
    pub(crate) fn opinion(&self) -> Option<&Opinion> {
        self.opinion.as_ref()
    }

    /// Time passes, and it looks at the composite.
    pub(crate) fn look(&mut self, t: SimTime, composite_bp: &[f64]) {
        if let Some(opinion) = &mut self.opinion {
            opinion.step(t, composite_bp);
        }
    }

    pub(crate) fn nudge(&mut self, bp: f64) {
        if let Some(opinion) = &mut self.opinion {
            opinion.nudge(bp);
        }
    }

    /// It trades for a bank, with its limits and temperament.
    pub fn seat(&mut self, trader: Trader) {
        self.requote_every_ms = trader.seat().temperament.requote_ms;
        self.budget.share = Some(SCREEN_SHARE);
        self.auction.max_mm = self.budget.clip(self.auction.max_mm, 1);
        self.trader = Some(trader);
    }

    /// Something happened: its trader sees what it can of it.
    pub(crate) fn on_event(&mut self, t: SimTime, event: &Event) {
        if let Event::RfqDone { rfq_id, winner, .. } = event
            && let Some(i) = self.quoted.remove(rfq_id)
            && *winner == self.party()
        {
            self.on_client(t, i);
        }
        if let Some(trader) = &mut self.trader {
            trader.on_event(t, event);
        }
        if let Some(opinion) = &mut self.opinion {
            opinion.on_event(t, event);
        }
    }

    pub(crate) fn beliefs(&self) -> Option<&Beliefs> {
        self.trader.as_ref().map(Trader::beliefs)
    }

    /// Its trader acts on the screen of others. No `MarketView` here: the fair stays out.
    pub(crate) fn on_screen(&mut self, screen: &Screen, out: &mut Vec<Action>) {
        let requotes = self.requotes_at(screen.t);
        let away = self.stance_at(screen.t) == Stance::Away;
        if let Some(trader) = &mut self.trader {
            if let Some(opinion) = &self.opinion {
                trader.thinks(opinion.curve_bp());
            }
            trader.on_screen(screen, &self.inventory_mm, requotes, away, out);
        }
    }

    /// What its trader adds to its (bid, offer) in a pillar, bp.
    pub fn tilt_bp(&self, pillar: usize) -> [f64; 2] {
        let trader = self.trader.as_ref();
        trader.map_or([0.0; 2], |t| t.tilt_bp(pillar))
    }

    fn bank_seat(&self) -> Option<&Seat> {
        self.trader.as_ref().map(Trader::seat)
    }

    /// The code of its bank.
    pub fn bank(&self) -> Option<&str> {
        self.bank_seat().map(|s| s.code.as_str())
    }

    /// The scheduled prints, with their windows.
    pub(crate) fn releases(&self) -> Vec<(SimTime, Window)> {
        self.prints.iter().map(|p| (p.0, p.2)).collect()
    }

    /// Its width as a multiple of the typical one: as its trader's policy last set it.
    fn temper_width(&self) -> f64 {
        self.trader.as_ref().map_or(1.0, Trader::width)
    }

    /// Its trader runs `policy` instead of its temperament. False if it has no bank.
    pub(crate) fn set_policy(&mut self, policy: Arc<dyn Policy>) -> bool {
        let Some(trader) = &mut self.trader else {
            return false;
        };
        trader.set_policy(policy);
        true
    }

    /// What its trader's policy last set, if it has a bank.
    pub(crate) fn knobs(&self) -> Option<Knobs> {
        self.trader.as_ref().map(|t| *t.knobs())
    }

    /// Its bank allows no more risk on `side` of pillar `i`.
    fn at_limit(&self, view: &MarketView, i: usize, side: Side) -> bool {
        let held = side.sign() as f64 * self.dv01(view, i);
        self.bank_seat().is_some_and(|s| held >= s.bucket_dv01)
    }

    /// Its total risk stays inside its bank's limit, or is reduced, once it trades `mm`.
    fn total_allows(&self, view: &MarketView, i: usize, side: Side, mm: i64) -> bool {
        let Some(seat) = self.bank_seat() else {
            return true;
        };
        let total: f64 = (0..view.pillars.len()).map(|k| self.dv01(view, k)).sum();
        let after = side.sign() as f64 * total + mm as f64 * view.pv01[i];
        after <= seat.total_dv01
    }

    #[cfg(test)]
    pub(crate) fn without_private_view(&mut self) {
        self.bias_sigma_bp = 0.0;
    }

    #[cfg(test)]
    pub(crate) fn with_private_view(&mut self, bp: f64) {
        self.bias_bp = bp;
        self.bias_kappa_per_day = 0.001; // it stays
    }

    #[cfg(test)]
    pub(crate) fn resting_on(&self, instr: Instrument, side: Side) -> Option<Bp8> {
        self.resting.get(&(instr, side)).map(|x| x.1)
    }

    /// It is also at the brokers. `rng`: its own stream for that.
    pub fn with_voice(self, rng: ChaCha8Rng) -> Self {
        let voice = Some(Voice::new(Party::Dealer(self.id), rng));
        Self { voice, ..self }
    }

    // ---------- brokers' colour and work-ups ----------

    pub(crate) fn voice_mut(&mut self) -> Option<&mut Voice> {
        self.voice.as_mut()
    }

    /// How readily it asks the brokers, 0 to 1.
    pub(crate) fn eagerness(&self) -> f64 {
        self.bank_seat()
            .map_or(0.5, |s| s.temperament.aggressiveness)
    }

    /// A broker tells it what it asked of `pillar`. Its opinion, if it has one, moves by its own
    /// trust when a side is told; otherwise nothing does.
    pub(crate) fn on_colour(&mut self, pillar: usize, seen: &ColourSeen) {
        let (Some(opinion), Said::Told(told)) = (&mut self.opinion, seen.said) else {
            return;
        };
        if let Some(side) = told.side {
            opinion.on_colour(&Colour {
                broker: seen.broker,
                pillar,
                side,
                size_mm: told.rough_mm.unwrap_or(0),
            });
        }
    }

    pub fn party(&self) -> Party {
        Party::Dealer(self.id)
    }

    pub fn inventory(&self) -> &[i64] {
        &self.inventory_mm
    }

    /// The strictest of what the prints ask for.
    fn stance_at(&self, t: SimTime) -> Stance {
        let around = |(print, back, w): &(SimTime, SimTime, Window)| {
            if t < print.plus(-w.pull_ms) || t >= print.plus(w.wide_ms) {
                Stance::Normal
            } else if t < *back {
                Stance::Away
            } else {
                Stance::Wide
            }
        };
        let all = self.prints.iter().map(around);
        all.max().unwrap_or(Stance::Normal)
    }

    /// What it takes the curve to be worth: its opinion, or the fair of a market that has one.
    fn fair_bp(&self, view: &MarketView, i: usize) -> f64 {
        let opinion = self.opinion.as_ref();
        opinion.map_or_else(|| view.fair_bp[i], |o| o.bp(i))
    }

    /// Its view of the level, whatever it holds.
    fn own_view(&self, view: &MarketView, i: usize) -> f64 {
        self.fair_bp(view, i) + self.bias_bp
    }

    /// EUR/bp it is long in pillar `i`.
    fn dv01(&self, view: &MarketView, i: usize) -> f64 {
        self.inventory_mm[i] as f64 * view.pv01[i]
    }

    /// Skew of its price on `side`, bp: up when short. `half` is the IDB half-width, which
    /// the side that reduces the inventory improves by at most; the side that adds to it is
    /// shaded by at most `shade`.
    fn skew_bp(&self, view: &MarketView, i: usize, side: Side, half: f64, shade: f64) -> f64 {
        let skew = -SKEW_BP_PER_DV01 * self.dv01(view, i);
        match side {
            Side::Buy => skew.clamp(-shade, half),
            Side::Sell => skew.clamp(-half, shade),
        }
    }

    /// Its IDB price on `side` before rounding, `width` times as wide as usual.
    fn idb_px(&self, view: &MarketView, i: usize, side: Side, width: f64) -> f64 {
        let half = idb_width_bp(view.pillars[i].n_years()) / 2.0;
        let temper = self.temper_width();
        // A narrow dealer never improves through its own view.
        let improve = half * temper.min(1.0);
        let skew = self.skew_bp(view, i, side, improve, 2.0 * half);
        let skew = match (&self.trader, side) {
            (Some(tr), Side::Buy) => (skew + tr.tilt_bp(i)[0]).clamp(-2.0 * half, improve),
            (Some(tr), Side::Sell) => (skew + tr.tilt_bp(i)[1]).clamp(-improve, 2.0 * half),
            (None, _) => skew,
        };
        self.own_view(view, i) + self.auction.skew_bp(i, view.t) + skew
            - side.sign() as f64 * half * width * temper
    }

    /// The price it posts, when quotes make the market. It knows where the market is: it would
    /// trade against the others' best price only if its opinion, less what it would hold costs,
    /// is worth a half-width more than that price, since crossing costs a half-width from the mid
    /// and getting out another one. Otherwise it shows the best price that does not trade.
    /// Hedges are another rule (`hedge`).
    fn against_cost(&self, view: &MarketView, i: usize, side: Side, px: Bp8) -> Bp8 {
        let (bid, offer) = view.best[i];
        let (Some(opinion), Some((best, _))) = (
            &self.opinion,
            match side {
                Side::Buy => offer,
                Side::Sell => bid,
            },
        ) else {
            return px;
        };
        if side.prefers(px, best) {
            return px;
        }
        let half = idb_width_bp(view.pillars[i].n_years()) / 2.0;
        let held = (side.sign() as f64 * self.dv01(view, i)).max(0.0);
        let worth = opinion.bp(i) - side.sign() as f64 * (half + SKEW_BP_PER_DV01 * held);
        let most = match side {
            Side::Buy => floor_tick(worth),
            Side::Sell => ceil_tick(worth),
        };
        if !side.prefers(most, best) {
            // The worse of the two limits for it.
            return if side.prefers(most, px) { most } else { px };
        }
        Bp8(best.0 - side.sign())
    }

    /// Replaces the quotes that are too far from where they should be (`all`: any that moved,
    /// and every one changes size).
    fn requote(&mut self, view: &MarketView, all: bool, out: &mut Vec<Action>) {
        let wide = self.stance == Stance::Wide;
        self.budget
            .renew(view, if wide { PRINT_SIZE_DIVISOR } else { 1 });
        let shrunk = std::mem::take(&mut self.shrunk);
        for (i, tenor) in view.pillars.iter().enumerate() {
            let instr = Instrument::HicpZc(*tenor);
            let clip = idb_clip_mm(tenor.n_years());
            let (width, size_mm) = if wide {
                (PRINT_WIDTH, self.budget.clip(clip, PRINT_SIZE_DIVISOR))
            } else {
                (1.0, self.budget.clip(clip, 1))
            };
            let mut posts = Vec::new();
            for side in [Side::Buy, Side::Sell] {
                let px = self.idb_px(view, i, side, width);
                let px = match side {
                    Side::Buy => floor_tick(px),
                    Side::Sell => ceil_tick(px),
                };
                let px = self.against_cost(view, i, side, px);
                let stops = self.at_limit(view, i, side);
                if let Some((order_id, cur)) = self.resting.get(&(instr, side)) {
                    if !all && !shrunk.contains(&(instr, side)) && self.holds(view, i, side, *cur) {
                        continue;
                    }
                    let near = (cur.0 - px.0).abs() < self.requote_tolerance_eighths;
                    if !all && near && !stops && !shrunk.contains(&(instr, side)) {
                        continue;
                    }
                    out.push(Action::Cancel {
                        by: self.party(),
                        order_id: *order_id,
                    });
                }
                if stops {
                    continue;
                }
                posts.push(Action::Post {
                    by: self.party(),
                    instr,
                    side,
                    px,
                    size_mm,
                });
            }
            out.extend(posts);
        }
    }

    /// Hedges an oversized inventory on the IDB, if the screen shows a price it would pay.
    fn hedge(&mut self, view: &MarketView, out: &mut Vec<Action>) {
        for (i, tenor) in view.pillars.iter().enumerate() {
            let dv01 = self.dv01(view, i);
            if dv01.abs() <= HEDGE_THRESHOLD_DV01
                || view.t.0 - self.last_hedge[i].0 < HEDGE_EVERY_MS
            {
                continue;
            }
            let mid = self.own_view(view, i);
            let half = idb_width_bp(tenor.n_years()) / 2.0;
            let (bid, offer) = view.best[i];
            let (side, best, limit) = if dv01 > 0.0 {
                (Side::Sell, bid, ceil_tick(mid - half))
            } else {
                (Side::Buy, offer, floor_tick(mid + half))
            };
            if best.is_none_or(|(px, _)| side.prefers(limit, px)) {
                continue;
            }
            self.last_hedge[i] = view.t;
            let inv = self.inventory_mm[i];
            out.push(Action::Intent {
                agent: self.party(),
                archetype: "dealer".into(),
                informed: false,
                text: format!("hedging {inv:+}mm {tenor} inventory on the IDB"),
            });
            out.push(Action::Aggress {
                by: self.party(),
                instr: Instrument::HicpZc(*tenor),
                side,
                size_mm: hedge_clip_mm(view.pv01[i]).min(inv.abs()),
                limit,
            });
        }
    }

    /// A named bank's dealer won a client's RFQ in pillar `i`: it hedges a while later. What
    /// other dealers' hedges leave it is not client flow: it hedges that only beyond its limit.
    fn on_client(&mut self, t: SimTime, i: usize) {
        let wait = self.rng.random_range(FLOW_WAIT_S) * SimTime::SECOND;
        let flow = &mut self.flow[i];
        flow.armed = true;
        flow.next = flow.next.max(t.plus(wait));
    }

    /// A named bank's dealer hedges client flow: once a client dealt with it in a tenor, the risk
    /// it holds there (net of its neighbours') beyond `FLOW_KEEP_SHARE` of its bucket limit,
    /// `FLOW_WAIT_S` later, clip by clip, on the IDB, a half-width through its own view at most,
    /// until it is back within that share. Beyond its bucket limit, whatever it came from, up to
    /// `1 + FLOW_PAY x aggressiveness` half-widths. A price it will not pay leaves it to try
    /// again at the next step.
    fn flow_hedge(&mut self, view: &MarketView, out: &mut Vec<Action>) {
        let Some(seat) = self.bank_seat() else {
            return;
        };
        let keep = FLOW_KEEP_SHARE * seat.bucket_dv01;
        let (limit_dv01, aggressiveness) = (seat.bucket_dv01, seat.temperament.aggressiveness);
        let kernel = ImpactParams::default();
        let all: Vec<f64> = (0..view.pillars.len())
            .map(|j| self.dv01(view, j))
            .collect();
        for (i, tenor) in view.pillars.iter().enumerate() {
            let dv01 = all[i];
            // What its neighbours hold offsets part of it, as their moves go together.
            let net: f64 = (0..all.len())
                .map(|j| kernel.tenor_weight(view.pillars[j], *tenor) * all[j])
                .sum();
            let risk = if net * dv01 > 0.0 {
                dv01.abs().min(net.abs())
            } else {
                0.0
            };
            if risk <= keep {
                self.flow[i].armed = false;
                self.flow[i].started = false;
                continue;
            }
            // It starts once a whole hedging clip is to be laid off, then goes down to `keep`.
            let starts = self.flow[i].started || risk > keep + HEDGE_CLIP_DV01;
            let beyond = dv01.abs() > limit_dv01;
            if !(self.flow[i].armed && starts || beyond) || view.t < self.flow[i].next {
                continue;
            }
            let pay = if beyond {
                1.0 + FLOW_PAY * aggressiveness
            } else {
                1.0
            };
            let need_mm = ((risk - keep) / view.pv01[i]).floor() as i64;
            if need_mm < 1 {
                continue;
            }
            let mid = self.own_view(view, i);
            let through = pay * idb_width_bp(tenor.n_years()) / 2.0;
            let (bid, offer) = view.best[i];
            let (side, best, limit) = if dv01 > 0.0 {
                (Side::Sell, bid, ceil_tick(mid - through))
            } else {
                (Side::Buy, offer, floor_tick(mid + through))
            };
            // Whole hedging clips: what is left below one waits for more.
            let clip = hedge_clip_mm(view.pv01[i]);
            let clips = (need_mm / clip).min(FLOW_CLIPS);
            if clips == 0 || best.is_none_or(|(px, _)| side.prefers(limit, px)) {
                continue;
            }
            let every = self.rng.random_range(FLOW_EVERY_S) * SimTime::SECOND;
            self.flow[i].next = view.t.plus(every);
            self.flow[i].started = true;
            let size_mm = clips * clip;
            let inv = self.inventory_mm[i];
            out.push(Action::Intent {
                agent: self.party(),
                archetype: "dealer".into(),
                informed: false,
                text: format!("hedging {inv:+}mm {tenor} client flow on the IDB"),
            });
            out.push(Action::Aggress {
                by: self.party(),
                instr: Instrument::HicpZc(*tenor),
                side,
                size_mm,
                limit,
            });
        }
    }

    pub fn on_step(&mut self, view: &MarketView, dt_ms: i64, out: &mut Vec<Action>) {
        let dt = dt_ms as f64 / 86_400_000.0;
        let decay = (-self.bias_kappa_per_day * dt).exp();
        let sd =
            self.bias_sigma_bp * ((1.0 - decay * decay) / (2.0 * self.bias_kappa_per_day)).sqrt();
        let z: f64 = StandardNormal.sample(&mut self.rng);
        self.bias_bp = self.bias_bp * decay + sd * z;

        let seated = self.trader.is_some();
        let stance = self.stance_at(view.t);
        let changed = stance != self.stance;
        self.stance = stance;
        if stance == Stance::Away {
            out.extend(self.resting.values().map(|(order_id, _)| Action::Cancel {
                by: self.party(),
                order_id: *order_id,
            }));
        } else {
            if changed || self.requotes_at(view.t) {
                self.requote(view, changed, out);
            }
            if seated {
                self.flow_hedge(view, out);
            } else {
                self.hedge(view, out);
            }
        }

        let own: Vec<f64> = (0..view.pillars.len())
            .map(|i| self.own_view(view, i))
            .collect();
        let own_view = |i: usize| own[i];
        self.auction
            .on_step(view, dt_ms, &self.inventory_mm, own_view, out);
    }

    /// Quotes the spreads, and takes a price richer than its legs.
    pub fn on_spreads(&mut self, view: &MarketView, seen: &[SpreadSeen], out: &mut Vec<Action>) {
        let changed = self.stance != self.spread_stance;
        self.spread_stance = self.stance;
        let terms = self.terms();
        let lines: Vec<(SpreadSeen, SpreadView)> = seen
            .iter()
            .map(|s| (*s, self.spread_view(view, s.legs)))
            .collect();
        let when = Requote {
            t: view.t,
            all: changed,
            due: self.requotes_at(view.t),
        };
        self.spreader
            .on_step(when, terms, &lines, &self.budget, out);
    }

    /// Quotes the flies, and takes a price richer than its legs.
    pub fn on_flies(&mut self, view: &MarketView, seen: &[FlySeen], out: &mut Vec<Action>) {
        let changed = self.stance != self.fly_stance;
        self.fly_stance = self.stance;
        let terms = self.terms();
        let lines: Vec<(FlySeen, SpreadView)> = seen
            .iter()
            .map(|f| (*f, self.fly_view(view, f.legs)))
            .collect();
        let when = Requote {
            t: view.t,
            all: changed,
            due: self.requotes_at(view.t),
        };
        if let Some(flier) = self.flier.as_mut() {
            flier.on_step(when, terms, &lines, &self.budget, out);
        }
    }

    /// Does it leave a price that a broker opened alone?
    fn holds(&self, view: &MarketView, i: usize, side: Side, px: Bp8) -> bool {
        let instr = Instrument::HicpZc(view.pillars[i]);
        let own = self.own_view(view, i);
        let voice = self.voice.as_ref();
        voice.is_some_and(|v| v.holds(instr, side, px, own, view.t))
    }

    /// Acts at the brokers: gives prices, answers.
    pub fn on_voice(
        &mut self,
        view: &MarketView,
        dt_ms: i64,
        checks: &[CheckSeen],
        shows: &[ShowSeen],
        out: &mut Vec<Action>,
    ) {
        let Some(mut voice) = self.voice.take() else {
            return;
        };
        let worth = |i: usize| self.worth_bp(view, i);
        let pillars = 0..view.pillars.len();
        let seen = VoiceView {
            market: view,
            own_bp: pillars.clone().map(|i| self.own_view(view, i)).collect(),
            worth_bp: pillars.clone().map(worth).collect(),
            dv01: pillars.map(|i| self.dv01(view, i)).collect(),
            terms: self.terms(),
            budget: &self.budget,
        };
        voice.on_step(&seen, dt_ms, checks, shows, out);
        self.voice = Some(voice);
    }

    /// Where it would buy and sell: skewed like its quotes to clients on the side that adds to
    /// its risk; on the other, through its view as far as a hedge would go, in proportion to
    /// what it needs to hedge.
    fn worth_bp(&self, view: &MarketView, i: usize) -> [f64; 2] {
        let half = idb_width_bp(view.pillars[i].n_years()) / 2.0;
        let dv01 = self.dv01(view, i);
        let need = (dv01.abs() / HEDGE_THRESHOLD_DV01).min(1.0);
        [Side::Buy, Side::Sell].map(|side| {
            self.own_view(view, i)
                + if side.sign() as f64 * dv01 > 0.0 {
                    self.skew_bp(view, i, side, half, f64::INFINITY)
                } else {
                    side.sign() as f64 * half * need
                }
        })
    }

    /// It is also on the platforms. `rng`: its own stream for that.
    pub fn with_platforms(self, rng: ChaCha8Rng) -> Self {
        let platforms = Some(PlatformTrader::new(Party::Dealer(self.id), rng));
        Self { platforms, ..self }
    }

    /// It may quote flies. `rng`: its own stream for what it takes there, drawn only when it sees
    /// a fly price to take.
    pub fn with_flies(self, rng: ChaCha8Rng) -> Self {
        let flier = Some(Flier::new(Party::Dealer(self.id), rng));
        Self { flier, ..self }
    }

    /// The broker quotes these flies: its budget counts them.
    pub fn set_flies(&mut self, flies: &[FlyId]) {
        self.budget.flies = flies.to_vec();
    }

    /// Its own view, and where it would trade, by pillar.
    fn own_levels(&self, view: &MarketView) -> (Vec<f64>, Vec<[f64; 2]>) {
        let pillars = 0..view.pillars.len();
        let own = pillars.clone().map(|i| self.own_view(view, i));
        (
            own.collect(),
            pillars.map(|i| self.worth_bp(view, i)).collect(),
        )
    }

    fn platform_desk<'a>(
        &'a self,
        view: &MarketView<'a>,
        levels: &'a (Vec<f64>, Vec<[f64; 2]>),
        dt_ms: i64,
        others: &'a [OtherLine],
    ) -> PlatformDesk<'a> {
        PlatformDesk {
            t: view.t,
            dt_ms,
            pillars: view.pillars,
            pv01: view.pv01,
            best: view.best,
            inventory_mm: &self.inventory_mm,
            own_bp: &levels.0,
            worth_bp: &levels.1,
            max_mm: self.auction.max_mm,
            others,
        }
    }

    /// Acts on the platforms it knows of, and before the axes of others.
    pub fn on_platforms(
        &mut self,
        view: &MarketView,
        dt_ms: i64,
        platforms: &[PlatformSeen],
        axes: &[AxeSeen],
        others: &[OtherLine],
        out: &mut Vec<Action>,
    ) {
        let Some(mut trader) = self.platforms.take() else {
            return;
        };
        let levels = self.own_levels(view);
        let desk = self.platform_desk(view, &levels, dt_ms, others);
        trader.on_step(&desk, platforms, out);
        if self.stance != Stance::Away {
            let fits = |a: &&AxeSeen| self.has_room(view, a.instr, a.side.opposite(), a.size_mm);
            let axes: Vec<AxeSeen> = axes.iter().filter(fits).copied().collect();
            trader.on_board(&desk, &axes, out);
        }
        self.platforms = Some(trader);
    }

    /// Its limits allow it, as for a client's RFQ.
    fn has_room(&self, view: &MarketView, instr: Instrument, side: Side, mm: i64) -> bool {
        let cap = self.bank_seat().map_or(RFQ_CAP_DV01, Seat::rfq_cap_dv01);
        let pillar = view.index_of(instr.tenor().n_years());
        pillar.is_some_and(|i| {
            let after = side.sign() * self.inventory_mm[i] + mm;
            after as f64 * view.pv01[i] <= cap && self.total_allows(view, i, side, mm)
        })
    }

    /// It asked for a price on `instr`: would it do `side` there?
    pub fn takes_quote(
        &self,
        view: &MarketView,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> bool {
        let levels = self.own_levels(view);
        let desk = self.platform_desk(view, &levels, 0, &[]);
        let i = view.index_of(instr.tenor().n_years());
        let held = i.map_or(0, |i| self.inventory_mm[i]);
        let cuts = side.sign() * held < 0;
        self.stance != Stance::Away
            && self.has_room(view, instr, side, size_mm)
            && desk.takes(instr, side, px, cuts)
    }

    /// A broker is about to open its price: it replaces the one it shows on that side.
    pub fn on_opened(
        &mut self,
        instr: Instrument,
        side: Side,
        px: Bp8,
        t: SimTime,
        out: &mut Vec<Action>,
    ) {
        if let Some((order_id, _)) = self.resting.get(&(instr, side)) {
            out.push(Action::Cancel {
                by: self.party(),
                order_id: *order_id,
            });
        }
        if let Some(voice) = &mut self.voice {
            voice.on_opened(instr, side, px, t);
        }
    }

    /// Width and size of its quotes, as a multiple and a divisor; none when it is away.
    fn terms(&self) -> Option<(f64, i64)> {
        let temper = self.temper_width();
        match self.stance {
            Stance::Away => None,
            Stance::Wide => Some((PRINT_WIDTH * temper, PRINT_SIZE_DIVISOR)),
            Stance::Normal => Some((temper, 1)),
        }
    }

    /// Its view of a spread: of its own mids of the legs, with and without the skew of its
    /// inventory. Its bias is the same in every tenor, so a spread has none.
    fn spread_view(&self, view: &MarketView, legs: [usize; 2]) -> SpreadView {
        let [short, long] = legs;
        let lesson = |i| self.auction.skew_bp(i, view.t);
        let own =
            self.fair_bp(view, long) - self.fair_bp(view, short) + (lesson(long) - lesson(short));
        let skew = |i: usize, side| {
            let half = idb_width_bp(view.pillars[i].n_years()) / 2.0;
            self.skew_bp(view, i, side, half, 2.0 * half)
        };
        let skewed = |side: Side| own + skew(long, side) - skew(short, side.opposite());
        SpreadView {
            own_bp: own,
            skewed_bp: [skewed(Side::Buy), skewed(Side::Sell)],
        }
    }

    /// Its view of a fly, 2·B − A − C of its own mids of the legs, with and without the skew of
    /// its inventory. Its bias is the same in every tenor, so a fly has none.
    fn fly_view(&self, view: &MarketView, legs: [usize; 3]) -> SpreadView {
        let [short, belly, long] = legs;
        let level = |i| self.fair_bp(view, i) + self.auction.skew_bp(i, view.t);
        let own = 2.0 * level(belly) - level(short) - level(long);
        let skew = |i: usize, side| {
            let half = idb_width_bp(view.pillars[i].n_years()) / 2.0;
            self.skew_bp(view, i, side, half, 2.0 * half)
        };
        let skewed = |side: Side| {
            own + 2.0 * skew(belly, side)
                - skew(short, side.opposite())
                - skew(long, side.opposite())
        };
        SpreadView {
            own_bp: own,
            skewed_bp: [skewed(Side::Buy), skewed(Side::Sell)],
        }
    }

    /// Staggered requotes: dealer i requotes when t ≡ i seconds (mod period).
    fn requotes_at(&self, t: SimTime) -> bool {
        // A seated trader's period is the one its policy last set.
        let every = self
            .trader
            .as_ref()
            .map_or(self.requote_every_ms, Trader::requote_ms);
        (t.0 / 1000 - i64::from(self.id)).rem_euclid(every / 1000) == 0
    }

    pub fn on_spread_ack(&mut self, spread: SpreadId, side: Side, order_id: u64, px: Bp8) {
        self.spreader.on_ack(spread, side, order_id, px);
    }

    pub fn on_fly_ack(&mut self, fly: FlyId, side: Side, order_id: u64, px: Bp8) {
        if let Some(flier) = self.flier.as_mut() {
            flier.on_ack(fly, side, order_id, px);
        }
    }

    /// `quoted_mm`: what its other open quotes on `instr` could make it trade on the same
    /// side.
    #[allow(clippy::too_many_arguments)]
    pub fn on_rfq(
        &mut self,
        view: &MarketView,
        rfq_id: u64,
        instr: Instrument,
        client_side: Side,
        size_mm: i64,
        quoted_mm: i64,
        out: &mut Vec<Action>,
    ) {
        let passes = self.rng.random::<f64>() < 0.1;
        let stance = self.stance_at(view.t);
        let side = client_side.opposite();
        // Where it would be if it won this and every other quote it has out.
        let cap = self.bank_seat().map_or(RFQ_CAP_DV01, Seat::rfq_cap_dv01);
        let takes = |i: &usize| {
            let mm = self.inventory_mm[*i] + side.sign() * (size_mm + quoted_mm);
            side.sign() as f64 * mm as f64 * view.pv01[*i] <= cap
                && self.total_allows(view, *i, side, size_mm + quoted_mm)
        };
        let pillar = view.index_of(instr.tenor().n_years()).filter(takes);
        let (false, true, Some(i)) = (passes, stance != Stance::Away, pillar) else {
            out.push(Action::PassRfq {
                rfq_id,
                by: self.party(),
            });
            return;
        };
        let years = instr.tenor().n_years();
        let half = idb_width_bp(years) / 2.0;
        let width = if stance == Stance::Wide {
            PRINT_WIDTH
        } else {
            1.0
        };
        let px = self.own_view(view, i) + self.skew_bp(view, i, side, half, f64::INFINITY)
            - side.sign() as f64 * width * self.temper_width() * rfq_half_bp(years, size_mm);
        let px = match side {
            Side::Buy => floor_tick(px),
            Side::Sell => ceil_tick(px),
        };
        if self.trader.is_some() {
            self.quoted.insert(rfq_id, i);
        }
        out.push(Action::QuoteRfq {
            rfq_id,
            by: self.party(),
            px,
        });
    }

    pub fn on_order_ack(&mut self, instr: Instrument, side: Side, order_id: u64, px: Bp8) {
        self.resting.insert((instr, side), (order_id, px));
    }

    pub fn on_order_closed(&mut self, order_id: u64) {
        self.resting.retain(|_, (id, _)| *id != order_id);
        self.spreader.on_closed(order_id);
        if let Some(flier) = self.flier.as_mut() {
            flier.on_closed(order_id);
        }
    }

    /// Its resting order `filled` traded `legs` (its side): its other orders that would add to
    /// the same risk show at most what is left of its budget, until its next requote.
    pub fn on_passive_fill(
        &mut self,
        filled: u64,
        legs: &[(Instrument, Side, i64)],
        size_mm: impl Fn(u64) -> i64,
        out: &mut Vec<Action>,
    ) {
        for (instr, side, mm) in legs {
            self.budget.fill(*instr, *side, *mm);
        }
        let by = self.party();
        for ((instr, side), (order_id, px)) in &self.resting {
            let most = self.budget.outright_mm(*instr, *side);
            if *order_id == filled || size_mm(*order_id) <= most {
                continue;
            }
            self.shrunk.insert((*instr, *side));
            out.push(Action::Cancel {
                by,
                order_id: *order_id,
            });
            if most > 0 {
                out.push(Action::Post {
                    by,
                    instr: *instr,
                    side: *side,
                    px: *px,
                    size_mm: most,
                });
            }
        }
        self.spreader.shrink(filled, &self.budget, &size_mm, out);
        if let Some(flier) = self.flier.as_mut() {
            flier.shrink(filled, &self.budget, size_mm, out);
        }
    }

    pub fn on_fill(&mut self, pillar: usize, side: Side, size_mm: i64) {
        self.inventory_mm[pillar] += side.sign() * size_mm;
    }

    pub fn on_interest_ack(&mut self, pillar: usize, side: Side, size_mm: i64) {
        self.auction.on_ack(pillar, side, size_mm);
    }

    pub fn on_interest_pulled(&mut self, pillar: usize, t: SimTime) {
        self.auction.on_pulled(pillar, t);
    }

    pub fn on_auction_fill(&mut self, pillar: usize, side: Side, size_mm: i64, t: SimTime) {
        self.on_fill(pillar, side, size_mm);
        self.auction.on_fill(pillar, size_mm, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;
    use rand::SeedableRng;

    fn view<'a>(
        t_s: i64,
        pillars: &'a [Tenor],
        fair: &'a [f64],
        best: &'a [(crate::Top, crate::Top)],
    ) -> MarketView<'a> {
        MarketView {
            t: SimTime(t_s * 1000),
            pillars,
            fair_bp: fair,
            open_bp: fair,
            best,
            pv01: &[PV01],
            brent: None,
            auction: None,
            spreads: &[],
        }
    }

    /// EUR/bp per mm of the one instrument of these tests: 100mm skews a mid by 1 bp.
    const PV01: f64 = 500.0;

    fn dealer() -> Dealer {
        dealer_around(&[])
    }

    fn dealer_around(prints: &[SimTime]) -> Dealer {
        let rng = |seed| ChaCha8Rng::seed_from_u64(seed);
        let prints: Vec<_> = prints.iter().map(|t| (*t, Window::FLASH)).collect();
        Dealer::new(0, 1, rng(1), rng(2), &prints, &mut rng(3), rng(4))
    }

    /// Posts and cancels a dealer sends at a requote time.
    fn requote(d: &mut Dealer, t_s: i64, fair_bp: f64) -> (usize, usize) {
        let pillars = [Tenor::years(10).unwrap()];
        let best = [(None, None)];
        let mut out = Vec::new();
        d.on_step(&view(t_s, &pillars, &[fair_bp], &best), 1000, &mut out);
        let mut next_id = 100 * t_s as u64;
        let (mut posts, mut cancels) = (0, 0);
        for a in &out {
            match a {
                Action::Post {
                    instr, side, px, ..
                } => {
                    posts += 1;
                    next_id += 1;
                    d.on_order_ack(*instr, *side, next_id, *px);
                }
                Action::Cancel { .. } => cancels += 1,
                _ => {}
            }
        }
        (posts, cancels)
    }

    #[test]
    fn small_fair_moves_do_not_move_the_screen_but_large_ones_do() {
        let mut d = dealer();
        d.bias_sigma_bp = 0.0; // isolate the rule from the dealer's private view
        assert_eq!(requote(&mut d, 0, 200.0), (2, 0), "first two-way");
        // 0.06 bp < tolerance (2 eighths = 0.25 bp): the quotes stay.
        assert_eq!(requote(&mut d, 10, 200.06), (0, 0));
        assert_eq!(requote(&mut d, 20, 200.12), (0, 0));
        // 0.6 bp: both sides are replaced.
        assert_eq!(requote(&mut d, 30, 200.6), (2, 2));
    }

    #[test]
    fn a_cut_outright_is_whole_again_at_the_next_requote() {
        let mut d = dealer();
        d.bias_sigma_bp = 0.0;
        assert_eq!(requote(&mut d, 0, 200.0), (2, 0));
        // 10mm of a 25mm clip traded on a spread: the offer shows 15mm, at its price.
        let (offer, px) = d.resting[&(ten(), Side::Sell)];
        let mut out = Vec::new();
        d.on_passive_fill(999, &[(ten(), Side::Sell, 10)], |_| 25, &mut out);
        let by = d.party();
        assert_eq!(
            out,
            [
                Action::Cancel {
                    by,
                    order_id: offer
                },
                Action::Post {
                    by,
                    instr: ten(),
                    side: Side::Sell,
                    px,
                    size_mm: 15
                },
            ]
        );
        d.on_order_closed(offer);
        d.on_order_ack(ten(), Side::Sell, 1_000, px);
        // Its target has not moved: only what was cut is replaced, once.
        assert_eq!(requote(&mut d, 5, 200.06), (0, 0));
        assert_eq!(requote(&mut d, 10, 200.06), (1, 1));
        assert_eq!(requote(&mut d, 20, 200.06), (0, 0));
    }

    // ---------- at the brokers ----------

    #[test]
    fn a_price_opened_by_a_broker_replaces_its_own_and_stays_a_while() {
        let mut d = dealer().with_voice(ChaCha8Rng::seed_from_u64(5));
        d.bias_sigma_bp = 0.0;
        assert_eq!(requote(&mut d, 0, 200.0), (2, 0));
        let (bid, _) = d.resting[&(ten(), Side::Buy)];
        let mut out = Vec::new();
        d.on_opened(ten(), Side::Buy, Bp8(1599), SimTime(3_000), &mut out);
        let by = d.party();
        assert_eq!(out, [Action::Cancel { by, order_id: bid }]);
        d.on_order_closed(bid);
        d.on_order_ack(ten(), Side::Buy, 2_000, Bp8(1599));
        // Its usual bid is 1596, three eighths below: not a reason to move.
        assert_eq!(requote(&mut d, 10, 200.0), (0, 0));
        assert_eq!(requote(&mut d, 60, 200.0), (0, 0));
        // A minute later it is its usual one again.
        assert_eq!(requote(&mut d, 70, 200.0), (1, 1));
        assert_eq!(d.resting[&(ten(), Side::Buy)].1, Bp8(1596));
        // Left behind by its view (199.875): at the next requote.
        d.on_opened(ten(), Side::Buy, Bp8(1600), SimTime(73_000), &mut out);
        d.on_order_ack(ten(), Side::Buy, 2_001, Bp8(1600));
        let (_, cancels) = requote(&mut d, 80, 199.8);
        assert_eq!(cancels, 1);
        // So is a price that a fill of a linked order cut.
        d.on_opened(ten(), Side::Buy, Bp8(1597), SimTime(81_000), &mut out);
        d.on_order_ack(ten(), Side::Buy, 2_002, Bp8(1597));
        let before = out.len();
        d.on_passive_fill(999, &[(ten(), Side::Buy, 10)], |_| 25, &mut out);
        assert!(out.len() > before);
        assert_eq!(requote(&mut d, 90, 199.8).1, 1);
    }

    #[test]
    fn a_price_opened_after_a_print_goes_when_the_dealer_quotes_normally_again() {
        let print = SimTime::from_hms(11, 0, 0);
        let mut d = dealer_around(&[print]).with_voice(ChaCha8Rng::seed_from_u64(5));
        d.bias_sigma_bp = 0.0;
        let normal = print.0 / 1000 + 300;
        requote(&mut d, normal - 10, 200.0);
        let mut out = Vec::new();
        let t = SimTime((normal - 5) * 1000);
        d.on_opened(ten(), Side::Buy, Bp8(1599), t, &mut out);
        d.on_order_ack(ten(), Side::Buy, 2_000, Bp8(1599));
        // Both sides, though it would have held the bid for another 50 s.
        assert_eq!(requote(&mut d, normal, 200.0), (2, 2));
        assert_eq!(d.resting[&(ten(), Side::Buy)].1, Bp8(1596));
    }

    #[test]
    fn a_price_at_a_broker_is_pulled_before_a_print_like_the_others() {
        let mut d =
            dealer_around(&[SimTime::from_hms(11, 0, 0)]).with_voice(ChaCha8Rng::seed_from_u64(5));
        d.bias_sigma_bp = 0.0;
        let pull = SimTime::from_hms(11, 0, 0).0 / 1000 - 60;
        requote(&mut d, pull - 10, 200.0);
        let mut out = Vec::new();
        d.on_opened(
            ten(),
            Side::Buy,
            Bp8(1599),
            SimTime((pull - 5) * 1000),
            &mut out,
        );
        d.on_order_ack(ten(), Side::Buy, 2_000, Bp8(1599));
        let mut out = Vec::new();
        let (pillars, best) = ([y10()], [(None, None)]);
        d.on_step(&view(pull, &pillars, &[200.0], &best), 1000, &mut out);
        let by = d.party();
        assert!(out.contains(&Action::Cancel {
            by,
            order_id: 2_000
        }));
        // And it says nothing more, whatever it holds.
        d.inventory_mm[0] = 200;
        for s in 0..60 {
            let mut out = Vec::new();
            let v = view(pull + s, &pillars, &[200.0], &best);
            d.on_step(&v, 1000, &mut out);
            out.clear();
            d.on_voice(&v, 1000, &[], &[], &mut out);
            assert!(out.is_empty(), "{out:?}");
        }
    }

    /// Does a dealer holding `dv01`, checked at `px` on `side`, deal or keep its order? (It may
    /// miss a call, so many are made.)
    fn deals(dv01: f64, side: Side, px: i64) -> bool {
        let mut d = holding(dv01).with_voice(ChaCha8Rng::seed_from_u64(5));
        let (pillars, best) = ([y10()], [(None, None)]);
        let (mut dealt, mut kept) = (0, 0);
        for id in 0..200 {
            let check = crate::CheckSeen {
                id,
                pillar: 0,
                side,
                px: Bp8(px),
                size_mm: 5,
                order_id: 7,
                order_px: Bp8(1600 + 40 * side.sign()),
                order_mm: 5,
                order_t: SimTime(0),
            };
            for s in 0..9 {
                let mut out = Vec::new();
                let v = view(100 + 10 * id as i64 + s, &pillars, &[200.0], &best);
                d.on_voice(&v, 1000, &[check], &[], &mut out);
                for a in out {
                    match a {
                        Action::AnswerCheck { deal: true, .. } => dealt += 1,
                        Action::AnswerCheck { deal: false, .. } => kept += 1,
                        Action::Show { .. } => {}
                        other => panic!("{other:?}"),
                    }
                }
            }
        }
        assert!((dealt > 0) != (kept > 0), "{dealt} {kept}");
        dealt > 0
    }

    #[test]
    fn checked_it_goes_through_its_view_only_as_much_as_it_needs_to_hedge() {
        // The highest price it buys, the lowest it sells, against its view of 200 bp (1600).
        let limits = |dv01: f64| {
            let sells = (1580..1620).find(|px| deals(dv01, Side::Buy, *px)).unwrap();
            let buys = (1580..1620)
                .rfind(|px| deals(dv01, Side::Sell, *px))
                .unwrap();
            (buys, sells)
        };
        // Flat: a quarter of a half-width, 0.125 bp, either way.
        assert_eq!(limits(0.0), (1599, 1601));
        // Long 35k, half of what it hedges at: sells 0.25 bp through its view; its skew is 0.7
        // bp, it buys 0.7 + 0.125 = 0.825 bp below: 199.175, so 199.125.
        assert_eq!(limits(35_000.0), (1593, 1598));
        // Long 70k and more: half a width, as it hedges on the screen. Skew 1.4: 198.475; long
        // 100k 2: 197.875.
        assert_eq!(limits(70_000.0), (1587, 1596));
        assert_eq!(limits(100_000.0), (1583, 1596));
        // Short: the mirror image.
        assert_eq!(limits(-35_000.0), (1602, 1607));
        assert_eq!(limits(-100_000.0), (1604, 1617));
    }

    // ---------- risk in EUR/bp ----------

    /// A quiet dealer with this much risk, EUR/bp (+ = long), in an instrument of the PV01 of
    /// these tests.
    fn holding(dv01: f64) -> Dealer {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = (dv01 / PV01).round() as i64;
        d
    }

    #[test]
    fn quotes_are_skewed_by_the_dv01_of_the_inventory() {
        // 10y, half-width 0.5 bp, 2 bp per 100k EUR/bp. Short 10k: both prices up 0.2 bp.
        let (bid, offer) = two_way(&holding(-10_000.0), 0);
        assert!((bid - 199.7).abs() < 1e-9 && (offer - 200.7).abs() < 1e-9);
        // Short 100k: 2 bp, but it never bids above its own view (200), and shades its
        // offer by one width (1 bp) at most: 200 + 0.5 + 1.
        let (bid, offer) = two_way(&holding(-100_000.0), 0);
        assert!((bid - 200.0).abs() < 1e-9 && (offer - 201.5).abs() < 1e-9);
        // Long: the mirror image.
        let (bid, offer) = two_way(&holding(100_000.0), 0);
        assert!((bid - 198.5).abs() < 1e-9 && (offer - 200.0).abs() < 1e-9);
    }

    #[test]
    fn the_same_notional_skews_a_long_tenor_more() {
        let skew = |pv01: f64| {
            let mut d = quiet_dealer();
            d.inventory_mm[0] = -10;
            let (pillars, best) = ([y10()], [(None, None)]);
            let pv01s = [pv01];
            let v = MarketView {
                pv01: &pv01s,
                ..view(0, &pillars, &[200.0], &best)
            };
            d.idb_px(&v, 0, Side::Sell, 1.0) - 200.5
        };
        // 10mm: 1y (98 EUR/bp per mm) 0.0196 bp, 30y (2,434) 0.4868 bp.
        assert!((skew(98.0) - 0.0196).abs() < 1e-9);
        assert!((skew(2_434.0) - 0.4868).abs() < 1e-9);
    }

    /// The dealer's RFQ price to a client on `side`, 50mm 10y (half-width 0.5 bp).
    fn rfq_px(d: &mut Dealer, side: Side) -> Option<Bp8> {
        let (pillars, best) = ([y10()], [(None, None)]);
        (0..100).find_map(|id| {
            let mut out = Vec::new();
            let v = view(0, &pillars, &[200.0], &best);
            d.on_rfq(&v, id, ten(), side, 50, 0, &mut out);
            match out[0] {
                Action::QuoteRfq { px, .. } => Some(px),
                _ => None,
            }
        })
    }

    #[test]
    fn an_offside_dealer_charges_clients_its_full_skew() {
        // Short 100k: 2 bp on its offer, so a buyer's limit (fair + 0.5 + tolerance) bounds
        // what it ends up with; its bid improves by half a width only.
        assert_eq!(rfq_px(&mut holding(0.0), Side::Buy), Some(Bp8(1604)));
        assert_eq!(rfq_px(&mut holding(-100_000.0), Side::Buy), Some(Bp8(1620)));
        assert_eq!(
            rfq_px(&mut holding(-100_000.0), Side::Sell),
            Some(Bp8(1600))
        );
    }

    /// Does it ever quote a client who buys (`Buy`) or sells `mm` of 10y, with `quoted` mm
    /// already quoted to others on the same side?
    fn quotes(inventory_dv01: f64, side: Side, mm: i64, quoted: i64) -> bool {
        let (pillars, best) = ([y10()], [(None, None)]);
        let mut d = holding(inventory_dv01);
        (0..100).any(|id| {
            let mut out = Vec::new();
            let v = view(0, &pillars, &[200.0], &best);
            d.on_rfq(&v, id, ten(), side, mm, quoted, &mut out);
            matches!(out[0], Action::QuoteRfq { .. })
        })
    }

    #[test]
    fn a_dealer_does_not_quote_a_client_beyond_its_inventory_cap() {
        // 500 EUR/bp per mm: 100mm are 50k. A client's buy leaves the dealer short.
        let cap = crate::params::RFQ_CAP_DV01;
        for (inventory, side) in [(-1.0, Side::Buy), (1.0, Side::Sell)] {
            assert!(quotes(inventory * (cap - 50_000.0), side, 100, 0));
            assert!(!quotes(inventory * (cap - 49_500.0), side, 100, 0));
            // What it has quoted elsewhere may trade first.
            assert!(quotes(inventory * (cap - 100_000.0), side, 100, 100));
            assert!(!quotes(inventory * (cap - 100_000.0), side, 100, 101));
            // It always takes what brings it back, even far beyond the cap.
            assert!(quotes(inventory * 2.0 * cap, side.opposite(), 100, 0));
            assert!(quotes(inventory * 2.0 * cap, side.opposite(), 100, 500));
            // Not through to the cap on the other side.
            assert!(!quotes(inventory * cap, side.opposite(), 2_000, 0));
        }
        // A ticket larger than the cap, from flat.
        assert!(!quotes(0.0, Side::Buy, 2_000, 0));
    }

    // ---------- hedging ----------

    /// Hedges sent at `t_s` with this book: (side, size, limit).
    fn hedges(d: &mut Dealer, t_s: i64, bid: i64, offer: i64) -> Vec<(Side, i64, Bp8)> {
        let pillars = [y10()];
        let best = [(Some((Bp8(bid), 25)), Some((Bp8(offer), 25)))];
        let mut out = Vec::new();
        d.on_step(&view(t_s, &pillars, &[200.0], &best), 1000, &mut out);
        out.iter()
            .filter_map(|a| match a {
                Action::Aggress {
                    side,
                    size_mm,
                    limit,
                    ..
                } => Some((*side, *size_mm, *limit)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_dealer_hedges_a_clip_at_most_one_half_width_through_its_mid() {
        // Fair 200 bp = 1600 eighths, half-width 0.5 bp = 4 eighths. Clip 25k EUR/bp = 50mm.
        let clip = (Side::Buy, 50, Bp8(1604));
        assert_eq!(hedges(&mut holding(-71_000.0), 1, 1596, 1604), [clip]);
        assert_eq!(
            hedges(&mut holding(71_000.0), 1, 1596, 1604),
            [(Side::Sell, 50, Bp8(1596))]
        );
        // Not beyond, and not below the threshold (70k EUR/bp).
        assert!(hedges(&mut holding(-71_000.0), 1, 1596, 1605).is_empty());
        assert!(hedges(&mut holding(71_000.0), 1, 1595, 1604).is_empty());
        assert!(hedges(&mut holding(-69_000.0), 1, 1596, 1604).is_empty());
        // However large the inventory: its skew does not move what it pays.
        assert!(hedges(&mut holding(-500_000.0), 1, 1596, 1605).is_empty());
    }

    #[test]
    fn a_dealer_hedges_every_ten_minutes_at_most() {
        let mut d = holding(-500_000.0);
        let at: Vec<i64> = (1..1_900)
            .filter(|t| !hedges(&mut d, *t, 1596, 1604).is_empty())
            .collect();
        assert_eq!(at, [1, 601, 1201, 1801]);
        // A price it refuses does not use up its turn.
        let mut d = holding(-500_000.0);
        assert!((1..700).all(|t| hedges(&mut d, t, 1596, 1606).is_empty()));
        assert_eq!(hedges(&mut d, 700, 1596, 1604).len(), 1);
    }

    #[test]
    fn an_offside_dealer_does_not_take_another_ones_hedge() {
        // At the hedge threshold and beyond, a short dealer's offer is out of reach of
        // another short dealer's hedge, whose private views differ by a fraction of a tick.
        for n in [1, 2, 5, 10, 20, 25, 30] {
            let pillars = [Tenor::years(n).unwrap()];
            let best = [(None, None)];
            let v = view(0, &pillars, &[200.0], &best);
            let offer = holding(-70_000.0).idb_px(&v, 0, Side::Sell, 1.0);
            let pays = 200.0 + idb_width_bp(n) / 2.0;
            assert!(offer >= pays + 0.9, "{n}y: offer {offer}, hedge {pays}");
        }
    }

    // ---------- prints ----------

    /// (bid, offer, size) resting after the dealer acts at `t_s`, fair at `fair` bp.
    fn screen(d: &mut Dealer, t_s: i64, fair: f64) -> Option<(Bp8, Bp8, i64)> {
        let pillars = [y10()];
        let best = [(None, None)];
        let mut out = Vec::new();
        d.on_step(&view(t_s, &pillars, &[fair], &best), 1000, &mut out);
        let mut size = None;
        for (k, a) in out.iter().enumerate() {
            match a {
                Action::Post {
                    instr,
                    side,
                    px,
                    size_mm,
                    ..
                } => {
                    size = Some(*size_mm);
                    d.on_order_ack(*instr, *side, (t_s * 10) as u64 + k as u64, *px);
                }
                Action::Cancel { order_id, .. } => d.on_order_closed(*order_id),
                _ => {}
            }
        }
        let px = |side| d.resting.get(&(ten(), side)).map(|x| x.1);
        Some((px(Side::Buy)?, px(Side::Sell)?, size.unwrap_or(0)))
    }

    #[test]
    fn a_dealer_leaves_the_screen_around_a_print_and_comes_back_wide() {
        let t0 = 3_600;
        let mut backs = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let rng = |seed| ChaCha8Rng::seed_from_u64(seed);
            let print = [(SimTime(t0 * 1000), Window::FLASH)];
            let mut d = Dealer::new(0, 1, rng(1), rng(2), &print, &mut rng(seed), rng(4));
            d.bias_sigma_bp = 0.0;
            let before: Vec<bool> = (t0 - 70..t0 - 60)
                .map(|t| screen(&mut d, t, 200.0).is_some())
                .collect();
            assert!(before.last().unwrap(), "quoting until a minute before");
            // Out from 60 s before to 5 to 60 s after.
            for t in t0 - 60..t0 + 5 {
                assert_eq!(screen(&mut d, t, 200.0), None, "{t}");
            }
            let back = (t0 + 5..).find(|t| screen(&mut d, *t, 208.0).is_some());
            let back = back.unwrap() - t0;
            assert!((5..=60).contains(&back), "{back}");
            backs.insert(back);
            // Twice the width, half the size (10y: 1 bp, 25mm), at once around the new fair.
            let mut e = Dealer::new(0, 1, rng(1), rng(2), &print, &mut rng(seed), rng(4));
            e.bias_sigma_bp = 0.0;
            let wide = (Bp8(207 * 8), Bp8(209 * 8), 12);
            assert_eq!(screen(&mut e, t0 + back, 208.0), Some(wide));
            // Back to normal five minutes after the print.
            let (b, o, _) = screen(&mut e, t0 + 299, 208.0).unwrap();
            assert_eq!((b, o), (wide.0, wide.1));
            let normal = (Bp8(1660), Bp8(1668), 25);
            assert_eq!(screen(&mut e, t0 + 300, 208.0), Some(normal));
        }
        assert!(backs.len() > 10, "dealers come back one by one: {backs:?}");
    }

    #[test]
    fn around_a_print_a_dealer_neither_hedges_nor_answers_clients_then_quotes_wide() {
        let print = [SimTime(3_600_000)];
        let mut d = dealer_around(&print);
        d.bias_sigma_bp = 0.0;
        d.inventory_mm[0] = -1_000;
        for t in 3_540..3_605 {
            assert!(hedges(&mut d, t, 1596, 1604).is_empty(), "{t}");
        }
        assert_eq!(hedges(&mut d, 3_900, 1596, 1604).len(), 1);
        d.inventory_mm[0] = 0;
        let quote = |d: &mut Dealer, t_s: i64| {
            let (pillars, best) = ([y10()], [(None, None)]);
            (0..50).find_map(|id| {
                let mut out = Vec::new();
                let v = view(t_s, &pillars, &[200.0], &best);
                d.on_rfq(&v, id, ten(), Side::Buy, 50, 0, &mut out);
                match out[0] {
                    Action::QuoteRfq { px, .. } => Some(px),
                    _ => None,
                }
            })
        };
        assert_eq!(quote(&mut d, 3_539), Some(Bp8(1604)));
        assert_eq!(quote(&mut d, 3_540), None);
        assert_eq!(quote(&mut d, 3_604), None);
        assert_eq!(
            quote(&mut d, 3_661),
            Some(Bp8(1608)),
            "twice the half-width"
        );
        assert_eq!(quote(&mut d, 3_900), Some(Bp8(1604)));
    }

    #[test]
    fn around_two_close_prints_the_stance_is_the_strictest() {
        // 11:00 and 11:03, in both orders: out from 11:02, although still wide after the first.
        let (a, b) = (SimTime::from_hms(11, 0, 0), SimTime::from_hms(11, 3, 0));
        for prints in [[a, b], [b, a]] {
            let d = dealer_around(&prints);
            let at = |m, s| d.stance_at(SimTime::from_hms(11, m, s));
            assert_eq!(at(1, 59), Stance::Wide);
            for (m, s) in [(2, 0), (2, 30), (3, 0), (3, 4)] {
                assert_eq!(at(m, s), Stance::Away, "11:{m:02}:{s:02}");
            }
            assert_eq!(at(4, 0), Stance::Wide);
            assert_eq!(at(7, 59), Stance::Wide, "five minutes after the second");
            assert_eq!(at(8, 0), Stance::Normal);
        }
    }

    // ---------- auctions ----------

    fn y10() -> Tenor {
        Tenor::years(10).unwrap()
    }

    fn ten() -> Instrument {
        Instrument::HicpZc(y10())
    }

    /// A dealer without a private view in a one-instrument world.
    fn quiet_dealer() -> Dealer {
        let mut d = dealer();
        d.bias_sigma_bp = 0.0;
        d
    }

    /// One step with the auction open, `flashing` or not; the actions on the auction.
    fn auction_step(d: &mut Dealer, t_s: i64, flashing: bool) -> Vec<Action> {
        auction_step_at(d, t_s, flashing, None)
    }

    /// Same, frozen at 200 bp with a 1 bp wide screen around `live_bp`.
    fn auction_step_at(
        d: &mut Dealer,
        t_s: i64,
        flashing: bool,
        live_bp: Option<f64>,
    ) -> Vec<Action> {
        let seen = [Some(crate::SeenLine {
            frozen_mid: Bp8(1600),
            flashing,
        })];
        let auction = Some(crate::AuctionSeen {
            session_id: 1,
            lines: &seen,
        });
        step_at(d, t_s, auction, live_bp)
    }

    fn step(d: &mut Dealer, t_s: i64, auction: Option<crate::AuctionSeen<'_>>) -> Vec<Action> {
        step_at(d, t_s, auction, None)
    }

    fn step_at(
        d: &mut Dealer,
        t_s: i64,
        auction: Option<crate::AuctionSeen<'_>>,
        live_bp: Option<f64>,
    ) -> Vec<Action> {
        let pillars = [y10()];
        let top = |bp: f64| Some((Bp8((bp * 8.0).round() as i64), 25));
        let best = [live_bp.map_or((None, None), |m| (top(m - 0.5), top(m + 0.5)))];
        let mut out = Vec::new();
        let v = MarketView {
            auction,
            ..view(t_s, &pillars, &[200.0], &best)
        };
        d.on_step(&v, 1000, &mut out);
        out.retain(|a| {
            matches!(
                a,
                Action::Interest { .. } | Action::PullInterest { .. } | Action::Intent { .. }
            )
        });
        out
    }

    /// An auction lasts five minutes, as in `infl-sim` (decision of 2026-11-24).
    const AUCTION_S: i64 = 300;

    /// Steps until the dealer posts an interest, accepted by the venue. Its time, side and
    /// size; the intent comes right before it.
    fn until_interest(
        d: &mut Dealer,
        from: i64,
        to: i64,
        flashing: bool,
    ) -> Option<(i64, Side, i64, String)> {
        for t in from..to {
            let out = auction_step(d, t, flashing);
            if out.is_empty() {
                continue;
            }
            let [
                Action::Intent {
                    agent,
                    informed: false,
                    text,
                    ..
                },
                Action::Interest {
                    by,
                    instr,
                    side,
                    size_mm,
                },
            ] = &out[..]
            else {
                panic!("{out:?}");
            };
            assert_eq!((*agent, *by, *instr), (d.party(), d.party(), ten()));
            d.on_interest_ack(0, *side, *size_mm);
            return Some((t, *side, *size_mm, text.clone()));
        }
        None
    }

    #[test]
    fn a_dealer_posts_the_interest_that_reduces_its_inventory() {
        for (inv, side, size) in [
            (60, Side::Sell, 50),
            (25, Side::Sell, 25),
            (-40, Side::Buy, 40),
        ] {
            let mut d = quiet_dealer();
            d.inventory_mm[0] = inv;
            let (t, s, q, text) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
            assert_eq!((s, q), (side, size));
            assert!((5..=90).contains(&t), "after its delay: {t}");
            assert!(
                text.contains("auction") && text.contains("inventory"),
                "{text}"
            );
            // It rests; the dealer does not post again, nor test its own flash.
            assert!((t + 1..AUCTION_S).all(|t| auction_step(&mut d, t, true).is_empty()));
        }
    }

    #[test]
    fn a_small_inventory_is_kept() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 20;
        assert!(until_interest(&mut d, 0, AUCTION_S, false).is_none());
    }

    #[test]
    fn an_interest_larger_than_the_inventory_left_is_pulled() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 50;
        let (t, ..) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
        // Sold 25mm elsewhere: 50mm of interest would flip the position.
        d.on_fill(0, Side::Sell, 25);
        let pull = Action::PullInterest {
            by: d.party(),
            instr: ten(),
        };
        assert_eq!(auction_step(&mut d, t + 1, true), [pull]);
        d.on_interest_pulled(0, SimTime((t + 1) * 1000));
        let (_, side, size, _) = until_interest(&mut d, t + 2, AUCTION_S, false).unwrap();
        assert_eq!((side, size), (Side::Sell, 25));
    }

    #[test]
    fn a_filled_interest_is_not_posted_again_once_the_inventory_is_small() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 50;
        let (t, ..) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
        d.on_auction_fill(0, Side::Sell, 50, SimTime(t * 1000));
        assert_eq!(d.inventory(), [0]);
        assert!(until_interest(&mut d, t + 1, AUCTION_S, false).is_none());
    }

    /// A dealer that has just posted a test, and the test.
    fn tester() -> (Dealer, i64, Side) {
        let mut d = quiet_dealer();
        let (t, side, size, text) = until_interest(&mut d, 0, 100_000, true).unwrap();
        assert_eq!(size, crate::params::AUCTION_TEST_MM);
        assert!(text.contains("testing"), "{text}");
        (d, t, side)
    }

    #[test]
    fn a_dealer_tests_only_what_flashes() {
        let mut d = quiet_dealer();
        assert!(until_interest(&mut d, 0, 5_000, false).is_none());
        tester();
    }

    #[test]
    fn a_test_is_pulled_after_three_to_eight_seconds_and_not_repeated() {
        let (mut d, t, _) = tester();
        let pulled = (t + 1..t + 20)
            .find(|t| !auction_step(&mut d, *t, true).is_empty())
            .unwrap();
        assert!((3..=8).contains(&(pulled - t)), "{}", pulled - t);
        d.on_interest_pulled(0, SimTime(pulled * 1000));
        assert!(until_interest(&mut d, pulled + 1, pulled + 5_000, true).is_none());
    }

    /// Where the dealer wants the middle of its IDB quotes.
    fn idb_mid(d: &Dealer, t_s: i64) -> f64 {
        let (bid, offer) = two_way(d, t_s);
        (bid + offer) / 2.0
    }

    /// Its IDB prices before rounding, with the fair at 200.
    fn two_way(d: &Dealer, t_s: i64) -> (f64, f64) {
        let pillars = [y10()];
        let best = [(None, None)];
        let v = view(t_s, &pillars, &[200.0], &best);
        (
            d.idb_px(&v, 0, Side::Buy, 1.0),
            d.idb_px(&v, 0, Side::Sell, 1.0),
        )
    }

    #[test]
    fn an_unfilled_test_means_the_flash_is_on_the_tests_side() {
        let (mut d, t, side) = tester();
        assert!((idb_mid(&d, t) - 200.0).abs() < 1e-9, "nothing learnt yet");
        d.on_interest_pulled(0, SimTime((t + 5) * 1000));
        // A buyer behind the flash: the mid goes up; a seller: down.
        let want = 200.0 + 0.25 * side.sign() as f64;
        assert!((idb_mid(&d, t + 6) - want).abs() < 1e-9);
        assert!((idb_mid(&d, t + 5 + 179) - want).abs() < 1e-9);
        assert!((idb_mid(&d, t + 5 + 180) - 200.0).abs() < 1e-9, "forgotten");
    }

    #[test]
    fn a_filled_test_means_the_flash_was_on_the_other_side() {
        for size in [4, 10] {
            let (mut d, t, side) = tester();
            d.on_auction_fill(0, side, size, SimTime(t * 1000));
            // Its inventory is now ±size, which skews the mid by itself.
            let inventory = -0.01 * (side.sign() * size) as f64;
            let want = 200.0 + inventory - 0.25 * side.sign() as f64;
            assert!((idb_mid(&d, t + 1) - want).abs() < 1e-9);
            // The pull of the remainder teaches nothing more.
            d.on_interest_pulled(0, SimTime((t + 5) * 1000));
            assert!((idb_mid(&d, t + 6) - want).abs() < 1e-9);
        }
    }

    #[test]
    fn what_a_dealer_posts_for_its_inventory_teaches_nothing() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 50;
        let (t, ..) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
        d.on_auction_fill(0, Side::Sell, 20, SimTime(t * 1000));
        d.on_interest_pulled(0, SimTime(t * 1000));
        assert!((idb_mid(&d, t) - (200.0 - 0.01 * 30.0)).abs() < 1e-9);
    }

    #[test]
    fn the_close_cancels_the_interest_and_the_next_auction_starts_afresh() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 50;
        let (t, ..) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
        assert!(step(&mut d, t + 1, None).is_empty());
        assert!(until_interest(&mut d, t + 2, t + 200, false).is_some());
    }

    #[test]
    fn an_instrument_out_of_the_auction_gets_no_interest() {
        let mut d = quiet_dealer();
        d.inventory_mm[0] = 50;
        let auction = Some(crate::AuctionSeen {
            session_id: 1,
            lines: &[None],
        });
        assert!((0..AUCTION_S).all(|t| step(&mut d, t, auction).is_empty()));
    }

    /// A dealer long 50mm whose sell interest rests, and when it was posted.
    fn resting_seller(seed: u64) -> (Dealer, i64) {
        let rng = |s| ChaCha8Rng::seed_from_u64(s);
        let mut d = Dealer::new(0, 1, rng(1), rng(seed), &[], &mut rng(3), rng(4));
        d.bias_sigma_bp = 0.0;
        d.inventory_mm[0] = 50;
        let (t, side, ..) = until_interest(&mut d, 0, AUCTION_S, false).unwrap();
        assert_eq!(side, Side::Sell);
        (d, t)
    }

    #[test]
    fn a_dealer_usually_pulls_when_the_market_leaves_the_frozen_mid_against_it() {
        // Frozen at 200 bp, 10y half-width 0.5 bp. Selling at 200 with the market at 200.75
        // is against it. Reaction probability 0.25 per second: 1 − 0.75^20 = 99.7% within 20 s,
        // and 25% at once.
        let (mut at_once, mut within_20) = (0, 0);
        for seed in 0..200 {
            let (mut d, t) = resting_seller(seed);
            let pull = Action::PullInterest {
                by: d.party(),
                instr: ten(),
            };
            let after = (1..=20)
                .find(|k| auction_step_at(&mut d, t + k, true, Some(200.75)) == [pull.clone()]);
            at_once += usize::from(after == Some(1));
            within_20 += usize::from(after.is_some());
        }
        assert!(within_20 >= 195, "{within_20} of 200 pulled within 20 s");
        assert!((25..=75).contains(&at_once), "{at_once} of 200 at once");
    }

    #[test]
    fn a_dealer_stays_while_the_market_is_close_or_in_its_favour() {
        // On the half-width (0.5 bp) it still stays; a fall helps a seller at 200.
        for live in [Some(200.5), Some(199.0), Some(200.0), None] {
            let (mut d, t) = resting_seller(3);
            for k in 1..=60 {
                let out = auction_step_at(&mut d, t + k, true, live);
                assert!(out.is_empty(), "{live:?}: {out:?}");
            }
        }
    }

    #[test]
    fn a_dealer_does_not_trade_through_its_own_view_in_an_auction() {
        // Frozen at 200 bp, 10y half-width 0.5 bp: through its view by that is the most it pays. Short 50mm, it would buy.
        let posts = |inventory, fair: f64| {
            let mut d = quiet_dealer();
            d.inventory_mm[0] = inventory;
            (0..AUCTION_S).any(|t| {
                let seen = [Some(crate::SeenLine {
                    frozen_mid: Bp8(1600),
                    flashing: false,
                })];
                let (pillars, best) = ([y10()], [(None, None)]);
                let fair = [fair];
                let v = MarketView {
                    auction: Some(crate::AuctionSeen {
                        session_id: 1,
                        lines: &seen,
                    }),
                    ..view(t, &pillars, &fair, &best)
                };
                let mut out = Vec::new();
                d.on_step(&v, 1000, &mut out);
                out.iter().any(|a| matches!(a, Action::Interest { .. }))
            })
        };
        assert!(posts(-50, 199.51) && !posts(-50, 199.49));
        assert!(posts(50, 200.49) && !posts(50, 200.51));
        assert!(posts(-50, 201.0) && posts(50, 199.0), "cheap is welcome");
    }

    #[test]
    fn a_dealer_does_not_test_a_flash_through_its_own_view() {
        // Flat, so the test's side is drawn: the sides tested over many days, the frozen mid
        // at 200 bp, 10y half-width 0.5 bp.
        let sides = |fair: f64| {
            let mut sides = [0, 0];
            for seed in 0..60 {
                let rng = |s| ChaCha8Rng::seed_from_u64(s);
                let mut d = Dealer::new(0, 1, rng(1), rng(seed), &[], &mut rng(3), rng(4));
                d.bias_sigma_bp = 0.0;
                for t in 0..5_000 {
                    let seen = [Some(crate::SeenLine {
                        frozen_mid: Bp8(1600),
                        flashing: true,
                    })];
                    let (pillars, best, fair) = ([y10()], [(None, None)], [fair]);
                    let v = MarketView {
                        auction: Some(crate::AuctionSeen {
                            session_id: 1,
                            lines: &seen,
                        }),
                        ..view(t, &pillars, &fair, &best)
                    };
                    let mut out = Vec::new();
                    d.on_step(&v, 1000, &mut out);
                    for a in &out {
                        if let Action::Interest { side, size_mm, .. } = a {
                            assert_eq!(*size_mm, crate::params::AUCTION_TEST_MM);
                            sides[usize::from(*side == Side::Sell)] += 1;
                        }
                    }
                }
            }
            sides
        };
        let [buys, sells] = sides(200.0);
        assert!(buys > 10 && sells > 10, "{buys} {sells}");
        // Inside the half-width it makes no difference; beyond, only the cheap side is tested.
        assert_eq!(sides(199.51), [buys, sells]);
        assert_eq!(sides(199.49), [0, sells]);
        assert_eq!(sides(200.51), [buys, 0]);
    }

    #[test]
    fn a_dealer_does_not_post_against_the_market() {
        let post = |live| {
            let mut d = quiet_dealer();
            d.inventory_mm[0] = 50;
            (0..AUCTION_S).any(|t| !auction_step_at(&mut d, t, false, Some(live)).is_empty())
        };
        assert!(!post(200.75), "selling at 200 in a 200.75 market");
        assert!(post(199.25), "the market fell: selling at 200 is good");
        // Short: the mirror image.
        let mut d = quiet_dealer();
        d.inventory_mm[0] = -50;
        assert!((0..AUCTION_S).all(|t| auction_step_at(&mut d, t, false, Some(199.25)).is_empty()));
    }
}
