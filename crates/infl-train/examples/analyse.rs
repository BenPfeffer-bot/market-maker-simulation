//! Where a trained policy's held-out gain comes from, policy against Rules by kind of day:
//! knobs (mean and within-day sd), RFQs won, IDB volume, and the exit PnL in parts.
//! `cargo run --release -p infl-train --example analyse -- <BANK> <weights.toml> [seeds] [threads] [control.toml]`

use std::path::Path;

use infl_agents::policy::Mlp;
use infl_train::fitness::{DayResult, KNOB_NAMES, Setup, Trader, evaluate};
use infl_train::train::TrainConfig;

fn mean(r: &[DayResult], f: impl Fn(&DayResult) -> f64) -> f64 {
    r.iter().map(f).sum::<f64>() / r.len() as f64
}

#[allow(clippy::needless_range_loop)] // k also names the cell after the last
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (bank, file) = (&args[1], &args[2]);
    let seeds: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
    let threads: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(8);
    let control = args
        .get(5)
        .map(|f| Mlp::from_toml(&std::fs::read_to_string(f).unwrap()).unwrap());
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mlp = Mlp::from_toml(&std::fs::read_to_string(file).unwrap()).unwrap();
    let config = TrainConfig {
        seed: 0,
        gens: 0,
        pop: 2,
        days: 1,
        hidden: mlp.hidden(),
        sigma: 0.0,
        step: 0.0,
        held_out: seeds,
        threads,
        surprises: vec![0],
        brent: true,
        mode: infl_train::mode::Mode::Free,
    };
    let dir = root
        .join("target/infl-train/analyse")
        .join(bank.to_lowercase());
    let setup = Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        bank,
        &dir,
        &config.all_variants(),
    )
    .unwrap();
    let held = config.held_out_days();
    let p = mlp.params();
    let c = control.as_ref().map(Mlp::params);
    let mut traders = vec![
        Trader::Mlp {
            hidden: mlp.hidden(),
            params: &p,
        },
        Trader::Rules,
    ];
    if let (Some(m), Some(c)) = (&control, &c) {
        traders.push(Trader::Mlp {
            hidden: m.hidden(),
            params: c,
        });
    }
    let r = evaluate(&setup, &traders, &held, config.threads);
    let per = held.len() / seeds;
    let who = ["policy", "rules", "control"];
    let mut all: Vec<Vec<DayResult>> = vec![Vec::new(); r.len()];
    for k in 0..=per {
        let (name, cells): (String, Vec<Vec<DayResult>>) = if k < per {
            let v = held[k].variant;
            let kind = ["down", "none", "up"][(v.surprise_tenths.signum() + 1) as usize];
            let oil = if v.brent_mirrored {
                "mirrored"
            } else {
                "as_is"
            };
            let of = |x: &[DayResult]| x.iter().skip(k).step_by(per).copied().collect::<Vec<_>>();
            let c: Vec<Vec<DayResult>> = r.iter().map(|x| of(x)).collect();
            for (a, c) in all.iter_mut().zip(&c) {
                a.extend(c.iter().copied());
            }
            (format!("{kind}_brent_{oil}"), c)
        } else {
            ("ALL".into(), all.clone())
        };
        println!("## {bank} {name} (n {})", cells[0].len());
        let paired = |a: &[DayResult], b: &[DayResult]| {
            let d: Vec<f64> = a
                .iter()
                .zip(b)
                .map(|(a, b)| a.exit_pnl - b.exit_pnl)
                .collect();
            let m = d.iter().sum::<f64>() / d.len() as f64;
            let sd = (d.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (d.len() - 1) as f64).sqrt();
            let wins = d.iter().filter(|x| **x > 0.0).count() as f64 / d.len() as f64;
            format!("{m:+.0} (sd {sd:.0}, wins {:.0} %)", 100.0 * wins)
        };
        println!("  policy - rules {}", paired(&cells[0], &cells[1]));
        if cells.len() > 2 {
            println!("  policy - control {}", paired(&cells[0], &cells[2]));
            println!("  control - rules {}", paired(&cells[2], &cells[1]));
        }
        for (who, c) in who.iter().zip(&cells) {
            let knobs: Vec<String> = (0..5)
                .map(|i| {
                    format!(
                        "{} {:.2}±{:.3}",
                        KNOB_NAMES[i],
                        mean(c, |d| d.knobs[i]),
                        mean(c, |d| d.knobs_sd[i])
                    )
                })
                .collect();
            println!(
                "  {who:<6} exit {:+9.0} = client {:+9.0} + street {:+9.0} + drift {:+9.0} + exit cost {:+9.0} | \
                 RFQs won {:.0}/{:.0} ({:.0} %) IDB {:.0} mm | close dv01 {:+.0}",
                mean(c, |d| d.exit_pnl),
                mean(c, |d| d.client_edge),
                mean(c, |d| d.street_edge),
                mean(c, |d| d.drift),
                mean(c, |d| d.exit_cost),
                mean(c, |d| d.rfqs_won as f64),
                mean(c, |d| d.rfqs_asked as f64),
                100.0 * mean(c, |d| d.rfqs_won as f64) / mean(c, |d| d.rfqs_asked as f64),
                mean(c, |d| d.idb_mm as f64),
                mean(c, |d| d.close_dv01),
            );
            println!("         knobs: {}", knobs.join(", "));
        }
    }
}
