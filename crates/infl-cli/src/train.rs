//! `infl-cli train`: trains the trader of a named bank by evolution strategies (`infl-train`)
//! and writes its weights with their provenance.

use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::Args;
use infl_scenario::shipped::shipped;
use infl_train::fitness::Setup;
use infl_train::mode::Mode;
use infl_train::train::{TrainConfig, refusals, train as run};

use crate::AnyResult;

#[derive(Debug, Args)]
pub struct TrainArgs {
    /// Code of the dealer bank whose trader is trained (scenarios/banks.toml).
    #[arg(long)]
    bank: String,
    /// Master seed of the run: noise and days.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 100)]
    gens: usize,
    /// Candidates per generation, even.
    #[arg(long, default_value_t = 32)]
    pop: usize,
    /// Days per evaluation; a multiple of 6 meets each opponent as often.
    #[arg(long, default_value_t = 12)]
    days: usize,
    /// Hidden units of the MLP.
    #[arg(long, default_value_t = 8)]
    hidden: usize,
    /// Noise of the candidates.
    #[arg(long, default_value_t = 0.1)]
    sigma: f64,
    /// Step of the parameters.
    #[arg(long, default_value_t = 0.05)]
    step: f64,
    /// Held-out days, seeds 1 to this.
    #[arg(long, default_value_t = 20)]
    held_out: usize,
    /// Workers (the weights do not depend on it); all cores by default.
    #[arg(long)]
    threads: Option<usize>,
    /// Where the weights go, e.g. scenarios/policies/<code>.toml.
    #[arg(long)]
    out: PathBuf,
    /// Surprises of the prints on the training days, tenths of a point.
    #[arg(
        long,
        value_delimiter = ',',
        allow_hyphen_values = true,
        default_value = "-3,-2,-1,0,1,2,3"
    )]
    surprises: Vec<i32>,
    /// Mirror the day's Brent trend on half of the days too.
    #[arg(long)]
    brent_mirror: bool,
    /// What the run may change: `state` (all but the output biases, frozen at Rules, and a
    /// price on day-mean knobs away from Rules), `bias` (the output biases only: the control),
    /// `free` (everything), `player` (as `state`, paid on what the bank makes on the player).
    #[arg(long, default_value = "state")]
    mode: String,
    /// The price of `state` on day-mean knobs away from Rules, EUR per squared range.
    #[arg(long, default_value_t = 2e6)]
    lambda: f64,
    /// The price of `state` on trading less than Rules (IDB volume, RFQ share more than 10 %
    /// below), EUR per squared shortfall.
    #[arg(long, default_value_t = 2e7)]
    activity_lambda: f64,
    /// Where the variants of the day are written (training material, not scenarios).
    #[arg(long, default_value = "target/infl-train/variants")]
    variants_dir: PathBuf,
    #[arg(long, default_value = "2026-03-03")]
    scenario: String,
    #[arg(long, default_value_os_t = shipped("scenarios"))]
    scenarios_dir: PathBuf,
    #[arg(long, default_value_os_t = shipped("data/fixings/hicpxt_ea_i15.csv"))]
    fixings: PathBuf,
}

pub fn train(a: &TrainArgs) -> AnyResult<()> {
    if a.pop < 2 || !a.pop.is_multiple_of(2) {
        return Err(format!("--pop {}: an even population of at least 2", a.pop).into());
    }
    if a.gens == 0 || a.days == 0 || a.held_out == 0 {
        return Err("--gens, --days and --held-out: at least 1".into());
    }
    let mode = match a.mode.as_str() {
        "state" => Mode::State {
            lambda: a.lambda,
            activity_lambda: a.activity_lambda,
        },
        "bias" => Mode::Bias,
        "player" => Mode::Player {
            lambda: a.lambda,
            activity_lambda: a.activity_lambda,
        },
        "free" => Mode::Free,
        other => return Err(format!("--mode {other}: state, player, bias or free").into()),
    };
    if a.surprises.is_empty() {
        return Err("--surprises: one at least".into());
    }
    let threads = a
        .threads
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, usize::from));
    let config = TrainConfig {
        seed: a.seed,
        gens: a.gens,
        pop: a.pop,
        days: a.days,
        hidden: a.hidden,
        sigma: a.sigma,
        step: a.step,
        held_out: a.held_out,
        threads,
        surprises: a.surprises.clone(),
        brent: a.brent_mirror,
        mode,
    };
    let setup = Setup::load(
        &a.scenarios_dir,
        &a.scenario,
        &a.fixings,
        &a.bank,
        &a.variants_dir,
        &config.all_variants(),
    )?;
    eprintln!(
        "training {} (player {}): {} gens of {} x {} days, {threads} threads",
        setup.bank(),
        setup.player(),
        a.gens,
        a.pop,
        a.days
    );
    let start = Instant::now();
    let outcome = run(&setup, &config, &mut |g, one| {
        eprintln!(
            "gen {g:>4}  centre - rules {:>+10.0}  mean {:>+12.0}  best {:>+12.0} EUR/day  {:>7.1} s",
            one.centre_vs_rules,
            one.mean,
            one.best,
            start.elapsed().as_secs_f64()
        );
    });
    eprintln!(
        "held-out seeds {:?}, {:.1} s:",
        config.held_out_seeds(),
        start.elapsed().as_secs_f64()
    );
    for k in &outcome.by_kind {
        let p = k.paired;
        eprintln!(
            "  {:<20} policy - rules {:+.0} EUR/day, sd {:.0}, n {}, better on {:.0} %; lean {:.2} vs {:.2}; \
             close dv01 {:+.0} vs {:+.0}",
            k.kind,
            p.mean,
            p.sd,
            p.n,
            100.0 * p.wins,
            k.lean_policy,
            k.lean_rules,
            k.close_dv01_policy,
            k.close_dv01_rules
        );
    }
    for k in &outcome.by_kind {
        eprintln!(
            "  {:<20} RFQ share {:.2} vs {:.2}, IDB {:.0} vs {:.0} mm, knob sd {:.3?}",
            k.kind,
            k.rfq_share_policy,
            k.rfq_share_rules,
            k.idb_mm_policy,
            k.idb_mm_rules,
            k.knobs_sd_policy
        );
    }
    let refused = refusals(&outcome.by_kind, 0.1, 0.05);
    if refused.is_empty() {
        eprintln!("accepted against Rules (no control given: see the held-out test)");
    }
    for r in refused {
        eprintln!("refused: {r}");
    }
    write(&a.out, &outcome.to_toml())
}

fn write(path: &Path, text: &str) -> AnyResult<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()).into())
}
