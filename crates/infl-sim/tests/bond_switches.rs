//! Switches and flies of bonds: a book per pair (per three) of bonds of one family, long less short (twice the belly
//! less the wings) in bp, its bonds booked DV01-neutral.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use infl_core::bond_trade::nearest_quarter;
use infl_core::{Bp8, Command, Event, SimTime};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, SwitchScreen, hash_events, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn inputs() -> Inputs {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let fr = dir.join("../data/fixings/frcpixt_fr_i15.csv");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
    inputs.with_bonds(&dir, &fixings, &fr, true).unwrap()
}

fn session(seed: u64, switches: bool, nominals: bool) -> Sim<ReplaySource> {
    let inputs = inputs().with_nominals(nominals).unwrap();
    let inputs = inputs.with_switches(switches).unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

fn open(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, true, false);
    sim.run_until(at(9, 5, 0), false);
    sim.take_events();
    sim
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

fn screen(sim: &Sim<ReplaySource>, code: &str) -> SwitchScreen {
    let all = sim.switch_screens().into_iter();
    all.into_iter().find(|s| s.code == code).unwrap()
}

fn face(sim: &Sim<ReplaySource>, code: &str) -> i64 {
    let risk = sim.player_bond_risk().positions;
    risk.iter()
        .find(|p| p.code == code)
        .map_or(0, |p| p.face_mm)
}

fn trades(sim: &mut Sim<ReplaySource>) -> Vec<Event> {
    let events = sim.take_events().into_iter().map(|r| r.event);
    events
        .filter(|e| matches!(e, Event::SwitchTrade { .. }))
        .collect()
}

#[test]
fn without_switches_there_is_none() {
    let mut sim = session(42, false, false);
    sim.run_until(at(9, 5, 0), false);
    assert!(!sim.switches_on() && sim.switch_screens().is_empty());
    let e = sim.command(cmd("lift oatei29/36 10")).unwrap_err();
    assert!(e.contains("no switches"), "{e}");
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let e = Inputs::load(&dir, "2026-03-03", &fixings)
        .unwrap()
        .with_switches(true)
        .unwrap_err();
    assert!(e.contains("bonds"), "{e}");
}

#[test]
fn a_family_has_a_switch_per_pair_of_consecutive_maturities() {
    let codes = |sim: &Sim<ReplaySource>| -> BTreeSet<String> {
        sim.switch_screens().into_iter().map(|s| s.code).collect()
    };
    // OATI36 is on French CPI, the Italian and the Spanish linkers alone: no switch.
    let linkers = [
        "OATEI29/36",
        "OATEI36/47",
        "DBRI30/33",
        "OATEI29/36BE",
        "OATEI36/47BE",
        "DBRI30/33BE",
        "OATEI29/36/47",
        "OATEI29/36/47BE",
    ];
    let want: BTreeSet<String> = linkers.iter().map(|c| c.to_string()).collect();
    assert_eq!(codes(&open(42)), want);
    // With the nominal book, the nominals' too.
    let sim = session(42, true, true);
    let mut want = want;
    want.extend(["OAT29/36", "OAT36/48", "DBR30/33", "OAT29/36/48"].map(String::from));
    assert_eq!(codes(&sim), want);
}

#[test]
fn a_switch_is_quoted_on_the_quarter_around_the_long_less_the_short() {
    let sim = open(42);
    for s in sim.switch_screens() {
        let (bid, offer) = (s.bid.unwrap(), s.offer.unwrap());
        // In yield, as on a bond's screen, the buyer of the long bids the higher spread.
        let in_yield = s.switch.book == infl_core::BondBook::Linker;
        assert_eq!(bid.0 > offer.0, in_yield, "{}: {bid:?} / {offer:?}", s.code);
        let mid = (bid.0.as_bp() + offer.0.as_bp()) / 2.0;
        assert!((mid - s.sheet_bp).abs() <= s.width_bp, "{}", s.code);
        assert!(bid.0.0 % 2 == 0 && offer.0.0 % 2 == 0, "on the quarter");
    }
    let (short, long) = (
        sim.bond_screen("OATEI29").unwrap(),
        sim.bond_screen("OATEI36").unwrap(),
    );
    let real = screen(&sim, "OATEI29/36").sheet_bp;
    assert!((real - (long.sheet_real_bp - short.sheet_real_bp)).abs() < 1e-9);
    let be = screen(&sim, "OATEI29/36BE").sheet_bp;
    assert!((be - (long.sheet_be_bp - short.sheet_be_bp)).abs() < 1e-9);
    let wing = sim.bond_screen("OATEI47").unwrap();
    let fly = screen(&sim, "OATEI29/36/47").sheet_bp;
    let want = 2.0 * long.sheet_real_bp - short.sheet_real_bp - wing.sheet_real_bp;
    assert!((fly - want).abs() < 1e-9);
}

#[test]
fn lifting_a_fly_buys_the_belly_and_sells_half_its_dv01_in_each_wing() {
    let mut sim = open(42);
    let (offer, _) = screen(&sim, "OATEI29/36/47").offer.unwrap();
    let [w1, belly, w2] = ["OATEI29", "OATEI36", "OATEI47"].map(|c| sim.bond_screen(c).unwrap());
    sim.command(cmd("lift oatei29/36/47 10")).unwrap();
    let trades = trades(&mut sim);
    let [
        Event::SwitchTrade {
            px, size_mm, legs, ..
        },
    ] = trades.as_slice()
    else {
        panic!("one trade: {trades:?}");
    };
    // The offer shows the smallest screen size of its bonds: 5mm, the 47s'.
    assert_eq!((*px, *size_mm), (offer, 5));
    let [l0, l1, l2] = legs.as_slice() else {
        panic!("three legs: {legs:?}")
    };
    // Twice the belly less the wings is the fly, to the eighth the belly rounds to.
    let fly = 2 * l1.yield_px.0 - l0.yield_px.0 - l2.yield_px.0;
    assert!((fly - offer.0).abs() <= 1, "{fly} vs {offer:?}");
    let half = |w: &infl_sim::BondScreen| (2.5 * belly.dv01_per_mm / w.dv01_per_mm).round() as i64;
    assert_eq!(
        (l0.face_mm, l1.face_mm, l2.face_mm),
        (half(&w1), 5, half(&w2))
    );
    assert_eq!(face(&sim, "OATEI36"), 5);
    assert!(face(&sim, "OATEI29") < 0 && face(&sim, "OATEI47") < 0);
}

#[test]
fn lifting_a_switch_buys_the_long_and_sells_the_short_dv01_neutral() {
    let mut sim = open(42);
    let s = screen(&sim, "OATEI29/36");
    let (offer, _) = s.offer.unwrap();
    let (short, long) = (
        sim.bond_screen("OATEI29").unwrap(),
        sim.bond_screen("OATEI36").unwrap(),
    );
    let short_mid = nearest_quarter(
        sim.bond_platform_mid_bp8(short.bond, infl_core::BondBook::Linker)
            .unwrap(),
    );
    sim.command(cmd("lift oatei29/36 10")).unwrap();
    let trades = trades(&mut sim);
    let [
        Event::SwitchTrade {
            px, size_mm, legs, ..
        },
    ] = trades.as_slice()
    else {
        panic!("one trade: {trades:?}");
    };
    assert_eq!((*px, *size_mm), (offer, 10));
    let [l0, l1] = legs.as_slice() else {
        panic!("two legs: {legs:?}")
    };
    // The short at its mid to the quarter, the long at that plus the switch.
    assert_eq!((l0.bond, l1.bond), (short.bond, long.bond));
    assert_eq!(l0.yield_px, short_mid);
    assert_eq!(Bp8(l1.yield_px.0 - l0.yield_px.0), offer);
    let neutral = (10.0 * long.dv01_per_mm / short.dv01_per_mm).round() as i64;
    assert_eq!((l0.face_mm, l1.face_mm), (neutral, 10));
    assert_eq!(
        (face(&sim, "OATEI36"), face(&sim, "OATEI29")),
        (10, -neutral)
    );
    assert_eq!(screen(&sim, "OATEI29/36").held_mm, 10);
    // Paid the offer: a small loss at the marks.
    let pnl = sim.player_bond_pnl();
    assert!(pnl < 0.0 && pnl > -20_000.0, "{pnl}");
}

#[test]
fn a_breakeven_switch_books_each_breakeven_with_its_comparator() {
    let mut sim = open(42);
    sim.command(cmd("hit oatei29/36be 10")).unwrap();
    let trades = trades(&mut sim);
    let [Event::SwitchTrade { legs, .. }] = trades.as_slice() else {
        panic!("one trade: {trades:?}");
    };
    assert_eq!(legs.len(), 4);
    // Sold: the long breakeven sold, the short one bought.
    assert_eq!(face(&sim, "OATEI36"), -10);
    assert!(face(&sim, "OAT36") > 0);
    assert!(face(&sim, "OATEI29") > 0 && face(&sim, "OAT29") < 0);
    assert_eq!(screen(&sim, "OATEI29/36BE").held_mm, -10);
}

#[test]
fn a_switch_beyond_the_face_limit_or_unknown_is_refused() {
    let mut sim = open(42);
    let e = sim.command(cmd("lift oatei29/36 300")).unwrap_err();
    assert!(e.contains("beyond"), "{e}");
    let e = sim.command(cmd("lift oatei29/47 10")).unwrap_err();
    assert!(e.contains("unknown switch OATEI29/47"), "{e}");
    // A resting order counts with the next one: 100mm of the 47s bid, then 100mm more lifted,
    // about twice as much of the 36s sold each time.
    let s = screen(&sim, "OATEI36/47BE");
    let below = infl_core::spread_px_text(Bp8(s.bid.unwrap().0.0 - 4));
    sim.command(cmd(&format!("bid oatei36/47be {below} 100")))
        .unwrap();
    let e = sim.command(cmd("lift oatei36/47be 100")).unwrap_err();
    assert!(e.contains("beyond"), "{e}");
}

#[test]
fn a_resting_switch_order_is_cancelled_like_any_other() {
    let mut sim = open(42);
    let s = screen(&sim, "DBRI30/33BE");
    let below = infl_core::spread_px_text(Bp8(s.bid.unwrap().0.0 - 2));
    sim.command(cmd(&format!("bid dbri30/33be {below} 10")))
        .unwrap();
    let orders = sim.player_bond_orders();
    assert_eq!(orders.len(), 1);
    let lines = sim.player_bond_order_lines();
    assert_eq!(lines[0].0, "DBRI30/33");
    sim.command(Command::Cancel {
        order_id: orders[0].id,
    })
    .unwrap();
    assert!(sim.player_bond_orders().is_empty());
}

#[test]
fn a_day_with_switches_replays_identically() {
    let mut sim = session(3, true, true);
    sim.run_until(at(9, 2, 0), false);
    sim.command(cmd("lift oatei29/36 10")).unwrap();
    sim.command(cmd("hit dbri30/33be 10")).unwrap();
    sim.run_until(at(11, 30, 0), false);
    sim.command(cmd("lift oat36/48 5")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    let events = sim.take_events();
    let commands = infl_sim::player_commands(&events);
    let mut again = session(3, true, true);
    let replayed = replay_commands(&mut again, &commands, at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replayed));
}
