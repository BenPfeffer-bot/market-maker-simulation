//! Offline training of the banks' trader policies.
//!
//! # What it does
//!
//! Antithetic evolution strategies ([`es`]) over the parameters of a small MLP
//! (`infl_agents::policy::Mlp`), starting from a net that gives the bank's `Rules` knobs whatever
//! it sees ([`init`]). A candidate plays a batch of seeded days against an opponent in the
//! player's seat ([`fitness`]: idle, careless, careful, and the exploit bots of
//! `infl-sim/tests`); every candidate of a generation plays the same days. Days are synthetic
//! variants of the scenario day ([`variants`]): the print's surprise (both signs, 1-3 tenths) and
//! the Brent trend (as is, or mirrored around its open) change from seed to seed, so that a
//! policy cannot learn the day's script. What a run may change and what it is paid is its
//! [`mode`]: `state` (all but the output biases, which stay at Rules; a price on day-mean knobs
//! away from Rules and on trading less), `player` (the same, paid on what the bank makes on the
//! player), `bias` (a constant temperament, a reference) and `free`. A run ends with a held-out
//! test on seeds 1-20, never trained on, against Rules ([`train::held_out`],
//! [`train::refusals`]). Everything is driven by the seed: the same seed, whatever the number of
//! threads, gives the same weights file byte for byte.
//!
//! This crate sits above `infl-sim`: it may use threads (days run on `std::thread::scope`
//! workers, reduced in day order) and reads the wall clock for its logs only.
//!
//! # How to run
//!
//! ```text
//! cargo run --release -p infl-cli -- train --bank KDM --seed 1 --gens 30 --pop 16 --days 12 \
//!     --held-out 20 --threads 8 --brent-mirror --mode state --lambda 2e6 --activity-lambda 2e7 \
//!     --variants-dir <dir outside scenarios/> --out <weights.toml>
//! ```
//!
//! About 30-60 s a generation on 8 threads (216 days); wrap long runs in `caffeinate -i` on a
//! Mac, whose sleep pauses them. Tools (`examples/`): `analyse` (a weights file against Rules
//! and a control, by kind of day: knobs, activity, PnL in parts), `width_drivers` (what the
//! policy sees when it widens), `noise` and `noise_player` (signal and noise of an ES step).
//! The held-out test of shipped files: `cargo test --release -p infl-train --test held_out --
//! --include-ignored`.
//!
//! # Why no policy ships (2026-11-30)
//!
//! No run passed its acceptance, so `scenarios/policies/` holds no file and the banks run
//! `Rules`. Numbers, EUR per bank and day; held-out cells are down / none / up surprise ×
//! Brent as is / mirrored, 20 seeds each, paired against Rules.
//!
//! - Run 1 (`free`, before the hedging fix): +350..+590k (KDM) and +80..+190k (HLB) in all six
//!   cells, but by doing less: KDM's width went to 1.48 (cap 1.5), RFQs won 45 → 17 %, IDB
//!   161 → 60 mm a day; the same knobs in every cell. A re-tuned temperament, refused.
//! - Run 2 (`state`, before the hedging fix): KDM +89..+187k in 6/6 but IDB −20..−26 %;
//!   HLB −49k on down / mirrored. The constant-temperament controls won by trading a third or
//!   half as much (IDB −64 %, −50 %).
//! - Run 3 (`state` with the activity price, after the hedging fix, Rules now earning): KDM
//!   −105k..+30k, sd 200-345k, wins 40-60 %; knobs moving 0.04 of their range at most:
//!   indistinguishable from Rules. Refused; HLB not run.
//! - Noise (48 common days, antithetic pairs around the Rules net): even a step of σ 0.03 gives
//!   a per-day sd of 115-230k on the exit PnL, pairs differing by 9-47k, about one standard error
//!   (17-34k): the day is chaotic, a small knob change diverges it. On what the bank makes on the
//!   player (60 days): sd 51-86k, standard error 7-11k, pairs 0.2-2.3 standard errors apart,
//!   while Rules already takes 26k a day from a careless player. A gain of 20k would need
//!   about 450 days per candidate (9-15 h a bank here).
//!
//! The careful scripted player loses more than the careless one since the hedging fix (exit
//! −631k against −20k a day against KDM): a question of game design, left open.

pub mod es;
pub mod fitness;
pub mod init;
pub mod ledger;
pub mod mode;
pub mod train;
pub mod variants;
