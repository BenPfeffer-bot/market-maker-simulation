//! Beliefs against the truth: the stated 90 % intervals of every bank's trader, on the five
//! others by name and on their sum, every half hour of the shipped day, with a player that
//! quotes its clients and hedges. Read per bucket. The parameters were fitted on seeds 2001 to
//! 2060, which no test uses.

mod common;

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;

use infl_agents::belief::{BUCKETS, Target};
use infl_core::{Command, Event, EventRecord, Instrument, Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_risk::bucket_weights;
use infl_sim::{Sim, Stop};

const TITLES: [&str; BUCKETS] = ["2y", "5y", "10y", "15y", "20y", "30y"];
/// Half the width of a 90 % interval, in standard deviations.
const Z90: f64 = 1.644_854;
/// A position is a whole number of mm: below this it is the same, EUR/bp.
const SAME: f64 = 1.0;

fn session(seed: u64, bank: &str) -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let text = std::fs::read_to_string(root.join("scenarios/banks.toml")).unwrap();
    let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
    let sim = common::session(seed, true).with_spreads(true);
    sim.with_banks(&banks, bank).unwrap()
}

/// Positions by party and bucket, EUR/bp, from the journal.
#[derive(Default)]
struct Truth {
    held: BTreeMap<Party, [f64; BUCKETS]>,
    rfqs: BTreeMap<u64, (Instrument, Side, i64)>,
}

impl Truth {
    fn add(&mut self, sim: &Sim<ReplaySource>, who: Party, instr: Instrument, side: Side, mm: i64) {
        let pv01 = sim.player_book().pv01_table().get(instr.tenor());
        let dv01 = side.sign() as f64 * mm as f64 * pv01;
        let held = self.held.entry(who).or_default();
        for (k, w) in bucket_weights(instr.tenor().n_years()) {
            held[k] += w * dv01;
        }
    }

    fn pass(
        &mut self,
        sim: &Sim<ReplaySource>,
        (a, b): (Party, Party),
        instr: Instrument,
        side: Side,
        mm: i64,
    ) {
        self.add(sim, a, instr, side, mm);
        self.add(sim, b, instr, side.opposite(), mm);
    }

    fn apply(&mut self, sim: &Sim<ReplaySource>, events: &[EventRecord]) {
        for r in events {
            match &r.event {
                Event::RfqIn {
                    rfq_id,
                    instr,
                    client_side,
                    size_mm,
                    ..
                } => {
                    self.rfqs.insert(*rfq_id, (*instr, *client_side, *size_mm));
                }
                Event::RfqDone { rfq_id, winner, .. } => {
                    let (instr, side, mm) = self.rfqs[rfq_id];
                    self.add(sim, *winner, instr, side.opposite(), mm);
                }
                Event::IdbTrade {
                    instr,
                    aggressor,
                    aggressor_side,
                    passive,
                    size_mm,
                    ..
                } => {
                    self.pass(
                        sim,
                        (*aggressor, *passive),
                        *instr,
                        *aggressor_side,
                        *size_mm,
                    );
                }
                Event::AuctionTrade {
                    instr,
                    buyer,
                    seller,
                    size_mm,
                    ..
                } => {
                    self.pass(sim, (*buyer, *seller), *instr, Side::Buy, *size_mm);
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
                    for ((instr, side), mm) in spread
                        .legs(*aggressor_side)
                        .into_iter()
                        .zip([*short_mm, *size_mm])
                    {
                        self.pass(sim, (*aggressor, *passive), instr, side, mm);
                    }
                }
                _ => {}
            }
        }
    }

    fn of(&self, who: Party, bucket: usize) -> f64 {
        self.held.get(&who).map_or(0.0, |h| h[bucket])
    }
}

/// The player quotes every client a little off the mid and cuts half of what it holds every
/// quarter of an hour.
fn play(sim: &mut Sim<ReplaySource>, until: SimTime) {
    while let Stop::PlayerRfq(rfq_id) = sim.run_until(until, true) {
        let rfq = sim.rfq(rfq_id).unwrap().clone();
        let mark = sim.mark_bp(rfq.instr);
        let px = match rfq.client_side {
            Side::Buy => infl_agents::ceil_tick(mark + 0.4),
            Side::Sell => infl_agents::floor_tick(mark - 0.4),
        };
        let _ = sim.command(Command::QuoteRfq { rfq_id, px });
    }
    for (instr, mm) in sim.player_book().positions() {
        let side = if mm > 0 { Side::Sell } else { Side::Buy };
        let size_mm = (mm.abs() / 2).clamp(1, 25);
        let _ = sim.command(Command::Aggress {
            instr,
            side,
            size_mm,
        });
    }
}

/// (inside, all) by bucket, of the names and of the market; and the sum of z² and of squared
/// errors relative to the truth, to see how the spread is wrong.
#[derive(Clone, Debug, Default)]
struct Score {
    inside: [u32; BUCKETS],
    all: [u32; BUCKETS],
    truth2: [f64; BUCKETS],
    error2: [f64; BUCKETS],
    var: [f64; BUCKETS],
}

impl Score {
    fn add(&mut self, k: usize, mean: f64, var: f64, truth: f64) {
        self.all[k] += 1;
        let off = (truth - mean).abs();
        self.inside[k] += u32::from(off <= Z90 * var.sqrt() + SAME);
        self.truth2[k] += truth * truth;
        self.error2[k] += off * off;
        self.var[k] += var;
    }

    fn merge(&mut self, o: &Score) {
        for k in 0..BUCKETS {
            self.inside[k] += o.inside[k];
            self.all[k] += o.all[k];
            self.truth2[k] += o.truth2[k];
            self.error2[k] += o.error2[k];
            self.var[k] += o.var[k];
        }
    }

    fn cover(&self, k: usize) -> f64 {
        f64::from(self.inside[k]) / f64::from(self.all[k])
    }

    fn print(&self, what: &str) {
        for (k, title) in TITLES.iter().enumerate() {
            let rms = |x: f64| (x / f64::from(self.all[k])).sqrt() / 1000.0;
            println!(
                "{what:>6} {title:>3}: {:>5.1} % of {}; rms position {:.0}k, error {:.0}k, stated {:.0}k",
                100.0 * self.cover(k),
                self.all[k],
                rms(self.truth2[k]),
                rms(self.error2[k]),
                rms(self.var[k]),
            );
        }
    }
}

const BANKS: [&str; 6] = ["ORS", "KDM", "HLB", "BTV", "NRV", "CLG"];

fn day(seed: u64) -> [Score; 2] {
    let mut sim = session(seed, BANKS[(seed % 6) as usize]);
    let mut truth = Truth::default();
    let mut scores: [Score; 2] = Default::default();
    let step = 15 * SimTime::MINUTE;
    let (mut t, end) = (sim.config().start, sim.config().end);
    let mut quarter = 0;
    while t < end {
        t = t.plus(step).min(end);
        quarter += 1;
        play(&mut sim, t);
        let events = sim.take_events();
        truth.apply(&sim, &events);
        if quarter % 2 != 0 {
            continue;
        }
        let parties: Vec<Party> = std::iter::once(Party::Player)
            .chain((1..=5).map(Party::Dealer))
            .collect();
        for me in &parties[1..] {
            let beliefs = sim.trader_beliefs(*me).unwrap();
            for target in beliefs.targets() {
                for k in 0..BUCKETS {
                    let (what, held) = match target {
                        Target::Named(p) => (0, truth.of(p, k)),
                        Target::Market => {
                            let others = parties.iter().filter(|p| *p != me);
                            (1, others.map(|p| truth.of(*p, k)).sum())
                        }
                    };
                    let g = beliefs.at(target, k, sim.time()).unwrap();
                    scores[what].add(k, g.mean, g.var, held);
                }
            }
        }
    }
    scores
}

fn sweep(seeds: RangeInclusive<u64>) -> [Score; 2] {
    let seeds: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    let mut total: [Score; 2] = Default::default();
    std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(seeds.len().div_ceil(workers))
            .map(|chunk| scope.spawn(move || chunk.iter().map(|s| day(*s)).collect::<Vec<_>>()))
            .collect();
        for d in handles.into_iter().flat_map(|h| h.join().unwrap()) {
            total[0].merge(&d[0]);
            total[1].merge(&d[1]);
        }
    });
    total[0].print("names");
    total[1].print("market");
    total
}

#[track_caller]
fn assert_calibrated(scores: &[Score; 2]) {
    let mut bad = Vec::new();
    for (what, s) in ["names", "market"].iter().zip(scores) {
        for (k, title) in TITLES.iter().enumerate() {
            let cover = s.cover(k);
            if !(0.80..=0.97).contains(&cover) {
                bad.push(format!("{what} {title}: {:.1} %", 100.0 * cover));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn intervals_cover_the_truth_on_twenty_seeds() {
    assert_calibrated(&sweep(1..=20));
}

#[test]
#[ignore = "100 seeds, a minute or more in debug"]
fn intervals_cover_the_truth_on_a_hundred_seeds() {
    assert_calibrated(&sweep(1..=100));
}

/// Where the parameters come from: to run by hand.
#[test]
#[ignore = "the fit"]
fn fit() {
    sweep(2001..=2060);
}
