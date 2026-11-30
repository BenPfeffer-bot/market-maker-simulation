//! A player's bid too close to the offer is taken by a named bank at least as fast with the
//! traders' policies on as with Rules (P5 of the trader-policies spec, amended 2026-11-30).
//!
//! On each of twenty seeds, from 09:00 (two hours before the 11:00 flash), the player waits for
//! a calm minute on the 10y (the mid of the screen of others moved at most a tick over the last
//! 60 s) and bids 25mm an eighth of the typical width (`params::idb_width_bp`, 1 bp at 10y, so
//! one tick) under the offer of the screen of others: three quarters of a half-width above their
//! mid, beyond every Rules take margin (`1 - 0.5 aggressiveness`). The time to the first fill of
//! that bid by a named bank is measured, at most ten minutes; an unfilled bid counts as never.
//! Auctions off, so no interest is pulled around the bid. (A quarter width, half a half-width,
//! is below every Rules take margin: unfilled both ways, it compared nothing.)
//!
//! No trained policy ships (2026-11-30): the Rules-reproducing Mlps must give Rules' runs seed
//! for seed, and the trained case is asserted only when `scenarios/policies/` holds a file.

mod common;

use std::collections::VecDeque;

use infl_core::{Bp8, Command, Event, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_sim::Sim;

const SEEDS: std::ops::RangeInclusive<u64> = 1..=20;
const YEARS: u32 = 10;
const SIZE_MM: i64 = 25;
/// The last minute must have moved the mid of others by at most this, bp8 (one tick).
const CALM_BP8: f64 = 1.0;
const CAP_MS: i64 = 10 * SimTime::MINUTE;

fn zc() -> Instrument {
    Instrument::HicpZc(Tenor::years(YEARS).unwrap())
}

/// One bid: when, where, and how long a named bank took to hit it.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    posted: SimTime,
    bid: Bp8,
    offer: Bp8,
    /// Seconds to the first fill by a named bank, if any within the cap.
    filled_s: Option<f64>,
    by: Option<String>,
}

/// Plays one seed, the bid `ticks` under the offer of others.
fn run(mut sim: Sim<ReplaySource>, ticks: i64) -> Run {
    let p = sim.pillar_of(zc()).unwrap();
    let mut t = SimTime::from_hms(9, 0, 0);
    sim.run_until(t, false);
    let _ = sim.take_events();
    let mut mids: VecDeque<f64> = VecDeque::new();
    let (bid, offer) = loop {
        assert!(t < SimTime::from_hms(10, 30, 0), "no calm minute");
        t = t.plus(SimTime::SECOND);
        sim.run_until(t, false);
        let _ = sim.take_events();
        let Some((b, o)) = sim.order_book(p).touch_excluding(Party::Player) else {
            mids.clear();
            continue;
        };
        mids.push_back((b.0 + o.0) as f64 / 2.0);
        if mids.len() > 60 {
            mids.pop_front();
        }
        let (lo, hi) = mids
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), m| {
                (l.min(*m), h.max(*m))
            });
        if mids.len() == 60 && hi - lo <= CALM_BP8 {
            let bid = Bp8(o.0 - ticks);
            if bid.0 > b.0 {
                break (bid, o);
            }
        }
    };
    let posted = sim.time();
    sim.command(Command::Post {
        instr: zc(),
        side: Side::Buy,
        px: bid,
        size_mm: SIZE_MM,
    })
    .unwrap();
    let end = posted.plus(CAP_MS);
    let mut out = Run {
        posted,
        bid,
        offer,
        filled_s: None,
        by: None,
    };
    while sim.time() < end && out.filled_s.is_none() {
        sim.run_until(sim.time().plus(SimTime::SECOND), false);
        for r in sim.take_events() {
            let Event::IdbTrade {
                aggressor,
                passive: Party::Player,
                ..
            } = &r.event
            else {
                continue;
            };
            let named = matches!(aggressor, Party::Dealer(_)).then(|| sim.bank_of(*aggressor));
            if let Some(Some(code)) = named {
                out.filled_s = Some((r.t.0 - posted.0) as f64 / 1000.0);
                out.by = Some(code.to_owned());
                break;
            }
        }
    }
    out
}

/// Every seed, in parallel, in seed order.
fn sweep(make: fn(u64) -> Sim<ReplaySource>, ticks: i64) -> Vec<Run> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = SEEDS
            .map(|s| scope.spawn(move || run(make(s), ticks)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

/// Median seconds to the fill, an unfilled bid counting as never (infinity).
fn median(runs: &[Run]) -> f64 {
    let mut s: Vec<f64> = runs
        .iter()
        .map(|r| r.filled_s.unwrap_or(f64::INFINITY))
        .collect();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

fn show(r: &Run) -> String {
    match (&r.filled_s, &r.by) {
        (Some(s), Some(by)) => format!("{s:>5.0} s {by}"),
        _ => "never".into(),
    }
}

/// The bid an eighth of the typical width under the offer, in ticks.
fn eighth() -> i64 {
    (infl_agents::params::idb_width_bp(YEARS) * 8.0 / 8.0).round() as i64
}

/// Prints the seeds as a markdown table and the medians; returns them (policy, Rules).
fn report(label: &str, policy: &[Run], rules: &[Run]) -> (f64, f64) {
    println!("\n### {label}: bid {} tick(s) under the offer\n", eighth());
    println!(
        "| seed | policy: posted, bid/offer bp | policy: fill | Rules: posted, bid/offer bp | Rules: fill |"
    );
    println!("|---|---|---|---|---|");
    for ((seed, a), b) in SEEDS.zip(policy).zip(rules) {
        println!(
            "| {seed} | {} {:.3}/{:.3} | {} | {} {:.3}/{:.3} | {} |",
            a.posted,
            a.bid.as_bp(),
            a.offer.as_bp(),
            show(a),
            b.posted,
            b.bid.as_bp(),
            b.offer.as_bp(),
            show(b),
        );
    }
    let filled = |rs: &[Run]| rs.iter().filter(|r| r.filled_s.is_some()).count();
    let (mp, mr) = (median(policy), median(rules));
    println!(
        "\n{label}: median policy {mp:.1} s ({} of 20 filled), Rules {mr:.1} s ({} of 20 filled)",
        filled(policy),
        filled(rules)
    );
    (mp, mr)
}

fn rules_runs() -> Vec<Run> {
    sweep(|s| common::policies::rules_session(s, false), eighth())
}

/// The policy path with each policy bank on its temperament: Rules' runs, seed for seed, and
/// Rules do take the bid.
#[test]
fn rules_reproducing_policies_take_the_close_bid_as_rules_do() {
    use common::policies::{Weights, rules_session, with_weights};
    let make = |s| with_weights(rules_session(s, false), Weights::Rules);
    let policy = sweep(make, eighth());
    let rules = rules_runs();
    let (mp, mr) = report("Rules-reproducing Mlps vs Rules", &policy, &rules);
    assert_eq!(policy, rules);
    assert!(mr.is_finite(), "Rules never take the eighth-width bid");
    assert!(mp <= mr);
}

/// The trained weights `banks.toml` names, once some ship: the median time to the fill is no
/// longer than with Rules.
#[test]
fn a_close_bid_is_taken_at_least_as_fast_with_trained_policies() {
    use common::policies::{Weights, rules_session, trained_files, with_weights};
    let files = trained_files();
    if files.is_empty() {
        println!("skipped: no trained policy in scenarios/policies/");
        return;
    }
    println!("trained: {files:?}");
    let make = |s| with_weights(rules_session(s, false), Weights::Trained);
    let policy = sweep(make, eighth());
    let rules = rules_runs();
    let (mp, mr) = report("trained policies vs Rules", &policy, &rules);
    assert!(mp <= mr, "{mp} s > {mr} s");
}
