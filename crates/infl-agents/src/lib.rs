//! Agent-based market participants: archetypes, mandates, decision rules, intent log.
//!
//! Agents see the latent fair curve (they *are* the market) and the IDB top of book; or, when
//! quotes make the market, each has its own opinion (`opinion`) and there is no fair.
//! They return [`Action`]s; the simulator applies them to the venues in order and reports
//! back acks and fills. Every number here is a v1 placeholder (PLAN.md Q1, Q2, Q10).

pub mod auction;
pub mod bank;
pub mod belief;
mod budget;
pub mod client;
pub mod dealer;
pub mod fly;
pub mod fr;
pub mod opinion;
pub mod params;
pub mod platform;
pub mod policy;
pub mod seen;
pub mod spread;
pub mod trader;
pub mod voice;

use belief::{Beliefs, Grid};
use infl_core::{
    Bp8, BrokerId, Event, FlyId, Instrument, Party, PlatformLine, Side, SimTime, SpreadId, Tenor,
    Window, rng::stream_seed,
};
use infl_market::MarketParams;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use seen::Screen;
use trader::Trader;

pub use bank::{FlowMix, Seat, Temperament};
pub use client::{Archetype, Client};
pub use dealer::Dealer;
pub use fly::FlySeen;
pub use opinion::{Colour, Opinion};
pub use platform::{AxeSeen, OtherLine, PlatformSeen, WindowLine};
pub use spread::SpreadSeen;
pub use voice::{CheckSeen, ColourSeen, ShowSeen, WorkupSeen};

/// Best (price, size) on the IDB, if any.
pub type Top = Option<(Bp8, i64)>;

/// What agents can see at a step.
#[derive(Clone, Debug)]
pub struct MarketView<'a> {
    pub t: SimTime,
    pub pillars: &'a [Tenor],
    /// Latent fair per pillar, bp. When quotes make the market there is none: the public
    /// composite, which nobody values anything by.
    pub fair_bp: &'a [f64],
    /// Opening fair per pillar, bp.
    pub open_bp: &'a [f64],
    /// IDB best (bid, offer) per pillar.
    pub best: &'a [(Top, Top)],
    /// EUR/bp per mm, per pillar.
    pub pv01: &'a [f64],
    pub brent: Option<f64>,
    /// The open auction, if any.
    pub auction: Option<AuctionSeen<'a>>,
    /// The listed spreads, none if the broker does not quote them.
    pub spreads: &'a [SpreadId],
}

/// One instrument of the open auction, as everyone sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeenLine {
    pub frozen_mid: Bp8,
    pub flashing: bool,
}

/// What everyone sees of the open auction: the frozen mids and which instruments flash,
/// never the side, the size, the owner or the number of the interests behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AuctionSeen<'a> {
    pub session_id: u64,
    /// Per pillar; `None` if the instrument is not in the auction.
    pub lines: &'a [Option<SeenLine>],
}

impl MarketView<'_> {
    pub fn index_of(&self, years: u32) -> Option<usize> {
        self.pillars.iter().position(|t| t.n_years() == years)
    }
}

/// An agent decision, applied by the simulator in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    OpenRfq {
        client: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        deadline: SimTime,
        panel: Vec<Party>,
        limit: Bp8,
    },
    QuoteRfq {
        rfq_id: u64,
        by: Party,
        px: Bp8,
    },
    PassRfq {
        rfq_id: u64,
        by: Party,
    },
    Post {
        by: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    Cancel {
        by: Party,
        order_id: u64,
    },
    /// Trade at the best price, unless it is worse than `limit`.
    Aggress {
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    },
    /// Post an order on a spread (cancelled like any other).
    PostSpread {
        by: Party,
        spread: SpreadId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Trade a spread at its best price, unless it is worse than `limit`.
    AggressSpread {
        by: Party,
        spread: SpreadId,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    },
    /// Post an auction interest.
    Interest {
        by: Party,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    },
    /// Pull one's auction interest.
    PullInterest {
        by: Party,
        instr: Instrument,
    },
    /// Accept the invitation to a platform.
    JoinPlatform {
        by: Party,
        platform_id: u64,
    },
    /// Post an interest on a platform.
    PlatformInterest {
        by: Party,
        platform_id: u64,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    },
    PullPlatform {
        by: Party,
        platform_id: u64,
        line: PlatformLine,
    },
    /// Ask about an axe: deal at its price, or a price if it has none.
    Enquire {
        by: Party,
        axe_id: u64,
        size_mm: i64,
        px: Option<Bp8>,
    },
    /// Give a price to a broker.
    Show {
        by: Party,
        broker: BrokerId,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Answer a check of one's order: deal, or repeat.
    AnswerCheck {
        by: Party,
        check_id: u64,
        deal: bool,
    },
    /// Answer a repeat: spin, or private.
    ReplyShow {
        by: Party,
        show_id: u64,
        spin: bool,
    },
    /// Take back a price given to a broker.
    WithdrawShow {
        by: Party,
        show_id: u64,
    },
    Intent {
        agent: Party,
        archetype: String,
        informed: bool,
        text: String,
    },
    /// Ask a broker what is going on in a tenor.
    AskColour {
        by: Party,
        broker: BrokerId,
        instr: Instrument,
    },
    /// In a work-up: that much more on one's turn, or no (what one still wants there is off).
    Workup {
        by: Party,
        workup_id: u64,
        want: Option<(Side, i64)>,
    },
    /// Post an order on a fly (cancelled like any other).
    PostFly {
        by: Party,
        fly: FlyId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    },
    /// Trade a fly at its best price, unless it is worse than `limit`.
    AggressFly {
        by: Party,
        fly: FlyId,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    },
}

/// A scheduled release that informed agents may anticipate.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownPrint {
    pub time: SimTime,
    /// Headline surprise, EA-equivalent pp: what the other macro funds chase after it.
    pub surprise: f64,
    /// What the informed fund expects of it before any of `nets` is out, same unit: the raw
    /// surprise for the EA flash, a noisy signal of it for a macro print.
    pub signal: f64,
    /// The EA flash only: the EA-equivalent surprises (time, pp) of the national flashes it is
    /// judged net of; the signal drops each once it is public ([`KnownPrint::signal_at`]).
    pub nets: Vec<(SimTime, f64)>,
    /// The informed fund leans from this long before, the others chase for this long after, ms.
    pub lead_ms: i64,
    pub chase_ms: i64,
    /// A signal or a surprise smaller than this says nothing, pp.
    pub threshold: f64,
}

impl KnownPrint {
    /// The EA flash headline: known exactly 45 min ahead, chased 30 min, beyond 0.05 pp.
    pub fn flash(time: SimTime, surprise: f64) -> Self {
        Self {
            time,
            surprise,
            signal: surprise,
            lead_ms: 45 * 60_000,
            chase_ms: 30 * 60_000,
            threshold: 0.05,
            nets: Vec::new(),
        }
    }

    /// What the informed fund expects at `t`: the signal less the national flashes out before
    /// `t` (the market has them), never one still to come.
    pub fn signal_at(&self, t: SimTime) -> f64 {
        self.nets
            .iter()
            .filter(|(at, _)| *at < t)
            .fold(self.signal, |s, (_, n)| s - n)
    }
}

/// The agent population.
#[derive(Clone, Debug)]
pub struct Agents {
    pub dealers: Vec<Dealer>,
    pub clients: Vec<Client>,
}

impl Agents {
    /// Default population: 3 dealers and 8 clients across the 5 archetypes. The dealers step
    /// away around each of `releases` (one per time, with its window); the clients know `prints`.
    pub fn default_population(
        seed: u64,
        n_pillars: usize,
        releases: &[(SimTime, Window)],
        prints: &[KnownPrint],
    ) -> Self {
        let rng = |name: String| ChaCha8Rng::seed_from_u64(stream_seed(seed, &name));
        let dealers = (1..=3)
            .map(|i| dealer(seed, i, n_pillars, releases))
            .collect();
        let specs = [
            (1, Archetype::Ldi, false),
            (2, Archetype::Ldi, false),
            (3, Archetype::Insurer, false),
            (4, Archetype::Insurer, false),
            (5, Archetype::MacroHf, true),
            (6, Archetype::MacroHf, false),
            (7, Archetype::RvHf, false),
            (8, Archetype::Corporate, false),
        ];
        let clients = specs
            .iter()
            .map(|(id, a, informed)| {
                Client::new(
                    *id,
                    *a,
                    *informed,
                    prints.to_vec(),
                    rng(format!("client/{id}")),
                )
            })
            .collect();
        Self { dealers, clients }
    }

    /// The dealers are the traders of named banks, in order, and clients ask banks by their
    /// flow. `player`: the flow of the player's bank.
    pub fn seat_banks(
        &mut self,
        seed: u64,
        player: FlowMix,
        banks: &[(Seat, FlowMix)],
        grid: &Grid,
        open: SimTime,
    ) {
        let first = self.dealers.first();
        let releases = first.map(Dealer::releases).unwrap_or_default();
        let n_pillars = first.map_or(0, |d| d.inventory().len());
        self.dealers = (1u8..)
            .zip(banks)
            .map(|(i, (seat, _))| {
                let mut d = dealer(seed, i, n_pillars, &releases);
                let me = d.party();
                let n = banks.len() as u8;
                let all = std::iter::once(Party::Player).chain((1..=n).map(Party::Dealer));
                let others: Vec<Party> = all.filter(|p| *p != me).collect();
                let grid = grid.clone();
                let trader = Trader::new(me, &others, seat.clone(), grid, bank::BELIEF, open);
                // Its time-to-print feature counts the prints that move the market.
                let moving: Vec<SimTime> = releases
                    .iter()
                    .filter(|(_, w)| w.importance >= 2)
                    .map(|(t, _)| *t)
                    .collect();
                d.seat(trader.with_prints(&moving));
                d
            })
            .collect();
        // Linker asset-swap supply, only with named banks: after the other clients, with its
        // own stream, so theirs are unchanged.
        let id = self.clients.iter().map(|c| c.id()).max().unwrap_or(0) + 1;
        let rng = ChaCha8Rng::seed_from_u64(stream_seed(seed, "client/supply"));
        self.clients.push(Client::supply(id, rng));
        for c in &mut self.clients {
            let dealers = (1u8..).zip(banks);
            let asks = dealers.map(|(i, (_, flow))| (Party::Dealer(i), flow.of(c.archetype)));
            let player = (Party::Player, player.of(c.archetype));
            c.asks(std::iter::once(player).chain(asks).collect());
        }
    }

    /// Something happened: the traders of the banks see what they can of it.
    pub fn on_event(&mut self, t: SimTime, event: &Event) {
        for d in &mut self.dealers {
            d.on_event(t, event);
        }
        for c in &mut self.clients {
            c.on_event(t, event);
        }
    }

    /// Quotes make the market: every dealer and client has its own opinion of the curve, from
    /// now on. `lines`: tenor, EUR/bp per mm and opening level in bp, by pillar.
    pub fn opine(&mut self, seed: u64, t: SimTime, lines: &[(Tenor, f64, f64)]) {
        let opinion = |who: Party, name: String| {
            let rng = ChaCha8Rng::seed_from_u64(stream_seed(seed, &name));
            Opinion::new(who, lines, MarketParams::default(), t, rng)
        };
        for (i, d) in self.dealers.iter_mut().enumerate() {
            d.opine(opinion(d.party(), format!("opinion/dealer/{}", i + 1)));
        }
        for c in &mut self.clients {
            let who = c.party();
            c.opine(opinion(who, format!("opinion/{who}")));
        }
    }

    /// Time passes, and everyone looks at the composite (bp by pillar).
    pub fn look(&mut self, t: SimTime, composite_bp: &[f64]) {
        for d in &mut self.dealers {
            d.look(t, composite_bp);
        }
        for c in &mut self.clients {
            c.look(t, composite_bp);
        }
    }

    /// Changes a dealer's private view, for tests.
    #[doc(hidden)]
    pub fn nudge(&mut self, who: Party, bp: f64) {
        if let Some(d) = self.dealer_mut(who) {
            d.nudge(bp);
        }
    }

    /// The dealers' opinions, hidden during a session; none when there is a fair.
    pub fn opinions(&self) -> impl Iterator<Item = &Opinion> {
        self.dealers.iter().filter_map(Dealer::opinion)
    }

    /// The clients' opinions, hidden during a session; none when there is a fair.
    pub fn client_opinions(&self) -> impl Iterator<Item = &Opinion> {
        self.clients.iter().filter_map(Client::opinion)
    }

    /// The trader of a bank acts on the screen of others.
    pub fn on_screen(&mut self, who: Party, screen: &Screen) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealers.iter_mut().find(|d| d.party() == who) {
            d.on_screen(screen, &mut out);
        }
        out
    }

    /// The trader of the bank of dealer `who` runs `policy` instead of its temperament. False if
    /// `who` has no bank.
    pub fn set_policy(&mut self, who: Party, policy: std::sync::Arc<dyn policy::Policy>) -> bool {
        self.dealer_mut(who).is_some_and(|d| d.set_policy(policy))
    }

    /// What the policy of the trader of `who` last set, if it has a bank.
    pub fn knobs(&self, who: Party) -> Option<policy::Knobs> {
        let dealer = self.dealers.iter().find(|d| d.party() == who)?;
        dealer.knobs()
    }

    /// What the trader of a bank believes; never shown during a session.
    pub fn beliefs(&self, who: Party) -> Option<&Beliefs> {
        let dealer = self.dealers.iter().find(|d| d.party() == who)?;
        dealer.beliefs()
    }

    fn dealer_mut(&mut self, who: Party) -> Option<&mut Dealer> {
        self.dealers.iter_mut().find(|d| d.party() == who)
    }

    /// Per-step decisions: dealers first (requote, hedge), then clients (new flow).
    pub fn on_step(&mut self, view: &MarketView, dt_ms: i64) -> Vec<Action> {
        let mut out = Vec::new();
        for d in &mut self.dealers {
            d.on_step(view, dt_ms, &mut out);
        }
        for c in &mut self.clients {
            c.on_step(view, dt_ms, &mut out);
        }
        out
    }

    /// One dealer quotes the spreads, after everyone has acted on the outrights of the step.
    /// `view` and `seen`: as they are now.
    pub fn on_spreads(
        &mut self,
        who: Party,
        view: &MarketView,
        seen: &[SpreadSeen],
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_spreads(view, seen, &mut out);
        }
        out
    }

    /// The broker quotes these flies: the dealers count them in their budgets.
    pub fn set_flies(&mut self, flies: &[FlyId]) {
        for d in &mut self.dealers {
            d.set_flies(flies);
        }
    }

    /// One dealer quotes the flies, after everyone has acted on the outrights and the spreads of
    /// the step. `view` and `seen`: as they are now.
    pub fn on_flies(&mut self, who: Party, view: &MarketView, seen: &[FlySeen]) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_flies(view, seen, &mut out);
        }
        out
    }

    /// One dealer acts at the brokers, after everyone has acted on the outrights of the step.
    /// `view`, the `checks` of its orders and its `shows`: as they are now.
    pub fn on_voice(
        &mut self,
        who: Party,
        view: &MarketView,
        dt_ms: i64,
        checks: &[CheckSeen],
        shows: &[ShowSeen],
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_voice(view, dt_ms, checks, shows, &mut out);
        }
        out
    }

    // ---------- brokers' colour and work-ups ----------

    /// The dealers ask the brokers for colour, by temperament, and take part in work-ups.
    pub fn start_talking(&mut self, seed: u64) {
        for d in &mut self.dealers {
            let Party::Dealer(id) = d.party() else {
                continue;
            };
            let rng = ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("colour/dealer/{id}")));
            let eagerness = d.eagerness();
            if let Some(v) = d.voice_mut() {
                v.talk(eagerness, rng);
            }
        }
    }

    /// The work-ups in which `who` is called, as they are when it acts at the brokers.
    pub fn on_workups(&mut self, who: Party, workups: Vec<WorkupSeen>) {
        if let Some(v) = self.dealer_mut(who).and_then(Dealer::voice_mut) {
            v.hear(workups);
        }
    }

    /// A broker tells `who` what it asked.
    pub fn on_colour(&mut self, who: Party, pillar: usize, seen: &ColourSeen) {
        if let Some(d) = self.dealer_mut(who) {
            d.on_colour(pillar, seen);
        }
    }

    /// One dealer acts on the platforms and the board. `view`, the `platforms` it knows of and
    /// the `axes` of others: as they are now.
    pub fn on_platforms(
        &mut self,
        who: Party,
        view: &MarketView,
        dt_ms: i64,
        platforms: &[PlatformSeen],
        axes: &[AxeSeen],
        others: &[OtherLine],
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_platforms(view, dt_ms, platforms, axes, others, &mut out);
        }
        out
    }

    /// `who` asked for a price and has it: does it do `side` there, for that size?
    pub fn takes_quote(
        &self,
        who: Party,
        view: &MarketView,
        instr: Instrument,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> bool {
        let dealer = self.dealers.iter().find(|d| d.party() == who);
        dealer.is_some_and(|d| d.takes_quote(view, instr, side, px, size_mm))
    }

    /// A broker is about to open a price of `who`: what it does first.
    pub fn on_opened(
        &mut self,
        who: Party,
        instr: Instrument,
        side: Side,
        px: Bp8,
        t: SimTime,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_opened(instr, side, px, t, &mut out);
        }
        out
    }

    /// Dealers in the panel answer a new RFQ. `panel`: who, and what its other open quotes
    /// could make it trade on the same side of `instr`, EUR mm.
    #[allow(clippy::too_many_arguments)]
    pub fn on_rfq(
        &mut self,
        view: &MarketView,
        rfq_id: u64,
        instr: Instrument,
        client_side: Side,
        size_mm: i64,
        panel: &[(Party, i64)],
    ) -> Vec<Action> {
        let mut out = Vec::new();
        for d in &mut self.dealers {
            let Some((_, quoted_mm)) = panel.iter().find(|(who, _)| *who == d.party()) else {
                continue;
            };
            d.on_rfq(
                view,
                rfq_id,
                instr,
                client_side,
                size_mm,
                *quoted_mm,
                &mut out,
            );
        }
        out
    }

    /// Human label of a party: archetype for clients.
    pub fn label(&self, who: Party) -> String {
        match who {
            Party::Client(id) => self
                .clients
                .iter()
                .find(|c| c.party() == who)
                .map(|c| format!("{} #{id}", c.archetype.name()))
                .unwrap_or_else(|| who.to_string()),
            _ => who.to_string(),
        }
    }

    /// A resting order was accepted by the IDB.
    pub fn on_order_ack(
        &mut self,
        by: Party,
        instr: Instrument,
        side: Side,
        order_id: u64,
        px: Bp8,
    ) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_order_ack(instr, side, order_id, px);
        }
    }

    /// A resting spread order was accepted.
    pub fn on_spread_ack(
        &mut self,
        by: Party,
        spread: SpreadId,
        side: Side,
        order_id: u64,
        px: Bp8,
    ) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_spread_ack(spread, side, order_id, px);
        }
    }

    /// A resting fly order was accepted.
    pub fn on_fly_ack(&mut self, by: Party, fly: FlyId, side: Side, order_id: u64, px: Bp8) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_fly_ack(fly, side, order_id, px);
        }
    }

    /// An order left the book (filled or cancelled).
    pub fn on_order_closed(&mut self, by: Party, order_id: u64) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_order_closed(order_id);
        }
    }

    /// The resting order `filled` of `who` traded `legs` (instrument, side of `who`, EUR mm):
    /// what it does at once about its other orders that would add to the same risk. `size_mm`:
    /// of a resting order.
    pub fn on_passive_fill(
        &mut self,
        who: Party,
        filled: u64,
        legs: &[(Instrument, Side, i64)],
        size_mm: impl Fn(u64) -> i64,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(d) = self.dealer_mut(who) {
            d.on_passive_fill(filled, legs, size_mm, &mut out);
        }
        out
    }

    /// `who` traded `size` on `side`.
    pub fn on_fill(&mut self, who: Party, pillar: usize, side: Side, size_mm: i64) {
        if let Some(d) = self.dealer_mut(who) {
            d.on_fill(pillar, side, size_mm);
        }
    }

    /// An auction interest was accepted; its fills, if any, are reported next.
    pub fn on_interest_ack(&mut self, by: Party, pillar: usize, side: Side, size_mm: i64) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_interest_ack(pillar, side, size_mm);
        }
    }

    /// An auction interest was pulled.
    pub fn on_interest_pulled(&mut self, by: Party, pillar: usize, t: SimTime) {
        if let Some(d) = self.dealer_mut(by) {
            d.on_interest_pulled(pillar, t);
        }
    }

    /// `who` traded `size` on `side` in an auction.
    pub fn on_auction_fill(
        &mut self,
        who: Party,
        pillar: usize,
        side: Side,
        size_mm: i64,
        t: SimTime,
    ) {
        if let Some(d) = self.dealer_mut(who) {
            d.on_auction_fill(pillar, side, size_mm, t);
        }
    }
}

/// Dealer `i` with its random streams.
fn dealer(seed: u64, i: u8, n_pillars: usize, releases: &[(SimTime, Window)]) -> Dealer {
    let rng =
        |what: &str| ChaCha8Rng::seed_from_u64(stream_seed(seed, &format!("{what}dealer/{i}")));
    let (own, auction, spread) = (rng(""), rng("auction/"), rng("spread/"));
    let mut print = rng("print/");
    let voice = rng("voice/");
    let platform = rng("platform/");
    let fly = rng("fly/");
    Dealer::new(i, n_pillars, own, auction, releases, &mut print, spread)
        .with_voice(voice)
        .with_platforms(platform)
        .with_flies(fly)
}

/// Rounds a bp level down to the tick grid.
pub fn floor_tick(bp: f64) -> Bp8 {
    Bp8((bp * 8.0).floor() as i64)
}

/// Rounds a bp level up to the tick grid.
pub fn ceil_tick(bp: f64) -> Bp8 {
    Bp8((bp * 8.0).ceil() as i64)
}
