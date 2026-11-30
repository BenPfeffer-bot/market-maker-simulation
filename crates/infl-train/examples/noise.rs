//! Signal and noise of an ES step: antithetic pairs around the Rules net, played on the same
//! days; per pair, the mean and the per-day sd of (plus − minus), in fitness of the run.
//! `cargo run --release -p infl-train --example noise -- <BANK> <days> <threads> <sigma>...`
use std::path::Path;

use infl_agents::policy::Mlp;
use infl_train::es::Es;
use infl_train::fitness::{DaySpec, Setup, Trader, evaluate, train_day};
use infl_train::init::rules_params;
use infl_train::mode::Mode;
use infl_train::train::{TrainConfig, generation_fitness};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bank = &a[1];
    let days: u64 = a[2].parse().unwrap();
    let threads: usize = a[3].parse().unwrap();
    let sigmas: Vec<f64> = a[4..].iter().map(|s| s.parse().unwrap()).collect();
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mode = Mode::State {
        lambda: 2e6,
        activity_lambda: 2e7,
    };
    let config = TrainConfig {
        seed: 1,
        gens: 1,
        pop: 8,
        days: days as usize,
        hidden: 8,
        sigma: 0.1,
        step: 0.05,
        held_out: 1,
        threads,
        surprises: vec![-3, -2, -1, 0, 1, 2, 3],
        brent: true,
        mode,
    };
    let setup = Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        bank,
        &root
            .join("target/infl-train/noise")
            .join(bank.to_lowercase()),
        &config.all_variants(),
    )
    .unwrap();
    let start = rules_params(8, setup.rules_knobs(), 1);
    let pool = config.pool();
    let specs: Vec<DaySpec> = (5_000_000..5_000_000 + days)
        .map(|s| train_day(s, &pool))
        .collect();
    for sigma in sigmas {
        let es = Es::new(mode.part(8, &start), sigma, 0.05, 4, 7);
        let cands: Vec<Vec<f64>> = es
            .candidates()
            .iter()
            .map(|x| mode.full(8, &start, x))
            .collect();
        let mut traders: Vec<Trader> = cands
            .iter()
            .map(|p| Trader::Mlp {
                hidden: 8,
                params: p,
            })
            .collect();
        traders.push(Trader::Rules);
        let r = evaluate(&setup, &traders, &specs, threads);
        let fit = generation_fitness(&r, mode, setup.rules_knobs());
        println!(
            "sigma {sigma}: fitness per candidate (Rules last) {:?}",
            fit.iter().map(|f| f.round()).collect::<Vec<_>>()
        );
        for k in 0..4 {
            let d: Vec<f64> = r[2 * k]
                .iter()
                .zip(&r[2 * k + 1])
                .map(|(p, m)| p.exit_pnl - m.exit_pnl)
                .collect();
            let mean = d.iter().sum::<f64>() / d.len() as f64;
            let sd =
                (d.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (d.len() - 1) as f64).sqrt();
            let vs_rules: Vec<f64> = r[2 * k]
                .iter()
                .zip(&r[8])
                .map(|(p, q)| p.exit_pnl - q.exit_pnl)
                .collect();
            let m2 = vs_rules.iter().sum::<f64>() / vs_rules.len() as f64;
            let sd2 = (vs_rules.iter().map(|x| (x - m2).powi(2)).sum::<f64>()
                / (vs_rules.len() - 1) as f64)
                .sqrt();
            println!(
                "  pair {k}: plus - minus {mean:+.0} (per-day sd {sd:.0}, se {:.0}); plus - rules {m2:+.0} (sd {sd2:.0})",
                sd / (d.len() as f64).sqrt()
            );
        }
    }
    let _ = Mlp::n_params(8);
}
