//! The market without a player stays a market: 100 seeded days, auctions, spreads and brokers
//! on and off.
//!
//! The no-flow path of a seed is the same session without agents: the latent fair's other
//! terms (factors, Brent, prints, noise) do not depend on flow, so what is left is the
//! impact of the agents' trades. Every bound is a placeholder (reference/assumptions.md).

pub mod common;

use std::collections::BTreeMap;

use infl_core::{Event, EventRecord, Party, Side, SimTime, Tenor};

/// Off the no-flow path, bp, whatever the client flow.
const PATH_BP: f64 = 3.0;
/// More of it per EUR/bp of net client flow: what the design review expects to be left of a
/// trade after an hour, 0.1 bp per 100mm of 10y (92k EUR/bp).
const PATH_BP_PER_DV01: f64 = 0.1 / 92_000.0;
/// Off the neighbours' interpolation, beyond the no-flow curve, bp.
const KINK_BP: f64 = 15.0;
/// Inventory of one dealer in one tenor, EUR/bp. One LDI ticket of 100mm 30y is
/// 243k EUR/bp, so a bound below one ticket plus the hedge threshold means nothing.
const INVENTORY_DV01: f64 = 350_000.0;
/// Trades between dealers on the IDB in a day (design review).
const DEALER_TRADES: usize = 100;

fn end() -> SimTime {
    SimTime::from_hms(23, 0, 0)
}

/// Fair curve by snapshot time, bp.
type Curves = BTreeMap<SimTime, Vec<f64>>;

fn curves(events: &[EventRecord]) -> Curves {
    events
        .iter()
        .filter_map(|r| match &r.event {
            Event::FairCurveSnapshot { pillars } => {
                Some((r.t, pillars.iter().map(|(_, y)| y * 100.0).collect()))
            }
            _ => None,
        })
        .collect()
}

/// Fair curves of the seed's session without agents.
fn no_flow(seed: u64) -> Curves {
    let mut sim = common::no_flow_session(seed);
    sim.run_until(end(), false);
    curves(&sim.take_events())
}

/// What one day looked like.
#[derive(Clone, Debug, Default)]
struct Day {
    seed: u64,
    auctions: bool,
    spreads: bool,
    brokers: bool,
    /// Largest excess over the path bound, its tenor and time, bp (negative: inside).
    over_path_bp: f64,
    over_path_at: String,
    /// Largest distance from the no-flow path, bp.
    off_path_bp: f64,
    kink_bp: f64,
    kink_at: String,
    inventory_dv01: f64,
    inventory_at: String,
    dealer_trades: usize,
}

impl Day {
    fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut check = |bad: bool, text: String| {
            if bad {
                out.push(text);
            }
        };
        check(
            self.over_path_bp > 0.0,
            format!(
                "{:.1} bp off its path ({})",
                self.off_path_bp, self.over_path_at
            ),
        );
        check(
            self.kink_bp > KINK_BP,
            format!("{:.1} bp kink ({})", self.kink_bp, self.kink_at),
        );
        check(
            self.inventory_dv01 > INVENTORY_DV01,
            format!(
                "{:.0} EUR/bp inventory ({})",
                self.inventory_dv01, self.inventory_at
            ),
        );
        check(
            self.dealer_trades >= DEALER_TRADES,
            format!("{} dealer-to-dealer trades", self.dealer_trades),
        );
        out
    }
}

/// Plays one day without the player and measures it.
fn day(seed: u64, auctions: bool, spreads: bool, brokers: bool, reference: &Curves) -> Day {
    let sim = common::session(seed, auctions).with_spreads(spreads);
    let mut sim = sim.with_brokers(brokers);
    sim.run_until(end(), false);
    let pillars: Vec<Tenor> = sim.pillars().to_vec();
    let pv01: Vec<f64> = pillars
        .iter()
        .map(|t| sim.player_book().pv01_table().get(*t))
        .collect();
    let mut d = Day {
        seed,
        auctions,
        spreads,
        brokers,
        over_path_bp: f64::NEG_INFINITY,
        ..Day::default()
    };
    let index = |i: infl_core::Instrument| pillars.iter().position(|t| *t == i.tenor()).unwrap();
    let mut rfqs = BTreeMap::new();
    let mut client_dv01 = 0.0;
    let mut print: Option<SimTime> = None;
    let mut inventory: BTreeMap<(Party, usize), f64> = BTreeMap::new();
    // (who, side, pillar, EUR/bp) of a trade's two parties.
    for r in &sim.take_events() {
        let mut fills: Vec<(Party, Side, usize, i64)> = Vec::new();
        match &r.event {
            Event::RfqIn {
                rfq_id,
                client,
                instr,
                client_side,
                size_mm,
                ..
            } => {
                rfqs.insert(*rfq_id, (*client, *instr, *client_side, *size_mm));
            }
            Event::RfqDone { rfq_id, winner, .. } => {
                let (client, instr, side, mm) = rfqs[rfq_id];
                let i = index(instr);
                fills.push((client, side, i, mm));
                fills.push((*winner, side.opposite(), i, mm));
            }
            Event::IdbTrade {
                instr,
                aggressor,
                aggressor_side,
                passive,
                size_mm,
                ..
            } => {
                let i = index(*instr);
                fills.push((*aggressor, *aggressor_side, i, *size_mm));
                fills.push((*passive, aggressor_side.opposite(), i, *size_mm));
                if let (Party::Dealer(_), Party::Dealer(_)) = (aggressor, passive) {
                    d.dealer_trades += 1;
                }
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
                if let (Party::Dealer(_), Party::Dealer(_)) = (aggressor, passive) {
                    d.dealer_trades += 1;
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
            Event::MacroRelease(_) => print = Some(r.t),
            // Quote-driven, a print moves nothing until someone quotes: the dealers are away, then
            // wide, for five minutes (`PRINT_NORMAL_MS`), which are left out.
            Event::FairCurveSnapshot { .. }
                if common::with_quotes()
                    && print.is_some_and(|p| r.t.0 - p.0 < 5 * SimTime::MINUTE) => {}
            Event::FairCurveSnapshot { pillars: curve } => {
                let off: Vec<f64> = curve
                    .iter()
                    .zip(&reference[&r.t])
                    .map(|((_, y), no_flow)| y * 100.0 - no_flow)
                    .collect();
                let bound = PATH_BP + PATH_BP_PER_DV01 * f64::abs(client_dv01);
                for (i, x) in off.iter().enumerate() {
                    d.off_path_bp = d.off_path_bp.max(x.abs());
                    if x.abs() - bound > d.over_path_bp {
                        d.over_path_bp = x.abs() - bound;
                        d.over_path_at = format!("{} {}", pillars[i], r.t);
                    }
                    if i > 0 && i + 1 < off.len() {
                        let years = |k: usize| f64::from(pillars[k].n_years());
                        let w = (years(i) - years(i - 1)) / (years(i + 1) - years(i - 1));
                        let kink = (x - (1.0 - w) * off[i - 1] - w * off[i + 1]).abs();
                        if kink > d.kink_bp {
                            d.kink_bp = kink;
                            d.kink_at = format!("{} {}", pillars[i], r.t);
                        }
                    }
                }
            }
            _ => {}
        }
        for (who, side, i, mm) in fills {
            let dv01 = side.sign() as f64 * mm as f64 * pv01[i];
            match who {
                Party::Client(_) => client_dv01 += dv01,
                Party::Dealer(_) => {
                    let inv = inventory.entry((who, i)).or_insert(0.0);
                    *inv += dv01;
                    if inv.abs() > d.inventory_dv01 {
                        d.inventory_dv01 = inv.abs();
                        d.inventory_at = format!("{who} {} {}", pillars[i], r.t);
                    }
                }
                Party::Player => panic!("the player does not trade"),
            }
        }
    }
    d
}

/// Every seed with auctions and spreads on and off, in parallel.
fn sweep(seeds: std::ops::RangeInclusive<u64>, brokers: bool) -> Vec<Day> {
    let seeds: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let per_worker = seeds.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(per_worker)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .flat_map(|&seed| {
                            let reference = no_flow(seed);
                            [(true, false), (false, false), (true, true), (false, true)].map(
                                |(auctions, spreads)| {
                                    day(seed, auctions, spreads, brokers, &reference)
                                },
                            )
                        })
                        .collect::<Vec<Day>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

#[track_caller]
fn assert_sane(days: &[Day]) {
    let max = |f: &dyn Fn(&Day) -> f64| days.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let bad: Vec<(&Day, Vec<String>)> = days
        .iter()
        .map(|d| (d, d.problems()))
        .filter(|(_, p)| !p.is_empty())
        .collect();
    let on = |auctions| bad.iter().filter(|(d, _)| d.auctions == auctions).count();
    let with_spreads = bad.iter().filter(|(d, _)| d.spreads).count();
    let summary = format!(
        "{} days, {} broken ({} with auctions, {} without; {} with spreads); worst: {:.1} bp off the path \
         ({:+.1} bp against its bound), {:.1} bp kink, {:.0} EUR/bp inventory, {:.0} \
         dealer-to-dealer trades",
        days.len(),
        bad.len(),
        on(true),
        on(false),
        with_spreads,
        max(&|d| d.off_path_bp),
        max(&|d| d.over_path_bp),
        max(&|d| d.kink_bp),
        max(&|d| d.inventory_dv01),
        max(&|d| d.dealer_trades as f64),
    );
    println!("{summary}");
    let list: Vec<String> = bad
        .iter()
        .map(|(d, p)| {
            format!(
                "seed {} auctions {} spreads {} brokers {}: {}",
                d.seed,
                d.auctions,
                d.spreads,
                d.brokers,
                p.join("; ")
            )
        })
        .collect();
    assert!(bad.is_empty(), "{summary}\n{}", list.join("\n"));
}

fn assert_days_are_sane(seeds: std::ops::RangeInclusive<u64>, brokers: bool) {
    let n = seeds.clone().count();
    let days = sweep(seeds, brokers);
    for spreads in [false, true] {
        let of: Vec<Day> = days
            .iter()
            .filter(|d| d.spreads == spreads)
            .cloned()
            .collect();
        assert_eq!(of.len(), 2 * n);
        assert_sane(&of);
    }
}

#[test]
fn twenty_days_without_a_player_are_sane() {
    assert_days_are_sane(1..=20, false);
}

#[test]
fn twenty_days_with_brokers_are_sane() {
    assert_days_are_sane(1..=20, true);
}

#[test]
#[ignore = "100 seeds, a minute in debug"]
fn a_hundred_days_without_a_player_are_sane() {
    assert_days_are_sane(1..=100, false);
}

#[test]
#[ignore = "100 seeds, a minute in debug"]
fn a_hundred_days_with_brokers_are_sane() {
    assert_days_are_sane(1..=100, true);
}
