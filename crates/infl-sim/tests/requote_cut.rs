//! A dealer quote cut by its budget is whole again at its next requote (review rev-f M1, L1).
//!
//! A dealer's size in a tenor and direction is one budget over its outright and spread quotes;
//! what its resting orders trade uses it up and cuts its other quotes, until its next requote
//! renews it (`infl-agents/src/budget.rs`, `reference/assumptions.md`: back "at full size"). Over
//! whole headless days with spreads on, no dealer quote may rest below its due size past that
//! dealer's next requote.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use infl_agents::params::{idb_clip_mm, spread_clip_mm};
use infl_core::{Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_scenario::Scenario;
use infl_sim::Sim;

/// Headless days of the review were 52001-52020; seed 52008 is its example.
const SEEDS: std::ops::RangeInclusive<u64> = 52001..=52020;
/// Dealer ids of the default population.
const DEALERS: std::ops::RangeInclusive<u8> = 1..=8;
/// Default requote period of an unseated dealer (`Dealer::requote_every_ms`), seconds.
const REQUOTE_S: i64 = 10;
/// Around a print a dealer is out, then wider and smaller (half its clip) until 5 min after:
/// `PRINT_PULL_MS` and `PRINT_NORMAL_MS` of `infl-agents/src/params.rs`. Its change of stance
/// replaces every quote, so quotes first seen small in that window are not counted.
const PRINT_BEFORE_MS: i64 = 60_000;
const PRINT_AFTER_MS: i64 = 5 * 60_000 + 1_000;

/// One dealer quote seen below its due size.
#[derive(Clone, Debug)]
struct Small {
    dealer: u8,
    what: String,
    spread: bool,
    side: Side,
    /// When first seen small, and last seen.
    from: SimTime,
    to: SimTime,
    size_mm: i64,
    due_mm: i64,
    /// Was it whole once (so a partial fill left it small) or posted small?
    was_whole: bool,
    /// Rested small through one of its dealer's requotes.
    through_requote: bool,
}

/// Staggered requotes: dealer i requotes when t ≡ i seconds (mod period).
fn requotes(dealer: u8, t: SimTime) -> bool {
    (t.0 / 1000 - i64::from(dealer)).rem_euclid(REQUOTE_S) == 0
}

/// One resting dealer quote: order id, dealer, what (a spread?), side, size and due size.
type Quote = (u64, u8, String, bool, Side, i64, i64);

/// Every resting dealer quote.
fn quotes(sim: &Sim<ReplaySource>) -> Vec<Quote> {
    let mut out = Vec::new();
    for d in DEALERS {
        let who = Party::Dealer(d);
        for (i, tenor) in sim.pillars().iter().enumerate() {
            let due = idb_clip_mm(tenor.n_years());
            for o in sim.order_book(i).orders_of(who) {
                out.push((o.id, d, format!("{tenor}"), false, o.side, o.size_mm, due));
            }
        }
        for s in sim.spreads() {
            let due = spread_clip_mm(s.long().n_years());
            for o in sim.spread_book(s).unwrap().orders_of(who) {
                out.push((o.id, d, format!("{s}"), true, o.side, o.size_mm, due));
            }
        }
    }
    out
}

/// Of one day: how many spread and outright quotes were seen small, and those that rested
/// small through a requote.
type Day = ([usize; 2], Vec<Small>);

/// One headless day with spreads on.
fn day(seed: u64, prints: &[SimTime]) -> Day {
    let mut sim = common::session(seed, false).with_spreads(true);
    let mut small: BTreeMap<u64, Small> = BTreeMap::new();
    let mut whole = BTreeSet::new();
    let mut done = Vec::new();
    while !sim.is_over() {
        let next = sim.time().plus(SimTime::SECOND);
        sim.run_until(next, false);
        let t = sim.time();
        let mut seen = BTreeSet::new();
        for (id, dealer, what, spread, side, size_mm, due_mm) in quotes(&sim) {
            seen.insert(id);
            if size_mm >= due_mm {
                whole.insert(id);
                continue;
            }
            let was_whole = whole.contains(&id);
            let s = small.entry(id).or_insert(Small {
                dealer,
                what,
                spread,
                side,
                from: t,
                to: t,
                size_mm,
                due_mm,
                was_whole,
                through_requote: false,
            });
            s.to = t;
            s.size_mm = size_mm;
            if requotes(dealer, t) && s.from < t {
                s.through_requote = true;
            }
        }
        let gone: Vec<u64> = small
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        for id in gone {
            done.extend(small.remove(&id));
        }
        whole.retain(|id| seen.contains(id));
    }
    done.extend(small.into_values());
    let around = |t: SimTime| {
        prints
            .iter()
            .any(|p| t.0 >= p.0 - PRINT_BEFORE_MS && t.0 <= p.0 + PRINT_AFTER_MS)
    };
    let outrights = done.iter().filter(|s| !s.spread).count();
    let cut = [done.len() - outrights, outrights];
    done.retain(|s| s.through_requote && !around(s.from));
    (cut, done)
}

fn prints() -> Vec<SimTime> {
    let dir = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scenarios/2026-03-03"
    ));
    let s = Scenario::load(dir).unwrap();
    s.prints.iter().map(|p| p.time).collect()
}

#[test]
fn no_dealer_quote_rests_below_its_due_size_past_its_next_requote() {
    let prints = prints();
    let results: Vec<(u64, Day)> = std::thread::scope(|scope| {
        let runs: Vec<_> = SEEDS
            .map(|seed| {
                let prints = &prints;
                scope.spawn(move || (seed, day(seed, prints)))
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let mut all = Vec::new();
    let mut cut = [0; 2];
    for (seed, (seen, bad)) in results {
        cut = [cut[0] + seen[0], cut[1] + seen[1]];
        for s in bad {
            all.push((seed, s));
        }
    }
    all.sort_by_key(|(_, s)| -(s.to.0 - s.from.0));
    for (seed, s) in all.iter().take(15) {
        eprintln!(
            "seed {seed} dealer {} {} {:?} {} of {}mm from {} to {} ({} s){}",
            s.dealer,
            s.what,
            s.side,
            s.size_mm,
            s.due_mm,
            s.from,
            s.to,
            (s.to.0 - s.from.0) / 1000,
            if s.was_whole { ", partly filled" } else { "" },
        );
    }
    let kinds = |spread: bool, filled: bool| {
        all.iter()
            .filter(|(_, s)| s.spread == spread && s.was_whole == filled)
            .count()
    };
    eprintln!(
        "seen small: {} spread quotes, {} outrights; {} rested small past a requote: spreads {} posted small, {} partly filled; \
         outrights {} posted small, {} partly filled",
        cut[0],
        cut[1],
        all.len(),
        kinds(true, false),
        kinds(true, true),
        kinds(false, false),
        kinds(false, true),
    );
    // Not vacuous: budgets cut quotes and fills leave them small every day.
    let days = SEEDS.count();
    assert!(
        cut[0] > 10 * days && cut[1] > days,
        "seen small, spreads and outrights: {cut:?}"
    );
    assert!(
        all.is_empty(),
        "{} quotes rested small past a requote",
        all.len()
    );
}
