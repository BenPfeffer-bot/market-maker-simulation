//! What the traders of the banks cost a careless and a careful player, by the exit PnL at the
//! close of twenty shipped days.
//!
//! Both are asked the same RFQs. The careless one leaves its prices on the screen for half an
//! hour, whatever the market does, and carries what clients give it; the careful one requotes
//! every ten seconds around the screen, steps out around the print and hedges a client trade
//! clip by clip. What the banks take from stale prices is read from their trades.

mod common;

use std::collections::BTreeMap;

use infl_core::{Command, Event, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_scenario::banks::{Bank, banks_from_str};
use infl_sim::{Sim, Stop};

const QUOTED: [u32; 4] = [2, 5, 10, 30];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Careless,
    Careful,
}

fn banks() -> Vec<Bank> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/banks.toml");
    banks_from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The shipped banks, their traders with or without wits: beliefs and temper off, the same
/// widths, limits and flow.
fn session(seed: u64, wits: bool) -> Sim<ReplaySource> {
    let mut banks = banks();
    for b in &mut banks {
        if !wits {
            b.temperament.aggressiveness = 0.0;
            b.temperament.lean = 0.0;
        }
    }
    let sim = common::session(seed, true).with_spreads(true);
    sim.with_banks(&banks, "NRV").unwrap()
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// Two-way prices of the quoted tenors, half a typical width around the mark.
fn quote(sim: &mut Sim<ReplaySource>) {
    let _ = sim.command(Command::CancelAll);
    for y in QUOTED {
        let mark = sim.mark_bp(zc(y));
        let half = infl_agents::params::idb_width_bp(y) / 2.0;
        let _ = sim.command(Command::TwoWay {
            instr: zc(y),
            bid: infl_agents::floor_tick(mark - half),
            offer: infl_agents::ceil_tick(mark + half),
            size_mm: 10,
        });
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Result {
    exit: f64,
    trades: usize,
    /// Trades the banks' traders did on purpose against a stale price of the player.
    picked: usize,
    /// What those were worth to them against their fair, EUR.
    picked_eur: f64,
}

fn play(seed: u64, style: Style, wits: bool) -> Result {
    let mut sim = session(seed, wits);
    let end = sim.config().end;
    let flash = SimTime::from_hms(11, 0, 0);
    let every = match style {
        Style::Careless => 30 * SimTime::MINUTE,
        Style::Careful => 10 * SimTime::SECOND,
    };
    let mut result = Result::default();
    let mut next = sim.config().start;
    let mut stale: BTreeMap<Party, SimTime> = BTreeMap::new();
    while sim.time() < end {
        next = next.plus(every).min(end);
        while let Stop::PlayerRfq(rfq_id) = sim.run_until(next, true) {
            let rfq = sim.rfq(rfq_id).unwrap().clone();
            let mark = sim.mark_bp(rfq.instr);
            let half = infl_agents::params::rfq_half_bp(rfq.instr.tenor().n_years(), rfq.size_mm);
            let px = match rfq.client_side {
                Side::Buy => infl_agents::ceil_tick(mark + half),
                Side::Sell => infl_agents::floor_tick(mark - half),
            };
            let _ = sim.command(Command::QuoteRfq { rfq_id, px });
        }
        if sim.is_over() {
            break;
        }
        let around = (-60..=300).contains(&((sim.time().0 - flash.0) / 1000));
        if style == Style::Careful && around {
            let _ = sim.command(Command::CancelAll);
        } else {
            quote(&mut sim);
        }
        // The careful one brings each tenor back inside 25k EUR/bp.
        if style == Style::Careful && !around {
            for (instr, mm) in sim.player_book().positions() {
                let pv01 = sim.player_book().pv01_table().get(instr.tenor());
                if (mm as f64 * pv01).abs() > 25_000.0 {
                    let side = if mm > 0 { Side::Sell } else { Side::Buy };
                    let size_mm = mm.abs().min(5);
                    let _ = sim.command(Command::Aggress {
                        instr,
                        side,
                        size_mm,
                    });
                }
            }
        }
        for r in sim.take_events() {
            match &r.event {
                Event::AgentIntent { agent, text, .. } if text.contains("stale price") => {
                    stale.insert(*agent, r.t);
                }
                Event::IdbTrade {
                    aggressor,
                    passive: Party::Player,
                    ..
                } if stale.get(aggressor) == Some(&r.t) => result.picked += 1,
                _ => {}
            }
        }
    }
    // Every trade of the player against a trader: what the trader made on the fair then.
    result.picked_eur = 0.0;
    for t in sim.player_book().trades() {
        if matches!(t.counterparty, Party::Dealer(_)) && t.role == infl_risk::TradeRole::IdbPassive
        {
            let pv01 = sim.player_book().pv01_table().get(t.instr.tenor());
            let edge = t.side.sign() as f64 * (t.fair_bp - t.px.as_bp());
            result.picked_eur -= edge * pv01 * t.size_mm as f64;
        }
    }
    result.trades = sim.player_book().trades().len();
    result.exit = sim.player_exit_pnl();
    result
}

fn sweep(style: Style, wits: bool, seeds: std::ops::RangeInclusive<u64>) -> Vec<Result> {
    let seeds: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .chunks(seeds.len().div_ceil(workers))
            .map(|c| {
                scope.spawn(move || c.iter().map(|s| play(*s, style, wits)).collect::<Vec<_>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

fn mean(rs: &[Result], f: impl Fn(&Result) -> f64) -> f64 {
    rs.iter().map(f).sum::<f64>() / rs.len() as f64
}

/// Mean and standard error.
fn summary(what: &str, rs: &[Result]) -> (f64, f64) {
    let m = mean(rs, |r| r.exit);
    let var = rs.iter().map(|r| (r.exit - m).powi(2)).sum::<f64>() / (rs.len() - 1) as f64;
    let se = (var / rs.len() as f64).sqrt();
    println!(
        "{what}: exit PnL {m:+.0} ± {se:.0} EUR/day, {:.0} trades, {:.1} picked off, \
         {:+.0} EUR/day to the banks that hit it",
        mean(rs, |r| r.trades as f64),
        mean(rs, |r| r.picked as f64),
        mean(rs, |r| r.picked_eur),
    );
    (m, se)
}

#[test]
fn a_careless_player_is_picked_off_and_a_careful_one_is_not() {
    let seeds = 1..=20;
    let careless = sweep(Style::Careless, true, seeds.clone());
    let careful = sweep(Style::Careful, true, seeds.clone());
    let (careless_pnl, _) = summary("careless, banks with wits", &careless);
    let (careful_pnl, _) = summary("careful, banks with wits", &careful);
    let careless_dull = sweep(Style::Careless, false, seeds.clone());
    let careful_dull = sweep(Style::Careful, false, seeds);
    summary("careless, banks without wits", &careless_dull);
    summary("careful, banks without wits", &careful_dull);
    let picked = |rs: &[Result]| mean(rs, |r| r.picked as f64);
    // Under Rules, with the linker supply and the flow hedging of the banks (2026-11-30), seeds
    // 1-20: the careless player is picked off 5.5 times a day, the careful one 0.3. Its exit PnL
    // is no longer the worse (-166k +- 77k vs -209k +- 38k; it was -693k vs -257k when the
    // street was one-sided): with two-way flow its stale quotes earn the half-width too. That
    // a careless player loses more is for the trained policies to add (guard's acceptance).
    assert!(picked(&careless) >= 3.0 * picked(&careful), "{careless:?}");
    println!(
        "exit PnL careless {careless_pnl:+.0} vs careful {careful_pnl:+.0} EUR/day (printed only)"
    );
    // Dull banks take nothing on purpose.
    assert!(picked(&careless_dull) < 1e-9 && picked(&careful_dull) < 1e-9);
}
