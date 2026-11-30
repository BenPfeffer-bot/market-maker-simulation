//! How coherent the market is, with a latent fair and quote-driven, on the same seeds.
//!
//! Definitions, chosen before the runs:
//! - the **mid** of a tenor is what the desk marks at (`Sim::mark_bp`), at the end of a step;
//! - **implied arbitrage**: the share of steps at which buying a listed spread on the spread
//!   screen and selling its legs on the outright ones, or the reverse, pays (DV01-neutral, at
//!   the touches, before any size);
//! - **lead-lag**: after a trade of at least a clip (an IDB trade, or an RFQ done), the move of
//!   the mid, signed by the aggressor (the client), 10 s and 5 min later: in the tenor, and the
//!   average of its two neighbours;
//! - **autocorrelation** of mid changes over a minute, at one minute (10y, pooled);
//! - **caused share**: the share of the mid changes (above 1e-3 bp) with a cause in the last five
//!   minutes: a trade (on the tape, in an auction, or an RFQ done) in the tenor, in a neighbour or
//!   in the other leg of a listed spread; a print or a headline; a move of Brent over five minutes
//!   beyond two standard deviations of its noise (0.3%). A quote is not a cause: every change
//!   follows one. What has no cause is what a trader calls random;
//! - **undone**: mid changes that the next change of that tenor undoes by more than half within a
//!   minute;
//! - **spread quotes**: the share of the mid changes at whose step nothing happened on the outright
//!   screen of that tenor, and something on the spread screens;
//! - the realised volatility of the 10y mid, per session, from one-minute changes;
//! - the dispersion of the dealers' opinions in the 10y, and its 95th percentile.
//!
//! Bounds of the quote-driven market, written before the runs they judge (seeds 1 to 100, without
//! and with the named banks; design review's bound on dealer trades is `market_sanity`'s): see
//! `Measures::problems`. The caused share counts Brent as defined above; counting it from where it
//! last counted is reported beside it, never instead.
//!
//! Seeds nobody had used, written before the runs they judge: 30001 to 30100 for the print and
//! Brent betas (`COHERENCE_FROM=30001`), 30101 to 30200 for a table, and 30201 to 30300 for the final
//! one, after trades were made to count over implied levels, as the design says. Anything else is
//! looked at on seeds 1 to 20.
//!
//! Second round, same rule and same bounds: 41001 to 41050 for the neighbours, 41101 to 41150 for
//! the dealer trades with banks, 41201 to 41250 for the volatility (bound: the realised volatility
//! of the 10y at least 85% of the latent fair's on the same seeds), 42001 to 42100 for the final
//! table; 42101 to 42200 for it again, after (a) and (c) were taken back (the requotes on news
//! made the market chase a sweep: the absurd offer paid millions). At most two attempts per target.

pub mod common;

use std::collections::BTreeMap;

use infl_core::{DriverId, Event, Instrument, Party, SimTime, SpreadId, Tenor};
use infl_data::ReplaySource;
use infl_sim::Sim;

fn zc(t: Tenor) -> Instrument {
    Instrument::HicpZc(t)
}

/// A cause counts for that many steps of a second.
const WINDOW: usize = 300;

/// Sums of one or several days.
#[derive(Clone, Debug, Default)]
struct Measures {
    steps: f64,
    arbitrage: f64,
    /// By horizon (10 s, 5 min): sum and count, of the tenor and of its neighbours.
    same: [(f64, f64); 2],
    near: [(f64, f64); 2],
    /// Sums of x, y, x², y², xy and count of consecutive one-minute changes of the 10y.
    auto: [f64; 6],
    changes: f64,
    caused: f64,
    by_spreads: f64,
    /// Also with Brent beyond its noise since it last was.
    caused_brent: f64,
    /// Sums of absolute changes: all, caused.
    size: [f64; 2],
    most_dealer_trades: f64,
    undone: f64,
    /// Realised variance of the 10y per day, bp².
    variance: f64,
    days: f64,
    dispersion: Vec<f64>,
    dealer_trades: f64,
    trades: f64,
    rfqs: [f64; 2],
    touch: (f64, f64),
    picks: f64,
}

impl Measures {
    fn add(mut self, o: &Self) -> Self {
        self.steps += o.steps;
        self.arbitrage += o.arbitrage;
        for h in 0..2 {
            for (a, b) in [(&mut self.same, o.same), (&mut self.near, o.near)] {
                a[h].0 += b[h].0;
                a[h].1 += b[h].1;
            }
        }
        for (a, b) in self.auto.iter_mut().zip(o.auto) {
            *a += b;
        }
        self.changes += o.changes;
        self.caused += o.caused;
        self.by_spreads += o.by_spreads;
        self.caused_brent += o.caused_brent;
        self.size[0] += o.size[0];
        self.size[1] += o.size[1];
        self.most_dealer_trades = self.most_dealer_trades.max(o.most_dealer_trades);
        self.undone += o.undone;
        self.variance += o.variance;
        self.days += o.days;
        self.dispersion.extend(&o.dispersion);
        self.dealer_trades += o.dealer_trades;
        self.trades += o.trades;
        for k in 0..2 {
            self.rfqs[k] += o.rfqs[k];
        }
        self.touch.0 += o.touch.0;
        self.touch.1 += o.touch.1;
        self.picks += o.picks;
        self
    }

    fn autocorrelation(&self) -> f64 {
        let [x, y, xx, yy, xy, n] = self.auto;
        let cov = xy / n - x / n * (y / n);
        cov / ((xx / n - (x / n).powi(2)) * (yy / n - (y / n).powi(2))).sqrt()
    }

    /// What is out of the bounds.
    fn problems(&self) -> Vec<String> {
        let of = |(sum, n): (f64, f64)| sum / n.max(1.0);
        let (same, near) = (self.same.map(of), self.near.map(of));
        let checks = [
            (
                "implied arbitrage, at most 0.01% of the time",
                self.arbitrage / self.steps <= 1e-4,
            ),
            (
                "caused share, at least 75%",
                self.caused / self.changes >= 0.75,
            ),
            ("undone, at most 10%", self.undone / self.changes <= 0.10),
            (
                "autocorrelation of one-minute changes, at most 0.05 either way",
                self.autocorrelation().abs() <= 0.05,
            ),
            (
                "after a trade, at most 0.1 bp between 10 s and 5 min",
                (same[1] - same[0]).abs() <= 0.1,
            ),
            (
                "neighbours, at least half of their move at 5 min done at 10 s",
                near[0] >= 0.5 * near[1],
            ),
            (
                "dealer trades, below 100 on any day",
                self.most_dealer_trades < 100.0,
            ),
        ];
        let bad = checks.into_iter().filter(|(_, ok)| !ok);
        bad.map(|(what, _)| what.to_string()).collect()
    }

    fn report(&self, name: &str) -> String {
        let of = |(sum, n): (f64, f64)| sum / n.max(1.0);
        let mut dispersion = self.dispersion.clone();
        dispersion.sort_by(f64::total_cmp);
        let at = |q: f64| {
            let k = (dispersion.len() as f64 * q) as usize;
            dispersion.get(k).copied().unwrap_or(0.0)
        };
        let per_day = |x: f64| x / self.days;
        format!(
            "{name}: implied arbitrage {:.3}% of the time; after a trade, same tenor {:+.3} bp at \
             10 s, {:+.3} at 5 min, neighbours {:+.3} and {:+.3}; autocorrelation of 1-minute \
             changes {:+.3}; {:.1}% of mid changes have a cause ({:.1}% counting Brent 0.3% from where it last counted; \
             {:.1}% of their size) ({:.0} changes a day, {:.1}% undone \
             within a minute, {:.1}% from spread quotes alone); 10y realised {:.2} bp a day; 10y touch {:.3} bp \
             wide; dispersion of opinions {:.2} bp (median), {:.2} (95%); trades a day {:.0}, of which {:.0} \
             between dealers ({:.0} on the worst day, {:.0} stale prices taken); RFQs a day {:.0} done, {:.0} not",
            100.0 * self.arbitrage / self.steps,
            of(self.same[0]),
            of(self.same[1]),
            of(self.near[0]),
            of(self.near[1]),
            self.autocorrelation(),
            100.0 * self.caused / self.changes,
            100.0 * self.caused_brent / self.changes,
            100.0 * self.size[1] / self.size[0],
            per_day(self.changes),
            100.0 * self.undone / self.changes,
            100.0 * self.by_spreads / self.changes,
            per_day(self.variance).sqrt(),
            of(self.touch),
            at(0.5),
            at(0.95),
            per_day(self.trades),
            per_day(self.dealer_trades),
            self.most_dealer_trades,
            per_day(self.picks),
            per_day(self.rfqs[0]),
            per_day(self.rfqs[1]),
        )
    }
}

fn session(seed: u64, quotes: bool) -> Sim<ReplaySource> {
    common::session(seed, true)
        .with_spreads(true)
        .with_brokers(true)
        .with_quotes(quotes)
}

fn day(seed: u64, quotes: bool) -> Measures {
    let mut sim = session(seed, quotes);
    let pillars = sim.pillars().to_vec();
    let n = pillars.len();
    let ten = pillars.iter().position(|t| t.n_years() == 10).unwrap();
    let mut m = Measures {
        days: 1.0,
        ..Measures::default()
    };
    let end = SimTime::from_hms(23, 0, 0);
    let mut mids: Vec<Vec<f64>> = Vec::new();
    // (step, pillar, sign) of the trades of at least a clip.
    let mut trades: Vec<(usize, usize, f64)> = Vec::new();
    // The steps at which each tenor's books changed, and the spreads'.
    let mut events: Vec<Vec<bool>> = Vec::new();
    let mut on_spreads: Vec<bool> = Vec::new();
    // The last cause in each tenor, and for all of them.
    let mut causes: Vec<Vec<Option<usize>>> = Vec::new();
    let mut cause: Vec<Option<usize>> = vec![None; n];
    let mut causes_brent: Vec<Vec<Option<usize>>> = Vec::new();
    let mut cause_brent: Vec<Option<usize>> = vec![None; n];
    let mut counted = 0.0;
    let mut brent: Vec<f64> = Vec::new();
    let mut last_brent = 0.0;
    let links: Vec<(usize, usize)> = SpreadId::listed()
        .iter()
        .map(|s| {
            let at = |t: Tenor| pillars.iter().position(|p| *p == t).unwrap();
            (at(s.short()), at(s.long()))
        })
        .collect();
    // The tenors a trade in `i` is a cause for.
    let linked = |i: usize, j: usize| i.abs_diff(j) <= 1 || links.contains(&(i.min(j), i.max(j)));
    let mut orders: BTreeMap<u64, usize> = BTreeMap::new();
    let mut rfqs = BTreeMap::new();
    sim.run_until(sim.time(), false);
    loop {
        let step = mids.len();
        let mut touched = vec![false; n];
        let mut spreads = false;
        let mut traded: Vec<usize> = Vec::new();
        let mut everywhere = false;
        let index = |i: Instrument| pillars.iter().position(|t| *t == i.tenor()).unwrap();
        for r in sim.take_events() {
            match &r.event {
                Event::IdbOrder {
                    order_id, instr, ..
                } => {
                    orders.insert(*order_id, index(*instr));
                    touched[index(*instr)] = true;
                }
                Event::IdbCancel { order_id } => touched[orders[order_id]] = true,
                Event::IdbTrade {
                    instr,
                    aggressor,
                    aggressor_side,
                    passive,
                    size_mm,
                    ..
                } => {
                    let i = index(*instr);
                    touched[i] = true;
                    traded.push(i);
                    m.trades += 1.0;
                    if let (Party::Dealer(_), Party::Dealer(_)) = (aggressor, passive) {
                        m.dealer_trades += 1.0;
                    }
                    if *size_mm >= infl_agents::params::idb_clip_mm(instr.tenor().n_years()) {
                        trades.push((step, i, aggressor_side.sign() as f64));
                    }
                }
                Event::RfqIn {
                    rfq_id,
                    instr,
                    client_side,
                    size_mm,
                    ..
                } => {
                    rfqs.insert(
                        *rfq_id,
                        (index(*instr), client_side.sign() as f64, *size_mm),
                    );
                }
                Event::RfqDone { rfq_id, .. } => {
                    let (i, sign, mm) = rfqs[rfq_id];
                    traded.push(i);
                    m.rfqs[0] += 1.0;
                    if mm >= infl_agents::params::idb_clip_mm(pillars[i].n_years()) {
                        trades.push((step, i, sign));
                    }
                }
                Event::SpreadTrade { spread, .. } => {
                    spreads = true;
                    traded.extend([index(spread.short_leg()), index(spread.long_leg())]);
                }
                Event::SpreadOrder { .. } | Event::SpreadCancel { .. } => spreads = true,
                Event::AuctionTrade { instr, .. } => traded.push(index(*instr)),
                Event::MacroRelease(_) | Event::Headline(_) => everywhere = true,
                Event::DriverTick {
                    driver: DriverId::Brent,
                    value,
                } => last_brent = *value,
                Event::AgentIntent { text, .. } if text.contains("takes a stale price") => {
                    m.picks += 1.0;
                }
                Event::RfqNoTrade { .. } => m.rfqs[1] += 1.0,
                _ => {}
            }
        }
        mids.push(pillars.iter().map(|t| sim.mark_bp(zc(*t))).collect());
        events.push(touched);
        on_spreads.push(spreads);
        brent.push(last_brent);
        let then: f64 = brent[step.saturating_sub(WINDOW)];
        everywhere |=
            then > 0.0 && (last_brent / then).ln().abs() > infl_agents::opinion::BRENT_NOISE;
        for (j, last) in cause.iter_mut().enumerate() {
            if everywhere || traded.iter().any(|i| linked(*i, j)) {
                *last = Some(step);
            }
        }
        causes.push(cause.clone());
        if counted <= 0.0 {
            counted = last_brent;
        }
        let drifted =
            counted > 0.0 && (last_brent / counted).ln().abs() > infl_agents::opinion::BRENT_NOISE;
        if drifted {
            counted = last_brent;
        }
        for (last, other) in cause_brent.iter_mut().zip(&cause) {
            *last = if drifted {
                Some(step)
            } else {
                (*last).max(*other)
            };
        }
        causes_brent.push(cause_brent.clone());
        m.steps += 1.0;
        for spread in sim.spreads() {
            let (bid, offer) = {
                let book = sim.spread_book(spread).unwrap();
                (
                    book.best_where(infl_core::Side::Buy, |_| true),
                    book.best_where(infl_core::Side::Sell, |_| true),
                )
            };
            let (implied_bid, implied_offer) = sim.implied_spread(spread, |_| true);
            let pays = |sells: Option<infl_core::Bp8>, buys: Option<infl_core::Bp8>| {
                sells.zip(buys).is_some_and(|(s, b)| s > b)
            };
            if pays(bid, implied_offer) || pays(implied_bid, offer) {
                m.arbitrage += 1.0;
                break;
            }
        }
        if let Some((bid, offer)) = sim.order_book(ten).touch_excluding(Party::Player) {
            m.touch.0 += (offer.0 - bid.0) as f64 / 8.0;
            m.touch.1 += 1.0;
        }
        if step.is_multiple_of(60)
            && let Some(d) = sim.dispersion_bp().get(ten)
        {
            m.dispersion.push(*d);
        }
        if sim.is_over() || !sim.step_toward(end) {
            break;
        }
    }
    m.most_dealer_trades = m.dealer_trades;
    let last = mids.len() - 1;
    for (h, steps) in [10, 300].into_iter().enumerate() {
        for &(k, i, sign) in &trades {
            // From the mid before the trade.
            if k == 0 || k + steps > last {
                continue;
            }
            let moved = |i: usize| sign * (mids[k + steps][i] - mids[k - 1][i]);
            m.same[h].0 += moved(i);
            m.same[h].1 += 1.0;
            let near: Vec<usize> = [i.wrapping_sub(1), i + 1]
                .into_iter()
                .filter(|j| *j < n)
                .collect();
            m.near[h].0 += near.iter().map(|j| moved(*j)).sum::<f64>() / near.len() as f64;
            m.near[h].1 += 1.0;
        }
    }
    let minutes: Vec<f64> = mids.iter().step_by(60).map(|x| x[ten]).collect();
    let changes: Vec<f64> = minutes.windows(2).map(|w| w[1] - w[0]).collect();
    m.variance = changes.iter().map(|x| x * x).sum();
    for w in changes.windows(2) {
        let (x, y) = (w[0], w[1]);
        for (a, b) in m.auto.iter_mut().zip([x, y, x * x, y * y, x * y, 1.0]) {
            *a += b;
        }
    }
    for i in 0..n {
        let mut before: Option<(usize, f64)> = None;
        for k in 1..mids.len() {
            let x = mids[k][i] - mids[k - 1][i];
            if x.abs() <= 1e-3 {
                continue;
            }
            let one = |yes: bool| f64::from(u8::from(yes));
            m.changes += 1.0;
            m.caused += one(causes[k][i].is_some_and(|c| k - c <= WINDOW));
            m.caused_brent += one(causes_brent[k][i].is_some_and(|c| k - c <= WINDOW));
            m.size[0] += x.abs();
            m.size[1] += one(causes[k][i].is_some_and(|c| k - c <= WINDOW)) * x.abs();
            m.by_spreads += one(!events[k][i] && on_spreads[k]);
            if let Some((at, was)) = before
                && k - at <= 60
                && x * was < 0.0
                && x.abs() > 0.5 * was.abs()
            {
                m.undone += 1.0;
            }
            before = Some((k, x));
        }
    }
    m
}

fn sweep(seeds: std::ops::RangeInclusive<u64>, quotes: bool) -> Measures {
    let seeds: Vec<u64> = seeds.collect();
    let workers = 4;
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let mine: Vec<u64> = seeds.iter().copied().skip(w).step_by(workers).collect();
                scope.spawn(move || {
                    let days = mine.into_iter().map(|s| day(s, quotes));
                    days.fold(Measures::default(), |a, b| a.add(&b))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .fold(Measures::default(), |a, b| a.add(&b))
    })
}

#[test]
#[ignore = "a measure, a minute: COHERENCE_DAYS=100"]
fn measure() {
    let days = std::env::var("COHERENCE_DAYS").map_or(10, |d| d.parse().unwrap());
    let from: u64 = std::env::var("COHERENCE_FROM").map_or(1, |d| d.parse().unwrap());
    for (quotes, name) in [(false, "latent fair"), (true, "quote-driven")] {
        let m = sweep(from..=from + days - 1, quotes);
        println!("{}\n    out of bounds: {:?}", m.report(name), m.problems());
    }
}
