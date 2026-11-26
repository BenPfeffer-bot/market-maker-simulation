//! Agent sanity (PLAN.md section 10) that needs a session: who is paid by the flow, and what
//! the dealers carry. The shipped day, no player. The seeds are held out: no other test,
//! review or calibration uses them (they stop at 300).

pub mod common;

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::LazyLock;

use infl_core::{Event, Party, Side, SimTime};

const HELD_OUT: RangeInclusive<u64> = 1001..=1040;
/// A wider one: run by hand, `--ignored`.
const HELD_OUT_LONG: RangeInclusive<u64> = 1001..=1200;
/// Markout horizon.
const HORIZON_MS: i64 = 30 * SimTime::MINUTE;
/// Inventory of one dealer in one tenor, EUR/bp: the bound of `market_sanity`, not weakened.
const INVENTORY_DV01: f64 = 350_000.0;

/// A macro HF's fill, from its side.
#[derive(Clone, Copy, Debug)]
struct Fill {
    informed: bool,
    markout_bp: f64,
}

#[derive(Clone, Debug, Default)]
struct Day {
    seed: u64,
    fills: Vec<Fill>,
    /// Largest inventory of one dealer in one tenor, EUR/bp, and where.
    inventory_dv01: f64,
    inventory_at: String,
}

fn day(seed: u64, spreads: bool, brokers: bool) -> Day {
    let sim = common::session(seed, true).with_spreads(spreads);
    let mut sim = sim.with_brokers(brokers);
    sim.run_until(SimTime::from_hms(23, 0, 0), false);
    let pillars = sim.pillars().to_vec();
    let pv01: Vec<f64> = pillars
        .iter()
        .map(|t| sim.player_book().pv01_table().get(*t))
        .collect();
    let events = sim.take_events();
    let index = |i: infl_core::Instrument| pillars.iter().position(|t| *t == i.tenor()).unwrap();

    // Latent fair per pillar at each snapshot (one a minute).
    let mut fair: BTreeMap<SimTime, Vec<f64>> = BTreeMap::new();
    // Macro HF requests: what its last intent said, and the RFQ that came of it.
    let mut intent: BTreeMap<Party, bool> = BTreeMap::new();
    let mut rfqs = BTreeMap::new();
    let mut open: Vec<(SimTime, usize, Side, f64, bool)> = Vec::new();
    let mut inventory: BTreeMap<(Party, usize), f64> = BTreeMap::new();
    let mut d = Day {
        seed,
        ..Day::default()
    };
    for r in &events {
        // (who, side, pillar, mm)
        let mut fills: Vec<(Party, Side, usize, i64)> = Vec::new();
        match &r.event {
            Event::FairCurveSnapshot { pillars } => {
                let bp = pillars.iter().map(|(_, y)| y * 100.0).collect();
                fair.insert(r.t, bp);
            }
            Event::AgentIntent {
                agent,
                archetype,
                informed,
                ..
            } => {
                if archetype == "macro HF" {
                    intent.insert(*agent, *informed);
                }
            }
            Event::RfqIn {
                rfq_id,
                client,
                instr,
                client_side,
                size_mm,
                ..
            } => {
                let informed = intent.get(client).copied();
                rfqs.insert(*rfq_id, (*client, *instr, *client_side, *size_mm, informed));
            }
            Event::RfqDone {
                rfq_id, winner, px, ..
            } => {
                let (client, instr, side, mm, informed) = rfqs[rfq_id];
                let i = index(instr);
                if let Some(informed) = informed {
                    open.push((r.t, i, side, px.as_bp(), informed));
                }
                fills.push((client, side, i, mm));
                fills.push((*winner, side.opposite(), i, mm));
            }
            Event::IdbTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                px,
                size_mm,
                ..
            } => {
                let i = index(*instr);
                if let Some(informed) = intent.get(aggressor).copied() {
                    open.push((r.t, i, *aggressor_side, px.as_bp(), informed));
                }
                fills.push((*aggressor, *aggressor_side, i, *size_mm));
                fills.push((*passive, aggressor_side.opposite(), i, *size_mm));
            }
            Event::SpreadTrade {
                spread,
                aggressor,
                aggressor_side,
                passive,
                size_mm,
                short_mm,
                ..
            } => {
                let legs = spread.legs(*aggressor_side).into_iter();
                for ((instr, side), mm) in legs.zip([*short_mm, *size_mm]) {
                    let i = index(instr);
                    fills.push((*aggressor, side, i, mm));
                    fills.push((*passive, side.opposite(), i, mm));
                }
            }
            Event::AuctionTrade {
                instr,
                buyer,
                seller,
                size_mm,
                ..
            } => {
                let i = index(*instr);
                fills.push((*buyer, Side::Buy, i, *size_mm));
                fills.push((*seller, Side::Sell, i, *size_mm));
            }
            _ => {}
        }
        for (who, side, i, mm) in fills {
            if !matches!(who, Party::Dealer(_)) {
                continue;
            }
            let inv = inventory.entry((who, i)).or_insert(0.0);
            *inv += side.sign() as f64 * mm as f64 * pv01[i];
            if inv.abs() > d.inventory_dv01 {
                d.inventory_dv01 = inv.abs();
                d.inventory_at = format!("{who} {} {}", pillars[i], r.t);
            }
        }
    }
    // The first snapshot at or after the horizon; a fill too close to the end has none.
    for (t, i, side, px, informed) in open {
        if let Some((_, curve)) = fair.range(t.plus(HORIZON_MS)..).next() {
            d.fills.push(Fill {
                informed,
                markout_bp: side.sign() as f64 * (curve[i] - px),
            });
        }
    }
    d
}

fn sweep(seeds: RangeInclusive<u64>, spreads: bool, brokers: bool) -> Vec<Day> {
    let seeds: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let per_worker = seeds.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(per_worker)
            .map(|chunk| {
                let day = move |s: &u64| day(*s, spreads, brokers);
                scope.spawn(move || chunk.iter().map(day).collect::<Vec<_>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

/// (fills, mean, squared standard error) of a markout.
fn stats(days: &[Day], informed: bool) -> (usize, f64, f64) {
    let x: Vec<f64> = days
        .iter()
        .flat_map(|d| &d.fills)
        .filter(|f| f.informed == informed)
        .map(|f| f.markout_bp)
        .collect();
    let n = x.len() as f64;
    let mean = x.iter().sum::<f64>() / n;
    let var = x.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (x.len(), mean, var / n)
}

/// Informed fills gain more than uninformed ones by more than two standard errors.
#[track_caller]
fn assert_informed_flow_is_better(days: &[Day]) {
    let (n_i, mean_i, se2_i) = stats(days, true);
    let (n_u, mean_u, se2_u) = stats(days, false);
    let se = (se2_i + se2_u).sqrt();
    let summary = format!(
        "{} days, 30 min markout: informed {mean_i:+.2} bp ({n_i} fills), uninformed \
         {mean_u:+.2} bp ({n_u} fills), gap {:+.2} ± {se:.2}",
        days.len(),
        mean_i - mean_u,
    );
    println!("{summary}");
    assert!(n_i >= 20 && n_u >= 20, "too few fills: {summary}");
    assert!(mean_i - mean_u > 2.0 * se, "{summary}");
}

#[track_caller]
fn assert_inventory_bounded(days: &[Day]) {
    let worst = days.iter().map(|d| d.inventory_dv01).fold(0.0, f64::max);
    let over: Vec<String> = days
        .iter()
        .filter(|d| d.inventory_dv01 > INVENTORY_DV01)
        .map(|d| {
            format!(
                "seed {}: {:.0} {}",
                d.seed, d.inventory_dv01, d.inventory_at
            )
        })
        .collect();
    let summary = format!(
        "{} days, worst {worst:.0} EUR/bp, {} over the bound",
        days.len(),
        over.len()
    );
    println!("{summary}");
    assert!(worst > 0.0, "no dealer traded");
    assert!(over.is_empty(), "{summary}: {over:?}");
}

/// Both tests read the same days.
static DAYS: LazyLock<Vec<Day>> = LazyLock::new(|| sweep(HELD_OUT, false, false));

#[test]
fn informed_flow_marks_out_better_on_held_out_seeds() {
    assert_informed_flow_is_better(&DAYS);
}

#[test]
fn dealer_inventory_is_bounded_on_held_out_seeds() {
    assert_inventory_bounded(&DAYS);
}

/// Seed 1130 broke the inventory bound (one dealer won 50mm and then 100mm of 30y LDI buying
/// within 41 s) until dealers had a cap on what they quote to clients.
#[test]
#[ignore = "200 seeds, a minute or more in debug"]
fn the_same_over_the_wider_set() {
    let days = sweep(HELD_OUT_LONG, false, false);
    assert_informed_flow_is_better(&days);
    assert_inventory_bounded(&days);
}

#[test]
fn both_hold_with_spreads_on() {
    let days = sweep(HELD_OUT, true, false);
    assert_informed_flow_is_better(&days);
    assert_inventory_bounded(&days);
}

/// The wider set with spreads on.
#[test]
#[ignore = "200 seeds, a minute or more in debug"]
fn both_hold_with_spreads_on_over_the_wider_set() {
    let days = sweep(HELD_OUT_LONG, true, false);
    assert_informed_flow_is_better(&days);
    assert_inventory_bounded(&days);
}

#[test]
fn both_hold_with_brokers_on() {
    for spreads in [false, true] {
        let days = sweep(HELD_OUT, spreads, true);
        assert_informed_flow_is_better(&days);
        assert_inventory_bounded(&days);
    }
}

/// The wider set with brokers on.
#[test]
#[ignore = "200 seeds, a minute or more in debug"]
fn both_hold_with_brokers_on_over_the_wider_set() {
    let days = sweep(HELD_OUT_LONG, true, true);
    assert_informed_flow_is_better(&days);
    assert_inventory_bounded(&days);
}
