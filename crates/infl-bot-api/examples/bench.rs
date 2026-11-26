//! Days per second of the environment, one thread and eight:
//! `cargo run --release -p infl-bot-api --example bench [days per thread]`.

use std::path::Path;
use std::time::Instant;

use infl_bot_api::{Action, Env, EnvConfig, Observation, Player, run};
use infl_core::{Bp8, Command, Side};

/// Quotes every client half a bp off the mark.
struct Quoter;

impl Player for Quoter {
    fn act(&mut self, obs: &Observation) -> Action {
        let open = obs.rfqs.iter().filter(|r| r.quoted.is_none());
        Action::of(open.filter_map(|r| {
            let line = obs.instruments.iter().find(|x| x.instr == r.instr)?;
            let px = match r.client_side {
                Side::Buy => ((line.mark_bp + 0.5) * 8.0).ceil(),
                Side::Sell => ((line.mark_bp - 0.5) * 8.0).floor(),
            };
            Some(Command::QuoteRfq {
                rfq_id: r.rfq_id,
                px: Bp8(px as i64),
            })
        }))
    }
}

fn days(config: &EnvConfig, seeds: std::ops::Range<u64>) {
    let mut env = Env::new(config.clone()).expect("the shipped day");
    for seed in seeds {
        run(&mut env, seed, &mut Quoter);
    }
}

fn main() {
    let n: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20);
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let shipped = EnvConfig::new(
        root.join("scenarios"),
        "2026-03-03",
        root.join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let full = shipped.clone().with_auctions(true).with_spreads(true);
    for (what, config) in [
        ("no option", shipped),
        ("auctions and spreads", full.clone()),
        ("auctions, spreads and banks", full.with_bank("NRV")),
    ] {
        for threads in [1, 8] {
            let start = Instant::now();
            std::thread::scope(|scope| {
                for k in 0..threads {
                    let config = &config;
                    scope.spawn(move || days(config, k * n..(k + 1) * n));
                }
            });
            let rate = (threads * n) as f64 / start.elapsed().as_secs_f64();
            println!("{what}, {threads} threads: {rate:.1} days/s");
        }
    }
}
