//! Iotas: an iota book per
//! linker, the cash breakeven less the ZC breakeven at its maturity, its swaps in the swap book.

use std::path::{Path, PathBuf};

use infl_core::bond_trade::nearest_quarter;
use infl_core::{Bp8, Command, Event, Instrument, Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_risk::TradeVenue;
use infl_sim::{Inputs, Sim, hash_events, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64, iotas: bool) -> Sim<ReplaySource> {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let fr = dir.join("../data/fixings/frcpixt_fr_i15.csv");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings)
        .unwrap()
        .with_bonds(&dir, &fixings, &fr, true)
        .unwrap()
        .with_iotas(iotas)
        .unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

fn open(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, true);
    sim.run_until(at(9, 5, 0), false);
    sim.take_events();
    sim
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

#[test]
fn without_iotas_there_is_no_iota_book() {
    let mut sim = session(42, false);
    sim.run_until(at(9, 5, 0), false);
    let s = sim.bond_screen("DBRI33").unwrap();
    assert!(s.iota_bid.is_none() && s.sheet_iota_bp.is_none());
    let e = sim.command(cmd("lift dbri33io 10")).unwrap_err();
    assert!(e.contains("no iotas"), "{e}");
}

#[test]
fn the_iotas_need_the_bonds() {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
    let e = inputs.with_iotas(true).unwrap_err();
    assert!(e.contains("bonds"), "{e}");
}

#[test]
fn every_linker_has_an_iota_book_quoted_around_the_sheet() {
    let sim = open(42);
    for code in sim.bond_linkers() {
        let s = sim.bond_screen(&code).unwrap();
        let (bid, offer) = (s.iota_bid.unwrap(), s.iota_offer.unwrap());
        assert!(bid.0 < offer.0, "{code}: {bid:?} / {offer:?}");
        let mid = (bid.0.as_bp() + offer.0.as_bp()) / 2.0;
        let sheet = s.sheet_iota_bp.unwrap();
        assert!(
            (mid - sheet).abs() <= s.width_bp,
            "{code}: {mid} vs {sheet}"
        );
        // PLAN.md C6's sign: the cash breakeven less the interpolated ZC marks, a few bp.
        assert!(sheet.abs() < 40.0, "{code}: {sheet}");
    }
}

#[test]
fn an_iota_bought_buys_the_cash_breakeven_and_receives_the_zc_swaps() {
    let mut sim = open(42);
    let s = sim.bond_screen("DBRI33").unwrap();
    let px = s.iota_offer.unwrap().0;
    sim.command(cmd("lift dbri33io 10")).unwrap();
    let events = sim.take_events();
    let trades: Vec<&Event> = events
        .iter()
        .map(|r| &r.event)
        .filter(|e| matches!(e, Event::IotaTrade { .. }))
        .collect();
    let [
        Event::IotaTrade {
            trade_id,
            aggressor,
            aggressor_side,
            px: done,
            size_mm,
            be_px,
            legs: [linker, comparator],
            swaps,
            ..
        },
    ] = trades.as_slice()
    else {
        panic!("one iota: {trades:?}");
    };
    assert_eq!((*aggressor, *aggressor_side), (Party::Player, Side::Buy));
    assert_eq!((*done, *size_mm), (px, 10));
    assert_eq!((linker.bond, linker.face_mm), (s.bond, 10));
    assert_eq!(comparator.yield_px, Bp8(linker.yield_px.0 + be_px.0));
    assert_eq!(linker.yield_px, nearest_quarter(linker.yield_px.0 as f64));
    // DBRI33 (7 years) on the two pillars around it, received.
    assert!((1..=2).contains(&swaps.len()), "{swaps:?}");
    let book = sim.player_book();
    for (instr, swap_px, mm) in swaps {
        assert!(matches!(instr, Instrument::HicpZc(_)), "{instr}");
        assert_eq!(book.position(*instr), -mm, "{instr}");
        let t = book.trades().iter().find(|t| t.instr == *instr).unwrap();
        assert_eq!(
            (t.venue, t.px, t.side),
            (TradeVenue::Iota(*trade_id), *swap_px, Side::Sell)
        );
    }
    // The iota is the cash breakeven less the swaps' breakeven read at the maturity, to the
    // rounding of the legs to the eighth.
    let zc: f64 = swaps
        .iter()
        .map(|(_, p, mm)| p.as_bp() * *mm as f64)
        .sum::<f64>()
        / swaps.iter().map(|(_, _, mm)| *mm as f64).sum::<f64>();
    assert!(
        (be_px.as_bp() - zc - px.as_bp()).abs() < 1.5,
        "{be_px} {zc} {px}"
    );
}

#[test]
fn an_iota_leaves_little_inflation_risk() {
    let mut sim = open(7);
    let s = sim.bond_screen("OATEI36").unwrap();
    // The best offer is one dealer's size.
    sim.command(cmd(&format!("lift oatei36io {}", s.size_mm)))
        .unwrap();
    let bonds: f64 = sim.player_bond_risk().inflation.iter().sum();
    assert!(
        (bonds - s.size_mm as f64 * s.dv01_per_mm).abs() < 1e-6,
        "{bonds}"
    );
    let swaps = sim.player_book().positions();
    assert!(
        !swaps.is_empty() && swaps.iter().all(|(_, mm)| *mm < 0),
        "{swaps:?}"
    );
}

#[test]
fn an_iota_and_its_breakeven_net_the_bonds() {
    let mut sim = open(42);
    sim.command(cmd("lift dbri33io 10")).unwrap();
    sim.command(cmd("hit dbri33be 10")).unwrap();
    let risk = sim.player_bond_risk();
    assert!(
        risk.positions.iter().all(|p| p.face_mm.abs() <= 1),
        "{risk:?}"
    );
}

#[test]
fn an_iotas_day_replays_identically() {
    let mut sim = session(3, true);
    sim.run_until(at(9, 2, 0), false);
    sim.command(cmd("lift dbri33io 10")).unwrap();
    sim.run_until(at(10, 40, 0), false);
    sim.command(cmd("hit oatei29io 5")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    let events = sim.take_events();
    let commands = infl_sim::player_commands(&events);
    let mut again = session(3, true);
    let replayed = replay_commands(&mut again, &commands, at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replayed));
}
