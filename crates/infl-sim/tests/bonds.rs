//! Tradable linkers and cash breakevens (M9 increment 1): dealer screens from the sheet, cash
//! prices, risk, replay; off by default.

use std::path::{Path, PathBuf};

use infl_core::{BondId, Bp8, Command, Event, EventRecord, Instrument, Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, hash_events, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64, bonds: bool) -> Sim<ReplaySource> {
    let (dir, fixings) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings)
        .unwrap()
        .with_bonds(
            &dir,
            &fixings,
            &dir.join("../data/fixings/frcpixt_fr_i15.csv"),
            bonds,
        )
        .unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

/// A session with bonds at 09:05, the screens full.
fn open(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, true);
    sim.run_until(at(9, 5, 0), false);
    sim.take_events();
    sim
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

fn is_bond(e: &Event) -> bool {
    matches!(
        e,
        Event::BondOrder { .. }
            | Event::BondCancel { .. }
            | Event::BondTrade { .. }
            | Event::BreakevenTrade { .. }
    )
}

const LINKERS: [&str; 8] = [
    "OATEI29", "OATEI36", "OATI36", "OATEI47", "DBRI30", "DBRI33", "BTPEI33", "BONOEI36",
];

#[test]
fn bonds_are_off_by_default_and_leave_no_trace() {
    let mut sim = session(42, false);
    sim.run_until(at(9, 30, 0), false);
    assert!(!sim.bonds_on());
    assert!(sim.bond_linkers().is_empty());
    let err = sim.command(cmd("lift dbri33 10")).unwrap_err();
    assert!(err.contains("no bonds"), "{err}");
    assert!(!sim.take_events().iter().any(|r| is_bond(&r.event)));
}

#[test]
fn every_linker_has_two_screens_quoted_from_the_sheet() {
    let sim = open(42);
    assert_eq!(sim.bond_linkers(), LINKERS.map(String::from).to_vec());
    for code in LINKERS {
        let s = sim.bond_screen(code).unwrap();
        let (bid, offer) = (s.linker_bid.unwrap().0, s.linker_offer.unwrap().0);
        // A yield screen: the bid yield is above the offer yield, both on the quarter.
        assert!(bid > offer, "{code}: {bid} / {offer}");
        assert!(bid.0 % 2 == 0 && offer.0 % 2 == 0, "{code}");
        let width = bid.as_bp() - offer.as_bp();
        assert!(
            width >= s.width_bp - 1e-9,
            "{code}: {width} < {}",
            s.width_bp
        );
        let mid = (bid.as_bp() + offer.as_bp()) / 2.0;
        assert!(
            (mid - s.sheet_real_bp).abs() <= 0.5,
            "{code}: {mid} vs sheet {}",
            s.sheet_real_bp
        );
        let (be_bid, be_offer) = (s.be_bid.unwrap().0, s.be_offer.unwrap().0);
        assert!(be_bid < be_offer, "{code}");
        let be_mid = (be_bid.as_bp() + be_offer.as_bp()) / 2.0;
        assert!(
            (be_mid - s.sheet_be_bp).abs() <= 0.5,
            "{code}: {be_mid} vs {}",
            s.sheet_be_bp
        );
        // The sheet's breakeven is the comparator's yield less the real yield.
        let be = s.sheet_nominal_bp - s.sheet_real_bp;
        assert!((be - s.sheet_be_bp).abs() < 1e-6, "{code}");
        // Implied from the linker screen and the comparator: wider than the book's own.
        let (ib, io) = s.implied_be;
        assert!(ib.unwrap() < io.unwrap(), "{code}");
        assert!(io.unwrap() - ib.unwrap() >= width, "{code}");
        // Three dealers a quarter apart: one of them at the top, with the screen size.
        assert_eq!(s.linker_bid.unwrap().1, s.size_mm, "{code}");
        assert_eq!(s.be_offer.unwrap().1, s.size_mm, "{code}");
    }
}

/// What a bond trade of the player paid, from its events.
fn bond_trades(events: &[EventRecord]) -> Vec<Event> {
    events
        .iter()
        .map(|r| r.event.clone())
        .filter(|e| matches!(e, Event::BondTrade { .. } | Event::BreakevenTrade { .. }))
        .collect()
}

#[test]
fn a_linker_bought_is_booked_at_its_cash_price() {
    let mut sim = open(42);
    let s = sim.bond_screen("DBRI33").unwrap();
    let offer = s.linker_offer.unwrap().0;
    sim.command(cmd("lift dbri33 10")).unwrap();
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
    // Cash = face/100 × (clean + accrued) × ratio: the accrued is between 0 and a coupon
    // (0.5% real, 0.5 a point).
    let ratio = leg.ratio_e5 as f64 / 1e5;
    assert!(ratio > 1.0 && ratio < 1.5, "{ratio}");
    let dirty_real = leg.cash_cents as f64 / (10.0 * 1e6) / ratio;
    let accrued = dirty_real - leg.clean.as_points();
    assert!((-1e-6..0.5).contains(&accrued), "accrued {accrued}");
    let risk = sim.player_bond_risk();
    let p = risk.positions.iter().find(|p| p.code == "DBRI33").unwrap();
    assert_eq!((p.instr, p.face_mm), (Instrument::Bond(s.bond), 10));
    assert!((p.dv01 - 10.0 * s.dv01_per_mm).abs() < 1e-6);
    // Bought at the offer: marked at the mid of what is left, the yield it was bought at is
    // that far below the mark (the next dealer's offer is a quarter further).
    let after = sim.bond_screen("DBRI33").unwrap();
    let mid = (after.linker_bid.unwrap().0.as_bp() + after.linker_offer.unwrap().0.as_bp()) / 2.0;
    assert!(
        after.linker_offer.unwrap().0 < offer,
        "the dealer's offer was taken: the next is dearer"
    );
    let want = -(mid - offer.as_bp()) * p.dv01;
    let pnl = sim.player_bond_pnl();
    assert!(
        (pnl - want).abs() < 0.05 * want.abs() + 60.0,
        "pnl {pnl} want {want}"
    );
}

#[test]
fn a_linker_bought_at_the_offer_and_sold_at_the_bid_loses_the_width() {
    let mut sim = open(7);
    let s = sim.bond_screen("OATEI29").unwrap();
    let (bid, offer) = (s.linker_bid.unwrap().0, s.linker_offer.unwrap().0);
    sim.command(cmd("lift oatei29 5")).unwrap();
    sim.command(cmd("hit oatei29 5")).unwrap();
    let trades = bond_trades(&sim.take_events());
    assert_eq!(trades.len(), 2, "{trades:?}");
    let risk = sim.player_bond_risk();
    assert!(risk.positions.iter().all(|p| p.face_mm == 0));
    let want = -(bid.as_bp() - offer.as_bp()) * 5.0 * s.dv01_per_mm;
    let pnl = sim.player_bond_pnl();
    // The two clean prices are rounded to 0.001: 10 EUR per mm at most.
    assert!(
        (pnl - want).abs() < 0.05 * want.abs() + 50.0,
        "pnl {pnl} want {want}"
    );
    assert!(pnl < 0.0);
}

#[test]
fn a_breakeven_bought_has_inflation_dv01_and_no_nominal_dv01() {
    let mut sim = open(42);
    let s = sim.bond_screen("DBRI33").unwrap();
    let px = s.be_offer.unwrap().0;
    sim.command(cmd("lift dbri33be 10")).unwrap();
    let trades = bond_trades(&sim.take_events());
    let [
        Event::BreakevenTrade {
            px: done,
            size_mm,
            legs: [linker, comparator],
            aggressor_side,
            ..
        },
    ] = trades.as_slice()
    else {
        panic!("one breakeven: {trades:?}");
    };
    assert_eq!((*done, *size_mm, *aggressor_side), (px, 10, Side::Buy));
    assert_eq!((linker.bond, linker.face_mm), (s.bond, 10));
    // The comparator at the linker plus the breakeven, DV01-neutral.
    assert_eq!(comparator.yield_px, Bp8(linker.yield_px.0 + px.0));
    let want_mm = (10.0 * s.dv01_per_mm / s.comparator_dv01_per_mm).round() as i64;
    assert_eq!(comparator.face_mm, want_mm.max(1));
    assert_eq!(comparator.ratio_e5, 100_000);
    let risk = sim.player_bond_risk();
    let inflation: f64 = risk.inflation.iter().sum();
    let nominal: f64 = risk.nominal.iter().sum();
    assert!(
        (inflation - 10.0 * s.dv01_per_mm).abs() < 1e-6,
        "{inflation}"
    );
    // Neutral to the rounding of the comparator to the mm.
    assert!(
        nominal.abs() <= 0.5 * s.comparator_dv01_per_mm + 1e-6,
        "{nominal}"
    );
    let face = |code: &str| {
        let p = risk.positions.iter().find(|p| p.code == code);
        p.map_or(0, |p| p.face_mm)
    };
    assert_eq!((face("DBRI33"), face(&s.comparator)), (10, -want_mm.max(1)));
    // Bought at the offer, the legs at the mids: down about the half width of the breakeven.
    let want = -(px.as_bp() - s.sheet_be_bp) * 10.0 * s.dv01_per_mm;
    let pnl = sim.player_bond_pnl();
    let slack = 0.25 * 10.0 * s.dv01_per_mm + 0.5 * s.comparator_dv01_per_mm + 100.0;
    assert!(
        (pnl - want).abs() < slack,
        "pnl {pnl} want {want} slack {slack}"
    );
}

#[test]
fn an_outright_linker_has_inflation_and_nominal_dv01() {
    let mut sim = open(42);
    let s = sim.bond_screen("BTPEI33").unwrap();
    sim.command(cmd("hit btpei33 5")).unwrap();
    let risk = sim.player_bond_risk();
    let d = 5.0 * s.dv01_per_mm;
    let inflation: f64 = risk.inflation.iter().sum();
    let nominal: f64 = risk.nominal.iter().sum();
    // Sold: short inflation, long nominal yields.
    assert!((inflation + d).abs() < 1e-6, "{inflation}");
    assert!((nominal - d).abs() < 1e-6, "{nominal}");
    // A 2033 bond (about 7 years) sits between the 5y and 10y buckets.
    assert!(
        risk.inflation[1] < 0.0 && risk.inflation[2] < 0.0,
        "{:?}",
        risk.inflation
    );
}

#[test]
fn the_player_posts_and_cancels_on_the_bond_screens() {
    let mut sim = open(42);
    let s = sim.bond_screen("DBRI30").unwrap();
    // A bid of the bond at a yield above the dealers' bid: better for the seller, so it rests.
    let mine = Bp8(s.linker_bid.unwrap().0.0 - 2);
    let line = format!("bid dbri30 {} 10", infl_core::spread_px_text(mine));
    sim.command(cmd(&line)).unwrap();
    let orders = sim.player_bond_orders();
    assert_eq!(orders.len(), 1, "{orders:?}");
    assert_eq!(
        sim.bond_screen("DBRI30").unwrap().linker_bid.unwrap().0,
        mine
    );
    let id = orders[0].id;
    sim.command(cmd(&format!("cxl {id}"))).unwrap();
    assert!(sim.player_bond_orders().is_empty());
    let events = sim.take_events();
    assert!(
        events
            .iter()
            .any(|r| r.event == Event::BondCancel { order_id: id })
    );
    // `cxl all` reaches them too.
    sim.command(cmd(&line)).unwrap();
    sim.command(Command::CancelAll).unwrap();
    assert!(sim.player_bond_orders().is_empty());
}

#[test]
fn what_no_bond_market_means_is_refused() {
    let mut sim = open(42);
    let s = sim.bond_screen("DBRI33").unwrap();
    for (line, says) in [
        ("lift dbr33 10", "not a linker"),
        ("lift xyz99 10", "unknown bond"),
        ("lift dbri33 300", "250mm"),
    ] {
        let e = sim.command(cmd(line)).unwrap_err();
        assert!(e.contains(says), "{line}: {e}");
    }
    // A bid of the bond 6 bp through the mid (a lower yield is a higher price) is a fat finger.
    let far = Bp8(s.linker_offer.unwrap().0.0 - 48);
    let line = format!("bid dbri33 {} 10", infl_core::spread_px_text(far));
    let e = sim.command(cmd(&line)).unwrap_err();
    assert!(e.contains("fat finger"), "{e}");
    assert!(
        sim.player_bond_risk()
            .positions
            .iter()
            .all(|p| p.face_mm == 0)
    );
}

#[test]
fn a_bonds_day_replays_identically() {
    let mut sim = session(3, true);
    let mut events = Vec::new();
    sim.run_until(at(9, 2, 0), false);
    sim.command(cmd("lift dbri33 10")).unwrap();
    sim.run_until(at(9, 40, 0), false);
    sim.command(cmd("lift oatei36be 5")).unwrap();
    sim.run_until(at(11, 5, 0), false);
    sim.command(cmd("hit dbri33be 10")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    events.extend(sim.take_events());
    assert!(
        events
            .iter()
            .any(|r| matches!(r.event, Event::BreakevenTrade { .. }))
    );
    let orders = events
        .iter()
        .filter(|r| matches!(r.event, Event::BondOrder { .. }))
        .count();
    // Dealers replace quotes only when they change: not thousands an hour.
    assert!(orders < 20_000, "{orders} bond orders in three hours");
    let commands = infl_sim::player_commands(&events);
    let mut again = session(3, true);
    let replayed = replay_commands(&mut again, &commands, at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replayed));
}

#[test]
fn bond_ids_follow_the_universe() {
    let sim = open(42);
    assert_eq!(sim.bond_screen("OATEI29").unwrap().bond, BondId(0));
    assert!(
        sim.bond_screen("OAT29").is_none(),
        "nominals have no screen"
    );
}

/// Lifting the same linker again and again: the dealers' skew makes it dearer (a lower yield)
/// each time, and the round trip back to flat at the screen never pays.
#[test]
fn buying_again_and_again_gets_dearer_and_never_pays() {
    let mut sim = open(11);
    let first = sim.bond_screen("DBRI33").unwrap().linker_offer.unwrap().0;
    let mut paid = Vec::new();
    for _ in 0..6 {
        sim.command(cmd("lift dbri33 10")).unwrap();
        let next = sim.time().plus(SimTime::SECOND);
        sim.run_until(next, false);
        for e in bond_trades(&sim.take_events()) {
            if let Event::BondTrade {
                leg,
                aggressor: Party::Player,
                ..
            } = e
            {
                paid.push(leg.yield_px);
            }
        }
    }
    assert_eq!(paid.len(), 6, "{paid:?}");
    assert_eq!(paid[0], first);
    // The dealer who sold is short a screen size: it requotes its offer a quarter dearer at
    // once (before it would run into its inventory cap).
    assert!(paid[1] < paid[0], "the skew moved the offer: {paid:?}");
    assert!(paid.windows(2).all(|w| w[1] <= w[0]), "{paid:?}");
    for _ in 0..6 {
        sim.command(cmd("hit dbri33 10")).unwrap();
        let next = sim.time().plus(SimTime::SECOND);
        sim.run_until(next, false);
    }
    assert!(
        sim.player_bond_risk()
            .positions
            .iter()
            .all(|p| p.face_mm == 0)
    );
    assert!(sim.player_bond_pnl() < 0.0, "{}", sim.player_bond_pnl());
}
