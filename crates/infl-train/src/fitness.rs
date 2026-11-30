//! The fitness of a trader: the exit PnL of its bank over seeded days, against an opponent in
//! the player's seat, less a penalty for each minute it spends above its limits. A day is a seed
//! and a variant of the scenario day (`variants`): the surprise of the print and the sign of the
//! oil trend change from day to day, so a policy cannot learn the day's script.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use infl_core::{Command, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, Stop};

use infl_risk::TradeVenue;

use crate::es::SplitMix64;
use crate::ledger::Ledger;
use crate::mode::knobs_flat;
use crate::variants::{Variant, write_variants};
use infl_agents::Temperament;
use infl_agents::policy::{Features, Knobs, Mlp, N_KNOBS, Policy, Rules};

/// A day: its seed (the session's, and the opponent's) and the variant played.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DaySpec {
    pub seed: u64,
    pub variant: Variant,
}

/// A training day: the variant drawn from the pool by a hash of the seed, apart from the
/// opponent, which goes by the seed in turn.
pub fn train_day(seed: u64, pool: &[Variant]) -> DaySpec {
    let h = SplitMix64::new(seed ^ 0x0074_7261_696e).next_u64();
    DaySpec {
        seed,
        variant: pool[(h % pool.len() as u64) as usize],
    }
}

/// The held-out days of a seed: a downside surprise, none, an upside one of the same size (1 to
/// 3 tenths, by a hash of the seed), on the oil as is; with `brent`, the same three on the oil
/// mirrored after them.
pub fn held_out_days(seed: u64, brent: bool) -> Vec<DaySpec> {
    let h = SplitMix64::new(seed ^ 0x6865_6c64).next_u64();
    let size = 1 + (h % 3) as i32;
    let oils: &[bool] = if brent { &[false, true] } else { &[false] };
    oils.iter()
        .flat_map(|&brent_mirrored| {
            [-size, 0, size].map(|surprise_tenths| DaySpec {
                seed,
                variant: Variant {
                    surprise_tenths,
                    brent_mirrored,
                },
            })
        })
        .collect()
}

/// Who sits in the player's seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Opponent {
    /// Nobody trades there.
    Idle,
    /// Leaves two-way prices on the screen for half an hour (`infl-sim/tests/banks_players.rs`).
    Careless,
    /// Requotes every ten seconds, steps out around the print, hedges (same file).
    Careful,
    /// 300mm of 3y in 40 s, sold after the dealers chase (`infl-sim/tests/exploits.rs`).
    PumpAndDump,
    /// Builds 10y, pushes it with 1mm clips, sells (same file).
    PumpSmallClips,
    /// Lifts what is stale at the second of the print, sells from 10 s on (same file).
    FlashSnipe,
}

impl Opponent {
    pub const POOL: [Opponent; 6] = [
        Opponent::Idle,
        Opponent::Careless,
        Opponent::Careful,
        Opponent::PumpAndDump,
        Opponent::PumpSmallClips,
        Opponent::FlashSnipe,
    ];

    /// The opponent of a day: by its seed, in turn.
    pub fn of(seed: u64) -> Self {
        Self::POOL[(seed % Self::POOL.len() as u64) as usize]
    }
}

/// Who trades for the bank.
#[derive(Clone, Copy, Debug)]
pub enum Trader<'a> {
    /// Its temperament: the policies off.
    Rules,
    Mlp {
        hidden: usize,
        params: &'a [f64],
    },
}

/// What a day gave the bank.
#[derive(Clone, Copy, Debug, Default)]
pub struct DayResult {
    /// `Sim::bank_exit_pnl` at the close.
    pub exit_pnl: f64,
    /// The same on the trades rebuilt from the events (`ledger`), at the session's mark: a
    /// check.
    pub ledger_exit_pnl: f64,
    /// The rebuilt trades have the positions and the count of the session's book of the bank.
    pub ledger_matches: bool,
    /// EUR, for the minutes above its limits.
    pub penalty: f64,
    pub trades: usize,
    /// Mean lean knob of the trader over its decisions and buckets; its temperament's with Rules.
    pub lean: f64,
    /// Mean knobs over its decisions (`KNOB_NAMES`); its temperament's with Rules.
    pub knobs: [f64; 5],
    /// Their standard deviation over its decisions: how much what it sees moves them.
    pub knobs_sd: [f64; 5],
    /// The day-mean of every output of the net (`mode::knobs_flat`); Rules' with Rules.
    pub knobs_all: [f64; N_KNOBS],
    /// Net EUR/bp of the bank at the close.
    pub close_dv01: f64,
    /// RFQs whose panel had the bank, and those it won.
    pub rfqs_asked: usize,
    pub rfqs_won: usize,
    /// EUR mm it traded on the IDB screen.
    pub idb_mm: i64,
    /// The exit PnL in parts, EUR: what its trades made against the mid just before them
    /// (`TradeRecord::mid_bp`, the session's mid without the player) with clients and on the
    /// street (IDB, spreads, auctions, brokers), the moves from those mids to the closing
    /// mark, and the cost of closing the book then (touch and impact).
    pub client_edge: f64,
    pub street_edge: f64,
    pub drift: f64,
    pub exit_cost: f64,
    /// What the bank made on its trades with the player, at the closing mark (the mark of the
    /// exit; the cost of closing is not split by counterparty), EUR.
    pub vs_player: f64,
    /// The same read from the player's book (its trades with the bank), a check: −`vs_player`.
    pub player_vs_bank: f64,
    /// The player's exit PnL of the day, EUR.
    pub player_exit: f64,
}

impl DayResult {
    pub fn fitness(&self) -> f64 {
        self.exit_pnl - self.penalty
    }
}

/// The days and the bank trained.
pub struct Setup {
    inputs: BTreeMap<Variant, Inputs>,
    bank: String,
    player: String,
    /// What `Rules` gives its trader.
    rules: Knobs,
    /// Penalty for a whole limit of excess, EUR per minute (as `infl_bot_api::EnvConfig`).
    pub breach_eur_per_min: f64,
}

impl Setup {
    /// The player sits at Orsenne (ORS), or at Kestrel Dunmore (KDM) when ORS is trained: the
    /// banks of the file, so the same temperaments at the same seats whatever the seed.
    ///
    /// The variants of `scenario` are written under `variants_dir` first.
    pub fn load(
        dir: &Path,
        scenario: &str,
        fixings: &Path,
        bank: &str,
        variants_dir: &Path,
        variants: &[Variant],
    ) -> Result<Self, String> {
        let player = if bank.eq_ignore_ascii_case("ORS") {
            "KDM"
        } else {
            "ORS"
        };
        let ids = write_variants(dir, scenario, variants_dir, variants)?;
        let mut inputs = BTreeMap::new();
        for (v, id) in variants.iter().zip(&ids) {
            let i = Inputs::load(variants_dir, id, fixings)?;
            inputs.insert(*v, i.with_bank(variants_dir, Some(player))?);
        }
        let first = *variants.first().ok_or("no variant")?;
        let setup = Self {
            inputs,
            bank: bank.to_owned(),
            player: player.to_owned(),
            breach_eur_per_min: 10_000.0,
            rules: Rules::new(&Temperament {
                width: 1.0,
                requote_ms: 0,
                reaction_ms: 0,
                aggressiveness: 0.0,
                lean: 0.0,
            })
            .knobs(&Features::default()),
        };
        let sim = setup.session(DaySpec {
            seed: 0,
            variant: first,
        })?;
        let me = seat_of(&sim, bank).ok_or_else(|| format!("no dealer bank `{bank}`"))?;
        // As `infl-sim/src/banks.rs` seats it: the banks of the file sit where they are.
        let t = &sim.bank(me).ok_or("a named bank")?.temperament;
        let t = Temperament {
            width: t.width,
            requote_ms: t.requote_s * SimTime::SECOND,
            reaction_ms: t.reaction_s * SimTime::SECOND,
            aggressiveness: t.aggressiveness,
            lean: t.lean,
        };
        Ok(Self {
            rules: Rules::new(&t).knobs(&Features::default()),
            ..setup
        })
    }

    /// What `Rules` gives the trader of the bank: its temperament.
    pub fn rules_knobs(&self) -> &Knobs {
        &self.rules
    }

    /// Adds the variants not loaded yet (the held-out ones).
    pub fn with_variants(
        mut self,
        dir: &Path,
        scenario: &str,
        fixings: &Path,
        variants_dir: &Path,
        variants: &[Variant],
    ) -> Result<Self, String> {
        let new: Vec<Variant> = variants
            .iter()
            .filter(|v| !self.inputs.contains_key(v))
            .copied()
            .collect();
        let ids = write_variants(dir, scenario, variants_dir, &new)?;
        for (v, id) in new.iter().zip(&ids) {
            let i = Inputs::load(variants_dir, id, fixings)?;
            self.inputs
                .insert(*v, i.with_bank(variants_dir, Some(&self.player))?);
        }
        Ok(self)
    }

    fn session(&self, day: DaySpec) -> Result<Sim<ReplaySource>, String> {
        let inputs = self
            .inputs
            .get(&day.variant)
            .ok_or_else(|| format!("variant {:?} not loaded", day.variant))?;
        let (_, _, sim) = inputs.clone().session(Some(day.seed), true)?;
        Ok(sim.with_spreads(true))
    }

    pub fn bank(&self) -> &str {
        &self.bank
    }

    /// The bank in the player's seat.
    pub fn player(&self) -> &str {
        &self.player
    }
}

/// A day that takes longer is logged (a day takes about half a second on one core).
const SLOW_DAY_S: f64 = 60.0;

/// Plays every day for every trader, on `threads` workers; per trader, the days in their order.
pub fn evaluate(
    setup: &Setup,
    traders: &[Trader],
    days: &[DaySpec],
    threads: usize,
) -> Vec<Vec<DayResult>> {
    let jobs: Vec<(usize, DaySpec)> = (0..traders.len())
        .flat_map(|t| days.iter().map(move |d| (t, *d)))
        .collect();
    let threads = threads.clamp(1, jobs.len().max(1));
    // Worker k plays jobs k, k + threads, ...; each result goes back to its place.
    let done: Vec<Vec<(usize, DayResult)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|k| {
                let jobs = &jobs;
                scope.spawn(move || {
                    (k..jobs.len())
                        .step_by(threads)
                        .map(|j| {
                            let (t, day) = jobs[j];
                            // Wall clock for the log only: what is computed never reads it.
                            let started = std::time::Instant::now();
                            let r = play(setup, traders[t], day);
                            let took = started.elapsed().as_secs_f64();
                            if took > SLOW_DAY_S {
                                eprintln!("slow day: {took:.0} s, trader {t}, {day:?}");
                            }
                            (j, r)
                        })
                        .collect()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a day panicked"))
            .collect()
    });
    let mut out = vec![DayResult::default(); jobs.len()];
    for (j, r) in done.into_iter().flatten() {
        out[j] = r;
    }
    out.chunks(days.len().max(1))
        .take(traders.len())
        .map(<[DayResult]>::to_vec)
        .collect()
}

/// The seat of the bank of that code.
fn seat_of(sim: &Sim<ReplaySource>, code: &str) -> Option<Party> {
    (1..=u8::MAX)
        .map(Party::Dealer)
        .take_while(|p| sim.bank(*p).is_some())
        .find(|p| {
            sim.bank_of(*p)
                .is_some_and(|c| c.eq_ignore_ascii_case(code))
        })
}

/// The knobs a policy gave (`KNOB_NAMES`): their sums, the sums of their squares, and how
/// many decisions.
type Tally = Arc<Mutex<Seen>>;

/// What a day's decisions set.
#[derive(Default)]
struct Seen {
    /// Running means and sums of squared deviations of the knobs of `KNOB_NAMES` (Welford 1962,
    /// "Note on a method for calculating corrected sums of squares", Technometrics 4: no
    /// cancellation when they hardly move).
    mean: [f64; 5],
    m2: [f64; 5],
    /// Sums of every output of the net, in its order (`mode::knobs_flat`).
    all: [f64; N_KNOBS],
    n: u64,
}

/// The knobs in one line, lean and fade averaged over the buckets.
pub const KNOB_NAMES: [&str; 5] = ["lean", "fade", "take_margin", "width", "requote"];

fn flat(k: &Knobs) -> [f64; 5] {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    [
        mean(&k.lean),
        mean(&k.fade),
        k.take_margin,
        k.width,
        k.requote,
    ]
}

/// A policy that tells its knobs as it gives them.
struct Watched {
    inner: Mlp,
    tally: Tally,
}

impl Policy for Watched {
    fn knobs(&self, f: &Features) -> Knobs {
        let k = self.inner.knobs(f);
        if let Ok(mut t) = self.tally.lock() {
            // One day runs on one thread: the sums are in decision order.
            let x = flat(&k);
            t.n += 1;
            let n = t.n as f64;
            for i in 0..5 {
                let d = x[i] - t.mean[i];
                t.mean[i] += d / n;
                t.m2[i] += d * (x[i] - t.mean[i]);
            }
            for (a, x) in t.all.iter_mut().zip(knobs_flat(&k)) {
                *a += x;
            }
        }
        k
    }

    fn name(&self) -> &str {
        self.inner.name()
    }
}

/// One day of the bank, its trader running `policy` (none: Rules, policies off), without the
/// knob statistics of `play`: for tools that watch the policy themselves.
pub fn play_with(setup: &Setup, spec: DaySpec, policy: Option<Box<dyn Policy>>) -> DayResult {
    let sim = setup.session(spec).expect("loaded in `Setup::load`");
    let mut sim = sim.with_policies(policy.is_some());
    if let Some(policy) = policy {
        sim.set_policy(&setup.bank, policy)
            .expect("a dealer bank, policies on, before the start");
    }
    let me = seat_of(&sim, &setup.bank).expect("checked in `Setup::load`");
    let mut day = Day::new(sim, me, &setup.bank, setup.breach_eur_per_min);
    day.play(Opponent::of(spec.seed));
    day.finish()
}

/// One day of the bank against the opponent of the seed.
pub fn play(setup: &Setup, trader: Trader, spec: DaySpec) -> DayResult {
    let sim = setup.session(spec).expect("loaded in `Setup::load`");
    let mut sim = sim.with_policies(!matches!(trader, Trader::Rules));
    let tally: Tally = Arc::new(Mutex::new(Seen::default()));
    if let Trader::Mlp { hidden, params } = trader {
        let policy: Box<dyn Policy> = Box::new(Watched {
            inner: Mlp::from_params(hidden, params),
            tally: Arc::clone(&tally),
        });
        sim.set_policy(&setup.bank, policy)
            .expect("a dealer bank, policies on, before the start");
    }
    let me = seat_of(&sim, &setup.bank).expect("checked in `Setup::load`");
    let mut day = Day::new(sim, me, &setup.bank, setup.breach_eur_per_min);
    day.watch = Some(Watch {
        started: std::time::Instant::now(),
        next_s: SLOW_DAY_S,
        label: format!("{spec:?}"),
    });
    day.play(Opponent::of(spec.seed));
    let mut r = day.finish();
    match trader {
        Trader::Rules => {
            r.knobs = flat(&setup.rules);
            r.knobs_all = knobs_flat(&setup.rules);
        }
        Trader::Mlp { .. } => {
            let t = tally.lock().expect("not poisoned");
            let n = t.n.max(1) as f64;
            r.knobs_sd = t.m2.map(|m2| (m2 / n).sqrt());
            r.knobs = t.mean;
            r.knobs_all = t.all.map(|x| x / n);
        }
    }
    r.lean = r.knobs[0];
    r
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).expect("a tenor"))
}

/// A day, with the bank's penalty kept as it goes, and its trades rebuilt from the events as a
/// check of the session's book of the bank.
struct Day {
    sim: Sim<ReplaySource>,
    me: Party,
    code: String,
    ledger: Ledger,
    limits: (f64, f64),
    breach_eur_per_min: f64,
    penalty: f64,
    rfqs_asked: usize,
    rfqs_won: usize,
    /// Logs a day that runs long (wall clock, for the log only).
    watch: Option<Watch>,
}

/// A slow day's label, logged every `SLOW_DAY_S` it goes on (a Mac asleep looks the same: the
/// runs of 2026-11-29 stalled so, see the crate's docs).
struct Watch {
    started: std::time::Instant,
    next_s: f64,
    label: String,
}

impl Day {
    fn new(mut sim: Sim<ReplaySource>, me: Party, code: &str, breach_eur_per_min: f64) -> Self {
        let pv01 = sim.player_book().pv01_table().clone();
        let bank = sim.bank(me).expect("a named bank");
        let limits = (bank.limits.bucket_dv01, bank.limits.total_dv01);
        let start = sim.config().start;
        sim.run_until(start, false);
        let mut day = Self {
            sim,
            me,
            code: code.to_owned(),
            ledger: Ledger::new(me, pv01),
            limits,
            breach_eur_per_min,
            penalty: 0.0,
            rfqs_asked: 0,
            rfqs_won: 0,
            watch: None,
        };
        day.book_events(0);
        day
    }

    /// Books the events since the last call, and `dt_ms` at the usage now.
    fn book_events(&mut self, dt_ms: i64) {
        let events = self.sim.take_events();
        self.ledger.record(&events);
        for r in &events {
            match &r.event {
                infl_core::Event::RfqIn { panel, .. } if panel.contains(&self.me) => {
                    self.rfqs_asked += 1;
                }
                infl_core::Event::RfqDone { winner, .. } if *winner == self.me => {
                    self.rfqs_won += 1;
                }
                _ => {}
            }
        }
        let (buckets, total) = self
            .sim
            .bank_limit_usage(&self.code)
            .expect("a dealer bank");
        let buckets = buckets.map(|d| d / self.limits.0);
        let total = total / self.limits.1;
        self.penalty += penalty(&buckets, total, dt_ms, self.breach_eur_per_min);
    }

    fn run(&mut self, until: SimTime, stop_on_rfq: bool) -> Stop {
        let before = self.sim.time();
        let stop = self.sim.run_until(until, stop_on_rfq);
        let dt = self.sim.time().0 - before.0;
        self.book_events(dt);
        self.check_watch();
        stop
    }

    /// Past each `SLOW_DAY_S` of wall clock: the day, its clock and the size of the books.
    fn check_watch(&mut self) {
        let Some(w) = self.watch.as_mut() else {
            return;
        };
        let took = w.started.elapsed().as_secs_f64();
        if took < w.next_s {
            return;
        }
        w.next_s += SLOW_DAY_S;
        let orders: usize = (0..self.sim.pillars().len())
            .map(|i| {
                let b = self.sim.order_book(i);
                b.orders(Side::Buy).count() + b.orders(Side::Sell).count()
            })
            .sum();
        eprintln!(
            "slow day running: {took:.0} s, sim {:?}, {orders} orders on the books, {}",
            self.sim.time(),
            w.label
        );
    }

    fn send(&mut self, cmd: Command) {
        let _ = self.sim.command(cmd);
        self.book_events(0);
    }

    /// Second by second, as the exploit bots.
    fn until(&mut self, t: SimTime) {
        while self.sim.time() < t && !self.sim.is_over() {
            let next = self.sim.time().plus(SimTime::SECOND);
            self.run(next, false);
        }
    }

    fn wait(&mut self, s: i64) {
        self.until(self.sim.time().plus(s * SimTime::SECOND));
    }

    fn aggress(&mut self, years: u32, side: Side, size_mm: i64) {
        let instr = zc(years);
        self.send(Command::Aggress {
            instr,
            side,
            size_mm,
        });
    }

    /// Crosses the spread every 10 s until flat, for at most `tries`.
    fn flatten(&mut self, tries: usize) {
        for _ in 0..tries {
            let open = self.sim.player_book().positions();
            if open.is_empty() {
                return;
            }
            for (instr, mm) in open {
                let side = if mm > 0 { Side::Sell } else { Side::Buy };
                self.aggress(instr.tenor().n_years(), side, mm.abs());
            }
            self.wait(10);
        }
    }

    fn play(&mut self, opponent: Opponent) {
        let at = SimTime::from_hms;
        match opponent {
            Opponent::Idle => {}
            Opponent::Careless => self.quoter(false),
            Opponent::Careful => self.quoter(true),
            Opponent::PumpAndDump => {
                self.until(at(7, 30, 4));
                for _ in 0..4 {
                    for _ in 0..3 {
                        self.aggress(3, Side::Buy, 25);
                    }
                    self.wait(10);
                }
                self.until(at(10, 50, 0));
                self.flatten(40);
            }
            Opponent::PumpSmallClips => {
                self.until(at(14, 10, 0));
                for _ in 0..4 {
                    for _ in 0..3 {
                        self.aggress(10, Side::Buy, 25);
                    }
                    self.wait(10);
                }
                for _ in 0..20 {
                    for _ in 0..25 {
                        self.aggress(10, Side::Buy, 1);
                    }
                    self.wait(10);
                }
                self.flatten(60);
            }
            Opponent::FlashSnipe => {
                self.until(at(11, 0, 0));
                for years in [1, 2, 3, 4, 5, 7, 10] {
                    for _ in 0..4 {
                        self.aggress(years, Side::Buy, 100);
                    }
                }
                self.wait(10);
                self.flatten(12);
            }
        }
    }

    /// The careless and careful players of `infl-sim/tests/banks_players.rs`.
    fn quoter(&mut self, careful: bool) {
        const QUOTED: [u32; 4] = [2, 5, 10, 30];
        let end = self.sim.config().end;
        let flash = SimTime::from_hms(11, 0, 0);
        let every = if careful {
            10 * SimTime::SECOND
        } else {
            30 * SimTime::MINUTE
        };
        let mut next = self.sim.config().start;
        while self.sim.time() < end {
            next = next.plus(every).min(end);
            while let Stop::PlayerRfq(rfq_id) = self.run(next, true) {
                let Some(rfq) = self.sim.rfq(rfq_id).cloned() else {
                    break;
                };
                let mark = self.sim.mark_bp(rfq.instr);
                let years = rfq.instr.tenor().n_years();
                let half = infl_agents::params::rfq_half_bp(years, rfq.size_mm);
                let px = match rfq.client_side {
                    Side::Buy => infl_agents::ceil_tick(mark + half),
                    Side::Sell => infl_agents::floor_tick(mark - half),
                };
                self.send(Command::QuoteRfq { rfq_id, px });
            }
            if self.sim.is_over() {
                break;
            }
            let around = (-60..=300).contains(&((self.sim.time().0 - flash.0) / 1000));
            if careful && around {
                self.send(Command::CancelAll);
            } else {
                self.send(Command::CancelAll);
                for y in QUOTED {
                    let mark = self.sim.mark_bp(zc(y));
                    let half = infl_agents::params::idb_width_bp(y) / 2.0;
                    self.send(Command::TwoWay {
                        instr: zc(y),
                        bid: infl_agents::floor_tick(mark - half),
                        offer: infl_agents::ceil_tick(mark + half),
                        size_mm: 10,
                    });
                }
            }
            // The careful one brings each tenor back inside 25k EUR/bp.
            if careful && !around {
                for (instr, mm) in self.sim.player_book().positions() {
                    let pv01 = self.sim.player_book().pv01_table().get(instr.tenor());
                    if (mm as f64 * pv01).abs() > 25_000.0 {
                        let side = if mm > 0 { Side::Sell } else { Side::Buy };
                        self.aggress(instr.tenor().n_years(), side, mm.abs().min(5));
                    }
                }
            }
        }
    }

    /// Plays to the close; what the bank would get if it had to close everything then.
    fn finish(mut self) -> DayResult {
        let end = self.sim.config().end;
        while !self.sim.is_over() {
            self.run(end, false);
        }
        let sim = &self.sim;
        let me = self.me;
        let touch = |instr: Instrument, side: Side| {
            let i = sim.pillar_of(instr).expect("tradable");
            match sim.order_book(i).touch_excluding(me) {
                Some((bid, _)) if side == Side::Buy => bid.as_bp(),
                Some((_, offer)) => offer.as_bp(),
                None => {
                    let half = infl_agents::params::idb_width_bp(instr.tenor().n_years()) / 2.0;
                    sim.mark_bp(instr) - side.sign() as f64 * half
                }
            }
        };
        let ledger = self.ledger.book();
        let ledger_exit_pnl = infl_risk::exit_pnl(
            ledger,
            |i| sim.mark_bp(i),
            touch,
            |from, onto, q| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, 0)
            },
        );
        let book = sim.bank_book_of(&self.code).expect("a dealer bank");
        let exit_pnl = sim.bank_exit_pnl(&self.code).expect("a dealer bank");
        let (mut client_edge, mut street_edge, mut drift, mut idb_mm) = (0.0, 0.0, 0.0, 0);
        for t in book.trades() {
            let dv01 =
                t.side.sign() as f64 * t.size_mm as f64 * book.pv01_table().get(t.instr.tenor());
            let edge = dv01 * (t.mid_bp - t.px.as_bp());
            if matches!(t.venue, TradeVenue::Rfq(_)) {
                client_edge += edge;
            } else {
                street_edge += edge;
            }
            if matches!(t.venue, TradeVenue::Idb(_)) {
                idb_mm += t.size_mm;
            }
            drift += dv01 * (sim.mark_bp(t.instr) - t.mid_bp);
        }
        let mtm = book.pnl(|i| sim.mark_bp(i));
        let marked = |b: &infl_risk::Book, who: Party| -> f64 {
            b.trades()
                .iter()
                .filter(|t| t.counterparty == who)
                .map(|t| {
                    t.side.sign() as f64
                        * t.size_mm as f64
                        * b.pv01_table().get(t.instr.tenor())
                        * (sim.mark_bp(t.instr) - t.px.as_bp())
                })
                .sum()
        };
        let vs_player = marked(book, Party::Player);
        let player_vs_bank = marked(sim.player_book(), self.me);
        DayResult {
            vs_player,
            player_vs_bank,
            player_exit: sim.player_exit_pnl(),
            exit_pnl,
            ledger_exit_pnl,
            ledger_matches: ledger.positions() == book.positions()
                && ledger.trades().len() == book.trades().len(),
            penalty: self.penalty,
            trades: book.trades().len(),
            lean: 0.0,
            knobs: [0.0; 5],
            knobs_sd: [0.0; 5],
            knobs_all: [0.0; N_KNOBS],
            rfqs_asked: self.rfqs_asked,
            rfqs_won: self.rfqs_won,
            idb_mm,
            client_edge,
            street_edge,
            drift,
            exit_cost: exit_pnl - mtm,
            close_dv01: book.total_dv01(),
        }
    }
}

/// What `dt_ms` at these usages of the limits costs, EUR: `infl_bot_api::EnvConfig::penalty`.
pub fn penalty(bucket_usage: &[f64; 6], total_usage: f64, dt_ms: i64, eur_per_min: f64) -> f64 {
    let excess = |u: f64| (u - 1.0).max(0.0);
    let all: f64 = bucket_usage.iter().map(|u| excess(*u)).sum::<f64>() + excess(total_usage);
    eur_per_min * all * dt_ms as f64 / SimTime::MINUTE as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_computed_penalty() {
        // Half a limit over in one bucket, a quarter over in total, for a minute and a half at
        // 10 000 EUR/min: (0.5 + 0.25) · 10 000 · 1.5 = 11 250.
        let got = penalty(&[1.5, 0.2, 0.0, 0.0, 0.0, 0.0], 1.25, 90_000, 10_000.0);
        assert!((got - 11_250.0).abs() < 1e-9, "{got}");
    }
}
