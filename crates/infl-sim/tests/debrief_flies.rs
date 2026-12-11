//! The debrief of flies: a fly is one line of three legs, counted as a package, marked out as
//! 2·B − A − C, and the debrief replays the journal of the session.

use std::path::Path;

use infl_core::{Bp8, Command, FlyId, Instrument, Party, Side, SimTime, Tenor, fly_px};
use infl_data::ReplaySource;
use infl_risk::{TradeRecord, TradeRole, TradeVenue};
use infl_sim::debrief::{Counts, Debrief, Product, trade_lines};
use infl_sim::{Sim, load_session};

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn id(s: &str) -> FlyId {
    s.parse().unwrap()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64) -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(seed),
        false,
    )
    .unwrap()
    .2
    .with_spreads(true)
    .with_flies(true)
}

fn record(years: u32, side: Side, px: i64, size_mm: i64, venue: TradeVenue) -> TradeRecord {
    TradeRecord {
        t: at(9, 0, 0),
        instr: zc(years),
        side,
        px: Bp8(px),
        size_mm,
        counterparty: Party::Dealer(1),
        venue,
        role: TradeRole::SpreadAggressive,
        mid_bp: 0.0,
        fair_bp: 0.0,
        mid_is_fair: false,
        order_seq: 0,
        impact_dv01: 0.0,
    }
}

#[test]
fn golden_three_legs_make_one_fly_line() {
    // Bought 25mm of 2s5s10s at −3.5 bp (fly::tests): 2y sold 31mm at 224, 5y bought 25mm at
    // 230.5, 10y sold 7mm at 240.5 bp; then an outright, then a spread of two legs.
    let (fly, spread) = (TradeVenue::Fly(9), TradeVenue::Spread(10));
    let trades = [
        record(2, Side::Sell, 1_792, 31, fly),
        record(5, Side::Buy, 1_844, 25, fly),
        record(10, Side::Sell, 1_924, 7, fly),
        record(10, Side::Buy, 1_930, 5, TradeVenue::Idb(11)),
        record(5, Side::Sell, 1_840, 12, spread),
        record(10, Side::Buy, 1_928, 6, spread),
    ];
    let lines = trade_lines(&trades);
    let what: Vec<(String, Side, i64, i64, Vec<usize>)> = lines
        .iter()
        .map(|l| {
            (
                l.what.to_string(),
                l.side,
                l.px.0,
                l.size_mm,
                l.legs.clone(),
            )
        })
        .collect();
    assert_eq!(
        what,
        [
            ("2s5s10s".into(), Side::Buy, -28, 25, vec![0, 1, 2]),
            ("10y".into(), Side::Buy, 1_930, 5, vec![3]),
            ("5s10s".into(), Side::Buy, 88, 6, vec![4, 5]),
        ]
    );
    assert_eq!(lines[0].what, Product::Fly(id("2s5s10s")));
    assert_eq!(lines[0].what.px_text(lines[0].px), "-3.5 bp");
    let c = Counts::of(&lines);
    assert_eq!(
        (c.packages, c.packages_mm, c.trades, c.volume_mm),
        (2, 31, 1, 5)
    );
    // Three legs of different trades are three outrights.
    let apart = [
        record(2, Side::Sell, 1_792, 31, TradeVenue::Fly(1)),
        record(5, Side::Buy, 1_844, 25, TradeVenue::Fly(2)),
        record(10, Side::Sell, 1_924, 7, TradeVenue::Fly(2)),
    ];
    assert!(trade_lines(&apart).iter().all(|l| !l.is_package()));
}

/// The player's commands of a morning on the flies: lifts and hits, and a two-way left out.
fn script(sim: &mut Sim<ReplaySource>, end: SimTime) -> Vec<(SimTime, Command)> {
    let mut commands = Vec::new();
    let mut t = at(9, 0, 0);
    let mut k = 0;
    while t < end {
        sim.run_until(t, false);
        let f = sim.flies()[k % 2];
        let side = if k % 3 == 0 { Side::Sell } else { Side::Buy };
        let mid = (sim.fly_mid_bp(f).unwrap() * 8.0) as i64;
        let cmd = match k % 3 {
            2 => Command::TwoWayFly {
                fly: f,
                bid: Bp8(mid - 2),
                offer: Bp8(mid + 2),
                size_mm: 10,
            },
            _ => Command::AggressFly {
                fly: f,
                side,
                size_mm: 10,
            },
        };
        commands.push((t, cmd.clone()));
        let _ = sim.command(cmd);
        k += 1;
        t = t.plus(10 * SimTime::MINUTE);
    }
    commands
}

#[test]
fn the_debrief_shows_each_fly_as_one_line_and_its_markout_as_the_fly() {
    let end = at(12, 0, 0);
    let mut sim = session(42);
    let commands = script(&mut sim, end);
    let d = Debrief::run(session(42), &commands, end).unwrap();
    let flies: Vec<_> = d
        .lines
        .iter()
        .filter(|l| matches!(l.line.what, Product::Fly(_)))
        .collect();
    assert!(flies.len() >= 4, "{} fly lines", flies.len());
    let pv01 = |i: Instrument| sim.player_book().pv01_table().get(i.tenor());
    for l in &flies {
        let Product::Fly(f) = l.line.what else {
            unreachable!()
        };
        let [a, b, c] = [0, 1, 2].map(|n| &d.trades[l.line.legs[n]].trade);
        assert_eq!([a.instr, b.instr, c.instr], f.instruments());
        assert_eq!(fly_px(a.px, b.px, c.px), l.line.px);
        assert_eq!((l.line.side, l.line.size_mm), (b.side, b.size_mm));
        // In bp, the belly counts twice; in EUR, the legs add up.
        for h in 0..5 {
            let leg = |n: usize| d.trades[l.line.legs[n]].markouts_bp[h];
            if let (Some(x), Some(y), Some(z), Some(m)) = (leg(0), leg(1), leg(2), l.markouts_bp[h])
            {
                assert!((x + 2.0 * y + z - m).abs() < 1e-9, "{h}");
            }
            let eur = |n: usize| d.trades[l.line.legs[n]].markouts_eur[h];
            if let (Some(x), Some(y), Some(z), Some(m)) =
                (eur(0), eur(1), eur(2), l.markouts_eur[h])
            {
                assert!((x + y + z - m).abs() < 1e-6, "{h}");
            }
        }
        // DV01-weighted wings, to the nearest mm.
        for w in [a, c] {
            let half = b.size_mm as f64 * pv01(b.instr) / 2.0;
            assert!((w.size_mm as f64 * pv01(w.instr) - half).abs() <= pv01(w.instr) / 2.0);
        }
    }
    let split: f64 = d.lines.iter().map(|l| l.split.total()).sum();
    assert!((split - d.pnl).abs() < 1e-6);
    // The player's own lifts are their own group.
    assert!(
        d.groups
            .iter()
            .any(|g| g.label == "own fly orders" && g.packages > 0)
    );
}
