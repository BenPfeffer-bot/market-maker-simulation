//! Bot API: in-process [`Player`] trait and training environment.
//!
//! A bot sees an [`Observation`] and answers with an [`Action`], the commands of the desk. Both
//! carry a version: a change of meaning, of a field or of its unit is a new one.
//!
//! - [`Observation`]: what a player sees at the desk (screens, clients, own orders, risk,
//!   prints, tape), never the latent fair, a party's name or limit, or what a trader believes.
//! - [`Action`]: player commands, applied in order at the time of the observation.
//! - Reward of a step: the change of the exit PnL, less a penalty for each minute spent above
//!   a DV01 limit (EUR).
//! - Hard limits are rules: a command that could take the book beyond a DV01 limit, with all
//!   that is already live on that side, is refused before it reaches the session, which keeps
//!   its own rules (fat finger, stop-out).
//!
//! The clock moves by [`EnvConfig::decision_ms`], or to the next RFQ for the player. The same
//! seed and the same actions give the same journal as the same commands played by hand.

mod guard;
mod mm;
mod observe;

use std::path::PathBuf;

use infl_core::{Command, EventRecord, SimTime};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim};

pub use mm::{MarketMaker, MmParams};
pub use observe::{
    AuctionObs, FillObs, InstrumentObs, OBSERVATION_VERSION, Observation, OrderObs, RfqObs,
    RiskObs, SpreadObs, TapeObs, What,
};

/// Version of [`Action`].
pub const ACTION_VERSION: u32 = 1;

/// What a bot does: version 1, commands applied in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub version: u32,
    pub commands: Vec<Command>,
}

impl Action {
    pub fn of(commands: impl IntoIterator<Item = Command>) -> Self {
        Self {
            version: ACTION_VERSION,
            commands: commands.into_iter().collect(),
        }
    }

    /// Nothing.
    pub fn wait() -> Self {
        Self::of([])
    }
}

/// A bot, or anything that trades in the player's place.
pub trait Player {
    fn act(&mut self, observation: &Observation) -> Action;
}

/// What a session is made of.
#[derive(Clone, Debug)]
pub struct EnvConfig {
    pub scenarios_dir: PathBuf,
    pub scenario: String,
    pub fixings: PathBuf,
    pub auctions: bool,
    pub spreads: bool,
    /// The player's bank; none: no named banks.
    pub bank: Option<String>,
    /// Time between two decisions, ms, unless an RFQ comes first.
    pub decision_ms: i64,
    /// Penalty for a whole limit of excess, EUR per minute (placeholder).
    pub breach_eur_per_min: f64,
}

impl EnvConfig {
    pub fn new(
        scenarios_dir: impl Into<PathBuf>,
        scenario: &str,
        fixings: impl Into<PathBuf>,
    ) -> Self {
        Self {
            scenarios_dir: scenarios_dir.into(),
            scenario: scenario.into(),
            fixings: fixings.into(),
            auctions: false,
            spreads: false,
            bank: None,
            decision_ms: 10 * SimTime::SECOND,
            breach_eur_per_min: 10_000.0,
        }
    }

    pub fn with_auctions(self, auctions: bool) -> Self {
        Self { auctions, ..self }
    }

    pub fn with_spreads(self, spreads: bool) -> Self {
        Self { spreads, ..self }
    }

    pub fn with_bank(self, code: &str) -> Self {
        Self {
            bank: Some(code.into()),
            ..self
        }
    }

    /// What `dt_ms` at these usages of the DV01 limits costs, EUR.
    pub fn penalty(&self, bucket_usage: &[f64; 6], total_usage: f64, dt_ms: i64) -> f64 {
        let excess = |u: f64| (u - 1.0).max(0.0);
        let all: f64 = bucket_usage.iter().map(|u| excess(*u)).sum::<f64>() + excess(total_usage);
        self.breach_eur_per_min * all * dt_ms as f64 / SimTime::MINUTE as f64
    }
}

/// The outcome of a step.
#[derive(Clone, Debug)]
pub struct Step {
    pub observation: Observation,
    /// EUR: the change of the exit PnL less `penalty`.
    pub reward: f64,
    pub penalty: f64,
    pub done: bool,
}

/// A day to play again and again.
pub struct Env {
    config: EnvConfig,
    inputs: Inputs,
    sim: Sim<ReplaySource>,
    seen: observe::Seen,
    events: Vec<EventRecord>,
    exit_pnl: f64,
}

impl Env {
    pub fn new(config: EnvConfig) -> Result<Self, String> {
        let dir = &config.scenarios_dir;
        let inputs = Inputs::load(dir, &config.scenario, &config.fixings)?
            .with_bank(dir, config.bank.as_deref())?;
        let sim = session(&config, &inputs, None)?;
        Ok(Self {
            config,
            inputs,
            sim,
            seen: observe::Seen::default(),
            events: Vec::new(),
            exit_pnl: 0.0,
        })
    }

    /// Starts the day of that seed.
    pub fn reset(&mut self, seed: u64) -> Observation {
        // The same inputs built a session in `new`.
        self.sim = session(&self.config, &self.inputs, Some(seed)).expect("inputs built before");
        self.seen = observe::Seen::default();
        self.events.clear();
        let start = self.sim.config().start;
        self.sim.run_until(start, false);
        self.exit_pnl = self.sim.player_exit_pnl();
        self.observe(Vec::new())
    }

    /// Does what the bot asked, then moves the clock to the next decision.
    pub fn step(&mut self, action: &Action) -> Step {
        let before = self.sim.time();
        let mut refused = Vec::new();
        if self.sim.is_over() {
            return Step {
                observation: self.observe(refused),
                reward: 0.0,
                penalty: 0.0,
                done: true,
            };
        }
        if action.version == ACTION_VERSION {
            for cmd in &action.commands {
                if let Err(why) = guard::check(&self.sim, cmd) {
                    refused.push(why);
                } else if let Err(why) = self.sim.command(cmd.clone()) {
                    refused.push(why);
                }
            }
        } else {
            refused.push(format!("action version {} unsupported", action.version));
        }
        let until = before.plus(self.config.decision_ms);
        self.sim.run_until(until, true);
        let observation = self.observe(refused);
        let risk = &observation.risk;
        let dt_ms = self.sim.time().0 - before.0;
        let penalty = self
            .config
            .penalty(&risk.bucket_usage, risk.total_usage, dt_ms);
        let reward = risk.exit_pnl - self.exit_pnl - penalty;
        self.exit_pnl = risk.exit_pnl;
        Step {
            reward,
            penalty,
            done: self.sim.is_over(),
            observation,
        }
    }

    pub fn is_done(&self) -> bool {
        self.sim.is_over()
    }

    /// The events since the last call or reset, to journal them: they hold what is hidden, and
    /// are not for the bot. To be drained in a long run.
    pub fn take_events(&mut self) -> Vec<EventRecord> {
        std::mem::take(&mut self.events)
    }

    /// The session, for the host: it holds what is hidden, and is not for the bot.
    pub fn sim(&self) -> &Sim<ReplaySource> {
        &self.sim
    }

    fn observe(&mut self, refused: Vec<String>) -> Observation {
        let events = self.sim.take_events();
        let observation = self.seen.observe(&self.sim, &events, refused);
        self.events.extend(events);
        observation
    }
}

fn session(
    config: &EnvConfig,
    inputs: &Inputs,
    seed: Option<u64>,
) -> Result<Sim<ReplaySource>, String> {
    let (_, _, sim) = inputs.clone().session(seed, config.auctions)?;
    Ok(sim.with_spreads(config.spreads))
}

/// Plays the day of that seed; the sum of the rewards, EUR.
pub fn run(env: &mut Env, seed: u64, player: &mut dyn Player) -> f64 {
    let mut observation = env.reset(seed);
    let mut total = 0.0;
    loop {
        let step = env.step(&player.act(&observation));
        total += step.reward;
        if step.done {
            return total;
        }
        observation = step.observation;
    }
}
