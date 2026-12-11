//! `infl-cli bot`: an example bot plays a scenario day headless, through the bot API, and
//! journals it like a player's session.

use std::path::PathBuf;

use infl_bot_api::{Env, EnvConfig, MarketMaker, Player};
use infl_core::{Party, SimTime};
use infl_journal::{Game, Header, JournalWriter, default_journal_path};
use infl_scenario::shipped::shipped;
use infl_sim::Inputs;

use crate::{AnyResult, eur};

/// The bots there are.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Strategy {
    /// Quotes both sides of every outright around the public mid, skewed by its inventory, and
    /// answers RFQs at those prices.
    Mm,
}

impl Strategy {
    /// Its name in the journal header (`game.player`).
    fn player(self) -> &'static str {
        match self {
            Strategy::Mm => "bot:mm",
        }
    }

    /// The bot, told the times of the day's scheduled prints (the public calendar).
    fn bot(self, prints: impl IntoIterator<Item = SimTime>) -> Box<dyn Player> {
        match self {
            Strategy::Mm => Box::new(MarketMaker::default().with_prints(prints)),
        }
    }
}

#[derive(Debug, Clone, clap::Args)]
pub struct BotArgs {
    pub scenario: String,
    #[arg(long)]
    pub seed: Option<u64>,
    #[arg(long, value_enum, default_value_t = Strategy::Mm)]
    pub strategy: Strategy,
    #[arg(long, default_value_os_t = shipped("scenarios"))]
    pub scenarios_dir: PathBuf,
    #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
    pub fixings: PathBuf,
    /// Journal path; default runs/<scenario>_seed<seed>_<unix time>_bot.jsonl
    #[arg(long)]
    pub journal: Option<PathBuf>,
    /// With the broker's auctions (the bot does not bid in them).
    #[arg(long)]
    pub auctions: bool,
    /// With the broker's ZC spreads (the bot does not quote them).
    #[arg(long)]
    pub spreads: bool,
    /// Trade for a bank of banks.toml, by code, against the five others.
    #[arg(long, value_name = "CODE")]
    pub bank: Option<String>,
}

pub fn bot(args: &BotArgs) -> AnyResult<()> {
    let dir = &args.scenarios_dir;
    let inputs =
        Inputs::load(dir, &args.scenario, &args.fixings)?.with_bank(dir, args.bank.as_deref())?;
    let pinned = inputs.fingerprint().to_owned();
    // The seed it falls back to is the scenario's.
    let (s, seed, _) = inputs.session(args.seed, args.auctions)?;
    let mut config = EnvConfig::new(dir, &args.scenario, &args.fixings)
        .with_auctions(args.auctions)
        .with_spreads(args.spreads);
    if let Some(code) = &args.bank {
        config = config.with_bank(code);
    }
    let mut env = Env::new(config)?;
    let mut bot = args.strategy.bot(s.prints.iter().map(|p| p.time));
    let mut observation = env.reset(seed);
    let header = Header::new(&s.id, seed)
        .with_auctions(args.auctions)
        .with_spreads(args.spreads)
        .with_bank(env.sim().bank_of(Party::Player))
        .with_inputs(pinned)
        .with_game(Game {
            player: Some(args.strategy.player().into()),
            ..Game::default()
        });
    let path = args
        .journal
        .clone()
        .unwrap_or_else(|| default_journal_path(&s.id, seed, "_bot"));
    let mut journal = JournalWriter::create(&path, header)?;
    loop {
        let step = env.step(&bot.act(&observation));
        for r in env.take_events() {
            journal.write(&r)?;
        }
        if step.done {
            break;
        }
        observation = step.observation;
    }
    for r in env.take_events() {
        journal.write(&r)?;
    }
    let sim = env.sim();
    let end_t = sim.time();
    let trades = sim.player_book().trades();
    let volume: i64 = trades.iter().map(|t| t.size_mm).sum();
    println!(
        "{}  (seed {seed}), played by {}",
        s.id,
        args.strategy.player()
    );
    println!(
        "session stopped at {end_t}; trades {}, volume {volume}mm, PnL {}, exit PnL {} (touch, less own impact)",
        trades.len(),
        eur(sim.player_pnl()),
        eur(sim.player_exit_pnl())
    );
    let hash = journal.finish(end_t)?;
    println!("journal {} (hash {hash:016x})", path.display());
    println!("replay: infl-cli replay {}", path.display());
    println!("debrief: infl-cli debrief {}", path.display());
    println!("parquet: infl-cli export --parquet {}", path.display());
    Ok(())
}
