//! What a policy sees when it widens: at every decision of its trader on the held-out days, the
//! width it sets and the features; the features whose mean moves most between the top decile
//! of width and all decisions, in sd of each feature over all decisions.
//! `cargo run --release -p infl-train --example width_drivers -- <BANK> <weights.toml> [seeds] [threads]`

use std::path::Path;
use std::sync::{Arc, Mutex};

use infl_agents::policy::{FEATURE_NAMES, Features, Knobs, Mlp, N_FEATURES, Policy};
use infl_train::fitness::{Setup, play_with};
use infl_train::mode::Mode;
use infl_train::train::TrainConfig;

/// A decision: the width set, and the features seen.
type Sample = (f64, [f64; N_FEATURES]);
type Samples = Arc<Mutex<Vec<Sample>>>;

struct Recorded {
    inner: Mlp,
    samples: Samples,
}

impl Policy for Recorded {
    fn knobs(&self, f: &Features) -> Knobs {
        let k = self.inner.knobs(f);
        self.samples.lock().unwrap().push((k.width, f.0));
        k
    }
    fn name(&self) -> &str {
        self.inner.name()
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (bank, file) = (&a[1], &a[2]);
    let seeds: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
    let threads: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(4);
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
        mode: Mode::Free,
    };
    let setup = Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        bank,
        &root
            .join("target/infl-train/width")
            .join(bank.to_lowercase()),
        &config.all_variants(),
    )
    .unwrap();
    let days = config.held_out_days();
    // Per day its samples, in day order whatever the threads.
    let per_day: Vec<Vec<Sample>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|k| {
                let (days, setup, mlp) = (&days, &setup, &mlp);
                scope.spawn(move || {
                    (k..days.len())
                        .step_by(threads)
                        .map(|j| {
                            let samples: Samples = Arc::new(Mutex::new(Vec::new()));
                            let policy = Box::new(Recorded {
                                inner: mlp.clone(),
                                samples: Arc::clone(&samples),
                            });
                            play_with(setup, days[j], Some(policy));
                            (j, std::mem::take(&mut *samples.lock().unwrap()))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut out = vec![Vec::new(); days.len()];
        for h in handles {
            for (j, s) in h.join().unwrap() {
                out[j] = s;
            }
        }
        out
    });
    let all: Vec<&Sample> = per_day.iter().flatten().collect();
    let mut widths: Vec<f64> = all.iter().map(|s| s.0).collect();
    widths.sort_by(f64::total_cmp);
    let q = |p: f64| widths[((widths.len() - 1) as f64 * p) as usize];
    let top = q(0.9);
    println!(
        "{bank}: {} decisions on {} days; width p10 {:.3}, p50 {:.3}, p90 {:.3}, max {:.3}",
        all.len(),
        days.len(),
        q(0.1),
        q(0.5),
        top,
        q(1.0)
    );
    let stats = |pick: &dyn Fn(&Sample) -> bool| -> ([f64; N_FEATURES], usize) {
        let mut m = [0.0; N_FEATURES];
        let mut n = 0;
        for s in all.iter().filter(|s| pick(s)) {
            for i in 0..N_FEATURES {
                m[i] += s.1[i];
            }
            n += 1;
        }
        (m.map(|x| x / n.max(1) as f64), n)
    };
    let (mean_all, _) = stats(&|_| true);
    let mut sd = [0.0; N_FEATURES];
    for s in &all {
        for i in 0..N_FEATURES {
            sd[i] += (s.1[i] - mean_all[i]).powi(2);
        }
    }
    let sd = sd.map(|x| (x / all.len() as f64).sqrt());
    let (mean_top, n_top) = stats(&|s| s.0 >= top);
    let mut z: Vec<(usize, f64)> = (0..N_FEATURES)
        .map(|i| {
            (
                i,
                if sd[i] > 1e-12 {
                    (mean_top[i] - mean_all[i]) / sd[i]
                } else {
                    0.0
                },
            )
        })
        .collect();
    z.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    println!(
        "top decile of width (>= {top:.3}, {n_top} decisions): features furthest from their mean, in sd:"
    );
    for (i, zi) in z.iter().take(6) {
        println!(
            "  {:<16} {:+.2} sd (top {:+.3} vs all {:+.3})",
            FEATURE_NAMES[*i], zi, mean_top[*i], mean_all[*i]
        );
    }
    // How width follows the time to the print, and share of days with a wide decile.
    let to_print = FEATURE_NAMES.iter().position(|n| *n == "to_print").unwrap();
    for (lo, hi) in [(0.0, 0.05), (0.05, 0.25), (0.25, 0.99), (0.99, 1.01)] {
        let w: Vec<f64> = all
            .iter()
            .filter(|s| s.1[to_print] >= lo && s.1[to_print] < hi)
            .map(|s| s.0)
            .collect();
        if !w.is_empty() {
            println!(
                "  to_print in [{lo}, {hi}): mean width {:.3} over {} decisions",
                w.iter().sum::<f64>() / w.len() as f64,
                w.len()
            );
        }
    }
}
