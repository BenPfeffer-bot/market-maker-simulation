//! The nominal book: the linkers'
//! comparators on screens of their own, and the breakevens' comparator dealt at their mid.

use std::path::{Path, PathBuf};

use infl_core::bond_trade::nearest_quarter;
use infl_core::{
    Bp8, Command, Event, EventRecord, Instrument, Party, Side, SimTime, spread_px_text,
};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, hash_events, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64, nominals: bool) -> Sim<ReplaySource> {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let fr = dir.join("../data/fixings/frcpixt_fr_i15.csv");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings)
        .unwrap()
        .with_bonds(&dir, &fixings, &fr, true)
        .unwrap()
        .with_nominals(nominals)
        .unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

/// A session with the nominal book at 09:05, the screens full.
fn open(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, true);
    sim.run_until(at(9, 5, 0), false);
    sim.take_events();
    sim
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

fn bond_trades(events: &[EventRecord]) -> Vec<Event> {
    events
        .iter()
        .map(|r| r.event.clone())
        .filter(|e| matches!(e, Event::BondTrade { .. } | Event::BreakevenTrade { .. }))
        .collect()
}

fn face(sim: &Sim<ReplaySource>, code: &str) -> i64 {
    let risk = sim.player_bond_risk();
    let p = risk.positions.iter().find(|p| p.code == code);
    p.map_or(0, |p| p.face_mm)
}

const NOMINALS: [&str; 7] = [
    "OAT29", "OAT36", "OAT48", "DBR30", "DBR33", "BTP33", "BONO37",
];

#[test]
fn without_the_nominal_book_a_comparator_is_not_traded_alone() {
    let mut sim = session(42, false);
    sim.run_until(at(9, 5, 0), false);
    assert!(!sim.nominals_on() && sim.bond_nominals().is_empty());
    assert!(sim.nominal_screen("OAT36").is_none());
    let e = sim.command(cmd("lift oat36 10")).unwrap_err();
    assert!(e.contains("not a linker"), "{e}");
}

#[test]
fn the_nominal_book_needs_the_bonds() {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
    let e = inputs.with_nominals(true).unwrap_err();
    assert!(e.contains("bonds"), "{e}");
}

#[test]
fn every_comparator_has_a_screen_quoted_around_the_sheet_at_its_width() {
    let sim = open(42);
    assert!(sim.nominals_on());
    assert_eq!(sim.bond_nominals(), NOMINALS.map(String::from).to_vec());
    for code in NOMINALS {
        let s = sim.nominal_screen(code).unwrap();
        let (bid, offer) = (s.bid.unwrap(), s.offer.unwrap());
        // A yield screen: the bid yield is above the offer yield, both on the quarter.
        assert!(bid.0 > offer.0, "{code}: {bid:?} / {offer:?}");
        assert!(bid.0.0 % 2 == 0 && offer.0.0 % 2 == 0, "{code}");
        let width = bid.0.as_bp() - offer.0.as_bp();
        // The comparator's fixed width, to the quarter outside, before any skew.
        assert!(width >= s.width_bp - 1e-9, "{code}: {width}");
        assert!(width <= s.width_bp + 0.5 + 1e-9, "{code}: {width}");
        let mid = (bid.0.as_bp() + offer.0.as_bp()) / 2.0;
        assert!(
            (mid - s.sheet_bp).abs() <= 0.5,
            "{code}: {mid} vs {}",
            s.sheet_bp
        );
        assert_eq!((bid.1, offer.1), (s.size_mm, s.size_mm), "{code}");
        let want = if code.starts_with("DBR") { 0.5 } else { 0.75 };
        assert!((s.width_bp - want).abs() < 1e-9, "{code}");
    }
    // A linker keeps its screens; a nominal has no breakeven book.
    assert!(sim.bond_screen("OAT36").is_none());
    assert_eq!(sim.bond_linkers().len(), 8);
}

#[test]
fn a_nominal_bought_is_booked_at_its_cash_price_with_nominal_dv01_only() {
    let mut sim = open(42);
    let s = sim.nominal_screen("OAT36").unwrap();
    let offer = s.offer.unwrap().0;
    sim.command(cmd("lift oat36 10")).unwrap();
    let trades = bond_trades(&sim.take_events());
    let [
        Event::BondTrade {
            aggressor,
            aggressor_side,
            leg,
            ..
        },
    ] = trades.as_slice()
    else {
        panic!("one outright trade: {trades:?}");
    };
    assert_eq!((*aggressor, *aggressor_side), (Party::Player, Side::Buy));
    assert_eq!((leg.bond, leg.face_mm, leg.yield_px), (s.bond, 10, offer));
    assert_eq!(leg.ratio_e5, 100_000, "a nominal is not indexed");
    // Cash = face/100 × (clean + accrued): the accrued is between 0 and a coupon (< 4 points).
    let dirty = leg.cash_cents as f64 / (10.0 * 1e6);
    let accrued = dirty - leg.clean.as_points();
    assert!((-1e-6..4.0).contains(&accrued), "accrued {accrued}");
    let risk = sim.player_bond_risk();
    let p = risk.positions.iter().find(|p| p.code == "OAT36").unwrap();
    assert_eq!((p.instr, p.face_mm), (Instrument::Bond(s.bond), 10));
    assert!((p.dv01 - 10.0 * s.dv01_per_mm).abs() < 1e-6);
    let inflation: f64 = risk.inflation.iter().sum();
    let nominal: f64 = risk.nominal.iter().sum();
    assert!(inflation.abs() < 1e-9, "{inflation}");
    assert!((nominal + p.dv01).abs() < 1e-6, "{nominal}");
    // Bought at the offer, marked at the book's mid: down about the half width.
    let pnl = sim.player_bond_pnl();
    assert!(
        pnl < 0.0 && pnl > -2.0 * s.width_bp * p.dv01 - 60.0,
        "pnl {pnl}"
    );
}

#[test]
fn a_breakevens_comparator_is_dealt_at_the_nominal_books_mid() {
    let mut sim = open(42);
    let n = sim.nominal_screen("DBR33").unwrap();
    let (bid, offer) = (n.bid.unwrap().0, n.offer.unwrap().0);
    let mid8 = (bid.0 + offer.0) as f64 / 2.0;
    let s = sim.bond_screen("DBRI33").unwrap();
    let px = s.be_offer.unwrap().0;
    sim.command(cmd("lift dbri33be 10")).unwrap();
    let trades = bond_trades(&sim.take_events());
    let [
        Event::BreakevenTrade {
            legs: [linker, comparator],
            ..
        },
    ] = trades.as_slice()
    else {
        panic!("one breakeven: {trades:?}");
    };
    assert_eq!(comparator.yield_px, nearest_quarter(mid8));
    assert_eq!(linker.yield_px, Bp8(comparator.yield_px.0 - px.0));
    // The implied breakeven of the screen is that of the two books.
    let s = sim.bond_screen("DBRI33").unwrap();
    let n = sim.nominal_screen("DBR33").unwrap();
    let (lb, lo) = (s.linker_bid.unwrap().0, s.linker_offer.unwrap().0);
    let (nb, no) = (n.bid.unwrap().0, n.offer.unwrap().0);
    let (ib, io) = s.implied_be;
    assert!((ib.unwrap() - (no.as_bp() - lb.as_bp())).abs() < 1e-9);
    assert!((io.unwrap() - (nb.as_bp() - lo.as_bp())).abs() < 1e-9);
}

#[test]
fn a_nominal_bought_on_its_book_nets_with_a_breakevens_comparator() {
    let mut sim = open(42);
    sim.command(cmd("lift oatei36be 5")).unwrap();
    let short = face(&sim, "OAT36");
    assert!(
        (-10..0).contains(&short),
        "the breakeven sold the comparator: {short}"
    );
    sim.command(cmd(&format!("lift oat36 {}", -short))).unwrap();
    assert_eq!(face(&sim, "OAT36"), 0);
    assert_eq!(face(&sim, "OATEI36"), 5);
}

#[test]
fn what_a_nominal_book_refuses() {
    let mut sim = open(42);
    for (line, says) in [
        ("lift oat36be 10", "no breakeven"),
        ("lift oat36 300", "250mm"),
    ] {
        let e = sim.command(cmd(line)).unwrap_err();
        assert!(e.contains(says), "{line}: {e}");
    }
    // A resting bid of the nominal counts with a breakeven's comparator against the face
    // limit: selling the breakeven buys the comparator.
    let bid = sim.nominal_screen("OAT36").unwrap().bid.unwrap().0;
    let line = format!("bid oat36 {} 240", spread_px_text(Bp8(bid.0 + 8)));
    sim.command(cmd(&line)).unwrap();
    let e = sim.command(cmd("hit oatei36be 30")).unwrap_err();
    assert!(e.contains("OAT36") && e.contains("250mm"), "{e}");
}

#[test]
fn a_nominals_day_replays_identically() {
    let mut sim = session(3, true);
    let mut events = Vec::new();
    sim.run_until(at(9, 2, 0), false);
    sim.command(cmd("lift oat36 10")).unwrap();
    sim.run_until(at(9, 40, 0), false);
    sim.command(cmd("lift oatei36be 5")).unwrap();
    sim.run_until(at(11, 5, 0), false);
    sim.command(cmd("hit dbr33 10")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    events.extend(sim.take_events());
    let commands = infl_sim::player_commands(&events);
    let mut again = session(3, true);
    let replayed = replay_commands(&mut again, &commands, at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replayed));
}
