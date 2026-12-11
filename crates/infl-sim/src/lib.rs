//! Simulation orchestrator: event clock, world state, player commands.
//!
//! The world advances in fixed steps (`step_ms`). Within a step at time t:
//!
//! 1. market diffusion to t;
//! 2. exogenous inputs stamped ≤ t (at a print the clients cancel the RFQs still open);
//! 3. the auction closes if it is over, then the next one opens if it is due (likewise the
//!    platforms, which then send their invitations); prices at brokers
//!    end at a print or an auction, and what is due there falls due;
//! 4. agents act (dealers first, then clients; dealer panels answer new RFQs at once), then
//!    the dealers act at the brokers and quote the spreads from the outright screen that leaves;
//! 5. RFQs due at t settle;
//! 6. limits and head of desk (a stop-out cancels everything the player has live);
//! 7. curve snapshot on the snapshot grid.
//!
//! Player commands are applied between steps, stamped with the current time, and
//! journaled first so a replay reproduces them exactly. Each is followed by step 6.
//!
//! Flow moves the latent fair once per transfer of risk into the market, when a client or the
//! player takes it: a client's RFQ or aggression, the player's aggression beyond the client
//! flow it hedges (see `flow`). Dealers only pass risk on, so what they do on the IDB moves
//! nothing.
//!
//! A dealer's size in a tenor and direction is one budget over every book it quotes: a fill of
//! one of its orders cuts its others that would add to the same risk to what is left, at once.
//!
//! Pausing is simply not calling `run_until`: no state depends on the wall clock.

pub mod auctions;
pub mod axes;
mod banks;
mod bonds;
pub mod brokers;
pub mod debrief;
mod flies;
mod flow;
mod frcpi;
pub mod inputs;
pub mod pacer;
pub mod platform_tape;
pub mod platforms;
mod quotes;
mod rate_books;
mod spreads;
pub mod talk;
pub use auctions::{AuctionLine, AuctionView};
pub use axes::{AxeView, EnquiryView};
pub use banks::read_policies;
pub use bonds::{
    BondPosition, BondRisk, BondScreen, MAX_BOND_FACE_MM, NominalScreen, SwitchScreen,
};
pub use brokers::{CheckView, PlayerQuestion, ShowView};
pub use inputs::{Inputs, diverged};
pub use pacer::Pacer;
pub use platform_tape::{PlatformTape, TapeLine};
pub use platforms::{PlatformPhase, PlatformRow, PlatformStatus, PlatformView, PlayerAuction};
pub use rate_books::{MAX_RATE_MM, RateScreen};
pub use talk::WorkupView;

use flies::FlyMarket;
use flow::FlowLedger;
use infl_agents::params::idb_width_bp;
use infl_agents::{Action, Agents, KnownPrint, MarketView, Top};
use infl_core::rng::StreamHash;
use infl_core::{
    Bp8, Command, Event, EventRecord, Instrument, Moot, Party, PrintKind, Side, SimTime, Window,
    rng::stream_seed,
};
use infl_curves::FixingSeries;
use infl_data::{ReplayParams, ReplaySource};
use infl_market::impact::ImpactParams;
use infl_market::{MarketDataSource, MarketEngine, MarketInput, MarketParams, ReadAcross};
use infl_risk::{
    Book, HeadOfDesk, Limits, LimitsConfig, Pv01Table, TradeRecord, TradeRole, TradeVenue,
};
use infl_scenario::Scenario;
pub use infl_venue::Rfq;
use infl_venue::{
    Answer, BrokerDesk, Fill, MatchSession, Order, OrderBook, Reply, RfqEngine, RfqOutcome,
    VenueError,
};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};
use spreads::SpreadMarket;

/// The player's market orders and limits further than this from the last mid, on the wrong
/// side, are refused: 5 bp (placeholder, reference/assumptions.md).
const FAT_FINGER_EIGHTHS: f64 = 40.0;
/// The same for a limit that would rest after a print, until there is a mid again: 50 bp
/// (placeholder, reference/assumptions.md), about three times the largest flash move of the scenario.
/// Also, at all times, for a quote to a client: against a typo, a few bp through the mid being a
/// pricing decision (placeholder, 2026-11-24).
const PRINT_FAT_FINGER_EIGHTHS: f64 = 400.0;

/// Session configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimConfig {
    pub scenario_id: String,
    pub seed: u64,
    pub start: SimTime,
    pub end: SimTime,
    pub step_ms: i64,
    pub snapshot_every_ms: i64,
    /// The broker holds auctions.
    pub auctions: bool,
    /// The broker quotes ZC spreads.
    pub spreads: bool,
    /// Prices can be given to brokers, who check the other side before opening them.
    pub brokers: bool,
    /// Quotes make the market: there is no latent fair (see `quotes.rs`).
    pub quotes: bool,
    /// The broker quotes ZC flies.
    pub flies: bool,
}

/// Market just before a trade, so without its own impact.
#[derive(Clone, Copy, Debug)]
struct PreTrade {
    mid_bp: f64,
    fair_bp: f64,
    mid_is_fair: bool,
    order_seq: u64,
}

/// An outright fill, as the aggressor did it.
#[derive(Clone, Copy, Debug)]
struct Leg {
    instr: Instrument,
    pillar: usize,
    side: Side,
    px: Bp8,
    size_mm: i64,
    venue: TradeVenue,
    /// Of the player, if it is the aggressor, if it is passive.
    roles: [TradeRole; 2],
    pre: PreTrade,
}

/// Why `run_until` returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Reached the requested time.
    Time,
    /// A new RFQ addressed to the player arrived.
    PlayerRfq(u64),
    /// The session is over.
    End,
}

/// A full trading session.
pub struct Sim<S: MarketDataSource> {
    cfg: SimConfig,
    market: MarketEngine,
    open_bp: Vec<f64>,
    /// EUR/bp per mm, per pillar.
    pv01: Vec<f64>,
    /// Last two-sided IDB mid without the player's orders at the end of a step, per pillar,
    /// eighths of a bp (the opening level until there is one). The player's own sweep within
    /// a second neither marks the book nor moves the fat-finger bound.
    last_mid_bp8: Vec<f64>,
    /// The (bid, offer) of that mid; none until there is one.
    last_touch: Vec<Option<(Bp8, Bp8)>>,
    /// Per pillar: a print came out and no two-sided mid of the others has been seen since
    /// (at the end of a step).
    unseen_since_print: Vec<bool>,
    /// What the player's trades brought into the market, per pillar.
    flows: Vec<FlowLedger>,
    source: S,
    agents: Agents,
    books: Vec<OrderBook>,
    rfqs: RfqEngine,
    order_owner: std::collections::BTreeMap<u64, (Party, usize)>,
    /// Orders opened by a broker after a check: firm until then (see `brokers.rs`).
    firm: std::collections::BTreeMap<u64, SimTime>,
    /// The listed spreads, none if they are off.
    spreads: Vec<SpreadMarket>,
    spread_owner: std::collections::BTreeMap<u64, (Party, usize)>,
    next_order_id: u64,
    next_trade_id: u64,
    book: Book,
    limits: Limits,
    hod: HeadOfDesk,
    t: SimTime,
    seq: u64,
    started: bool,
    ended: bool,
    out: Vec<EventRecord>,
    new_player_rfqs: Vec<u64>,
    auction: Option<MatchSession>,
    /// Scheduled auctions already due (opened or skipped).
    auctions_due: usize,
    next_auction_id: u64,
    next_interest_id: u64,
    /// The player's bank, then the dealers', in order; none if they have no names.
    banks: Vec<infl_scenario::banks::Bank>,
    /// The traders of the banks may run a policy instead of their temperament (`banks.rs`).
    policies: bool,
    /// The book of each dealer that trades for a bank, kept on the side: no event reads it.
    bank_books: std::collections::BTreeMap<Party, Book>,
    /// Prices given to brokers and not shown yet.
    brokers: BrokerDesk,
    /// Scheduled prints, one per time with the strictest window: around them nothing is checked.
    prints: Vec<(SimTime, Window)>,
    /// The index prints against the opening curve, for the debrief (`debrief/prints.rs`).
    priced_prints: Vec<debrief::PricedPrint>,
    /// What the brokers say, and the work-ups.
    talk: talk::Talk,
    /// The auction platforms of the day, off by default.
    platforms: platforms::Platforms,
    /// The brokers' curves, if quotes make the market (from the start).
    quotes: Option<quotes::QuoteMarket>,
    /// The listed flies, none if they are off.
    flies: Vec<FlyMarket>,
    fly_owner: std::collections::BTreeMap<u64, (Party, usize)>,
    /// The FRCPI market, off by default (`frcpi.rs`).
    fr: Option<frcpi::FrMarket>,
    /// Linkers and cash breakevens, with bonds on (see `bonds.rs`).
    bonds: Option<Box<bonds::BondDesk>>,
    /// The fixings and the rolls, with `fixings` or `rolls` on (see `rate_books.rs`).
    rate_books: Option<Box<rate_books::RateDesk>>,
    /// The macro prints of `macro.toml` are on (header flag `macro`): only the debrief reads it,
    /// the prints themselves are in the source like any other.
    macro_prints: bool,
}

/// Loads scenario `id` from `dir` and the fixing history from `fixings`, then builds a
/// replay session, with the broker's `auctions` or not. `seed` defaults to the scenario's
/// default seed.
pub fn load_session(
    dir: &std::path::Path,
    id: &str,
    fixings: &std::path::Path,
    seed: Option<u64>,
    auctions: bool,
) -> Result<(Scenario, u64, Sim<ReplaySource>), String> {
    Inputs::load(dir, id, fixings)?.session(seed, auctions)
}

/// Builds a replay session for `scenario` with the default agent population.
pub fn build_session(
    scenario: &Scenario,
    seed: u64,
    fixings: &FixingSeries,
    params: MarketParams,
    auctions: bool,
) -> Result<Sim<ReplaySource>, String> {
    let pv01 = Pv01Table::from_curves(
        scenario.date,
        &scenario.inflation_open,
        &scenario.discount_open,
        fixings,
        10,
    )
    .map_err(|e| format!("PV01 table: {e}"))?;
    let cfg = SimConfig {
        scenario_id: scenario.id.clone(),
        seed,
        start: scenario.session_start,
        end: scenario.session_end,
        step_ms: scenario.step_ms,
        snapshot_every_ms: scenario.snapshot_every_ms,
        auctions,
        spreads: false,
        brokers: false,
        quotes: false,
        flies: false,
    };
    let market = MarketEngine::new(
        params.clone(),
        &scenario.inflation_open,
        scenario.session_start,
        seed,
    );
    let replay = ReplayParams {
        macro_prints: params.macro_prints,
        ..ReplayParams::for_scenario(scenario)
    };
    let source = ReplaySource::new(scenario, seed, replay);
    let prints = known_prints(scenario, seed, &params);
    let windows = Window::by_time(scenario.prints.iter().map(|p| (p.time, p.importance)));
    let agents = Agents::default_population(seed, scenario.inflation_open.len(), &windows, &prints);
    // The head of desk warns ahead of the market movers: the EA flash, and macro prints of
    // importance 3 (D).
    let releases = scenario
        .prints
        .iter()
        .filter(|p| p.importance >= 3 && p.print.kind != PrintKind::HicpFlashCore)
        .map(|p| match p.print.kind {
            PrintKind::HicpFlashHeadline => (p.time, infl_risk::hod::FLASH.to_string()),
            k => (p.time, k.label().to_string()),
        })
        .collect();
    let mut sim = Sim::new(
        cfg,
        market,
        source,
        agents,
        Book::new(pv01),
        LimitsConfig::default(),
        HeadOfDesk::new(releases),
    );
    sim.prints = windows;
    sim.priced_prints = debrief::priced_prints(scenario, fixings);
    Ok(sim)
}

/// The informed fund's signal of a macro print correlates this much with its surprise (D).
const INFORMED_CORR: f64 = 0.5;

/// What the macro funds know of the day's prints, in EA-equivalent headline pp, read in order
/// (`infl_market::ReadAcross`): the EA flash headline exactly, as always; a macro print of
/// importance ≥ 2 as a noisy signal `s + ε` of correlation [`INFORMED_CORR`], on the stream
/// `informed/<id>`, leaned on beyond half an sd, from 45 or 15 min ahead (importance 3 or 2) and
/// chased 30 or 10 min after. The EA core flash and EIA crude stocks (Brent) are not.
fn known_prints(scenario: &Scenario, seed: u64, params: &MarketParams) -> Vec<KnownPrint> {
    let mut read = ReadAcross::default();
    let mut out = Vec::new();
    // The national flashes out since the last EA flash: (time, β_c·s_c).
    let mut nets = Vec::new();
    for p in &scenario.prints {
        let known = read.headline_pp;
        let s = read.take(params, &p.print).ea_headline_pp(params);
        let kind = p.print.kind;
        if kind == PrintKind::HicpFlashHeadline {
            // The fund knows the EA figure; it nets a national flash only once that is public.
            out.push(KnownPrint {
                signal: p.print.surprise(),
                nets: std::mem::take(&mut nets),
                ..KnownPrint::flash(p.time, s)
            });
            continue;
        }
        if kind.reads_across() {
            nets.push((p.time, read.headline_pp - known));
        }
        if p.importance < 2 || kind == PrintKind::HicpFlashCore {
            continue;
        }
        let one_sd = infl_core::MacroPrint {
            actual: p.print.consensus + params.macro_prints.sd(kind),
            ..p.print.clone()
        };
        let sd = ReadAcross::default()
            .take(params, &one_sd)
            .ea_headline_pp(params)
            .abs();
        if sd <= 0.0 {
            continue;
        }
        let mut rng =
            ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("informed/{}", p.print.id)));
        let z: f64 = StandardNormal.sample(&mut rng);
        let noise_sd = sd * (1.0 / (INFORMED_CORR * INFORMED_CORR) - 1.0).sqrt();
        let (lead, chase) = if p.importance >= 3 {
            (45, 30)
        } else {
            (15, 10)
        };
        out.push(KnownPrint {
            time: p.time,
            surprise: s,
            signal: s + noise_sd * z,
            lead_ms: lead * SimTime::MINUTE,
            chase_ms: chase * SimTime::MINUTE,
            threshold: 0.5 * sd,
            nets: Vec::new(),
        });
    }
    out
}

impl<S: MarketDataSource> Sim<S> {
    pub fn new(
        cfg: SimConfig,
        market: MarketEngine,
        source: S,
        agents: Agents,
        book: Book,
        limits: LimitsConfig,
        hod: HeadOfDesk,
    ) -> Self {
        let n = market.pillars().len();
        let open_bp: Vec<f64> = (0..n).map(|i| market.fair_bp(i)).collect();
        let pv01 = market
            .pillars()
            .iter()
            .map(|t| book.pv01_table().get(*t))
            .collect();
        let last_mid_bp8 = open_bp.iter().map(|bp| bp * 8.0).collect();
        let t = cfg.start;
        let (spreads, flies) = (cfg.spreads, cfg.flies);
        let sim = Self {
            cfg,
            market,
            open_bp,
            pv01,
            last_mid_bp8,
            last_touch: vec![None; n],
            unseen_since_print: vec![false; n],
            flows: vec![FlowLedger::default(); n],
            source,
            agents,
            books: vec![OrderBook::default(); n],
            rfqs: RfqEngine::default(),
            order_owner: Default::default(),
            firm: Default::default(),
            spreads: Vec::new(),
            spread_owner: Default::default(),
            next_order_id: 0,
            next_trade_id: 0,
            book,
            limits: Limits::new(limits),
            hod,
            t,
            seq: 0,
            started: false,
            ended: false,
            out: Vec::new(),
            new_player_rfqs: Vec::new(),
            auction: None,
            auctions_due: 0,
            next_auction_id: 0,
            next_interest_id: 0,
            banks: Vec::new(),
            policies: false,
            bank_books: Default::default(),
            brokers: BrokerDesk::default(),
            prints: Vec::new(),
            priced_prints: Vec::new(),
            talk: talk::Talk::default(),
            platforms: platforms::Platforms::default(),
            quotes: None,
            flies: Vec::new(),
            fly_owner: Default::default(),
            fr: None,
            bonds: None,
            rate_books: None,
            macro_prints: false,
        };
        sim.with_spreads(spreads).with_flies(flies)
    }

    /// The day's prints include those of `macro.toml` (see [`crate::Inputs::with_macro`]).
    pub fn with_macro(mut self, on: bool) -> Self {
        self.macro_prints = on;
        self
    }

    /// Whether the macro prints are on.
    pub fn macro_on(&self) -> bool {
        self.macro_prints
    }

    /// The session closes at `end`, before the end of the scenario: up to there it is the same
    /// day, then a real close. To be called before the session starts.
    pub fn with_close(mut self, end: SimTime) -> Self {
        assert!(!self.started, "the session has started");
        self.cfg.end = end.clamp(self.cfg.start, self.cfg.end);
        self
    }

    // ---------- read access for UIs ----------

    pub fn config(&self) -> &SimConfig {
        &self.cfg
    }
    pub fn time(&self) -> SimTime {
        self.t
    }
    pub fn is_over(&self) -> bool {
        self.ended
    }
    pub fn market(&self) -> &MarketEngine {
        &self.market
    }
    /// Impact parameters of the latent fair.
    pub fn impact_params(&self) -> &ImpactParams {
        self.market.impact_params()
    }
    pub fn player_book(&self) -> &Book {
        &self.book
    }
    pub fn limits(&self) -> &Limits {
        &self.limits
    }
    pub fn pillars(&self) -> &[infl_core::Tenor] {
        self.market.pillars()
    }
    pub fn order_book(&self, pillar: usize) -> &OrderBook {
        &self.books[pillar]
    }
    /// The pillar of an EA outright; none for the FR lines (`frcpi.rs`).
    pub fn pillar_of(&self, instr: Instrument) -> Option<usize> {
        if !instr.is_hicp() {
            return None;
        }
        self.market
            .pillars()
            .iter()
            .position(|t| *t == instr.tenor())
    }
    /// Archetype label of a client, e.g. "LDI pension fund".
    pub fn client_label(&self, who: Party) -> String {
        self.agents.label(who)
    }
    pub fn rfq(&self, id: u64) -> Option<&Rfq> {
        self.rfqs.get(id)
    }
    /// Open RFQs addressed to the player that the player has not answered yet.
    pub fn player_rfqs(&self) -> Vec<&Rfq> {
        self.rfqs
            .open_for(Party::Player)
            .into_iter()
            .filter(|r| !r.passed.contains(&Party::Player))
            .collect()
    }
    pub fn player_orders(&self) -> Vec<(Instrument, Order)> {
        self.books
            .iter()
            .enumerate()
            .flat_map(|(i, b)| {
                let instr = Instrument::HicpZc(self.market.pillars()[i]);
                b.orders_of(Party::Player)
                    .into_iter()
                    .map(move |o| (instr, o))
            })
            .collect()
    }
    /// Mark in bp, from what the desk has seen only, never the latent fair: the IDB mid of
    /// the other participants' quotes when two-sided (the player's own orders never mark the
    /// book), else the last one at the end of a step, else the opening level of the
    /// scenario's `[curves]` (public; no previous settle is given for swaps). When quotes make
    /// the market: the composite of the brokers' curves without the player's live prices; once the
    /// session is over, its average over the last half hour (the official mark of the close).
    pub fn mark_bp(&self, instr: Instrument) -> f64 {
        if let Some(bp) = self.fr_mid_bp(instr) {
            return bp;
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        self.closing_mark_bp(i)
            .unwrap_or_else(|| self.mark_now_bp(instr))
    }
    /// The same, of now whatever the time.
    fn mark_now_bp(&self, instr: Instrument) -> f64 {
        if let Some(bp) = self.fr_mid_bp(instr) {
            return bp;
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        if let Some(bp) = self.composite_mark_bp(i) {
            return bp;
        }
        self.books[i]
            .mid_excluding_bp8(Party::Player)
            .unwrap_or(self.last_mid_bp8[i])
            / 8.0
    }
    /// Whether [`Sim::mark_bp`] of `instr` is a price seen now (the others' two-sided quotes, the
    /// composite, the closing mark), not the last mid an emptied book kept.
    pub fn is_quoted(&self, instr: Instrument) -> bool {
        if let Some(book) = self.fr_book(instr) {
            return book.mid_excluding_bp8(Party::Player).is_some();
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        self.closing_mark_bp(i).is_some()
            || self.composite_mark_bp(i).is_some()
            || self.books[i].mid_excluding_bp8(Party::Player).is_some()
    }
    pub fn player_pnl(&self) -> f64 {
        self.book.pnl(|i| self.mark_bp(i))
    }
    /// PnL if the player had to close everything now (see [`infl_risk::exit_pnl`]), on the
    /// touches that [`Sim::mark_bp`] is the mid of.
    pub fn player_exit_pnl(&self) -> f64 {
        infl_risk::exit_pnl(
            &self.book,
            |i| self.mark_now_bp(i),
            |i, side| self.touch_bp(i, side),
            |from, onto, q| {
                // Nothing on the FR lines moves the fair (frcpi.rs).
                if !(from.is_hicp() && onto.is_hicp()) {
                    return 0.0;
                }
                self.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, 0)
            },
        )
    }
    /// The others' best price on `side` in bp, when their book is two-sided, else the last
    /// one at the end of a step, else half a typical width beside the mark.
    fn touch_bp(&self, instr: Instrument, side: Side) -> f64 {
        if let Instrument::FrZc(t) = instr {
            return self.fr_touch_of(t, side, Party::Player);
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        match self.books[i]
            .touch_excluding(Party::Player)
            .or(self.last_touch[i])
        {
            Some((bid, _)) if side == Side::Buy => bid.as_bp(),
            Some((_, offer)) => offer.as_bp(),
            None => {
                let half = idb_width_bp(instr.tenor().n_years()) / 2.0;
                self.mark_now_bp(instr) - side.sign() as f64 * half
            }
        }
    }

    /// A trade of `who`: to the player's book, or to its bank's book kept on the side.
    pub(crate) fn record_trade(&mut self, who: Party, trade: TradeRecord) {
        if who == Party::Player {
            self.book.add_trade(trade);
        } else if let Some(book) = self.bank_books.get_mut(&who) {
            book.add_trade(trade);
        }
    }

    /// Drains the events produced since the last call.
    pub fn take_events(&mut self) -> Vec<EventRecord> {
        std::mem::take(&mut self.out)
    }

    // ---------- internals ----------

    fn emit(&mut self, event: Event) {
        self.agents.on_event(self.t, &event);
        self.talk.on_event(self.t, &event);
        self.quotes_see(&event);
        let rec = EventRecord {
            seq: self.seq,
            t: self.t,
            event,
        };
        self.seq += 1;
        self.out.push(rec);
    }

    /// The latent fair, bp; when quotes make the market there is none, and it is the public
    /// composite (the opening levels before the session starts).
    pub(crate) fn fair_bp(&self, pillar: usize) -> f64 {
        match self.composite_bp() {
            Some(composite) => composite[pillar],
            None => self.market.fair_bp(pillar),
        }
    }

    fn view_parts(&self) -> (Vec<f64>, Vec<(Top, Top)>) {
        let fair = (0..self.books.len()).map(|i| self.fair_bp(i)).collect();
        let best = self
            .books
            .iter()
            .map(|b| (b.best(Side::Buy), b.best(Side::Sell)))
            .collect();
        (fair, best)
    }

    fn drain_inputs(&mut self) {
        while self.source.peek_time().is_some_and(|ti| ti <= self.t) {
            let (_, input) = self.source.pop().expect("peeked");
            self.market.apply(&input);
            let event = match input {
                MarketInput::Driver { driver, value } => Event::DriverTick { driver, value },
                MarketInput::Print(p) => Event::MacroRelease(p),
                MarketInput::Headline(h) => Event::Headline(h),
            };
            let print = match &event {
                Event::MacroRelease(p) => Some(p.clone()),
                _ => None,
            };
            if let Some(p) = &print {
                self.bonds_after_a_print(p);
                self.rates_after_a_print();
            }
            self.emit(event);
            if let Some(p) = &print {
                self.unseen_since_print.fill(true);
                self.spreads_after_a_print();
                self.flies_after_a_print();
                self.fr_after_a_print(p);
                self.brokers.end_where(Moot::Print, |_| true);
                self.cancel_rfqs();
            }
        }
    }

    /// A print came out: the clients cancel the RFQs still open, whose limits were set
    /// without it.
    fn cancel_rfqs(&mut self) {
        self.withdraw_rfq_quotes(|_| true);
        for rfq_id in self.rfqs.cancel_all() {
            self.emit(Event::RfqNoTrade { rfq_id });
        }
    }

    fn withdraw_rfq_quotes(&mut self, who: impl Fn(Party) -> bool) {
        for (rfq_id, by) in self.rfqs.withdraw(who) {
            self.emit(Event::RfqWithdrawn { rfq_id, by });
        }
    }

    fn update_last_mids(&mut self) {
        for (i, book) in self.books.iter().enumerate() {
            if let Some(mid) = book.mid_excluding_bp8(Party::Player) {
                self.last_mid_bp8[i] = mid;
                self.last_touch[i] = book.touch_excluding(Party::Player);
                self.unseen_since_print[i] = false;
            }
        }
        self.update_spread_mids();
        self.update_fly_mids();
        self.update_fr_mids();
        self.update_bond_mids();
        self.update_rate_mids();
        self.update_quotes();
    }

    /// Mid and fair of `instr` now. Read it before matching an order (one reading for all
    /// its fills) or before an RFQ's flow reaches the market.
    fn pre_trade(&self, instr: Instrument, pillar: usize) -> PreTrade {
        PreTrade {
            mid_bp: self.mark_bp(instr),
            // Without a fair, the mark: the public composite holds the player's own prices.
            fair_bp: match self.quotes {
                Some(_) => self.mark_bp(instr),
                None => self.market.fair_bp(pillar),
            },
            // Never: the mark does not read the fair.
            mid_is_fair: false,
            order_seq: self.seq,
        }
    }

    /// Records the fills of one order.
    fn record_fills(&mut self, instr: Instrument, pillar: usize, pre: PreTrade, fills: &[Fill]) {
        let mut flow_mm = 0;
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            self.emit(Event::IdbTrade {
                trade_id,
                instr,
                aggressor: f.aggressor,
                aggressor_side: f.aggressor_side,
                passive: f.passive,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
            });
            let leg = Leg {
                instr,
                pillar,
                side: f.aggressor_side,
                px: f.px,
                size_mm: f.size_mm,
                venue: TradeVenue::Idb(trade_id),
                roles: [TradeRole::IdbAggressive, TradeRole::IdbPassive],
                pre,
            };
            flow_mm += self.book_fill(f.aggressor, f.passive, leg);
            if self.books[pillar].get(f.passive_order).is_none()
                && let Some((owner, _)) = self.order_owner.remove(&f.passive_order)
            {
                self.agents.on_order_closed(owner, f.passive_order);
                self.brokers.order_gone(f.passive_order, true);
            }
        }
        self.add_flow(pillar, flow_mm);
        self.linked_orders(fills, |_, side, mm| [(instr, side, mm)]);
    }

    /// Linked orders, as at an interdealer broker: once the fills of one order are recorded,
    /// those whose orders they filled cut their others that would add to the same risk. `legs`:
    /// what the owner of a filled order on that side traded.
    fn linked_orders<const N: usize>(
        &mut self,
        fills: &[Fill],
        legs: impl Fn(&Self, Side, i64) -> [(Instrument, Side, i64); N],
    ) {
        for f in fills {
            let legs = legs(self, f.aggressor_side.opposite(), f.size_mm);
            let (books, owners) = (&self.books, &self.order_owner);
            let (spreads, spread_owners) = (&self.spreads, &self.spread_owner);
            let (flies, fly_owners) = (&self.flies, &self.fly_owner);
            let size_mm = |order_id: u64| {
                let outright = owners.get(&order_id).map(|(_, i)| &books[*i]);
                let spread = spread_owners
                    .get(&order_id)
                    .map(|(_, k)| spreads[*k].book());
                let fly = fly_owners.get(&order_id).map(|(_, k)| flies[*k].book());
                let order = outright.or(spread).or(fly).and_then(|b| b.get(order_id));
                order.map_or(0, |o| o.size_mm)
            };
            let (who, filled) = (f.passive, f.passive_order);
            let actions = self.agents.on_passive_fill(who, filled, &legs, size_mm);
            self.apply_agent_actions(actions);
        }
    }

    /// Books one outright fill of any venue that has an aggressor: both parties' positions, the
    /// player's trade and ledger. Returns what it brings into the market, signed EUR mm.
    fn book_fill(&mut self, aggressor: Party, passive: Party, leg: Leg) -> i64 {
        let signed_mm = leg.side.sign() * leg.size_mm;
        let flows = &mut self.flows[leg.pillar];
        let new_mm = match (aggressor, passive) {
            (Party::Player, _) => flows.own_trade(signed_mm),
            (Party::Client(_), Party::Player) => flows.client_trade(signed_mm),
            (Party::Client(_), _) => signed_mm,
            (Party::Dealer(_), Party::Player) => {
                flows.silent_trade(-signed_mm);
                0
            }
            (Party::Dealer(_), _) => 0,
        };
        let opposite = leg.side.opposite();
        for (who, other, side, role) in [
            (aggressor, passive, leg.side, leg.roles[0]),
            (passive, aggressor, opposite, leg.roles[1]),
        ] {
            self.agents.on_fill(who, leg.pillar, side, leg.size_mm);
            self.record_trade(
                who,
                TradeRecord {
                    t: self.t,
                    instr: leg.instr,
                    side,
                    px: leg.px,
                    size_mm: leg.size_mm,
                    counterparty: other,
                    venue: leg.venue,
                    role,
                    mid_bp: leg.pre.mid_bp,
                    fair_bp: leg.pre.fair_bp,
                    mid_is_fair: leg.pre.mid_is_fair,
                    order_seq: leg.pre.order_seq,
                    impact_dv01: if role.is_aggressive() {
                        new_mm as f64 * self.pv01[leg.pillar]
                    } else {
                        0.0
                    },
                },
            );
        }
        new_mm
    }

    /// One parent order's new risk reaches the fair.
    fn add_flow(&mut self, pillar: usize, flow_mm: i64) {
        if flow_mm != 0 && self.quotes.is_none() {
            let dv01 = flow_mm as f64 * self.pv01[pillar];
            self.market.add_flow(pillar, dv01);
        }
    }

    fn post(
        &mut self,
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<u64, VenueError> {
        let pillar = self.pillar_of(instr).ok_or(VenueError::NoLiquidity)?;
        let id = self.next_order_id + 1;
        let order = Order {
            id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let pre = self.pre_trade(instr, pillar);
        let (fills, rest) = self.books[pillar].add(order)?;
        self.next_order_id = id;
        self.emit(Event::IdbOrder {
            order_id: id,
            by,
            instr,
            side,
            px,
            size_mm,
        });
        self.record_fills(instr, pillar, pre, &fills);
        if rest.is_some() {
            self.order_owner.insert(id, (by, pillar));
            self.agents.on_order_ack(by, instr, side, id, px);
        }
        Ok(id)
    }

    /// Cancels an order, outright or spread.
    fn cancel(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        if self.spread_owner.contains_key(&order_id) {
            return self.cancel_spread(by, order_id);
        }
        if self.fly_owner.contains_key(&order_id) {
            return self.cancel_fly(by, order_id);
        }
        if self.fr_owns(order_id) {
            return self.fr_cancel(by, order_id);
        }
        if self.is_bond_order(order_id) {
            return self.cancel_bond(by, order_id);
        }
        if self.is_rate_order(order_id) {
            return self.cancel_rate(by, order_id);
        }
        let (owner, pillar) = *self
            .order_owner
            .get(&order_id)
            .ok_or(VenueError::UnknownOrder(order_id))?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        self.free_firm(by, pillar, order_id)?;
        self.remove_order(by, pillar, order_id);
        Ok(())
    }

    /// Takes an order off its book.
    fn remove_order(&mut self, by: Party, pillar: usize, order_id: u64) {
        self.books[pillar].cancel(order_id);
        self.order_owner.remove(&order_id);
        self.agents.on_order_closed(by, order_id);
        self.brokers.order_gone(order_id, false);
        self.emit(Event::IdbCancel { order_id });
    }

    fn aggress(
        &mut self,
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    ) -> Result<(), VenueError> {
        let pillar = self.pillar_of(instr).ok_or(VenueError::NoLiquidity)?;
        let pre = self.pre_trade(instr, pillar);
        let fills = self.books[pillar].aggress(by, side, size_mm, limit)?;
        self.record_fills(instr, pillar, pre, &fills);
        Ok(())
    }

    fn apply_agent_actions(&mut self, actions: Vec<Action>) {
        // Firm orders their owner wants to replace: a price that does not improve one is dropped.
        let mut kept: Vec<(Party, Instrument, Side, u64)> = Vec::new();
        for a in actions {
            match a {
                Action::Intent {
                    agent,
                    archetype,
                    informed,
                    text,
                } => {
                    self.emit(Event::AgentIntent {
                        agent,
                        archetype,
                        informed,
                        text,
                    });
                }
                Action::Post {
                    by,
                    instr,
                    side,
                    px,
                    size_mm,
                } => {
                    let firm = kept.iter().find(|k| (k.0, k.1, k.2) == (by, instr, side));
                    match firm {
                        Some(k) => self.improve_firm(k.3, by, instr, side, px, size_mm),
                        None => {
                            let _ = self.post(by, instr, side, px, size_mm);
                        }
                    }
                }
                Action::Cancel { by, order_id } => {
                    if let Err(VenueError::Firm(..)) = self.cancel(by, order_id)
                        && let Some((instr, side)) = self.order_line(order_id)
                    {
                        kept.push((by, instr, side, order_id));
                    }
                }
                Action::Aggress {
                    by,
                    instr,
                    side,
                    size_mm,
                    limit,
                } => {
                    let _ = self.aggress(by, instr, side, size_mm, limit);
                }
                Action::PostSpread {
                    by,
                    spread,
                    side,
                    px,
                    size_mm,
                } => {
                    let _ = self.post_spread(by, spread, side, px, size_mm);
                }
                Action::AggressSpread {
                    by,
                    spread,
                    side,
                    size_mm,
                    limit,
                } => {
                    let _ = self.aggress_spread(by, spread, side, size_mm, limit);
                }
                Action::PostFly {
                    by,
                    fly,
                    side,
                    px,
                    size_mm,
                } => {
                    let _ = self.post_fly(by, fly, side, px, size_mm);
                }
                Action::AggressFly {
                    by,
                    fly,
                    side,
                    size_mm,
                    limit,
                } => {
                    let _ = self.aggress_fly(by, fly, side, size_mm, limit);
                }
                Action::Interest {
                    by,
                    instr,
                    side,
                    size_mm,
                } => {
                    let _ = self.post_interest(by, instr, side, size_mm);
                }
                Action::PullInterest { by, instr } => {
                    let _ = self.pull_interest(by, instr);
                }
                Action::JoinPlatform { by, platform_id } => {
                    let _ = self.join_platform(by, platform_id);
                }
                Action::PlatformInterest {
                    by,
                    platform_id,
                    line,
                    side,
                    size_mm,
                } => {
                    let _ = self.post_on_platform(by, platform_id, line, side, size_mm);
                }
                Action::PullPlatform {
                    by,
                    platform_id,
                    line,
                } => {
                    let _ = self.pull_from_platform(by, platform_id, line);
                }
                Action::Enquire {
                    by,
                    axe_id,
                    size_mm,
                    px,
                } => self.enquire(by, axe_id, size_mm, px),
                Action::Show {
                    by,
                    broker,
                    instr,
                    side,
                    px,
                    size_mm,
                } => {
                    let _ = self.show_price(broker, by, instr, side, px, size_mm);
                }
                Action::AnswerCheck { by, check_id, deal } => {
                    let answer = if deal { Answer::Deal } else { Answer::Repeat };
                    let _ = self.answer_check(by, check_id, answer);
                }
                Action::ReplyShow { by, show_id, spin } => {
                    let reply = if spin { Reply::Spin } else { Reply::Private };
                    let _ = self.reply_show(by, show_id, reply);
                }
                Action::WithdrawShow { by, show_id } => {
                    let _ = self.brokers.withdraw(show_id, by);
                }
                Action::AskColour { by, broker, instr } => {
                    let _ = self.ask_colour(by, broker, instr);
                }
                Action::Workup {
                    by,
                    workup_id,
                    want,
                } => {
                    let _ = self.workup_say(by, workup_id, want);
                }
                Action::QuoteRfq { rfq_id, by, px } => {
                    if self.rfqs.quote(rfq_id, by, px, self.t).is_ok() {
                        self.emit(Event::RfqQuote { rfq_id, by, px });
                    }
                }
                Action::PassRfq { rfq_id, by } => {
                    if self.rfqs.pass(rfq_id, by, self.t).is_ok() {
                        self.emit(Event::RfqPass { rfq_id, by });
                    }
                }
                Action::OpenRfq {
                    client,
                    instr,
                    side,
                    size_mm,
                    deadline,
                    panel,
                    limit,
                } => {
                    let id = self.rfqs.open(
                        client,
                        instr,
                        side,
                        size_mm,
                        self.t,
                        deadline,
                        panel.clone(),
                        limit,
                    );
                    self.emit(Event::RfqIn {
                        rfq_id: id,
                        client,
                        instr,
                        client_side: side,
                        size_mm,
                        deadline,
                        panel: panel.clone(),
                    });
                    if panel.contains(&Party::Player) {
                        self.new_player_rfqs.push(id);
                    }
                    let (fair, best) = self.view_parts();
                    let (seen, spreads) = (self.seen_lines(), self.spreads());
                    let view = MarketView {
                        t: self.t,
                        pillars: self.market.pillars(),
                        fair_bp: &fair,
                        open_bp: &self.open_bp,
                        best: &best,
                        pv01: &self.pv01,
                        brent: self.market.brent(),
                        auction: self.auction_seen(&seen),
                        spreads: &spreads,
                    };
                    let quoted = |who| self.quoted_mm(who, instr, side.opposite(), Some(id));
                    let panel: Vec<(Party, i64)> =
                        panel.into_iter().map(|who| (who, quoted(who))).collect();
                    let answers = self.agents.on_rfq(&view, id, instr, side, size_mm, &panel);
                    self.apply_agent_actions(answers);
                }
            }
        }
    }

    fn settle_rfqs(&mut self) {
        for outcome in self.rfqs.settle_due(self.t) {
            match outcome {
                RfqOutcome::NoTrade { rfq } => self.emit(Event::RfqNoTrade { rfq_id: rfq.id }),
                RfqOutcome::Done {
                    rfq,
                    winner,
                    px,
                    cover,
                } => {
                    self.emit(Event::RfqDone {
                        rfq_id: rfq.id,
                        winner,
                        px,
                        cover,
                    });
                    let pillar = self.pillar_of(rfq.instr).expect("rfq on a pillar");
                    let pre = self.pre_trade(rfq.instr, pillar);
                    let client_mm = rfq.client_side.sign() * rfq.size_mm;
                    let flow_mm = if winner == Party::Player {
                        self.flows[pillar].client_trade(client_mm)
                    } else {
                        client_mm
                    };
                    self.add_flow(pillar, flow_mm);
                    let dealer_side = rfq.client_side.opposite();
                    self.agents
                        .on_fill(winner, pillar, dealer_side, rfq.size_mm);
                    self.record_trade(
                        winner,
                        TradeRecord {
                            t: self.t,
                            instr: rfq.instr,
                            side: dealer_side,
                            px,
                            size_mm: rfq.size_mm,
                            counterparty: rfq.client,
                            venue: TradeVenue::Rfq(rfq.id),
                            role: TradeRole::Rfq,
                            mid_bp: pre.mid_bp,
                            fair_bp: pre.fair_bp,
                            mid_is_fair: pre.mid_is_fair,
                            order_seq: pre.order_seq,
                            impact_dv01: 0.0,
                        },
                    );
                }
            }
        }
    }

    fn check_risk(&mut self) {
        let buckets = self.book.dv01_buckets();
        let total = buckets.iter().sum();
        let pnl = self.player_pnl();
        let was_stopped = self.limits.stopped_out();
        let changes = self.limits.evaluate(&buckets, total, pnl);
        for (limit, usage, state) in &changes {
            self.emit(Event::LimitStatus {
                limit: limit.clone(),
                usage: *usage,
                state: *state,
            });
        }
        for text in self.hod.evaluate(self.t, &buckets, &changes) {
            self.emit(Event::HodMessage { text });
        }
        if self.limits.stopped_out() && !was_stopped {
            self.cancel_all_of_player();
        }
    }

    /// Outright orders, then spread orders, then fly orders, then FR orders, then bond orders,
    /// then orders on rate lines.
    fn player_order_ids(&self) -> Vec<u64> {
        let outrights = self.player_orders().into_iter().map(|(_, o)| o.id);
        let spreads = self.player_spread_orders().into_iter().map(|(_, o)| o.id);
        let flies = self.player_fly_orders().into_iter().map(|(_, o)| o.id);
        let fr = self.player_fr_orders().into_iter().map(|(_, o)| o.id);
        let bonds = self.player_bond_order_ids();
        let rates = self.player_rate_order_ids();
        outrights
            .chain(spreads)
            .chain(flies)
            .chain(fr)
            .chain(bonds)
            .chain(rates)
            .collect()
    }

    /// Cancels the player's orders, RFQ quotes and auction interests.
    fn cancel_all_of_player(&mut self) {
        for id in self.player_order_ids() {
            let _ = self.cancel(Party::Player, id);
        }
        self.withdraw_rfq_quotes(|p| p == Party::Player);
        if self.auction.is_some() {
            let _ = self.pull_player_interests(None);
        }
        self.pull_player_from_platforms();
        self.take_down_axes(Party::Player);
        self.brokers
            .end_where(Moot::StoppedOut, |s| s.by == Party::Player);
        self.wants_off(Party::Player);
        self.pump_brokers();
    }

    fn snapshot(&mut self) {
        let pillars = (0..self.books.len())
            .map(|i| (self.market.pillars()[i], self.fair_bp(i) / 100.0))
            .collect();
        self.emit(Event::FairCurveSnapshot { pillars });
    }

    fn start(&mut self) {
        self.started = true;
        self.start_talking();
        self.open_quotes();
        self.emit(Event::SessionStart {
            scenario_id: self.cfg.scenario_id.clone(),
            seed: self.cfg.seed,
        });
        self.drain_inputs();
        self.agent_step();
        self.update_last_mids();
        self.snapshot();
    }

    fn agent_step(&mut self) {
        self.look();
        self.bank_step();
        let (fair, best) = self.view_parts();
        let (seen, spreads) = (self.seen_lines(), self.spreads());
        let view = MarketView {
            t: self.t,
            pillars: self.market.pillars(),
            fair_bp: &fair,
            open_bp: &self.open_bp,
            best: &best,
            pv01: &self.pv01,
            brent: self.market.brent(),
            auction: self.auction_seen(&seen),
            spreads: &spreads,
        };
        let actions = self.agents.on_step(&view, self.cfg.step_ms);
        self.apply_agent_actions(actions);
        self.pump_brokers();
        self.voice_step();
        self.spread_step();
        self.fly_step();
        self.fr_step();
        self.bond_step();
        self.rate_step();
        self.platform_step();
    }

    /// Everyone looks at the composite.
    fn look(&mut self) {
        if let Some(quotes) = &self.quotes {
            self.agents.look(self.t, quotes.public_bp());
        }
    }

    fn step(&mut self) {
        self.t = self.t.plus(self.cfg.step_ms).min(self.cfg.end);
        // Without a latent fair, nothing diffuses but the agents' opinions.
        if self.quotes.is_none() {
            self.market.step(self.t);
        }
        self.fr_clock();
        self.drain_inputs();
        self.auction_step();
        self.platform_clock();
        self.axe_clock();
        self.broker_clock();
        self.agent_step();
        self.pump_brokers();
        self.settle_rfqs();
        self.update_last_mids();
        self.check_risk();
        if (self.t.0 - self.cfg.start.0) % self.cfg.snapshot_every_ms == 0 || self.t == self.cfg.end
        {
            self.snapshot();
        }
    }

    /// Advances until `until`, the end of the session, or (if `stop_on_rfq`) the arrival
    /// of a new RFQ for the player — whichever comes first. Never steps past `until`:
    /// a step runs only once its end time is reached (the session end always is).
    pub fn run_until(&mut self, until: SimTime, stop_on_rfq: bool) -> Stop {
        if !self.started {
            self.start();
        }
        if self.ended {
            return Stop::End;
        }
        while self.t < self.cfg.end && self.t.plus(self.cfg.step_ms).min(self.cfg.end) <= until {
            self.step();
            // On the closing step the session ends first, as in a replay.
            if stop_on_rfq
                && self.t < self.cfg.end
                && let Some(id) = self.new_player_rfqs.first().copied()
            {
                self.new_player_rfqs.clear();
                return Stop::PlayerRfq(id);
            }
            self.new_player_rfqs.clear();
        }
        if self.t >= self.cfg.end {
            self.ended = true;
            self.brokers.end_where(Moot::SessionEnd, |_| true);
            self.pump_brokers();
            self.emit(Event::SessionEnd);
            return Stop::End;
        }
        Stop::Time
    }

    /// Takes at most one step toward `until` (none if that step would pass it) and says
    /// whether the sim advanced. Lets a front end observe the market after every step,
    /// so what it derives depends on sim time only, never on how the caller paces it.
    pub fn step_toward(&mut self, until: SimTime) -> bool {
        let before = self.t;
        self.run_until(until.min(self.t.plus(self.cfg.step_ms)), false);
        self.t != before
    }

    /// Applies a player command at the current time. The command is always journaled;
    /// a rejection is journaled right after it, then the limits are checked.
    pub fn command(&mut self, cmd: Command) -> Result<(), String> {
        if !self.started {
            self.start();
        }
        self.emit(Event::PlayerCommand { cmd: cmd.clone() });
        let res = if self.ended {
            Err("session is over".to_string())
        } else {
            let res = self.apply_command(&cmd);
            self.pump_brokers();
            res
        };
        if let Err(reason) = &res {
            self.emit(Event::CommandRejected {
                cmd,
                reason: reason.clone(),
            });
        }
        // At once: nothing the player does at this time may follow a stop-out.
        if !self.ended {
            self.check_risk();
        }
        res
    }

    /// What the open RFQ quotes of `who` (but the one on `except`) could trade on `side`, EUR
    /// mm.
    fn quoted_mm(&self, who: Party, instr: Instrument, side: Side, except: Option<u64>) -> i64 {
        self.rfqs
            .open_for(who)
            .iter()
            .filter(|r| r.instr == instr && r.client_side.opposite() == side)
            .filter(|r| r.quotes.contains_key(&who) && Some(r.id) != except)
            .map(|r| r.size_mm)
            .sum()
    }

    /// What the player's live orders, spread legs, prices at brokers, RFQ quotes and auction interest could still
    /// trade on `side`, EUR mm, without what a new quote on `rfq` or a new interest (`interest`) would
    /// replace.
    fn pending_mm(&self, instr: Instrument, side: Side, rfq: Option<u64>, interest: bool) -> i64 {
        let me = Party::Player;
        let orders: i64 = self
            .player_orders()
            .iter()
            .filter(|(i, o)| *i == instr && o.side == side)
            .map(|(_, o)| o.size_mm)
            .sum();
        let quotes = self.quoted_mm(me, instr, side, rfq);
        let interest = match &self.auction {
            Some(a) if !interest => a.interest_of(me, instr),
            _ => None,
        };
        let legs = self.pending_legs_mm(instr, side) + self.pending_fly_legs_mm(instr, side);
        let shows = self.pending_shows_mm(instr, side);
        orders
            + self.pending_platforms_mm(instr, side)
            + legs
            + shows
            + quotes
            + interest.map_or(0, |(s, mm)| if s == side { mm } else { 0 })
    }

    /// Refuses, once stopped out, anything that with the `pending` orders could trade past
    /// flat.
    fn reduce_only(
        &self,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        pending_mm: i64,
    ) -> Result<(), String> {
        if self.limits.stopped_out()
            && size_mm.saturating_add(pending_mm) > self.book.reducible_mm(instr, side)
        {
            Err("stopped out: reduce-only".into())
        } else {
            Ok(())
        }
    }

    /// Refuses a limit through the last mid by more than the fat-finger bound. After a print,
    /// until there is a new one, the mid of before binds closely only what would trade at once:
    /// the rest is held to the wide bound, or the dealers back would trade at a typo's price.
    fn check_limit(&self, by: Party, instr: Instrument, side: Side, px: Bp8) -> Result<(), String> {
        let Some(i) = self.pillar_of(instr) else {
            return Ok(()); // refused by the venue
        };
        let best = self.books[i].best_against(side.opposite(), by);
        let mid = self.last_mid_bp8[i];
        match through_the_mid(side, px, mid, best, self.unseen_since_print[i]) {
            Some(off) => Err(self.fat_finger(format!("{side} {instr} at {px} bp"), off, i)),
            None => Ok(()),
        }
    }

    /// The RFQ the player may answer now. One sent to others only is an unknown one: the other
    /// checks depend on its instrument and its side, so they come after this one.
    fn player_rfq(&self, rfq_id: u64) -> Result<&Rfq, String> {
        let found = self.rfqs.answerable(rfq_id, Party::Player, self.t);
        found.map_err(|e| match e {
            VenueError::NotInPanel(id) => VenueError::UnknownRfq(id).to_string(),
            e => e.to_string(),
        })
    }

    /// Refuses a quote to a client through the last mid by more than the wide bound, which only
    /// a typo reaches (a percent on the bp grid), on the side that gives away.
    fn check_quote(&self, instr: Instrument, side: Side, px: Bp8) -> Result<(), String> {
        let Some(i) = self.pillar_of(instr) else {
            return Ok(()); // no RFQ is open on it
        };
        let off = side.sign() as f64 * (px.0 as f64 - self.last_mid_bp8[i]);
        if off > PRINT_FAT_FINGER_EIGHTHS {
            let off = (off, PRINT_FAT_FINGER_EIGHTHS);
            return Err(self.fat_finger(format!("{side} {instr} at {px} bp"), off, i));
        }
        Ok(())
    }

    fn fat_finger(&self, what: String, off: (f64, f64), pillar: usize) -> String {
        let mid = format!("{:.4} bp", self.last_mid_bp8[pillar] / 8.0);
        fat_finger(&what, off, &mid)
    }

    /// The player lifts or hits the best price, unless it is too far from the last mid.
    fn player_aggress(
        &mut self,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let e = |x: VenueError| x.to_string();
        let i = self
            .pillar_of(instr)
            .ok_or_else(|| e(VenueError::NoLiquidity))?;
        let best = self.books[i]
            .best_against(side.opposite(), Party::Player)
            .ok_or_else(|| e(VenueError::NoLiquidity))?;
        let off = best.0 as f64 - self.last_mid_bp8[i];
        if off.abs() > FAT_FINGER_EIGHTHS {
            let off = (off, FAT_FINGER_EIGHTHS);
            return Err(self.fat_finger(format!("{side} {instr} at {best} bp"), off, i));
        }
        self.aggress(Party::Player, instr, side, size_mm, best)
            .map_err(e)
    }

    fn apply_command(&mut self, cmd: &Command) -> Result<(), String> {
        cmd.check()?;
        if let Some(res) = self.fr_command(cmd) {
            return res;
        }
        let me = Party::Player;
        let e = |x: VenueError| x.to_string();
        match *cmd {
            Command::QuoteRfq { rfq_id, px } => {
                let rfq = self.player_rfq(rfq_id)?;
                let (instr, side, size_mm) = (rfq.instr, rfq.client_side.opposite(), rfq.size_mm);
                let pending = self.pending_mm(instr, side, Some(rfq_id), false);
                self.reduce_only(instr, side, size_mm, pending)?;
                self.check_quote(instr, side, px)?;
                self.rfqs.quote(rfq_id, me, px, self.t).map_err(e)?;
                self.emit(Event::RfqQuote { rfq_id, by: me, px });
            }
            Command::PassRfq { rfq_id } => {
                self.player_rfq(rfq_id)?;
                self.rfqs.pass(rfq_id, me, self.t).map_err(e)?;
                self.emit(Event::RfqPass { rfq_id, by: me });
            }
            Command::Post {
                instr,
                side,
                px,
                size_mm,
            } => {
                let pending = self.pending_mm(instr, side, None, false);
                self.reduce_only(instr, side, size_mm, pending)?;
                self.check_limit(Party::Player, instr, side, px)?;
                self.post(me, instr, side, px, size_mm).map_err(e)?;
            }
            Command::TwoWay {
                instr,
                bid,
                offer,
                size_mm,
            } => {
                if self.limits.stopped_out() {
                    return Err("stopped out: reduce-only".into());
                }
                self.check_limit(Party::Player, instr, Side::Buy, bid)?;
                self.check_limit(Party::Player, instr, Side::Sell, offer)?;
                // Both sides or none: the second one must not be refused once the first is live.
                if let Some(i) = self.pillar_of(instr)
                    && self.books[i].crosses_own(me, Side::Sell, offer)
                {
                    return Err(e(VenueError::SelfCross));
                }
                self.post(me, instr, Side::Buy, bid, size_mm).map_err(e)?;
                self.post(me, instr, Side::Sell, offer, size_mm)
                    .map_err(e)?;
            }
            Command::Aggress {
                instr,
                side,
                size_mm,
            } => {
                let pending = self.pending_mm(instr, side, None, false);
                self.reduce_only(instr, side, size_mm, pending)?;
                self.player_aggress(instr, side, size_mm)?;
            }
            Command::Cancel { order_id } => self.cancel(me, order_id).map_err(e)?,
            Command::CancelAll => {
                // What is firm stays, and is not a refusal: it is still there to be seen. Refused
                // only if nothing else was there to take: a refusal changes nothing.
                let mut firm = Vec::new();
                let mut took = false;
                for id in self.player_order_ids() {
                    match self.cancel(me, id) {
                        Err(why @ VenueError::Firm(..)) => firm.push(why.to_string()),
                        other => {
                            other.map_err(e)?;
                            took = true;
                        }
                    }
                }
                took |= self.brokers.shows().any(|s| s.by == me);
                self.brokers.end_where(Moot::Withdrawn, |s| s.by == me);
                took |= self.wants_off(me);
                if !took && !firm.is_empty() {
                    return Err(firm.join("; "));
                }
            }
            Command::Interest {
                instr,
                side,
                size_mm,
            } if self.platforms.on => self.player_interest(None, instr.into(), side, size_mm)?,
            Command::PullInterest { instr } if self.platforms.on => {
                self.player_pull(None, instr.map(Into::into))?
            }
            Command::JoinPlatform { platform_id } => self.join_platform(me, platform_id)?,
            Command::DeclinePlatform { platform_id } => self.decline_platform(me, platform_id)?,
            Command::LeavePlatform { platform_id } => self.leave_platform(me, platform_id)?,
            Command::PlatformInterest {
                platform_id,
                line,
                side,
                size_mm,
            } => self.player_interest(Some(platform_id), line, side, size_mm)?,
            Command::PullPlatform { platform_id, line } => {
                self.player_pull(Some(platform_id), line)?
            }
            Command::BondInterest {
                platform_id,
                ref code,
                book,
                side,
                size_mm,
            } => {
                let line = self.player_bond_line(code, book)?;
                self.player_interest(platform_id, line, side, size_mm)?
            }
            Command::PullBondInterest {
                platform_id,
                ref code,
                book,
            } => {
                let line = self.player_bond_line(code, book)?;
                self.player_pull(platform_id, Some(line))?
            }
            Command::Axe {
                instr,
                side,
                size_mm,
                px,
            } => self.player_axe(instr, side, size_mm, px)?,
            Command::AxeOff { axe_id } => self.player_axe_off(axe_id)?,
            Command::AxeDeal { enquiry_id } => self.player_axe_deal(enquiry_id)?,
            Command::AxePass { enquiry_id } => self.player_axe_pass(enquiry_id)?,
            Command::AxeQuote { enquiry_id, px } => self.player_axe_quote(enquiry_id, px)?,
            Command::Interest {
                instr,
                side,
                size_mm,
            } => {
                let pending = self.pending_mm(instr, side, None, true);
                self.reduce_only(instr, side, size_mm, pending)?;
                self.post_interest(me, instr, side, size_mm).map_err(e)?;
            }
            Command::PullInterest { instr } => self.pull_player_interests(instr).map_err(e)?,
            Command::PostSpread {
                spread,
                side,
                px,
                size_mm,
            } => self.player_spread(spread, &[(side, px)], size_mm)?,
            Command::TwoWaySpread {
                spread,
                bid,
                offer,
                size_mm,
            } => {
                let quotes = [(Side::Buy, bid), (Side::Sell, offer)];
                self.player_spread(spread, &quotes, size_mm)?;
            }
            Command::AggressSpread {
                spread,
                side,
                size_mm,
            } => self.player_spread_aggress(spread, side, size_mm)?,
            Command::PostFly {
                fly,
                side,
                px,
                size_mm,
            } => self.player_fly(fly, &[(side, px)], size_mm)?,
            Command::TwoWayFly {
                fly,
                bid,
                offer,
                size_mm,
            } => {
                let quotes = [(Side::Buy, bid), (Side::Sell, offer)];
                self.player_fly(fly, &quotes, size_mm)?;
            }
            Command::AggressFly { fly, side, size_mm } => {
                self.player_fly_aggress(fly, side, size_mm)?
            }
            Command::Show {
                broker,
                instr,
                side,
                px,
                size_mm,
            } => self.player_show(broker, instr, side, px, size_mm)?,
            Command::Deal { check_id } => self.player_deal(check_id)?,
            Command::DealOnly { side } => self.player_deal_only(side)?,
            Command::Repeat { check_id } => self.player_repeat(check_id)?,
            Command::Private { show_id } => self.player_reply(show_id, Reply::Private)?,
            Command::Spin { show_id } => self.player_reply(show_id, Reply::Spin)?,
            Command::Withdraw { show_id } => self.player_withdraw(show_id)?,
            Command::AskColour { broker, instr } => self.player_asks(broker, instr)?,
            Command::More {
                workup_id,
                size_mm,
                side,
            } => self.player_more(workup_id, size_mm, side)?,
            Command::NoMore { workup_id } => self.player_no_more(workup_id)?,
            Command::Join { workup_id } => self.player_joins(workup_id)?,
            Command::BondPost {
                ref code,
                book,
                side,
                px,
                size_mm,
            } => self.player_bond_post(code, book, side, px, size_mm)?,
            Command::BondAggress {
                ref code,
                book,
                side,
                size_mm,
            } => self.player_bond_aggress(code, book, side, size_mm)?,
            Command::RatePost {
                line,
                side,
                px,
                size_mm,
            } => self.player_rate_post(line, side, px, size_mm)?,
            Command::RateAggress {
                line,
                side,
                size_mm,
            } => self.player_rate_aggress(line, side, size_mm)?,
        }
        Ok(())
    }
}

/// How far (eighths) a limit of the player is through the last mid, and the bound, if it is
/// refused for that. `best`: the price it could trade against. `unseen`: a print came out since
/// that mid, which binds closely only what would trade at once.
fn through_the_mid(
    side: Side,
    px: Bp8,
    last_mid_bp8: f64,
    best: Option<Bp8>,
    unseen: bool,
) -> Option<(f64, f64)> {
    let trades = best.is_some_and(|b| b == px || side.prefers(b, px));
    let off = side.sign() as f64 * (px.0 as f64 - last_mid_bp8);
    let bound = if trades || !unseen {
        FAT_FINGER_EIGHTHS
    } else {
        PRINT_FAT_FINGER_EIGHTHS
    };
    (off > bound).then_some((off, bound))
}

fn fat_finger(what: &str, (off_eighths, bound): (f64, f64), mid: &str) -> String {
    format!(
        "fat finger: {what} is {:.1} bp from the last mid ({mid}), the limit is {:.0} bp",
        off_eighths.abs() / 8.0,
        bound / 8.0
    )
}

/// Replays journaled player commands against a fresh session and returns every event
/// produced, up to `end_t` (the time the original session stopped).
pub fn replay_commands<S: MarketDataSource>(
    sim: &mut Sim<S>,
    commands: &[(SimTime, Command)],
    end_t: SimTime,
) -> Result<Vec<EventRecord>, String> {
    let mut events = Vec::new();
    for (t, cmd) in commands {
        sim.run_until(*t, false);
        if sim.time() != *t {
            return Err(format!("cannot reach command time {t} (at {})", sim.time()));
        }
        events.extend(sim.take_events());
        let _ = sim.command(cmd.clone());
        events.extend(sim.take_events());
    }
    sim.run_until(end_t, false);
    events.extend(sim.take_events());
    Ok(events)
}

/// The player commands of a journaled event stream, with the time they were applied.
pub fn player_commands(events: &[EventRecord]) -> Vec<(SimTime, Command)> {
    events
        .iter()
        .filter_map(|r| match &r.event {
            Event::PlayerCommand { cmd } => Some((r.t, cmd.clone())),
            _ => None,
        })
        .collect()
}

/// Hash of an event sequence (see [`infl_core::hash_record`]).
pub fn hash_events(events: &[EventRecord]) -> u64 {
    let mut h = StreamHash::default();
    for e in events {
        infl_core::hash_record(&mut h, e);
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;
    use std::path::Path;

    fn session(seed: u64) -> Sim<ReplaySource> {
        load(seed, false)
    }

    fn load(seed: u64, auctions: bool) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (_, _, sim) = load_session(
            &root.join("scenarios"),
            "2026-03-03",
            &root.join("data/fixings/hicpxt_ea_i15.csv"),
            Some(seed),
            auctions,
        )
        .unwrap();
        sim
    }

    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    /// A session at 09:00 (dealers quote two-way) and the 10y pillar index.
    fn at_nine() -> (Sim<ReplaySource>, usize) {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(9, 0, 0), false);
        let i = sim.pillar_of(ten()).unwrap();
        assert!(sim.books[i].mid_excluding_bp8(Party::Player).is_some());
        (sim, i)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[track_caller]
    fn assert_recorded(t: &TradeRecord, role: TradeRole, mid: f64, fair: f64) {
        assert_eq!(t.role, role);
        assert!(close(t.mid_bp, mid), "mid {} vs {mid}", t.mid_bp);
        assert!(close(t.fair_bp, fair), "fair {} vs {fair}", t.fair_bp);
    }

    /// EUR/bp of a signed size of 10y.
    fn dv01_10y(sim: &Sim<ReplaySource>, mm: f64) -> f64 {
        mm * sim.player_book().pv01_table().get(ten().tenor())
    }

    /// The latent fair moved by the kernel of these signed sizes, so the recorded
    /// pre-impact fair differs from the fair after the trade.
    #[track_caller]
    fn assert_impact(sim: &Sim<ReplaySource>, i: usize, fair_before: f64, flows: &[f64]) {
        let want: f64 = flows
            .iter()
            .map(|q| sim.impact_params().kernel_bp(dv01_10y(sim, *q), 0))
            .sum();
        assert!(want.abs() > 1e-3);
        let got = sim.market().fair_bp(i) - fair_before;
        assert!(close(got, want), "impact {got} vs {want}");
    }

    #[test]
    fn aggressive_trade_records_mid_and_fair_before_impact() {
        let (mut sim, i) = at_nine();
        let best = sim.books[i].best(Side::Sell).unwrap();
        let (mid, fair) = (sim.mark_bp(ten()), sim.market().fair_bp(i));
        // Take the whole best offer, so the mid moves too.
        sim.command(Command::Aggress {
            instr: ten(),
            side: Side::Buy,
            size_mm: best.1,
        })
        .unwrap();
        assert!(!close(sim.mark_bp(ten()), mid), "the level must be gone");
        let trades = sim.player_book().trades();
        assert!(!trades.is_empty());
        for t in trades {
            assert_recorded(t, TradeRole::IdbAggressive, mid, fair);
        }
        let flows: Vec<f64> = trades.iter().map(|t| t.size_mm as f64).collect();
        assert_impact(&sim, i, fair, &flows);
    }

    #[test]
    fn two_level_sweep_records_one_mid() {
        let (mut sim, i) = at_nine();
        let levels = sim.books[i].levels(Side::Sell);
        let ((_, q1), (p2, _)) = (levels[0], levels[1]);
        let (mid, fair) = (sim.mark_bp(ten()), sim.market().fair_bp(i));
        sim.command(Command::Post {
            instr: ten(),
            side: Side::Buy,
            px: p2,
            size_mm: q1 + 1,
        })
        .unwrap();
        let trades = sim.player_book().trades();
        let px: std::collections::BTreeSet<Bp8> = trades.iter().map(|t| t.px).collect();
        assert_eq!(px.len(), 2, "the order must sweep two levels");
        for t in trades {
            assert_recorded(t, TradeRole::IdbAggressive, mid, fair);
        }
    }

    #[test]
    fn passive_fill_records_mid_and_fair_before_impact() {
        let (mut sim, i) = at_nine();
        // The player improves the bid by a tick; a client hits it.
        let px = Bp8(sim.books[i].best(Side::Buy).unwrap().0.0 + 1);
        sim.command(Command::Post {
            instr: ten(),
            side: Side::Buy,
            px,
            size_mm: 30,
        })
        .unwrap();
        assert!(sim.player_book().trades().is_empty());
        let (mid, fair) = (sim.mark_bp(ten()), sim.market().fair_bp(i));
        sim.aggress(Party::Client(1), ten(), Side::Sell, 30, px)
            .unwrap();
        let trades = sim.player_book().trades();
        assert_eq!((trades.len(), trades[0].side), (1, Side::Buy));
        assert_recorded(&trades[0], TradeRole::IdbPassive, mid, fair);
        assert_impact(&sim, i, fair, &[-30.0]);
    }

    #[test]
    fn mid_falls_back_to_the_last_two_sided_mid_on_a_one_sided_book() {
        let (mut sim, i) = at_nine();
        let mid = sim.mark_bp(ten());
        let bids: Vec<u64> = sim
            .order_owner
            .iter()
            .filter(|(id, (_, p))| {
                *p == i && sim.books[i].get(**id).is_some_and(|o| o.side == Side::Buy)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in bids {
            sim.books[i].cancel(id);
        }
        assert!(sim.books[i].best(Side::Buy).is_none());
        let fair = sim.market().fair_bp(i);
        sim.command(Command::Aggress {
            instr: ten(),
            side: Side::Buy,
            size_mm: 10,
        })
        .unwrap();
        for t in sim.player_book().trades() {
            assert_recorded(t, TradeRole::IdbAggressive, mid, fair);
            assert!(!t.mid_is_fair);
        }
        assert!((mid - fair).abs() > 1e-3);
        assert!(!sim.player_book().trades().is_empty());
    }

    /// Opens a 100mm 10y RFQ asked to the player only, quotes it and settles it.
    /// The client buys; returns the fair just before settlement.
    fn win_rfq(sim: &mut Sim<ReplaySource>, i: usize) -> f64 {
        let t = sim.t;
        let id = sim.rfqs.open(
            Party::Client(0),
            ten(),
            Side::Buy,
            100,
            t,
            t.plus(SimTime::SECOND),
            vec![Party::Player],
            Bp8(1_000_000),
        );
        let fair = sim.market().fair_bp(i);
        sim.command(Command::QuoteRfq {
            rfq_id: id,
            px: Bp8(2_000),
        })
        .unwrap();
        sim.settle_rfqs();
        fair
    }

    #[test]
    fn rfq_records_mid_and_fair_before_impact() {
        let (mut sim, i) = at_nine();
        let mid = sim.mark_bp(ten());
        let fair = win_rfq(&mut sim, i);
        let trades = sim.player_book().trades();
        assert_eq!((trades.len(), trades[0].side), (1, Side::Sell));
        assert_recorded(&trades[0], TradeRole::Rfq, mid, fair);
        assert_impact(&sim, i, fair, &[100.0]);
    }

    #[test]
    fn rfq_mid_falls_back_to_the_last_two_sided_mid_on_an_empty_book() {
        let (mut sim, i) = at_nine();
        let mid = sim.mark_bp(ten());
        sim.books[i] = OrderBook::default();
        let fair = win_rfq(&mut sim, i);
        let t = &sim.player_book().trades()[0];
        assert_recorded(t, TradeRole::Rfq, mid, fair);
        assert!((mid - fair).abs() > 1e-3 && !t.mid_is_fair);
    }

    #[test]
    fn own_impact_of_a_same_second_order_after_a_one_sided_sweep() {
        let (mut sim, i) = at_nine();
        // Empty the offers, then sell: the sale's reference is the last two-sided mid, which
        // holds nothing of the sweep yet.
        let mid = sim.mark_bp(ten());
        let levels = sim.books[i].levels(Side::Sell);
        let size: i64 = levels.iter().map(|(_, q)| q).sum();
        let fair = sim.market().fair_bp(i);
        sim.command(Command::Post {
            instr: ten(),
            side: Side::Buy,
            px: levels.last().unwrap().0,
            size_mm: size,
        })
        .unwrap();
        assert!(sim.books[i].best(Side::Sell).is_none());
        let swept = sim.market().fair_bp(i);
        assert!(swept > fair + 0.1);
        sim.command(Command::Aggress {
            instr: ten(),
            side: Side::Sell,
            size_mm: 25,
        })
        .unwrap();
        let t = sim.player_book().trades().last().unwrap().clone();
        assert!(t.side == Side::Sell && close(t.mid_bp, mid) && !t.mid_is_fair);
        let a = infl_risk::attribute(
            sim.player_book(),
            sim.time(),
            |x| sim.mark_bp(x),
            |from, onto, q, dt| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, dt)
            },
        );
        // Attributed at once: the sweep and the sale have moved the fair, the mark (the same
        // mid) has not. Own impact is w·(kernel(sweep) + kernel(−sale)), the market takes it
        // back.
        // Fill sizes may differ from 25mm, so sum over the sale's fills.
        let sale: Vec<_> = sim
            .player_book()
            .trades()
            .iter()
            .zip(&a.by_trade)
            .filter(|(t, _)| t.side == Side::Sell)
            .collect();
        let pv01 = sim.player_book().pv01_table().get(ten().tenor());
        let kernel: f64 = sim
            .player_book()
            .trades()
            .iter()
            .map(|t| {
                let q = dv01_10y(&sim, (t.side.sign() * t.size_mm) as f64);
                sim.impact_params().kernel_bp(q, 0)
            })
            .sum();
        let mm: i64 = sale.iter().map(|(t, _)| t.size_mm).sum();
        let want = -(mm as f64) * pv01 * kernel;
        let own: f64 = sale.iter().map(|(_, s)| s.own_impact).sum();
        let market: f64 = sale.iter().map(|(_, s)| s.market).sum();
        assert!(want.abs() > 1.0);
        assert!((own - want).abs() < 1e-6, "own impact {own} vs {want}");
        assert!((market + want).abs() < 1e-6, "market {market}");
        assert!((a.total.total() - sim.player_pnl()).abs() < 1e-6);
    }

    // ---------- the mark is what the screen showed ----------

    fn no_agents() -> Agents {
        Agents {
            dealers: Vec::new(),
            clients: Vec::new(),
        }
    }

    /// What everyone sees of one step: events that are not debrief-only, and the books.
    type Seen = (Vec<Event>, Vec<[Vec<(Bp8, i64)>; 2]>);

    fn seen(sim: &mut Sim<ReplaySource>) -> Seen {
        let events = sim
            .take_events()
            .into_iter()
            .map(|r| r.event)
            .filter(|e| {
                !matches!(
                    e,
                    Event::FairCurveSnapshot { .. }
                        | Event::AgentIntent { .. }
                        | Event::AuctionInterest { .. }
                        | Event::AuctionPull { .. }
                )
            })
            .collect();
        let books = sim
            .books
            .iter()
            .map(|b| [b.levels(Side::Buy), b.levels(Side::Sell)])
            .collect();
        (events, books)
    }

    /// Long 1y and short 10y on the screen at 10:58.
    fn positioned() -> Sim<ReplaySource> {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(10, 58, 0), false);
        for (years, side) in [(1, Side::Buy), (10, Side::Sell)] {
            sim.command(Command::Aggress {
                instr: Instrument::HicpZc(Tenor::years(years).unwrap()),
                side,
                size_mm: 25,
            })
            .unwrap();
        }
        assert_eq!(sim.player_book().positions().len(), 2);
        sim
    }

    /// Runs two sessions from 10:59 to 11:01, one with its latent fair pushed away, and
    /// compares the PnL every second as long as they look the same. Returns how many.
    fn seconds_looking_alike(agents: bool) -> usize {
        let t = |m, s| SimTime::from_hms(10, m, s);
        let (mut a, mut b) = (positioned(), positioned());
        a.run_until(t(58, 59), false);
        let before = a.player_pnl();
        for sim in [&mut a, &mut b] {
            sim.run_until(t(59, 0), false);
            if !agents {
                sim.agents = no_agents();
            }
            sim.take_events();
        }
        for i in 0..b.books.len() {
            b.market.add_flow(i, 1e6);
        }
        for s in 0..=120 {
            let now = t(59, 0).plus(s * SimTime::SECOND);
            a.run_until(now, false);
            b.run_until(now, false);
            if seen(&mut a) != seen(&mut b) {
                return s as usize;
            }
            let (x, y) = (a.player_pnl(), b.player_pnl());
            assert!(close(x, y), "{now}: {x} and {y}, the same screens");
            assert!(close(x, before), "{now}: {x}, {before} on the last mids");
        }
        121
    }

    #[test]
    fn around_the_flash_the_pnl_depends_on_public_events_only() {
        // The dealers of seed 42 come back from 11:00:05 on, around their own fairs.
        assert!(seconds_looking_alike(true) > 60);
        // Nobody comes back: the same screens for the whole two minutes.
        assert_eq!(seconds_looking_alike(false), 121);
    }

    #[test]
    fn the_mark_is_rebuilt_from_the_screens() {
        let mut sim = positioned();
        let mid = |sim: &Sim<ReplaySource>, i: usize| {
            sim.books[i]
                .mid_excluding_bp8(Party::Player)
                .map(|m| m / 8.0)
        };
        let mut last: Vec<f64> = (0..sim.books.len())
            .map(|i| mid(&sim, i).unwrap())
            .collect();
        let mut without_mid = 0;
        // Through the withdrawal, the print and the return; own quotes never mark.
        sim.command(Command::TwoWay {
            instr: ten(),
            bid: Bp8(1_000),
            offer: Bp8(2_500),
            size_mm: 1,
        })
        .unwrap();
        for s in 0..300 {
            sim.run_until(
                SimTime::from_hms(10, 58, 0).plus(s * SimTime::SECOND),
                false,
            );
            for (i, last) in last.iter_mut().enumerate() {
                match mid(&sim, i) {
                    Some(m) => *last = m,
                    None => without_mid += 1,
                }
            }
            let want = sim.book.pnl(|x| last[sim.pillar_of(x).unwrap()]);
            assert!(close(sim.player_pnl(), want), "{}", sim.time());
        }
        assert!(without_mid > 12 * 60, "{without_mid}");
    }

    #[test]
    fn before_any_two_sided_mid_the_mark_is_the_opening_level() {
        let mut sim = session(42);
        sim.agents = no_agents();
        for t in [(7, 0, 0), (11, 30, 0)] {
            sim.run_until(SimTime::from_hms(t.0, t.1, t.2), false);
            // [curves] of the scenario: 10y 2.09%.
            assert!(close(sim.mark_bp(ten()), 209.0), "{}", sim.mark_bp(ten()));
        }
        let i = sim.pillar_of(ten()).unwrap();
        assert!((sim.market().fair_bp(i) - 209.0).abs() > 0.1);
    }

    #[test]
    fn trades_done_without_a_screen_sum_to_the_pnl() {
        let (mut sim, i) = at_nine();
        sim.command(lift(25)).unwrap();
        sim.run_until(SimTime::from_hms(10, 59, 30), false);
        assert!(sim.books[i].mid_bp8().is_none());
        win_rfq(&mut sim, i);
        let sums = |sim: &Sim<ReplaySource>| {
            let a = infl_risk::attribute(
                sim.player_book(),
                sim.time(),
                |x| sim.mark_bp(x),
                |from, onto, q, dt| {
                    sim.impact_params()
                        .cross_bp(from.tenor(), onto.tenor(), q, dt)
                },
            );
            let by_trade: f64 = a.by_trade.iter().map(infl_risk::PnlSplit::total).sum();
            assert!((a.total.total() - sim.player_pnl()).abs() < 1e-6);
            assert!((by_trade - sim.player_pnl()).abs() < 1e-6);
            a
        };
        let edge = sums(&sim).total.client_edge;
        // Sold 100mm at 250 bp, against the mid last shown at 10:58:59.
        let want = -dv01_10y(&sim, 100.0) * (sim.last_mid_bp8[i] / 8.0 - 250.0);
        assert!((edge - want).abs() < 1e-6, "{edge} vs {want}");
        sim.run_until(SimTime::from_hms(11, 10, 0), false);
        sums(&sim);
        assert!(sim.player_book().trades().iter().all(|t| !t.mid_is_fair));
    }

    // ---------- exit PnL ----------

    /// `mm` of 10y bought at `px` on the books, without anything traded.
    fn give(sim: &mut Sim<ReplaySource>, years: u32, mm: i64, px: Bp8) {
        let instr = Instrument::HicpZc(Tenor::years(years).unwrap());
        sim.book.add_trade(TradeRecord {
            t: sim.t,
            instr,
            side: if mm > 0 { Side::Buy } else { Side::Sell },
            px,
            size_mm: mm.abs(),
            counterparty: Party::Dealer(1),
            venue: TradeVenue::Idb(0),
            role: TradeRole::IdbPassive,
            mid_bp: px.as_bp(),
            fair_bp: px.as_bp(),
            mid_is_fair: false,
            order_seq: 0,
            impact_dv01: 0.0,
        });
    }

    #[test]
    fn the_exit_pnl_crosses_the_spread_and_moves_the_market() {
        for mm in [50, -50] {
            let (mut sim, i) = at_nine();
            let [bid, offer] = tops(&sim, i);
            // The player's own better prices are not where it can exit.
            for (side, px) in [(Side::Buy, bid.0 + 1), (Side::Sell, offer.0 - 1)] {
                sim.command(Command::Post {
                    instr: ten(),
                    side,
                    px: Bp8(px),
                    size_mm: 10,
                })
                .unwrap();
            }
            give(&mut sim, 10, mm, Bp8(1_600));
            let dv01 = dv01_10y(&sim, mm as f64);
            let impact = sim.impact_params().kernel_bp(-dv01, 0);
            let touch = if mm > 0 { bid } else { offer };
            let want = dv01 * (touch.as_bp() + impact - 200.0);
            let got = sim.player_exit_pnl();
            assert!((got - want).abs() < 1e-6, "{mm}mm: {got} vs {want}");
            assert!(got < sim.player_pnl());
        }
        let (mut sim, _) = at_nine();
        give(&mut sim, 10, 50, Bp8(1_600));
        // Long 7y as well: each sale weighs on the other, through the cross-tenor kernel.
        let before = sim.player_exit_pnl() - sim.player_pnl();
        give(&mut sim, 7, 50, Bp8(1_600));
        let (d7, d10) = (
            sim.player_book()
                .dv01(Instrument::HicpZc(Tenor::years(7).unwrap())),
            sim.player_book().dv01(ten()),
        );
        let seven = sim.pillar_of(Instrument::HicpZc(Tenor::years(7).unwrap()));
        let seven = seven.unwrap();
        let half = (tops(&sim, seven)[1].as_bp() - tops(&sim, seven)[0].as_bp()) / 2.0;
        let p = sim.impact_params();
        let cross = p.tenor_weight(Tenor::years(7).unwrap(), ten().tenor());
        let want = -d7 * half - p.kernel_bp(d7, 0) * d7 - 2.0 * cross * p.kernel_bp(d7, 0) * d10;
        let got = sim.player_exit_pnl() - sim.player_pnl() - before;
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }

    #[test]
    fn a_flat_book_exits_at_the_official_pnl() {
        let (mut sim, i) = at_nine();
        let px = tops(&sim, i);
        player_trades(&mut sim, i, 25, px);
        let open = (sim.player_exit_pnl(), sim.player_pnl());
        assert!(open.0 < open.1);
        player_trades(&mut sim, i, -25, px);
        assert_eq!(sim.player_book().position(ten()), 0);
        let flat = (sim.player_exit_pnl(), sim.player_pnl());
        assert!(flat.1 < 0.0 && (flat.0 - flat.1).abs() < f64::MIN_POSITIVE);
    }

    #[test]
    fn without_a_two_sided_screen_the_exit_is_on_the_last_touches() {
        let (mut sim, i) = at_nine();
        sim.run_until(SimTime::from_hms(10, 58, 59), false);
        let [bid, _] = tops(&sim, i);
        give(&mut sim, 10, 10, bid);
        let dv01 = dv01_10y(&sim, 10.0);
        let want = -dv01 * sim.impact_params().kernel_bp(dv01, 0);
        for t in [(10, 58, 59), (10, 59, 30), (11, 0, 3)] {
            sim.run_until(SimTime::from_hms(t.0, t.1, t.2), false);
            let got = sim.player_exit_pnl();
            assert!((got - want).abs() < 1e-6, "{t:?}: {got} vs {want}");
        }
        // A one-sided screen does not mark the book: it is not where one exits either.
        let (mut sim, i) = at_nine();
        let [bid, _] = tops(&sim, i);
        give(&mut sim, 10, 10, bid);
        for d in 1..=3 {
            for o in sim.books[i].orders_of(Party::Dealer(d)) {
                if o.side == Side::Sell {
                    sim.cancel(Party::Dealer(d), o.id).unwrap();
                }
            }
        }
        sim.post(Party::Dealer(1), ten(), Side::Buy, Bp8(bid.0 + 20), 25)
            .unwrap();
        let got = sim.player_exit_pnl();
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }

    #[test]
    fn before_any_two_sided_screen_the_exit_is_half_a_typical_width_off() {
        let mut sim = session(42);
        sim.agents = no_agents();
        sim.run_until(SimTime::from_hms(7, 30, 0), false);
        give(&mut sim, 10, 10, Bp8(1_672)); // the opening level, 209.0 bp
        // 10y: 1 bp wide.
        let dv01 = dv01_10y(&sim, 10.0);
        let want = -dv01 * (0.5 + sim.impact_params().kernel_bp(dv01, 0));
        let got = sim.player_exit_pnl();
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }

    // ---------- one impact per risk transfer ----------

    /// How much the fair of the 10y moves while `f` acts.
    fn moves(sim: &mut Sim<ReplaySource>, i: usize, f: impl FnOnce(&mut Sim<ReplaySource>)) -> f64 {
        let before = sim.market().fair_bp(i);
        f(sim);
        sim.market().fair_bp(i) - before
    }

    fn best_offer(sim: &Sim<ReplaySource>, i: usize) -> Bp8 {
        sim.books[i].best(Side::Sell).unwrap().0
    }

    fn lift(size_mm: i64) -> Command {
        Command::Aggress {
            instr: ten(),
            side: Side::Buy,
            size_mm,
        }
    }

    #[test]
    fn a_dealers_hedge_does_not_move_the_fair_a_second_time() {
        let (mut sim, i) = at_nine();
        let moved = moves(&mut sim, i, |sim| {
            let px = best_offer(sim, i);
            let passive = sim.books[i].levels(Side::Sell)[0].1;
            // Whoever rests there, one of the two others can lift it.
            let by = (1..=3)
                .map(Party::Dealer)
                .find(|d| sim.books[i].best_against(Side::Sell, *d) == Some(px));
            sim.aggress(by.unwrap(), ten(), Side::Buy, 10.min(passive), px)
                .unwrap();
        });
        assert!(close(moved, 0.0), "{moved}");
        // A client's aggression does: it is new risk.
        let moved = moves(&mut sim, i, |sim| {
            let px = best_offer(sim, i);
            sim.aggress(Party::Client(1), ten(), Side::Buy, 10, px)
                .unwrap();
        });
        let dv01 = dv01_10y(&sim, 10.0);
        assert!(close(moved, sim.impact_params().kernel_bp(dv01, 0)));
    }

    #[test]
    fn the_players_hedge_of_client_flow_does_not_move_the_fair_again() {
        let (mut sim, i) = at_nine();
        win_rfq(&mut sim, i); // a client bought 100mm from the player
        let mut lifted = 0;
        while lifted < 100 {
            let moved = moves(&mut sim, i, |sim| {
                let before = sim.player_book().trades().len();
                let size = 25.min(100 - lifted);
                // Refill what earlier clips took: the rule, not the depth, is under test.
                let px = Bp8(sim.market().fair_bp(i).mul_add(8.0, 4.0) as i64);
                sim.post(Party::Dealer(2), ten(), Side::Sell, px, 25)
                    .unwrap();
                sim.command(lift(size)).unwrap();
                lifted += sim.player_book().trades()[before..]
                    .iter()
                    .map(|t| t.size_mm)
                    .sum::<i64>();
            });
            assert!(close(moved, 0.0), "{moved} bp after {lifted}mm");
        }
        assert_eq!((lifted, sim.player_book().position(ten())), (100, 0));
        assert!(
            sim.player_book()
                .trades()
                .iter()
                .all(|t| close(t.impact_dv01, 0.0))
        );
        // Hedged: the next clip is the player's own.
        let px = Bp8(sim.market().fair_bp(i).mul_add(8.0, 4.0) as i64);
        sim.post(Party::Dealer(2), ten(), Side::Sell, px, 25)
            .unwrap();
        let moved = moves(&mut sim, i, |sim| sim.command(lift(10)).unwrap());
        let dv01 = dv01_10y(&sim, 10.0);
        assert!(close(moved, sim.impact_params().kernel_bp(dv01, 0)));
        let last = sim.player_book().trades().last().unwrap();
        assert!(close(last.impact_dv01, dv01));
    }

    #[test]
    fn only_the_part_beyond_the_client_flow_is_the_players_own_impact() {
        let (mut sim, i) = at_nine();
        win_rfq(&mut sim, i);
        sim.flows[i] = FlowLedger::default();
        sim.flows[i].client_trade(15);
        let moved = moves(&mut sim, i, |sim| sim.command(lift(25)).unwrap());
        let filled: i64 = sim.player_book().position(ten()) + 100;
        assert!(filled > 15);
        let dv01 = dv01_10y(&sim, (filled - 15) as f64);
        assert!(close(moved, sim.impact_params().kernel_bp(dv01, 0)));
        // The other way round, nothing is left to net against.
        assert_eq!(unhedged_mm(&sim, i), 0);
    }

    #[test]
    fn a_client_transfer_on_the_screen_is_hedged_without_a_second_impact() {
        let (mut sim, i) = at_nine();
        let px = Bp8(sim.books[i].best(Side::Buy).unwrap().0.0 + 1);
        sim.command(Command::Post {
            instr: ten(),
            side: Side::Buy,
            px,
            size_mm: 10,
        })
        .unwrap();
        sim.aggress(Party::Client(1), ten(), Side::Sell, 10, px)
            .unwrap();
        assert_eq!(unhedged_mm(&sim, i), -10);
        let hit = Command::Aggress {
            instr: ten(),
            side: Side::Sell,
            size_mm: 10,
        };
        let moved = moves(&mut sim, i, |sim| sim.command(hit).unwrap());
        assert!(close(moved, 0.0));
    }

    /// Client flow the player holds and has not hedged, signed as the clients traded.
    fn unhedged_mm(sim: &Sim<ReplaySource>, i: usize) -> i64 {
        sim.flows[i].unhedged()
    }

    #[test]
    fn a_dealer_who_hits_the_players_bid_takes_over_its_hedge() {
        // A client bought 100mm; a dealer sells the player 40 on its bid: 60 left to hedge.
        let (mut sim, i) = at_nine();
        sim.limits.cfg.stop_loss = 1e12;
        client_trades(&mut sim, 100);
        let [bid, _] = tops(&sim, i);
        sim.command(Command::Post {
            instr: ten(),
            side: Side::Buy,
            px: Bp8(bid.0 + 1),
            size_mm: 40,
        })
        .unwrap();
        let by = Party::Dealer(1);
        let moved = moves(&mut sim, i, |sim| {
            sim.aggress(by, ten(), Side::Sell, 40, bid).unwrap();
        });
        assert_eq!(sim.player_book().position(ten()), -60);
        assert!(close(moved, 0.0), "dealers only pass risk on: {moved}");
        assert_eq!(unhedged_mm(&sim, i), 60);
        let px = tops(&sim, i);
        let moved = moves(&mut sim, i, |sim| player_trades(sim, i, 100, px));
        let want = bp_of(&sim, 40.0);
        assert!(close(moved, want), "{moved} vs {want}");
    }

    #[test]
    fn an_agent_never_trades_beyond_the_limit_of_its_order() {
        let (mut sim, i) = at_nine();
        let aggress = |side, limit| Action::Aggress {
            by: Party::Client(1),
            instr: ten(),
            side,
            size_mm: 5,
            limit,
        };
        for side in [Side::Buy, Side::Sell] {
            let best = sim.books[i].best(side.opposite()).unwrap().0;
            let trades = sim.next_trade_id;
            // One eighth short of the best price: nothing.
            let short = Bp8(best.0 - side.sign());
            sim.apply_agent_actions(vec![aggress(side, short)]);
            assert_eq!(sim.next_trade_id, trades, "{side} at {best}, limit {short}");
            sim.apply_agent_actions(vec![aggress(side, best)]);
            assert_eq!(sim.next_trade_id, trades + 1);
        }
    }

    /// The client buys (+) or sells (-) `mm` of 10y from the player alone, by RFQ, now.
    fn client_trades(sim: &mut Sim<ReplaySource>, mm: i64) {
        let t = sim.t;
        let side = if mm > 0 { Side::Buy } else { Side::Sell };
        let id = sim.rfqs.open(
            Party::Client(0),
            ten(),
            side,
            mm.abs(),
            t,
            t.plus(SimTime::SECOND),
            vec![Party::Player],
            Bp8(2_000 + side.sign() * 1_000),
        );
        let px = Bp8((sim.mark_bp(ten()) * 8.0) as i64);
        sim.command(Command::QuoteRfq { rfq_id: id, px }).unwrap();
        sim.settle_rfqs();
    }

    /// The player lifts (+) or hits (-) `mm` of 10y in one fill, `px` of the level being
    /// topped up for it by a dealer. Checks that what moves the fair is what is booked.
    fn player_trades(sim: &mut Sim<ReplaySource>, i: usize, mm: i64, px: [Bp8; 2]) {
        let (side, px) = match mm > 0 {
            true => (Side::Buy, px[1]),
            false => (Side::Sell, px[0]),
        };
        sim.post(Party::Dealer(2), ten(), side.opposite(), px, mm.abs())
            .unwrap();
        let before = sim.player_book().trades().len();
        let moved = moves(sim, i, |sim| {
            sim.command(Command::Aggress {
                instr: ten(),
                side,
                size_mm: mm.abs(),
            })
            .unwrap();
        });
        let new = &sim.player_book().trades()[before..];
        assert_eq!(new.iter().map(|t| t.size_mm).sum::<i64>(), mm.abs());
        let booked: f64 = new.iter().map(|t| t.impact_dv01).sum();
        assert!(close(moved, sim.impact_params().kernel_bp(booked, 0)));
    }

    /// Best bid and offer of the 10y.
    fn tops(sim: &Sim<ReplaySource>, i: usize) -> [Bp8; 2] {
        [Side::Buy, Side::Sell].map(|s| sim.books[i].best(s).unwrap().0)
    }

    fn bp_of(sim: &Sim<ReplaySource>, mm: f64) -> f64 {
        sim.impact_params().kernel_bp(dv01_10y(sim, mm), 0)
    }

    #[test]
    fn a_round_trip_around_client_flow_moves_the_fair_there_and_back() {
        // M1: long 50mm of its own, the player sells 100mm to a client. It owes the client
        // flow 50mm: of the next 100mm it buys, 50 hedge and 50 are new risk.
        let (mut sim, i) = at_nine();
        sim.limits.cfg.stop_loss = 1e12;
        let px = tops(&sim, i);
        player_trades(&mut sim, i, 50, px);
        client_trades(&mut sim, 100);
        assert_eq!(sim.player_book().position(ten()), -50);
        assert_eq!(unhedged_mm(&sim, i), 50);
        let want = bp_of(&sim, 50.0);
        let there = moves(&mut sim, i, |sim| player_trades(sim, i, 100, px));
        assert!(close(there, want), "{there} vs {want}");
        let booked = sim.player_book().trades().iter().rev().take(1);
        let booked: f64 = booked.map(|t| t.impact_dv01).sum();
        assert!(booked > 0.0, "the new risk is the player's own impact");
        let back = moves(&mut sim, i, |sim| player_trades(sim, i, -100, px));
        assert!(close(back, -want), "{back} vs {}", -want);
        assert_eq!(unhedged_mm(&sim, i), 50);
    }

    #[test]
    fn the_same_net_trades_move_the_fair_the_same_in_any_order() {
        for seed in 0..60 {
            let draw = |what: &str, k: usize, below: u64| {
                infl_core::rng::stream_seed(seed, &format!("{what}/{k}")) % below
            };
            // (by a client, signed mm).
            let mut ops: Vec<(bool, i64)> = (0..8)
                .map(|k| {
                    let mm = 10 * (1 + draw("size", k, 6) as i64);
                    let sign = 1 - 2 * draw("side", k, 2) as i64;
                    (draw("who", k, 2) == 0, sign * mm)
                })
                .collect();
            let mut first: Option<f64> = None;
            for order in 0..4 {
                // Every dealer has quoted after ten seconds.
                let mut sim = session(42);
                sim.run_until(sim.time().plus(10 * SimTime::SECOND), false);
                let i = sim.pillar_of(ten()).unwrap();
                sim.limits.cfg.stop_loss = 1e12;
                let px = tops(&sim, i);
                let moved = moves(&mut sim, i, |sim| {
                    for (client, mm) in &ops {
                        if *client {
                            client_trades(sim, *mm);
                        } else {
                            player_trades(sim, i, *mm, px);
                        }
                        let owed = -sim.player_book().position(ten());
                        let held = unhedged_mm(sim, i);
                        assert!(
                            held == 0 || held * owed > 0 && held.abs() <= owed.abs(),
                            "{ops:?}: {held}mm unhedged, the position owes {owed}"
                        );
                    }
                });
                let want = *first.get_or_insert(moved);
                assert!(
                    close(moved, want),
                    "{ops:?}: {moved}, {want} in another order"
                );
                ops.sort_by_key(|op| draw(&format!("{order}/{op:?}"), 0, u64::MAX));
            }
        }
    }

    // ---------- fat fingers ----------

    #[test]
    fn a_market_order_far_from_the_last_mid_is_refused() {
        let (mut sim, i) = at_nine();
        let mid = sim.books[i].mid_excluding_bp8(Party::Player).unwrap();
        // Empty the offers; a client's order at 9% is all that is left.
        for d in 1..=3 {
            for o in sim.books[i].orders_of(Party::Dealer(d)) {
                if o.side == Side::Sell {
                    sim.cancel(Party::Dealer(d), o.id).unwrap();
                }
            }
        }
        sim.post(Party::Dealer(1), ten(), Side::Sell, Bp8(7200), 25)
            .unwrap();
        let err = sim.command(lift(25)).unwrap_err();
        assert!(err.contains("fat finger") && err.contains("10y"), "{err}");
        assert!(sim.player_book().trades().is_empty());
        // Up to the bound it trades: 5 bp = 40 eighths.
        sim.post(
            Party::Dealer(1),
            ten(),
            Side::Sell,
            Bp8(mid as i64 + 40),
            25,
        )
        .unwrap();
        sim.command(lift(25)).unwrap();
        assert_eq!(sim.player_book().position(ten()), 25);
    }

    #[test]
    fn the_bound_on_market_orders_holds_above_and_below_the_mid() {
        // Both sides, the only price left far on either side of the mid: a hit far below it
        // and a lift far above, and the bargains too, which are stale prices.
        for side in [Side::Buy, Side::Sell] {
            for off in [42, 60, -42, -60] {
                let (mut sim, i) = at_nine();
                let mid = sim.books[i].mid_excluding_bp8(Party::Player).unwrap() as i64;
                sim.books[i] = OrderBook::default();
                sim.post(Party::Dealer(1), ten(), side.opposite(), Bp8(mid + off), 25)
                    .unwrap();
                let cmd = Command::Aggress {
                    instr: ten(),
                    side,
                    size_mm: 25,
                };
                let err = sim.command(cmd).unwrap_err();
                assert!(err.contains("fat finger"), "{side} {off}: {err}");
                assert!(sim.player_book().trades().is_empty());
            }
        }
    }

    #[test]
    fn an_order_through_the_mid_by_more_than_the_bound_is_refused() {
        let (mut sim, i) = at_nine();
        let mid = sim.books[i].mid_excluding_bp8(Party::Player).unwrap() as i64;
        let post = |side, px| Command::Post {
            instr: ten(),
            side,
            px: Bp8(px),
            size_mm: 1,
        };
        for cmd in [
            post(Side::Buy, mid + 42),
            post(Side::Sell, mid - 42),
            Command::TwoWay {
                instr: ten(),
                bid: Bp8(mid - 50),
                offer: Bp8(mid - 42),
                size_mm: 1,
            },
        ] {
            let err = sim.command(cmd).unwrap_err();
            assert!(err.contains("fat finger"), "{err}");
        }
        assert!(
            sim.player_orders().is_empty(),
            "no leg of the two-way either"
        );
        // Far on its own side is a matter of patience, not a slip.
        sim.command(post(Side::Buy, mid - 200)).unwrap();
        sim.command(post(Side::Sell, mid + 200)).unwrap();
        assert_eq!(sim.player_orders().len(), 2);
    }

    // A percent typed by habit that is on the 1/8 bp grid: 2.5 is 2.5 bp = 20 eighths, some
    // 206 bp below the 10y. Whatever would sell there is refused, in and out of the window
    // after a print; what would buy there rests far from the market and never trades.
    #[test]
    fn a_percent_on_the_bp_grid_is_a_fat_finger() {
        let cmd = |text: String| text.parse::<Command>().unwrap();
        for after_a_print in [false, true] {
            let mut sim = match after_a_print {
                true => just_after_the_flash().0,
                false => at_nine().0,
            };
            let id = open_rfq(&mut sim, 60);
            for text in [
                "offer 10y 2.5 25".to_string(),
                "10y 2.5/2.625 25".into(),
                "10y 2/2.5 25".into(),
                format!("q {id} 2.5"),
            ] {
                let err = sim.command(cmd(text.clone())).unwrap_err();
                assert!(err.contains("fat finger"), "{text}: {err}");
                assert!(err.contains("at 2.") && err.contains(" bp)"), "{err}");
            }
            assert!(sim.player_orders().is_empty() && sim.player_book().trades().is_empty());
            sim.command(cmd("bid 10y 2.5 25".into())).unwrap();
            assert!(sim.player_book().trades().is_empty());
        }
    }

    // A quote to a client is bound against typos only: 50 bp = 400 eighths through the last
    // mid at all times, on the side that gives away. 10 bp = 80 eighths through it is a pricing
    // decision, and a wide quote is a price. In the print window the bound is the same.
    #[test]
    fn a_quote_to_a_client_is_bound_against_typos_only() {
        for after_a_print in [false, true] {
            for client in [Side::Buy, Side::Sell] {
                let mut sim = match after_a_print {
                    true => just_after_the_flash().0,
                    false => at_nine().0,
                };
                let i = sim.pillar_of(ten()).unwrap();
                let me = client.opposite();
                let t = sim.t;
                let id = sim.rfqs.open(
                    Party::Client(0),
                    ten(),
                    client,
                    25,
                    t,
                    t.plus(60_000),
                    vec![Party::Player],
                    Bp8(1_000_000),
                );
                let mid = sim.last_mid_bp8[i].round() as i64;
                let quote = |through: i64| Command::QuoteRfq {
                    rfq_id: id,
                    px: Bp8(mid + me.sign() * through),
                };
                for typo in [402, 1_600] {
                    let err = sim.command(quote(typo)).unwrap_err();
                    assert!(err.contains("fat finger"), "{err}");
                    assert!(err.contains("the limit is 50 bp"), "{err}");
                }
                for price in [80, 398, -80, -1_600] {
                    sim.command(quote(price)).unwrap();
                }
            }
        }
    }

    // Last mid 1674.5 eighths = 209.3125 bp, half an eighth shown exactly.
    #[test]
    fn a_fat_finger_message_gives_the_last_mid_in_bp() {
        let (mut sim, i) = at_nine();
        sim.last_mid_bp8[i] = 1_674.5;
        let err = sim.fat_finger("SELL 10y".into(), (1_654.5, 40.0), i);
        assert_eq!(
            err,
            "fat finger: SELL 10y is 206.8 bp from the last mid (209.3125 bp), \
             the limit is 5 bp"
        );
    }

    #[test]
    fn the_fat_finger_bound_follows_the_last_mid_not_the_players_quotes() {
        let (mut sim, i) = at_nine();
        sim.run_until(SimTime::from_hms(10, 59, 30), false);
        assert!(sim.books[i].mid_bp8().is_none(), "dealers are out");
        let last = sim.last_mid_bp8[i];
        sim.command(Command::TwoWay {
            instr: ten(),
            bid: Bp8(last as i64 - 100),
            offer: Bp8(last as i64 + 200),
            size_mm: 1,
        })
        .unwrap();
        sim.run_until(SimTime::from_hms(10, 59, 40), false);
        assert!((sim.last_mid_bp8[i] - last).abs() < 1e-9);
    }

    /// The player alone with the print of 11:00 (nobody quotes), and the 1y.
    fn just_after_the_flash() -> (Sim<ReplaySource>, Instrument, usize) {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(11, 0, 1), false);
        let one = Instrument::HicpZc(Tenor::years(1).unwrap());
        let i = sim.pillar_of(one).unwrap();
        assert!(sim.books[i].mid_bp8().is_none());
        let moved = sim.market().fair_bp(i) - sim.last_mid_bp8[i] / 8.0;
        assert!(moved > 8.0, "the 1y jumped {moved} bp");
        (sim, one, i)
    }

    /// `bid` and `offer` bp off the fair of `instr`.
    fn two_way(sim: &Sim<ReplaySource>, instr: Instrument, bid: f64, offer: f64) -> Command {
        let fair = sim.market().fair_bp(sim.pillar_of(instr).unwrap());
        let px = |bp: f64| Bp8(((fair + bp) * 8.0) as i64);
        Command::TwoWay {
            instr,
            bid: px(bid),
            offer: px(offer),
            size_mm: 10,
        }
    }

    #[test]
    fn after_a_print_the_first_price_is_not_bound_to_the_mid_of_before() {
        let (mut sim, one, i) = just_after_the_flash();
        // M3: 2 bp each side of where the market is.
        sim.command(two_way(&sim, one, -2.0, 2.0)).unwrap();
        assert_eq!(sim.player_orders().len(), 2);
        let post = |side, px| Command::Post {
            instr: one,
            side,
            px: Bp8(px),
            size_mm: 10,
        };
        sim.command(Command::CancelAll).unwrap();
        let fair = (sim.market().fair_bp(i) * 8.0) as i64;
        sim.command(post(Side::Buy, fair - 8)).unwrap();
        // The mid of others, once there is one, binds again: 5 bp from it.
        sim.command(Command::CancelAll).unwrap();
        sim.run_until(SimTime::from_hms(11, 1, 1), false);
        let mid = sim.last_mid_bp8[i] as i64;
        assert!((mid - fair).abs() < 24, "the screen is around the new fair");
        sim.books[i] = OrderBook::default();
        for cmd in [post(Side::Buy, mid + 42), post(Side::Sell, mid - 42)] {
            let err = sim.command(cmd).unwrap_err();
            assert!(err.contains("fat finger"), "{err}");
        }
        assert!(sim.player_book().trades().is_empty());
    }

    #[test]
    fn in_the_print_window_a_typo_is_refused_on_both_sides() {
        // 100 bp: 3 typed for 2 in the hundreds. The dealers back would trade at its price.
        for years in [1, 10] {
            let (mut sim, ..) = just_after_the_flash();
            let instr = Instrument::HicpZc(Tenor::years(years).unwrap());
            let last = sim.last_mid_bp8[sim.pillar_of(instr).unwrap()];
            let post = |side, px| Command::Post {
                instr,
                side,
                px: Bp8(px),
                size_mm: 25,
            };
            for side in [Side::Buy, Side::Sell] {
                let off = |bp: i64| last.round() as i64 + side.sign() * bp * 8;
                for bp in [51, 100, 500] {
                    let err = sim.command(post(side, off(bp))).unwrap_err();
                    assert!(err.contains("fat finger"), "{err}");
                    assert!(err.contains("the limit is 50 bp"), "{err}");
                }
                // The harmless side of the mid is free, and 49 bp is not a typo.
                for bp in [49, -100] {
                    sim.command(post(side, off(bp))).unwrap();
                    sim.command(Command::CancelAll).unwrap();
                }
            }
            let two_way = |bid, offer| Command::TwoWay {
                instr,
                bid: Bp8(last as i64 + bid),
                offer: Bp8(last as i64 + offer),
                size_mm: 25,
            };
            for cmd in [two_way(800, 810), two_way(-810, -800)] {
                let err = sim.command(cmd).unwrap_err();
                assert!(err.contains("fat finger"), "{err}");
            }
            assert!(sim.player_orders().is_empty());
            sim.run_until(SimTime::from_hms(11, 2, 0), false);
            assert!(sim.player_book().trades().is_empty());
        }
    }

    #[test]
    fn nothing_out_of_range_reaches_a_book_and_nothing_overflows() {
        let (mut sim, one, _) = just_after_the_flash();
        for px in [Bp8(i64::MAX), Bp8(i64::MIN), Bp8(16_001), Bp8(-16_001)] {
            for side in [Side::Buy, Side::Sell] {
                let cmd = Command::Post {
                    instr: one,
                    side,
                    px,
                    size_mm: 1,
                };
                assert!(sim.command(cmd).unwrap_err().contains("beyond"));
            }
            let quote = Command::QuoteRfq { rfq_id: 1, px };
            assert!(sim.command(quote).unwrap_err().contains("beyond"));
        }
        for size_mm in [10_001, i64::MAX] {
            let (instr, side) = (one, Side::Buy);
            for cmd in [
                Command::Post {
                    instr,
                    side,
                    px: Bp8(1_600),
                    size_mm,
                },
                Command::TwoWay {
                    instr,
                    bid: Bp8(1_600),
                    offer: Bp8(1_700),
                    size_mm,
                },
                Command::Aggress {
                    instr,
                    side,
                    size_mm,
                },
                Command::Interest {
                    instr,
                    side,
                    size_mm,
                },
            ] {
                assert!(sim.command(cmd).unwrap_err().contains("size"));
            }
        }
        assert!(sim.player_orders().is_empty());
        sim.run_until(SimTime::from_hms(11, 2, 0), false);
    }

    #[test]
    fn a_crossed_two_way_is_refused_whole() {
        let (mut sim, i) = at_nine();
        let mid = sim.last_mid_bp8[i] as i64;
        for offer in [mid - 30, mid - 31] {
            let cmd = Command::TwoWay {
                instr: ten(),
                bid: Bp8(mid - 30),
                offer: Bp8(offer),
                size_mm: 10,
            };
            let err = sim.command(cmd).unwrap_err();
            assert!(err.contains("below"), "{err}");
            assert!(sim.player_orders().is_empty(), "its bid stays");
        }
    }

    #[test]
    fn at_the_open_the_opening_level_binds() {
        let mut sim = session(42);
        sim.agents = no_agents();
        sim.run_until(SimTime::from_hms(7, 0, 5), false);
        // 10y 209.0 bp.
        for (side, px) in [(Side::Buy, 1_672 + 42), (Side::Sell, 1_672 - 42)] {
            let cmd = Command::Post {
                instr: ten(),
                side,
                px: Bp8(px),
                size_mm: 10,
            };
            let err = sim.command(cmd).unwrap_err();
            assert!(err.contains("fat finger"), "{err}");
        }
    }

    #[test]
    fn before_the_print_the_empty_screen_does_not_lift_the_bound() {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(10, 59, 59), false);
        let (i, mid) = (sim.pillar_of(ten()).unwrap(), sim.last_mid_bp8[6] as i64);
        assert!(i == 6 && sim.books[i].mid_bp8().is_none());
        for (side, px) in [(Side::Buy, mid + 42), (Side::Sell, mid - 42)] {
            let cmd = Command::Post {
                instr: ten(),
                side,
                px: Bp8(px),
                size_mm: 10,
            };
            let err = sim.command(cmd).unwrap_err();
            assert!(err.contains("fat finger"), "{err}");
        }
    }

    #[test]
    fn after_a_print_aggression_is_still_bound_to_the_last_mid() {
        for side in [Side::Buy, Side::Sell] {
            let (mut sim, one, i) = just_after_the_flash();
            let last = sim.last_mid_bp8[i] as i64;
            // A dealer's order far away from it: neither taken nor crossed by a limit.
            let far = Bp8(last + side.sign() * 60);
            sim.post(Party::Dealer(1), one, side.opposite(), far, 25)
                .unwrap();
            let lift = Command::Aggress {
                instr: one,
                side,
                size_mm: 10,
            };
            let crossing = Command::Post {
                instr: one,
                side,
                px: far,
                size_mm: 10,
            };
            for cmd in [lift, crossing] {
                let err = sim.command(cmd).unwrap_err();
                assert!(err.contains("fat finger"), "{err}");
            }
            assert!(sim.player_book().trades().is_empty());
            // Short of it, it only rests.
            sim.command(Command::Post {
                instr: one,
                side,
                px: Bp8(far.0 - side.sign()),
                size_mm: 10,
            })
            .unwrap();
            assert!(sim.player_book().trades().is_empty());
        }
    }

    // ---------- prints ----------

    /// Opens a 25mm 10y RFQ for `secs` that one dealer never answers.
    fn open_rfq(sim: &mut Sim<ReplaySource>, secs: i64) -> u64 {
        let t = sim.t;
        sim.rfqs.open(
            Party::Client(0),
            ten(),
            Side::Buy,
            25,
            t,
            t.plus(secs * SimTime::SECOND),
            vec![Party::Player, Party::Dealer(1), Party::Dealer(2)],
            Bp8(1_000_000),
        )
    }

    // An RFQ the player was not sent is an unknown one, whatever is typed and whatever its
    // state: a refusal that depends on the price would tell its instrument and its side.
    #[test]
    fn an_rfq_of_others_is_unknown_to_the_player() {
        for stopped_out in [false, true] {
            for client in [Side::Buy, Side::Sell] {
                let (mut sim, i) = at_nine();
                let (t, mid) = (sim.t, sim.last_mid_bp8[i].round() as i64);
                let panel = vec![Party::Dealer(1), Party::Dealer(2)];
                let (end, limit) = (t.plus(60_000), Bp8(1_000_000));
                let id = sim
                    .rfqs
                    .open(Party::Client(0), ten(), client, 25, t, end, panel, limit);
                if stopped_out {
                    sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
                }
                for now in [t, end] {
                    sim.t = now;
                    for rfq_id in [id, id + 1] {
                        let unknown = Err(format!("unknown RFQ #{rfq_id}"));
                        for px in [-16_000, mid, 16_000] {
                            let px = Bp8(px);
                            assert_eq!(sim.command(Command::QuoteRfq { rfq_id, px }), unknown);
                        }
                        assert_eq!(sim.command(Command::PassRfq { rfq_id }), unknown);
                    }
                }
            }
        }
    }

    // 2.5 bp is a typo, and 25mm more are not allowed after a stop-out: a closed RFQ is closed
    // first.
    #[test]
    fn a_closed_rfq_says_so_before_anything_else() {
        for stopped_out in [false, true] {
            for passed in [false, true] {
                let (mut sim, _) = at_nine();
                let rfq_id = open_rfq(&mut sim, 60);
                if passed {
                    sim.command(Command::PassRfq { rfq_id }).unwrap();
                } else {
                    sim.t = sim.t.plus(60_000);
                }
                if stopped_out {
                    sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
                }
                let closed = Err(format!("RFQ #{rfq_id} is closed"));
                let px = Bp8(20);
                assert_eq!(sim.command(Command::QuoteRfq { rfq_id, px }), closed);
            }
        }
    }

    #[test]
    fn a_print_cancels_the_open_rfqs() {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(10, 59, 50), false);
        // One is due at the very second of the print: the print comes first.
        let (id, due) = (open_rfq(&mut sim, 30), open_rfq(&mut sim, 10));
        let quote = |rfq_id, px| Command::QuoteRfq {
            rfq_id,
            px: Bp8(px),
        };
        for rfq_id in [id, due] {
            sim.command(quote(rfq_id, 2_000)).unwrap();
        }
        sim.rfqs
            .quote(id, Party::Dealer(1), Bp8(1_990), sim.t)
            .unwrap();
        sim.take_events();
        sim.run_until(SimTime::from_hms(11, 0, 0), false);
        assert!(sim.rfq(id).is_none() && sim.rfq(due).is_none());
        assert!(sim.player_rfqs().is_empty());
        let after: Vec<Event> = sim
            .take_events()
            .into_iter()
            .map(|r| r.event)
            .skip_while(|e| !matches!(e, Event::MacroRelease(_)))
            .skip(1)
            .take(5)
            .collect();
        let me = Party::Player;
        let withdrawn = |rfq_id, by| Event::RfqWithdrawn { rfq_id, by };
        assert_eq!(
            after,
            [
                withdrawn(id, me),
                withdrawn(id, Party::Dealer(1)),
                withdrawn(due, me),
                Event::RfqNoTrade { rfq_id: id },
                Event::RfqNoTrade { rfq_id: due },
            ]
        );
        let reason = sim.command(quote(id, 2_001)).unwrap_err();
        assert!(reason.contains("cancelled by the client"), "{reason}");
        let reason = sim.command(Command::PassRfq { rfq_id: id }).unwrap_err();
        assert!(reason.contains("cancelled by the client"), "{reason}");
        sim.run_until(SimTime::from_hms(11, 0, 30), false);
        assert!(sim.player_book().trades().is_empty());
        // Each ended once.
        let ended = |r: &EventRecord| {
            matches!(r.event, Event::RfqNoTrade { rfq_id } | Event::RfqDone { rfq_id, .. }
                if rfq_id == id || rfq_id == due)
        };
        assert!(!sim.take_events().iter().any(ended));
    }

    #[test]
    fn the_screen_is_empty_around_the_flash_and_back_within_a_minute() {
        let mut sim = session(42);
        let dealers = |sim: &Sim<ReplaySource>| -> usize {
            (1..=3)
                .flat_map(|d| {
                    sim.books
                        .iter()
                        .map(move |b| b.orders_of(Party::Dealer(d)).len())
                })
                .sum()
        };
        sim.run_until(SimTime::from_hms(10, 58, 59), false);
        assert_eq!(dealers(&sim), 72);
        for t in [(10, 59, 0), (10, 59, 59), (11, 0, 0), (11, 0, 4)] {
            sim.run_until(SimTime::from_hms(t.0, t.1, t.2), false);
            assert_eq!(dealers(&sim), 0, "{t:?}");
        }
        sim.run_until(SimTime::from_hms(11, 1, 0), false);
        assert_eq!(dealers(&sim), 72);
        sim.run_until(SimTime::from_hms(11, 4, 59), false);
        let five = sim
            .pillar_of(Instrument::HicpZc(Tenor::years(5).unwrap()))
            .unwrap();
        let widest = |sim: &Sim<ReplaySource>| {
            let own = sim.books[five].orders_of(Party::Dealer(1));
            (own[1].px.0 - own[0].px.0, own[0].size_mm)
        };
        let (wide, half) = widest(&sim);
        sim.run_until(SimTime::from_hms(11, 5, 30), false);
        let (normal, full) = widest(&sim);
        assert!(
            wide >= normal + 6 && half == 12 && full == 25,
            "{wide} {normal} {half}"
        );
    }

    // ---------- dealers' cap ----------

    #[test]
    fn a_dealer_counts_its_open_quotes_in_its_cap() {
        // 100mm of 30y are 243k EUR/bp: no dealer can take two of them. The player never
        // answers, so both RFQs are open. Seed 1130 won 50 and 100 in 41 s that way.
        let (mut sim, _) = at_nine();
        let thirty = Instrument::HicpZc(Tenor::years(30).unwrap());
        let dealers: Vec<Party> = (1..=3).map(Party::Dealer).collect();
        let mut quoted: Vec<Vec<Party>> = Vec::new();
        for (instr, side) in [
            (thirty, Side::Buy),
            (thirty, Side::Buy),
            (thirty, Side::Sell),
            (ten(), Side::Buy),
        ] {
            sim.take_events();
            let mut panel = dealers.clone();
            panel.push(Party::Player);
            sim.apply_agent_actions(vec![Action::OpenRfq {
                client: Party::Client(1),
                instr,
                side,
                size_mm: 100,
                deadline: sim.t.plus(60 * SimTime::SECOND),
                panel,
                limit: Bp8(1_000_000),
            }]);
            let events = sim.take_events();
            quoted.push(
                events
                    .iter()
                    .filter_map(|r| match r.event {
                        Event::RfqQuote { by, .. } => Some(by),
                        _ => None,
                    })
                    .collect(),
            );
        }
        assert!(!quoted[0].is_empty(), "from flat it fits");
        let again: Vec<_> = quoted[1].iter().filter(|d| quoted[0].contains(d)).collect();
        assert!(again.is_empty(), "{again:?} quoted both");
        // The other side, and another tenor, are not in the way (one in ten passes anyway).
        assert!(quoted[2].len() >= 2 && quoted[3].len() >= 2, "{quoted:?}");
    }

    // ---------- stop-out ----------

    /// Long 25mm of 10y with orders, an RFQ quote and (if open) an interest live.
    fn armed(sim: &mut Sim<ReplaySource>) -> u64 {
        let i = sim.pillar_of(ten()).unwrap();
        sim.command(lift(25)).unwrap();
        let mid = sim.books[i].mid_bp8().unwrap() as i64;
        for side in [Side::Buy, Side::Sell] {
            sim.command(Command::Post {
                instr: ten(),
                side,
                px: Bp8(mid - side.sign() * 20),
                size_mm: 10,
            })
            .unwrap();
        }
        let id = open_rfq(sim, 60);
        sim.command(Command::QuoteRfq {
            rfq_id: id,
            px: Bp8(2_000),
        })
        .unwrap();
        id
    }

    #[test]
    fn the_stop_out_cancels_everything_the_player_has_live() {
        let mut sim = load(42, true);
        sim.run_until(SimTime::from_hms(8, 45, 0), false);
        let id = armed(&mut sim);
        sim.command(Command::Interest {
            instr: Instrument::HicpZc(Tenor::years(5).unwrap()),
            side: Side::Buy,
            size_mm: 10,
        })
        .unwrap();
        sim.take_events();
        sim.limits.cfg.stop_loss = 1.0;
        sim.run_until(SimTime::from_hms(8, 45, 1), false);
        assert!(sim.limits().stopped_out());
        assert!(sim.player_orders().is_empty());
        assert!(!sim.rfq(id).unwrap().quotes.contains_key(&Party::Player));
        assert!(sim.auction().unwrap().lines.iter().all(|l| l.own.is_none()));
        let events = sim.take_events();
        let count = |f: &dyn Fn(&Event) -> bool| events.iter().filter(|r| f(&r.event)).count();
        assert!(
            count(&|e| matches!(
                e,
                Event::RfqWithdrawn {
                    by: Party::Player,
                    ..
                }
            )) == 1
        );
        assert!(count(&|e| matches!(e, Event::AuctionPull { .. })) >= 1);
        assert!(count(&|e| matches!(e, Event::IdbCancel { .. })) >= 2);
        // Once: what is posted afterwards to reduce stays.
        let sell = Command::Post {
            instr: ten(),
            side: Side::Sell,
            px: Bp8(sim.mark_bp(ten()) as i64 * 8 + 40),
            size_mm: 25,
        };
        sim.command(sell).unwrap();
        sim.run_until(SimTime::from_hms(8, 46, 0), false);
        assert_eq!(sim.player_orders().len(), 1);
    }

    /// The limit and HoD messages among `events`.
    fn messages(events: &[EventRecord]) -> Vec<String> {
        events
            .iter()
            .filter_map(|r| match &r.event {
                Event::LimitStatus { limit, state, .. } => Some(format!("{limit} {state:?}")),
                Event::HodMessage { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_command_that_stops_the_player_out_is_the_last_free_one() {
        let (mut sim, _) = at_nine();
        let id = armed(&mut sim);
        sim.take_events();
        // Crossing the spread again loses more than that.
        sim.limits.cfg.stop_loss = 1.0;
        let t = sim.time();
        sim.command(lift(1)).unwrap();
        assert!(sim.limits().stopped_out());
        assert!(sim.player_orders().is_empty());
        assert!(!sim.rfq(id).unwrap().quotes.contains_key(&Party::Player));
        let events = sim.take_events();
        let stop = [
            "stop_loss Breach",
            "You're stopped out for the day. Reduce only from here.",
        ];
        assert_eq!(messages(&events), stop);
        assert!(events.iter().all(|r| r.t == t));
        // At the same time: refused, and said once.
        let bid = Command::Post {
            instr: ten(),
            side: Side::Buy,
            px: Bp8(1_000),
            size_mm: 1,
        };
        for cmd in [lift(1), bid] {
            assert_eq!(sim.command(cmd).unwrap_err(), "stopped out: reduce-only");
        }
        sim.run_until(t.plus(5_000), false);
        assert!(messages(&sim.take_events()).is_empty());
    }

    #[test]
    fn a_limit_breached_by_a_command_is_said_at_once_and_once() {
        let (mut sim, i) = at_nine();
        let px = best_offer(&sim, i);
        sim.post(Party::Dealer(2), ten(), Side::Sell, px, 400)
            .unwrap();
        sim.take_events();
        let cut = Command::Aggress {
            instr: ten(),
            side: Side::Sell,
            size_mm: 10,
        };
        sim.command(lift(150)).unwrap(); // 137k EUR/bp, 91% of the 10y bucket
        let warned = messages(&sim.take_events());
        assert_eq!(warned[0], "dv01_10y Warn");
        assert_eq!(warned.len(), 2, "{warned:?}");
        sim.command(cut).unwrap(); // still a warning
        sim.run_until(sim.time().plus(5_000), false);
        assert!(messages(&sim.take_events()).is_empty());
    }

    #[test]
    fn the_pre_flash_message_is_sent_once() {
        let mut sim = session(42);
        sim.run_until(SimTime::from_hms(10, 50, 0), false);
        let two = Instrument::HicpZc(Tenor::years(2).unwrap());
        let i = sim.pillar_of(two).unwrap();
        let px = best_offer(&sim, i);
        sim.post(Party::Dealer(2), two, Side::Sell, px, 200)
            .unwrap();
        sim.take_events();
        for _ in 0..2 {
            sim.command(Command::Aggress {
                instr: two,
                side: Side::Buy,
                size_mm: 80,
            })
            .unwrap();
        }
        let said = messages(&sim.take_events());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("Cut your front end"), "{said:?}");
        sim.run_until(SimTime::from_hms(10, 51, 0), false);
        assert!(messages(&sim.take_events()).is_empty());
    }

    #[test]
    fn reduce_only_counts_what_is_pending() {
        let mut sim = load(42, true);
        sim.run_until(SimTime::from_hms(8, 45, 0), false);
        sim.command(lift(25)).unwrap();
        let held = sim.player_book().position(ten());
        sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
        assert!(sim.limits().stopped_out());
        let far = Bp8(sim.books[sim.pillar_of(ten()).unwrap()].mid_bp8().unwrap() as i64 + 40);
        let offer = |size_mm| Command::Post {
            instr: ten(),
            side: Side::Sell,
            px: far,
            size_mm,
        };
        let int = |size_mm| Command::Interest {
            instr: ten(),
            side: Side::Sell,
            size_mm,
        };
        let refused =
            |r: Result<(), String>| assert_eq!(r.unwrap_err(), "stopped out: reduce-only");
        // Past flat: refused, although it would leave a smaller position than now.
        refused(sim.command(offer(held + 1)));
        sim.command(offer(held - 10)).unwrap();
        refused(sim.command(offer(11)));
        refused(sim.command(int(11)));
        sim.command(int(4)).unwrap();
        // A replacement frees what it replaces.
        sim.command(int(6)).unwrap();
        refused(sim.command(int(11)));
        refused(sim.command(offer(5)));
        refused(sim.command(Command::Aggress {
            instr: ten(),
            side: Side::Sell,
            size_mm: 5,
        }));
        // An RFQ quote is pending too, and may be requoted.
        let t = sim.t;
        let id = sim.rfqs.open(
            Party::Client(0),
            ten(),
            Side::Buy,
            4,
            t,
            t.plus(60_000),
            vec![Party::Player, Party::Dealer(1)],
            Bp8(1_000_000),
        );
        for px in [2_000, 1_999] {
            sim.command(Command::QuoteRfq {
                rfq_id: id,
                px: Bp8(px),
            })
            .unwrap();
        }
        refused(sim.command(offer(1)));
        sim.command(Command::PassRfq { rfq_id: id }).unwrap();
        sim.command(offer(4)).unwrap();
    }

    #[test]
    fn an_rfq_on_the_closing_step_ends_the_session() {
        let first = match session(42).run_until(SimTime::from_hms(23, 0, 0), true) {
            Stop::PlayerRfq(_) => {
                let mut s = session(42);
                s.run_until(SimTime::from_hms(23, 0, 0), true);
                s.time()
            }
            other => panic!("{other:?}"),
        };
        let mut sim = session(42);
        sim.cfg.end = first;
        assert_eq!(sim.run_until(first, true), Stop::End);
        assert!(sim.is_over());
        // Nothing can be journaled that a replay (which ends first) would reject.
        assert!(
            sim.command(Command::Aggress {
                instr: ten(),
                side: Side::Buy,
                size_mm: 10,
            })
            .is_err()
        );
        let events = sim.take_events();
        let ends = events
            .iter()
            .filter(|r| matches!(r.event, Event::SessionEnd))
            .count();
        assert_eq!(ends, 1);
    }

    #[test]
    fn attribution_of_a_played_morning_sums_to_the_pnl() {
        let (mut sim, i) = at_nine();
        win_rfq(&mut sim, i);
        sim.command(Command::Aggress {
            instr: Instrument::HicpZc(Tenor::years(7).unwrap()),
            side: Side::Buy,
            size_mm: 25,
        })
        .unwrap();
        sim.run_until(SimTime::from_hms(10, 0, 0), false);
        let a = infl_risk::attribute(
            sim.player_book(),
            sim.time(),
            |x| sim.mark_bp(x),
            |from, onto, q, dt| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, dt)
            },
        );
        // Sold 100mm at 250 bp against a mid near 208, then paid up for a
        // hedge in the 7y: new risk there, felt in the 10y.
        assert!(a.total.client_edge > 0.0 && a.total.bid_offer_paid < 0.0);
        assert!(a.total.own_impact.abs() > 1.0);
        assert!((a.total.total() - sim.player_pnl()).abs() < 1e-6);
    }
}

#[cfg(test)]
mod macro_tests {
    use super::*;
    use std::path::Path;

    fn day() -> Scenario {
        let dir = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scenarios/2026-03-03"
        ));
        Scenario::load(dir).unwrap()
    }

    /// The 3 March day with an EA PPI print of importance 2 at 14:00, `z` sd above its consensus.
    fn with_ppi(z: f64) -> Scenario {
        let mut s = day();
        let sd = MacroParams::default().sd(PrintKind::EaPpi);
        s.prints.push(infl_scenario::ScheduledPrint {
            time: SimTime::from_hms(14, 0, 0),
            reference_month: "2026-01".parse().unwrap(),
            source: "test".into(),
            print: infl_core::MacroPrint {
                id: "PPI".into(),
                kind: PrintKind::EaPpi,
                actual: 0.3 + sd * z,
                consensus: 0.3,
                prior: 0.3,
            },
            importance: 2,
            status: infl_scenario::macro_prints::Status::Synthetic,
        });
        s
    }

    use infl_market::MacroParams;

    #[test]
    fn informed_clients_get_the_flash_exactly_and_a_noisy_signal_of_a_macro_print() {
        let p = MarketParams::default();
        // The EA flash: its surprise, exactly, as before macro prints.
        let flash = known_prints(&day(), 1, &p);
        assert_eq!(flash.len(), 1);
        assert_eq!(
            flash[0],
            KnownPrint::flash(SimTime::from_hms(11, 0, 0), 1.9 - 1.7)
        );
        // A PPI print: 1 sd is 0.4·e^(−1/3)/70 pp EA-equivalent; the signal has correlation 0.5
        // with the surprise over seeds and surprises, leaned on 15 min ahead, chased 10 min.
        let sd = 0.4 * (-1.0_f64 / 3.0).exp() / 70.0;
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for seed in 1..=600_u64 {
            // Surprises of ±0.5, ±1.5 sd in turn: mean zero, sd ≈ 1.1.
            let z = [-1.5, -0.5, 0.5, 1.5][(seed % 4) as usize];
            let known = known_prints(&with_ppi(z), seed, &p);
            let ppi = known
                .iter()
                .find(|k| k.time == SimTime::from_hms(14, 0, 0))
                .unwrap();
            assert!((ppi.surprise - z * sd).abs() < 1e-12);
            assert!((ppi.threshold - 0.5 * sd).abs() < 1e-12);
            assert_eq!((ppi.lead_ms, ppi.chase_ms), (15 * 60_000, 10 * 60_000));
            xs.push(ppi.surprise);
            ys.push(ppi.signal);
        }
        let n = xs.len() as f64;
        let mean = |v: &[f64]| v.iter().sum::<f64>() / n;
        let (mx, my) = (mean(&xs), mean(&ys));
        let cov: f64 = xs
            .iter()
            .zip(&ys)
            .map(|(x, y)| (x - mx) * (y - my))
            .sum::<f64>()
            / n;
        let var = |v: &[f64], m: f64| v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / n;
        let corr = cov / (var(&xs, mx) * var(&ys, my)).sqrt();
        // The noise is set for a 1 sd surprise; these have sd √1.25: corr = 1.118/√(1.25+3) = 0.54.
        assert!((corr - 0.54).abs() < 0.08, "{corr}");
    }

    #[test]
    fn the_ea_signal_nets_only_the_national_flashes_already_out() {
        // The IT flash at 11:00, β_IT·s_IT = 0.229·(0.4/0.229) = +0.4 pp EA-equivalent, then the
        // EA flash of the same second, 1.9 vs 1.7: +0.2 pp raw, +0.2 − 0.4 = −0.2 pp net of IT.
        // At 10:30 IT is not out: the fund expects +0.2. After 11:00 the market has IT: −0.2.
        let p = MarketParams::default();
        let mut s = day();
        let eleven = SimTime::from_hms(11, 0, 0);
        let s_it = 0.4 / p.macro_prints.beta_it;
        s.prints.insert(
            0,
            infl_scenario::ScheduledPrint {
                time: eleven,
                reference_month: "2026-02".parse().unwrap(),
                source: "test".into(),
                print: infl_core::MacroPrint {
                    id: "IT".into(),
                    kind: PrintKind::ItHicpFlash,
                    actual: 1.5 + s_it,
                    consensus: 1.5,
                    prior: 1.5,
                },
                importance: 2,
                status: infl_scenario::macro_prints::Status::Synthetic,
            },
        );
        let known = known_prints(&s, 1, &p);
        let ea = known
            .iter()
            .find(|k| k.time == eleven && k.lead_ms == 45 * 60_000)
            .unwrap();
        assert!((ea.signal - 0.2).abs() < 1e-9, "{}", ea.signal);
        assert!((ea.signal_at(SimTime::from_hms(10, 30, 0)) - 0.2).abs() < 1e-9);
        assert!(
            (ea.signal_at(eleven) - 0.2).abs() < 1e-9,
            "IT is not out before 11:00:00"
        );
        let after = ea.signal_at(SimTime(eleven.0 + 1));
        assert!((after + 0.2).abs() < 1e-9, "{after}");
        assert!(
            (ea.surprise + 0.2).abs() < 1e-9,
            "chased net of IT: {}",
            ea.surprise
        );
    }
}
