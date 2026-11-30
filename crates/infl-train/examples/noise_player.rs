//! Signal and noise of an ES step on what the bank makes on the player (`DayResult::vs_player`):
//! antithetic pairs around the Rules net, played on the same days (opponents that trade), per
//! pair the mean and per-day sd of plus − minus; and what Rules makes on each opponent, the
//! scale of a plausible effect.
//! `cargo run --release -p infl-train --example noise_player -- <BANK> <days> <threads> <sigma>...`
use std::path::Path;

use infl_train::es::Es;
use infl_train::fitness::{DaySpec, Opponent, Setup, Trader, evaluate, train_day};
use infl_train::init::rules_params;
use infl_train::mode::Mode;
use infl_train::train::TrainConfig;

fn stats(d: &[f64]) -> (f64, f64, f64) {
    let n = d.len() as f64;
    let m = d.iter().sum::<f64>() / n;
    let sd = (d.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    (m, sd, sd / n.sqrt())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bank = &a[1];
    let days: usize = a[2].parse().unwrap();
    let threads: usize = a[3].parse().unwrap();
    let sigmas: Vec<f64> = a[4..].iter().map(|s| s.parse().unwrap()).collect();
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mode = Mode::Player {
        lambda: 2e6,
        activity_lambda: 2e7,
    };
    let config = TrainConfig {
        seed: 1,
        gens: 1,
        pop: 8,
        days,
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
    let specs: Vec<DaySpec> = (5_000_000u64..)
        .filter(|s| Opponent::of(*s) != Opponent::Idle)
        .take(days)
        .map(|s| train_day(s, &pool))
        .collect();
    let mut first = true;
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
        let rules = &r[8];
        if first {
            first = false;
            println!(
                "{bank} under Rules, {days} days: what the bank makes on the player, EUR/day:"
            );
            for o in Opponent::POOL.into_iter().filter(|o| *o != Opponent::Idle) {
                let v: Vec<f64> = rules
                    .iter()
                    .zip(&specs)
                    .filter(|(_, s)| Opponent::of(s.seed) == o)
                    .map(|(d, _)| d.vs_player)
                    .collect();
                let p: Vec<f64> = rules
                    .iter()
                    .zip(&specs)
                    .filter(|(_, s)| Opponent::of(s.seed) == o)
                    .map(|(d, _)| d.player_exit)
                    .collect();
                let (m, sd, se) = stats(&v);
                let (pm, _, _) = stats(&p);
                println!(
                    "  {o:?}: {m:+.0} (sd {sd:.0}, se {se:.0}, n {}); the player's exit {pm:+.0}",
                    v.len()
                );
            }
            let (m, sd, _) = stats(&rules.iter().map(|d| d.vs_player).collect::<Vec<_>>());
            println!(
                "  all: {m:+.0} (sd {sd:.0}); bank exit {:+.0}",
                stats(&rules.iter().map(|d| d.exit_pnl).collect::<Vec<_>>()).0
            );
        }
        println!("sigma {sigma}:");
        for k in 0..4 {
            let pm: Vec<f64> = r[2 * k]
                .iter()
                .zip(&r[2 * k + 1])
                .map(|(p, m)| p.vs_player - m.vs_player)
                .collect();
            let pr: Vec<f64> = r[2 * k]
                .iter()
                .zip(rules)
                .map(|(p, q)| p.vs_player - q.vs_player)
                .collect();
            let ex: Vec<f64> = r[2 * k]
                .iter()
                .zip(rules)
                .map(|(p, q)| p.exit_pnl - q.exit_pnl)
                .collect();
            let (m, sd, se) = stats(&pm);
            let (m2, sd2, _) = stats(&pr);
            let (m3, sd3, _) = stats(&ex);
            println!(
                "  pair {k}: on the player plus − minus {m:+.0} (sd {sd:.0}, se {se:.0}); plus − rules {m2:+.0} (sd {sd2:.0}); bank exit plus − rules {m3:+.0} (sd {sd3:.0})"
            );
        }
    }
}
