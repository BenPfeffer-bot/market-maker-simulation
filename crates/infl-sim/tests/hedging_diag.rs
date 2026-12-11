//! Where a named bank's day goes, by bank: the client risk it takes by tenor, how and how fast
//! it is hedged, what it holds at the close, and the exit PnL in parts. A measuring tool, not a
//! check: `HEDGE_DIAG_DIR=<variants dir> HEDGE_DIAG_OUT=<file> cargo test --release -p infl-sim
//! --test hedging_diag -- --ignored --nocapture`. The variants are the trainer's synthetic days
//! (`<id>-{d,n,u}<k>[-bm]`, surprise of k tenths, Brent mirrored), the player idle at ORS.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use infl_core::{Command, Event, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_risk::{TradeRole, TradeVenue};
use infl_sim::{Inputs, Sim, Stop};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

/// One bank's day.
#[derive(Clone, Debug, Default)]
struct BankDay {
    code: String,
    kind: String,
    exit: f64,
    client_edge: f64,
    street_edge: f64,
    drift: f64,
    /// Of the drift: the latent fair's move since each trade.
    drift_fair: f64,
    exit_cost: f64,
    /// Client DV01 taken, signed, by pillar.
    client_by_pillar: Vec<f64>,
    client_gross: f64,
    /// Street DV01 that reduced the risk of the tenor (hedges), by how.
    hedged: BTreeMap<String, f64>,
    /// Street DV01 that added to it.
    added: BTreeMap<String, f64>,
    /// Of the client DV01, the share offset (first in, first out) by street trades within 10
    /// minutes, an hour, by the close.
    within_10m: f64,
    within_60m: f64,
    by_close: f64,
    /// Mean delay of what was offset, minutes.
    mean_lag_min: f64,
    hedge_intents: usize,
    close_by_pillar: Vec<f64>,
    close_total: f64,
    /// Largest bucket held at the close over the bucket limit.
    close_bucket_usage: f64,
    bucket_limit: f64,
    pillars: Vec<String>,
    /// Of the day, the same for every bank.
    d2d: usize,
}

fn how(role: TradeRole, venue: TradeVenue, cpty: Party) -> String {
    let who = match cpty {
        Party::Player => "player",
        Party::Dealer(_) => "dealer",
        Party::Client(_) => "client",
    };
    let r = match (venue, role) {
        (TradeVenue::Idb(_), TradeRole::IdbAggressive) => "idb-aggr",
        (TradeVenue::Idb(_), _) => "idb-pass",
        (TradeVenue::Auction(_), _) => "auction",
        (TradeVenue::Spread(_), _) => "spread",
        (TradeVenue::Fly(_), _) => "fly",
        (TradeVenue::Iota(_), _) => "iota",
        (TradeVenue::Rfq(_), _) => "rfq",
    };
    format!("{r}/{who}")
}

/// With `HEDGE_DIAG_OPPONENTS=1`, the player's seat plays the trainer's opponent of the seed
/// (`infl-train/src/fitness.rs`, by seed mod 6); otherwise it is idle.
fn opponents() -> bool {
    std::env::var("HEDGE_DIAG_OPPONENTS").is_ok_and(|v| v == "1")
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// The session and the hedging intents seen, by dealer.
struct Seat {
    sim: Sim<ReplaySource>,
    intents: BTreeMap<Party, usize>,
    /// Trades between dealers on the IDB and the spreads, as `market_sanity.rs` counts them.
    d2d: usize,
}

impl Seat {
    fn book(&mut self) {
        for r in self.sim.take_events() {
            match &r.event {
                Event::IdbTrade {
                    aggressor: Party::Dealer(_),
                    passive: Party::Dealer(_),
                    ..
                }
                | Event::SpreadTrade {
                    aggressor: Party::Dealer(_),
                    passive: Party::Dealer(_),
                    ..
                } => self.d2d += 1,
                _ => {}
            }
            if let Event::AgentIntent { agent, text, .. } = &r.event
                && text.starts_with("hedging")
            {
                *self.intents.entry(*agent).or_default() += 1;
            }
        }
    }

    fn run(&mut self, until: SimTime, stop_on_rfq: bool) -> Stop {
        let stop = self.sim.run_until(until, stop_on_rfq);
        self.book();
        stop
    }

    fn send(&mut self, cmd: Command) {
        let _ = self.sim.command(cmd);
        self.book();
    }

    fn until(&mut self, t: SimTime) {
        while self.sim.time() < t && !self.sim.is_over() {
            let next = self.sim.time().plus(SimTime::SECOND);
            self.run(next, false);
        }
    }

    fn wait(&mut self, s: i64) {
        self.until(self.sim.time().plus(s * SimTime::SECOND));
    }

    fn aggress(&mut self, years: u32, side: Side, size_mm: i64) {
        let instr = zc(years);
        self.send(Command::Aggress {
            instr,
            side,
            size_mm,
        });
    }

    fn flatten(&mut self, tries: usize) {
        for _ in 0..tries {
            let open = self.sim.player_book().positions();
            if open.is_empty() {
                return;
            }
            for (instr, mm) in open {
                let side = if mm > 0 { Side::Sell } else { Side::Buy };
                self.aggress(instr.tenor().n_years(), side, mm.abs());
            }
            self.wait(10);
        }
    }

    /// As `infl-train/src/fitness.rs` `Day::play`.
    fn play(&mut self, seed: u64) {
        let at = SimTime::from_hms;
        match seed % 6 {
            0 => {}
            1 => self.quoter(false),
            2 => self.quoter(true),
            3 => {
                self.until(at(7, 30, 4));
                for _ in 0..4 {
                    for _ in 0..3 {
                        self.aggress(3, Side::Buy, 25);
                    }
                    self.wait(10);
                }
                self.until(at(10, 50, 0));
                self.flatten(40);
            }
            4 => {
                self.until(at(14, 10, 0));
                for _ in 0..4 {
                    for _ in 0..3 {
                        self.aggress(10, Side::Buy, 25);
                    }
                    self.wait(10);
                }
                for _ in 0..20 {
                    for _ in 0..25 {
                        self.aggress(10, Side::Buy, 1);
                    }
                    self.wait(10);
                }
                self.flatten(60);
            }
            _ => {
                self.until(at(11, 0, 0));
                for years in [1, 2, 3, 4, 5, 7, 10] {
                    for _ in 0..4 {
                        self.aggress(years, Side::Buy, 100);
                    }
                }
                self.wait(10);
                self.flatten(12);
            }
        }
    }

    /// The careless and careful players of `banks_players.rs`.
    fn quoter(&mut self, careful: bool) {
        const QUOTED: [u32; 4] = [2, 5, 10, 30];
        let end = self.sim.config().end;
        let flash = SimTime::from_hms(11, 0, 0);
        let every = if careful {
            10 * SimTime::SECOND
        } else {
            30 * SimTime::MINUTE
        };
        let mut next = self.sim.config().start;
        while self.sim.time() < end {
            next = next.plus(every).min(end);
            while let Stop::PlayerRfq(rfq_id) = self.run(next, true) {
                let Some(rfq) = self.sim.rfq(rfq_id).cloned() else {
                    break;
                };
                let mark = self.sim.mark_bp(rfq.instr);
                let years = rfq.instr.tenor().n_years();
                let half = infl_agents::params::rfq_half_bp(years, rfq.size_mm);
                let px = match rfq.client_side {
                    Side::Buy => infl_agents::ceil_tick(mark + half),
                    Side::Sell => infl_agents::floor_tick(mark - half),
                };
                self.send(Command::QuoteRfq { rfq_id, px });
            }
            if self.sim.is_over() {
                break;
            }
            let around = (-60..=300).contains(&((self.sim.time().0 - flash.0) / 1000));
            self.send(Command::CancelAll);
            if !(careful && around) {
                for y in QUOTED {
                    let mark = self.sim.mark_bp(zc(y));
                    let half = infl_agents::params::idb_width_bp(y) / 2.0;
                    self.send(Command::TwoWay {
                        instr: zc(y),
                        bid: infl_agents::floor_tick(mark - half),
                        offer: infl_agents::ceil_tick(mark + half),
                        size_mm: 10,
                    });
                }
            }
            if careful && !around {
                for (instr, mm) in self.sim.player_book().positions() {
                    let pv01 = self.sim.player_book().pv01_table().get(instr.tenor());
                    if (mm as f64 * pv01).abs() > 25_000.0 {
                        let side = if mm > 0 { Side::Sell } else { Side::Buy };
                        self.aggress(instr.tenor().n_years(), side, mm.abs().min(5));
                    }
                }
            }
        }
    }
}

fn kinds(seed: u64) -> Vec<(String, String)> {
    let k = 1 + seed % 3;
    let mut v = Vec::new();
    for bm in ["", "-bm"] {
        for (name, s) in [
            ("down", format!("d{k}")),
            ("none", "n0".into()),
            ("up", format!("u{k}")),
        ] {
            let oil = if bm.is_empty() { "as_is" } else { "mirrored" };
            v.push((format!("{name}_{oil}"), format!("2026-03-03-{s}{bm}")));
        }
    }
    v
}

fn play(dir: &Path, id: &str, kind: &str, seed: u64) -> Vec<BankDay> {
    let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
    let inputs = Inputs::load(dir, id, &fixings)
        .unwrap()
        .with_bank(dir, Some("ORS"))
        .unwrap();
    let (_, _, sim) = inputs.session(Some(seed), true).unwrap();
    let sim = sim.with_spreads(true);
    let mut seat = Seat {
        sim,
        intents: BTreeMap::new(),
        d2d: 0,
    };
    let start = seat.sim.config().start;
    seat.run(start, false);
    if opponents() {
        seat.play(seed);
    }
    let end = seat.sim.config().end;
    while !seat.sim.is_over() {
        seat.run(end, false);
    }
    let Seat { sim, intents, d2d } = seat;
    let pillars = sim.pillars().to_vec();
    let mut out = Vec::new();
    for d in 1..=5u8 {
        let who = Party::Dealer(d);
        let Some(code) = sim.bank_of(who).map(str::to_owned) else {
            continue;
        };
        let bank = sim.bank(who).unwrap().clone();
        let book = sim.bank_book_of(&code).unwrap();
        let pv01 = |instr: infl_core::Instrument| book.pv01_table().get(instr.tenor());
        let exit = sim.bank_exit_pnl(&code).unwrap();
        let mut day = BankDay {
            code: code.clone(),
            kind: kind.into(),
            exit,
            client_by_pillar: vec![0.0; pillars.len()],
            close_by_pillar: vec![0.0; pillars.len()],
            bucket_limit: bank.limits.bucket_dv01,
            pillars: pillars.iter().map(|t| t.to_string()).collect(),
            d2d,
            hedge_intents: intents.get(&who).copied().unwrap_or(0),
            ..Default::default()
        };
        // Open client lots by pillar: (time, signed dv01 left).
        let mut lots: Vec<Vec<(SimTime, f64)>> = vec![Vec::new(); pillars.len()];
        let mut held = vec![0.0; pillars.len()];
        let (mut w10, mut w60, mut wall, mut lag) = (0.0, 0.0, 0.0, 0.0);
        for tr in book.trades() {
            let i = sim.pillar_of(tr.instr).unwrap();
            let dv01 = tr.side.sign() as f64 * tr.size_mm as f64 * pv01(tr.instr);
            let edge = dv01 * (tr.mid_bp - tr.px.as_bp());
            day.drift += dv01 * (sim.mark_bp(tr.instr) - tr.mid_bp);
            day.drift_fair += dv01 * (sim.market().fair_bp(i) - tr.fair_bp);
            if matches!(tr.venue, TradeVenue::Rfq(_)) {
                day.client_edge += edge;
                day.client_by_pillar[i] += dv01;
                day.client_gross += dv01.abs();
                lots[i].push((tr.t, dv01));
            } else {
                day.street_edge += edge;
                let reduces = held[i] * dv01 < 0.0;
                let key = how(tr.role, tr.venue, tr.counterparty);
                let m = if reduces {
                    &mut day.hedged
                } else {
                    &mut day.added
                };
                *m.entry(key).or_default() += dv01.abs();
                // Offsets the oldest client lots of the other sign.
                let mut left = dv01;
                for lot in lots[i].iter_mut() {
                    if left == 0.0 || lot.1 * left >= 0.0 {
                        continue;
                    }
                    let take = left.abs().min(lot.1.abs());
                    let delay = (tr.t.0 - lot.0.0) as f64 / 60_000.0;
                    if delay <= 10.0 {
                        w10 += take;
                    }
                    if delay <= 60.0 {
                        w60 += take;
                    }
                    wall += take;
                    lag += take * delay;
                    lot.1 -= lot.1.signum() * take;
                    left -= left.signum() * take;
                }
                lots[i].retain(|l| l.1.abs() > 1e-9);
            }
            held[i] += dv01;
        }
        let g = day.client_gross.max(1.0);
        day.within_10m = w10 / g;
        day.within_60m = w60 / g;
        day.by_close = wall / g;
        day.mean_lag_min = if wall > 0.0 { lag / wall } else { 0.0 };
        for (instr, _) in book.positions() {
            let i = sim.pillar_of(instr).unwrap();
            day.close_by_pillar[i] = book.dv01(instr);
        }
        day.close_total = book.total_dv01();
        let (buckets, _) = sim.bank_limit_usage(&code).unwrap();
        day.close_bucket_usage = buckets.iter().fold(0.0_f64, |a, b| a.max(*b)) / day.bucket_limit;
        let mtm = book.pnl(|i| sim.mark_bp(i));
        day.exit_cost = exit - mtm;
        out.push(day);
    }
    out
}

fn mean(v: &[&BankDay], f: impl Fn(&BankDay) -> f64) -> f64 {
    v.iter().map(|d| f(d)).sum::<f64>() / v.len().max(1) as f64
}

fn report(days: &[BankDay], pillars: &[String]) -> String {
    let mut s = String::new();
    let codes: Vec<String> = {
        let mut c: Vec<String> = days.iter().map(|d| d.code.clone()).collect();
        c.sort();
        c.dedup();
        c
    };
    let cells = [
        "down_as_is",
        "none_as_is",
        "up_as_is",
        "down_mirrored",
        "none_mirrored",
        "up_mirrored",
    ];
    let groups: [(&str, &[&str]); 3] = [
        (
            "none/mirrored",
            &[
                "none_as_is",
                "none_mirrored",
                "down_mirrored",
                "up_mirrored",
            ],
        ),
        (
            "surprise",
            &["down_as_is", "up_as_is", "down_mirrored", "up_mirrored"],
        ),
        ("all", &cells),
    ];
    for code in &codes {
        let of: Vec<&BankDay> = days.iter().filter(|d| &d.code == code).collect();
        let limit = of[0].bucket_limit;
        writeln!(s, "## {code} (bucket limit {limit:.0}, n {})", of.len()).unwrap();
        for cell in cells {
            let c: Vec<&BankDay> = of.iter().copied().filter(|d| d.kind == cell).collect();
            line(&mut s, cell, &c);
        }
        for (name, kinds) in groups {
            let c: Vec<&BankDay> = of
                .iter()
                .copied()
                .filter(|d| kinds.contains(&d.kind.as_str()))
                .collect();
            line(&mut s, name, &c);
        }
        let all: Vec<&BankDay> = of.clone();
        let by = |f: &dyn Fn(&BankDay, usize) -> f64| {
            (0..pillars.len())
                .map(|i| format!("{} {:+.0}k", pillars[i], mean(&all, |d| f(d, i)) / 1e3))
                .collect::<Vec<_>>()
                .join(" ")
        };
        writeln!(
            s,
            "  client dv01 by tenor: {}",
            by(&|d, i| d.client_by_pillar[i])
        )
        .unwrap();
        writeln!(
            s,
            "  close dv01 by tenor:  {}",
            by(&|d, i| d.close_by_pillar[i])
        )
        .unwrap();
        let mut keys: Vec<String> = all.iter().flat_map(|d| d.hedged.keys().cloned()).collect();
        keys.extend(all.iter().flat_map(|d| d.added.keys().cloned()));
        keys.sort();
        keys.dedup();
        let h: Vec<String> = keys
            .iter()
            .map(|k| {
                format!(
                    "{k} -{:.0}k/+{:.0}k",
                    mean(&all, |d| d.hedged.get(k).copied().unwrap_or(0.0)) / 1e3,
                    mean(&all, |d| d.added.get(k).copied().unwrap_or(0.0)) / 1e3
                )
            })
            .collect();
        writeln!(s, "  street dv01 reducing/adding: {}", h.join(", ")).unwrap();
        writeln!(
            s,
            "  client gross {:.0}k; offset within 10m {:.0} %, 60m {:.0} %, by close {:.0} %; mean lag {:.0} min; hedge intents {:.1}/day",
            mean(&all, |d| d.client_gross) / 1e3,
            100.0 * mean(&all, |d| d.within_10m),
            100.0 * mean(&all, |d| d.within_60m),
            100.0 * mean(&all, |d| d.by_close),
            mean(&all, |d| d.mean_lag_min),
            mean(&all, |d| d.hedge_intents as f64),
        )
        .unwrap();
    }
    // The street: what all the banks together took from clients and hold at the close.
    let n = days.len() as f64 / codes.len() as f64;
    let street: Vec<String> = (0..pillars.len())
        .map(|i| {
            let c: f64 = days.iter().map(|d| d.client_by_pillar[i]).sum::<f64>() / n;
            let h: f64 = days.iter().map(|d| d.close_by_pillar[i]).sum::<f64>() / n;
            format!("{} {:+.0}k/{:+.0}k", pillars[i], c / 1e3, h / 1e3)
        })
        .collect();
    writeln!(
        s,
        "## street (all banks, per day): client taken / close held: {}",
        street.join(" ")
    )
    .unwrap();
    let d2d: Vec<usize> = days.iter().step_by(codes.len()).map(|d| d.d2d).collect();
    writeln!(
        s,
        "## dealer-to-dealer trades per day: mean {:.0}, max {}, days >= 100: {} of {}",
        d2d.iter().sum::<usize>() as f64 / d2d.len() as f64,
        d2d.iter().max().unwrap(),
        d2d.iter().filter(|n| **n >= 100).count(),
        d2d.len()
    )
    .unwrap();
    let sum = |f: &dyn Fn(&BankDay) -> f64| days.iter().map(f).sum::<f64>() / n / 1e3;
    writeln!(
        s,
        "## street PnL per day (sum of banks): exit {:+.0}k = client {:+.0}k + street {:+.0}k + drift {:+.0}k (fair {:+.0}k) + exit cost {:+.0}k",
        sum(&|d| d.exit),
        sum(&|d| d.client_edge),
        sum(&|d| d.street_edge),
        sum(&|d| d.drift),
        sum(&|d| d.drift_fair),
        sum(&|d| d.exit_cost),
    )
    .unwrap();
    s
}

fn line(s: &mut String, name: &str, c: &[&BankDay]) {
    writeln!(
        s,
        "  {name:<14} exit {:+8.0}k = client {:+7.0}k + street {:+6.0}k + drift {:+7.0}k (fair {:+7.0}k) + exit cost {:+7.0}k | close {:+5.0}k, max bucket {:.0} % | n {}",
        mean(c, |d| d.exit) / 1e3,
        mean(c, |d| d.client_edge) / 1e3,
        mean(c, |d| d.street_edge) / 1e3,
        mean(c, |d| d.drift) / 1e3,
        mean(c, |d| d.drift_fair) / 1e3,
        mean(c, |d| d.exit_cost) / 1e3,
        mean(c, |d| d.close_total) / 1e3,
        100.0 * mean(c, |d| d.close_bucket_usage),
        c.len(),
    )
    .unwrap();
}

#[test]
#[ignore = "measuring tool, minutes in release"]
fn where_a_banks_day_goes() {
    let dir = PathBuf::from(std::env::var("HEDGE_DIAG_DIR").expect("HEDGE_DIAG_DIR"));
    let seeds: u64 = std::env::var("HEDGE_DIAG_SEEDS").map_or(20, |s| s.parse().unwrap());
    let threads: usize = std::env::var("HEDGE_DIAG_THREADS").map_or(8, |s| s.parse().unwrap());
    let jobs: Vec<(u64, String, String)> = (1..=seeds)
        .flat_map(|seed| kinds(seed).into_iter().map(move |(k, id)| (seed, k, id)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some((seed, kind, id)) = jobs.get(k) else {
                        break;
                    };
                    let r = play(&dir, id, kind, *seed);
                    results.lock().unwrap().push((k, r));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);
    let days: Vec<BankDay> = results.into_iter().flat_map(|r| r.1).collect();
    let names = days[0].pillars.clone();
    let text = report(&days, &names);
    println!("{text}");
    if let Ok(path) = std::env::var("HEDGE_DIAG_OUT") {
        std::fs::write(path, text).unwrap();
    }
}

/// What the dealer-to-dealer trades of one day of `market_sanity_banks` are, by the aggressor's
/// intent at the same instant. `HEDGE_DAY=<seed>,<auctions>,<brokers>`.
#[test]
#[ignore = "measuring tool"]
fn what_the_dealer_trades_of_a_day_are() {
    let spec = std::env::var("HEDGE_DAY").unwrap_or("8,false,true".into());
    let v: Vec<&str> = spec.split(',').collect();
    let (seed, auctions, brokers): (u64, bool, bool) = (
        v[0].parse().unwrap(),
        v[1].parse().unwrap(),
        v[2].parse().unwrap(),
    );
    let spreads = v.get(3).is_some_and(|x| *x == "true");
    let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
    let dir = root().join("scenarios");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings)
        .unwrap()
        .with_bank(&dir, Some("ORS"))
        .unwrap();
    let (_, _, sim) = inputs.session(Some(seed), auctions).unwrap();
    let mut sim = sim.with_spreads(spreads).with_brokers(brokers);
    sim.run_until(SimTime::from_hms(23, 0, 0), false);
    let mut last: BTreeMap<Party, (SimTime, String)> = BTreeMap::new();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut before = String::new();
    for r in sim.take_events() {
        let name: String = format!("{:?}", r.event)
            .chars()
            .take_while(|c| c.is_alphanumeric())
            .collect();
        let prev = std::mem::replace(&mut before, name);
        match &r.event {
            Event::AgentIntent { agent, text, .. } => {
                if text.contains("takes a stale price") || text.starts_with("hedging") {
                    let what: String = text.split(':').next().unwrap_or("").into();
                    *kinds.entry(format!("intent {agent} {what}")).or_default() += 1;
                }
                let w: Vec<&str> = text.split_whitespace().take(3).collect();
                last.insert(*agent, (r.t, w.join(" ")));
            }
            Event::IdbTrade {
                aggressor: a @ Party::Dealer(_),
                passive: Party::Dealer(_),
                instr,
                ..
            } => {
                let why = match last.get(a) {
                    Some((t, w)) if *t == r.t => w.clone(),
                    _ => format!("no intent, after {prev}"),
                };
                *kinds
                    .entry(format!("idb {} | {why}", instr.tenor()))
                    .or_default() += 1;
            }
            Event::SpreadTrade {
                aggressor: Party::Dealer(_),
                passive: Party::Dealer(_),
                ..
            } => {
                *kinds.entry("spread".into()).or_default() += 1;
            }
            _ => {}
        }
    }
    let total: usize = kinds
        .iter()
        .filter(|(k, _)| !k.starts_with("intent"))
        .map(|(_, n)| n)
        .sum();
    println!("{spec}: {total} dealer-to-dealer trades");
    for (k, n) in kinds {
        println!("  {n:4} {k}");
    }
}

/// The days `trader_rules.rs` pins, as it plays them, with their hashes: to re-pin.
#[test]
#[ignore = "measuring tool"]
fn trader_rules_hashes() {
    for (seed, quotes) in [(42, false), (7, false), (42, true)] {
        let (_, _, sim) = infl_sim::load_session(
            &root().join("scenarios"),
            "2026-03-03",
            &root().join("data/fixings/hicpxt_ea_i15.csv"),
            Some(seed),
            false,
        )
        .unwrap();
        let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
        let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
        let mut sim: Sim<_> = sim.with_quotes(quotes).with_banks(&banks, "ORS").unwrap();
        sim.run_until(SimTime::from_hms(23, 0, 0), false);
        let events = sim.take_events();
        println!(
            "({seed}, {quotes}, {:#018x})",
            infl_sim::hash_events(&events)
        );
    }
}

/// The close bid of guard's `policies_close_bid.rs` under Rules (banks of the file, the player at
/// ORS, auctions off): from 09:00, after a calm minute on the 10y, the player bids 25mm one tick
/// (an eighth of the width) under the offer of others; seconds to the first fill by a named bank,
/// at most ten minutes, by seed, and the median (unfilled = never).
#[test]
#[ignore = "measuring tool"]
fn close_bid_under_rules() {
    use std::collections::VecDeque;
    let zc10 = zc(10);
    let run = |seed: u64| -> Option<f64> {
        let (_, _, sim) = infl_sim::load_session(
            &root().join("scenarios"),
            "2026-03-03",
            &root().join("data/fixings/hicpxt_ea_i15.csv"),
            Some(seed),
            false,
        )
        .unwrap();
        let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
        let banks = infl_scenario::banks::banks_from_str(&text).unwrap();
        let mut sim: Sim<_> = sim.with_banks(&banks, "ORS").unwrap();
        let p = sim.pillar_of(zc10).unwrap();
        let mut t = SimTime::from_hms(9, 0, 0);
        sim.run_until(t, false);
        let _ = sim.take_events();
        let mut mids: VecDeque<f64> = VecDeque::new();
        let bid = loop {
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
            let lo = mids.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = mids.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if mids.len() == 60 && hi - lo <= 1.0 && o.0 - 1 > b.0 {
                break infl_core::Bp8(o.0 - 1);
            }
        };
        let posted = sim.time();
        sim.command(Command::Post {
            instr: zc10,
            side: Side::Buy,
            px: bid,
            size_mm: 25,
        })
        .unwrap();
        let end = posted.plus(10 * SimTime::MINUTE);
        while sim.time() < end {
            sim.run_until(sim.time().plus(SimTime::SECOND), false);
            for r in sim.take_events() {
                if let Event::IdbTrade {
                    aggressor: a @ Party::Dealer(_),
                    passive: Party::Player,
                    ..
                } = &r.event
                    && sim.bank_of(*a).is_some()
                {
                    return Some((r.t.0 - posted.0) as f64 / 1000.0);
                }
            }
        }
        None
    };
    let times: Vec<Option<f64>> = std::thread::scope(|s| {
        let h: Vec<_> = (1..=20u64).map(|seed| s.spawn(move || run(seed))).collect();
        h.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut v: Vec<f64> = times.iter().map(|x| x.unwrap_or(f64::INFINITY)).collect();
    println!("by seed: {times:?}");
    v.sort_by(f64::total_cmp);
    let filled = times.iter().filter(|x| x.is_some()).count();
    println!(
        "close bid under Rules: median {:.1} s, {filled} of 20 filled",
        (v[9] + v[10]) / 2.0
    );
}
