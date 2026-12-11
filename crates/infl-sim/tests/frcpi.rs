//! The FRCPI market (M8, header flag `frcpi`): dealers quote FR ZC and the FR–EA spread, the
//! player trades them, risk per index, replay, no free round trip.

use std::path::{Path, PathBuf};

use infl_core::{Command, CpiIndex, Event, Instrument, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_sim::{Inputs, Sim, hash_events, player_commands, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn ty(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}

fn session(seed: u64, frcpi: bool) -> Sim<ReplaySource> {
    let r = root();
    let inputs = Inputs::load(
        &r.join("scenarios"),
        "2026-03-03",
        &r.join("data/fixings/hicpxt_ea_i15.csv"),
    )
    .unwrap();
    let inputs = inputs
        .with_frcpi(
            &r.join("scenarios"),
            &r.join("data/fixings/frcpixt_fr_i15.csv"),
            frcpi,
        )
        .unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

#[test]
fn off_there_is_no_fr_market() {
    let mut sim = session(42, false);
    assert!(sim.fr_lines().is_empty());
    sim.run_until(at(9, 0, 0), false);
    let err = sim.command(cmd("lift fr10y 10")).unwrap_err();
    assert!(err.contains("FRCPI"), "{err}");
    let events = sim.take_events();
    assert!(!events.iter().any(|r| matches!(
        r.event,
        Event::FrOrder { .. } | Event::FrTrade { .. } | Event::FrCancel { .. }
    )));
}

#[test]
fn off_the_fingerprint_is_the_one_of_before() {
    let r = root();
    let load = || {
        Inputs::load(
            &r.join("scenarios"),
            "2026-03-03",
            &r.join("data/fixings/hicpxt_ea_i15.csv"),
        )
        .unwrap()
    };
    let fr = r.join("data/fixings/frcpixt_fr_i15.csv");
    let before = load().fingerprint().to_owned();
    let off = load().with_frcpi(&r.join("scenarios"), &fr, false).unwrap();
    assert_eq!(off.fingerprint(), before);
    let on = load().with_frcpi(&r.join("scenarios"), &fr, true).unwrap();
    assert_ne!(on.fingerprint(), before);
}

#[test]
fn dealers_quote_every_listed_fr_line_around_the_ea_mark_plus_the_spread() {
    let mut sim = session(42, true);
    let listed: Vec<u32> = vec![2, 5, 10, 15, 20, 30];
    let lines = sim.fr_lines();
    assert_eq!(lines.len(), 2 * listed.len());
    sim.run_until(at(9, 30, 0), false);
    let factor = sim.fr_spread_factor_bp().unwrap();
    for n in listed {
        let zc = Instrument::FrZc(ty(n));
        let ea = Instrument::FrEa(ty(n));
        for instr in [zc, ea] {
            let book = sim.fr_book(instr).unwrap();
            assert!(book.best(Side::Buy).is_some(), "{instr} bid");
            assert!(book.best(Side::Sell).is_some(), "{instr} offer");
        }
        // FR ZC mid ≈ EA mark + the FR–EA mid, within the dealers' noise and skew.
        let ea_mark = sim.mark_bp(Instrument::HicpZc(ty(n)));
        let fr = sim.fr_mid_bp(zc).unwrap();
        let spread = sim.fr_mid_bp(ea).unwrap();
        assert!(
            (fr - ea_mark - spread).abs() < 1.5,
            "{n}y: {fr} {ea_mark} {spread}"
        );
        // FR below EA all along the curve, about the opening spread plus the factor.
        assert!(spread < 0.0, "{n}y: {spread}");
        assert!(spread.abs() < 120.0 && factor.abs() < 10.0);
    }
}

#[test]
fn the_player_trades_fr_lines_and_sees_its_risk_per_index() {
    let mut sim = session(42, true);
    sim.run_until(at(9, 30, 0), false);
    sim.command(cmd("lift fr10y 10")).unwrap();
    assert_eq!(sim.player_book().position(Instrument::FrZc(ty(10))), 10);
    // A package: FR 5y bought, EA 5y sold, as much of each.
    sim.command(cmd("lift frea5y 10")).unwrap();
    let book = sim.player_book();
    assert_eq!(book.position(Instrument::FrZc(ty(5))), 10);
    assert_eq!(book.position(Instrument::HicpZc(ty(5))), -10);
    assert_eq!(book.position(Instrument::FrEa(ty(5))), 0);
    let fr = book.dv01_buckets_of(CpiIndex::FrCpiXt);
    let ea = book.dv01_buckets_of(CpiIndex::HicpXt);
    assert!(fr[1] > 0.0 && fr[2] > 0.0, "{fr:?}");
    assert!(ea[1] < 0.0 && ea[2].abs() < 1e-9, "{ea:?}");
    // Equal notionals, the same tenor: the PV01s of the legs are within 2%.
    assert!((fr[1] / -ea[1] - 1.0).abs() < 0.02, "{fr:?} {ea:?}");
    // The legs of the package differ by its price.
    let trades = book.trades().to_vec();
    let (fr_leg, ea_leg) = (&trades[trades.len() - 2], &trades[trades.len() - 1]);
    assert_eq!(fr_leg.instr, Instrument::FrZc(ty(5)));
    assert_eq!(ea_leg.instr, Instrument::HicpZc(ty(5)));
    let events = sim.take_events();
    let px = events
        .iter()
        .rev()
        .find_map(|r| match r.event {
            Event::FrTrade {
                instr: Instrument::FrEa(_),
                px,
                legs: Some((f, e)),
                ..
            } => Some((px, f, e)),
            _ => None,
        })
        .unwrap();
    assert_eq!(px.1, fr_leg.px);
    assert_eq!(px.2, ea_leg.px);
    assert_eq!(fr_leg.px.0 - ea_leg.px.0, px.0.0);
    // The PnL is finite and every position is marked.
    assert!(sim.player_pnl().is_finite() && sim.player_exit_pnl().is_finite());
}

#[test]
fn fr_orders_rest_and_are_cancelled_with_the_others() {
    let mut sim = session(42, true);
    sim.run_until(at(9, 30, 0), false);
    let bid = sim
        .fr_book(Instrument::FrZc(ty(10)))
        .unwrap()
        .best(Side::Buy)
        .unwrap()
        .0;
    let below = infl_core::Bp8(bid.0 - 8);
    sim.command(cmd(&format!("bid fr10y {below} 10"))).unwrap();
    sim.command(cmd("bid 10y 200 10")).unwrap();
    assert_eq!(sim.player_fr_orders().len(), 1);
    sim.command(cmd("cxl all")).unwrap();
    assert!(sim.player_fr_orders().is_empty());
    assert!(sim.player_orders().is_empty());
}

#[test]
fn what_does_not_carry_fr_lines_refuses_them() {
    let mut sim = session(42, true);
    sim.run_until(at(9, 30, 0), false);
    for refused in [
        "int fr10y buy 10",
        "show fr10y 177 bid 10",
        "axe fr10y buy 10",
    ] {
        assert!(sim.command(cmd(refused)).is_err(), "{refused}");
    }
    // A typo far through the FR screen is refused like on the outrights.
    assert!(sim.command(cmd("bid fr10y 260 10")).is_err());
}

#[test]
fn a_round_trip_on_the_fr_lines_does_not_pay() {
    for seed in [42, 7, 1] {
        let mut sim = session(seed, true);
        sim.run_until(at(10, 0, 0), false);
        sim.command(cmd("lift fr10y 10")).unwrap();
        sim.command(cmd("hit fr10y 10")).unwrap();
        // The triangle: FR bought outright, sold back through the spread, the EA leg sold.
        sim.command(cmd("lift fr5y 10")).unwrap();
        sim.command(cmd("hit frea5y 10")).unwrap();
        sim.command(cmd("hit 5y 10")).unwrap();
        let book = sim.player_book();
        assert_eq!(book.position(Instrument::FrZc(ty(10))), 0);
        assert_eq!(book.position(Instrument::FrZc(ty(5))), 0);
        assert_eq!(book.position(Instrument::HicpZc(ty(5))), 0);
        let pnl = sim.player_pnl();
        assert!(pnl < 0.0, "seed {seed}: {pnl}");
    }
}

#[test]
fn a_day_with_fr_trades_replays_to_the_same_stream() {
    let mut sim = session(7, true);
    sim.run_until(at(9, 30, 0), false);
    sim.command(cmd("lift fr10y 10")).unwrap();
    sim.command(cmd("hit frea10y 10")).unwrap();
    sim.run_until(at(11, 30, 0), false);
    sim.command(cmd("hit fr2y 10")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    let events = sim.take_events();
    let fr_trades = events
        .iter()
        .filter(|r| matches!(r.event, Event::FrTrade { .. }))
        .count();
    assert!(fr_trades >= 3, "{fr_trades}");
    let mut again = session(7, true);
    let replayed = replay_commands(&mut again, &player_commands(&events), at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&events));
}

#[test]
fn the_debrief_marks_fr_trades_on_the_fr_screen_and_a_package_is_one_line() {
    use infl_sim::debrief::{Debrief, Product};
    let commands = vec![
        (at(9, 30, 0), cmd("lift fr10y 10")),
        (at(9, 30, 0), cmd("lift frea5y 10")),
    ];
    let d = Debrief::run(session(42, true), &commands, at(10, 30, 0)).unwrap();
    assert_eq!(d.lines.len(), 2, "{:?}", d.lines);
    let fr10 = &d.lines[0];
    assert_eq!(fr10.line.what, Product::Outright(Instrument::FrZc(ty(10))));
    // One minute later the FR 10y has not moved by more than a few bp: marked on its own screen,
    // not on the EA one 30 bp above.
    let m = fr10.markouts_bp[0].unwrap();
    assert!(m.abs() < 3.0, "{m}");
    let pkg = &d.lines[1];
    assert_eq!(pkg.line.what, Product::Outright(Instrument::FrEa(ty(5))));
    assert!(pkg.line.is_package());
    assert_eq!(pkg.line.side, Side::Buy);
    assert_eq!(pkg.line.legs.len(), 2);
    let [fr, ea] = [&d.trades[pkg.line.legs[0]], &d.trades[pkg.line.legs[1]]];
    assert_eq!(pkg.line.px.0, fr.trade.px.0 - ea.trade.px.0);
    assert!(pkg.line.px.0 < 0, "FR below EA: {}", pkg.line.px);
    let m = pkg.markouts_bp[0].unwrap();
    assert!(m.abs() < 3.0, "{m}");
    assert_eq!(
        pkg.line.what.px_text(pkg.line.px),
        format!("{} bp", infl_core::spread_px_text(pkg.line.px))
    );
}

#[test]
fn dealers_never_trade_each_other_on_the_fr_lines() {
    for seed in [42, 7] {
        let mut sim = session(seed, true);
        let mut narrowest = i64::MAX;
        while !sim.is_over() {
            let next = sim.time().plus(60 * SimTime::SECOND);
            sim.run_until(next, false);
            for instr in sim.fr_lines() {
                let b = sim.fr_book(instr).unwrap();
                if let (Some((bid, _)), Some((offer, _))) = (b.best(Side::Buy), b.best(Side::Sell))
                {
                    narrowest = narrowest.min(offer.0 - bid.0);
                }
            }
        }
        let events = sim.take_events();
        let between_dealers = events
            .iter()
            .filter(|r| matches!(r.event, Event::FrTrade { .. }))
            .count();
        assert_eq!(between_dealers, 0, "seed {seed}");
        // Never locked nor crossed; at least a quarter of a bp wide.
        assert!(narrowest >= 2, "seed {seed}: {narrowest} eighths");
    }
}

// ---------- review of M8 (2026-12-07) ----------

fn banked_session(seed: u64, bank: &str) -> Sim<ReplaySource> {
    let r = root();
    let inputs = Inputs::load(
        &r.join("scenarios"),
        "2026-03-03",
        &r.join("data/fixings/hicpxt_ea_i15.csv"),
    )
    .unwrap()
    .with_bank(&r.join("scenarios"), Some(bank))
    .unwrap()
    .with_frcpi(
        &r.join("scenarios"),
        &r.join("data/fixings/frcpixt_fr_i15.csv"),
        true,
    )
    .unwrap();
    inputs.session(Some(seed), true).unwrap().2
}

fn bank_codes() -> Vec<String> {
    let text = std::fs::read_to_string(root().join("scenarios/banks.toml")).unwrap();
    let codes = text.lines().filter_map(|l| l.strip_prefix("code = \""));
    codes.map(|c| c.trim_end_matches('"').to_owned()).collect()
}

#[test]
fn the_debrief_limits_count_both_legs_of_an_fr_ea_package() {
    use infl_sim::debrief::Debrief;
    let commands = vec![(at(9, 30, 0), cmd("lift frea10y 10"))];
    let d = Debrief::run(session(42, true), &commands, at(10, 0, 0)).unwrap();
    // Live, the same package: long FR 10y against short EA 10y, the residual of the two legs.
    let mut live = session(42, true);
    live.run_until(at(9, 30, 0), false);
    live.command(cmd("lift frea10y 10")).unwrap();
    let held = live.player_book().dv01_buckets()[2].abs() / live.limits().cfg.bucket_dv01;
    let row = d
        .limits
        .limits
        .iter()
        .find(|l| l.limit == "dv01_10y")
        .unwrap();
    assert!((row.worst - held).abs() < 1e-9, "{} vs {held}", row.worst);
}

#[test]
fn a_dealers_bank_books_the_fr_trades_it_does() {
    let mut sim = banked_session(42, "ORS");
    sim.run_until(at(9, 30, 0), false);
    sim.command(cmd("lift fr10y 10")).unwrap();
    sim.command(cmd("lift frea5y 10")).unwrap();
    let others: Vec<String> = bank_codes().into_iter().filter(|c| c != "ORS").collect();
    let held = |instr| -> i64 {
        let books = others.iter().filter_map(|c| sim.bank_book_of(c));
        books.map(|b| b.position(instr)).sum()
    };
    // Only the player trades the FR lines: the dealers hold the other side of each leg.
    assert_eq!(held(Instrument::FrZc(ty(10))), -10);
    assert_eq!(held(Instrument::FrZc(ty(5))), -10);
    for c in &others {
        if sim.bank_book_of(c).is_some() {
            assert!(sim.bank_limit_usage(c).unwrap().1.is_finite(), "{c}");
            assert!(sim.bank_exit_pnl(c).unwrap().is_finite(), "{c}");
        }
    }
}

#[test]
fn a_dealer_counts_the_fr_leg_of_a_package_against_its_fr_cap() {
    use std::collections::BTreeMap;
    let mut sim = session(42, true);
    sim.run_until(at(9, 30, 0), false);
    // Sell the dealers FR–EA 10y packages, and FR 10y where its cap leaves its last bid, until
    // one is long 50mm FR 10y.
    let mut bought: BTreeMap<infl_core::Party, i64> = BTreeMap::new();
    let full = loop {
        let _ = sim.command(cmd("hit frea10y 10"));
        let _ = sim.command(cmd("hit fr10y 10"));
        for r in sim.take_events() {
            if let Event::FrTrade {
                passive, size_mm, ..
            } = r.event
            {
                *bought.entry(passive).or_default() += size_mm;
            }
        }
        if let Some((d, _)) = bought.iter().find(|(_, mm)| **mm >= 50) {
            break *d;
        }
        sim.run_until(sim.time().plus(11 * SimTime::SECOND), false);
        assert!(sim.time() < at(10, 30, 0), "{bought:?}");
    };
    sim.run_until(sim.time().plus(11 * SimTime::SECOND), false);
    // It adds no more FR 10y: no bid on the FR 10y outright either.
    let book = sim.fr_book(Instrument::FrZc(ty(10))).unwrap();
    let bids = book
        .orders_of(full)
        .into_iter()
        .filter(|o| o.side == Side::Buy);
    assert_eq!(bids.count(), 0, "{full} still bids fr10y");
}

/// At any instant, what a dealer holds of FR 10y and what it bids on `fr10y` and `frea10y`
/// stays within its cap: two bids served before its next requote cannot pass it.
#[test]
fn a_dealers_fr_bids_on_both_lines_of_a_tenor_stay_within_its_cap() {
    use std::collections::BTreeMap;
    let mut sim = session(42, true);
    sim.run_until(at(9, 30, 0), false);
    let lines = [Instrument::FrZc(ty(10)), Instrument::FrEa(ty(10))];
    let mut bought: BTreeMap<infl_core::Party, i64> = BTreeMap::new();
    while bought.values().all(|mm| *mm < 50) {
        let _ = sim.command(cmd("hit frea10y 10"));
        let _ = sim.command(cmd("hit fr10y 10"));
        for r in sim.take_events() {
            if let Event::FrTrade {
                passive, size_mm, ..
            } = r.event
            {
                *bought.entry(passive).or_default() += size_mm;
            }
        }
        sim.run_until(sim.time().plus(11 * SimTime::SECOND), false);
        assert!(sim.time() < at(10, 30, 0), "{bought:?}");
        for (who, held) in &bought {
            let bids: i64 = lines
                .iter()
                .flat_map(|i| sim.fr_book(*i).unwrap().orders_of(*who))
                .filter(|o| o.side == Side::Buy)
                .map(|o| o.size_mm)
                .sum();
            assert!(held + bids <= 50, "{who}: {held}mm held, {bids}mm bid");
        }
    }
}

#[test]
fn a_dealer_refills_a_partly_lifted_fr_offer_to_its_clip() {
    for seed in [42, 7] {
        let mut sim = session(seed, true);
        sim.run_until(at(9, 30, 0), false);
        for instr in sim.fr_lines() {
            sim.command(cmd(&format!("lift {instr} 1"))).unwrap();
        }
        sim.run_until(at(9, 30, 30), false);
        let mut short = Vec::new();
        for instr in sim.fr_lines() {
            let offers = sim.fr_book(instr).unwrap().orders(Side::Sell);
            let partial = offers.filter(|o| o.size_mm % 5 != 0);
            short.extend(partial.map(|o| (instr, o.owner, o.size_mm)));
        }
        assert!(short.is_empty(), "seed {seed}: {short:?}");
    }
}
