//! Rate lines: a book
//! per HICPxT month not yet published, the next twelve, quoted in year-on-year rate, and a ZC
//! roll per pillar.

use std::path::{Path, PathBuf};

use infl_core::{Bp8, Command, Event, Party, PlatformLine, Side, SimTime, YearMonth};
use infl_data::ReplaySource;
use infl_sim::{Inputs, MAX_RATE_MM, RateScreen, Sim, hash_events, replay_commands};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64, (fixings, rolls): (bool, bool)) -> Sim<ReplaySource> {
    let (dir, csv) = (
        root().join("scenarios"),
        root().join("data/fixings/hicpxt_ea_i15.csv"),
    );
    let inputs = Inputs::load(&dir, "2026-03-03", &csv)
        .unwrap()
        .with_fixing_swaps(fixings)
        .with_rolls(rolls);
    inputs.session(Some(seed), true).unwrap().2
}

fn open(seed: u64) -> Sim<ReplaySource> {
    let mut sim = session(seed, (true, true));
    sim.run_until(at(9, 5, 0), false);
    sim.take_events();
    sim
}

fn cmd(s: &str) -> Command {
    s.parse().unwrap()
}

fn ym(s: &str) -> YearMonth {
    s.parse().unwrap()
}

fn screens(sim: &Sim<ReplaySource>, rolls: bool) -> Vec<RateScreen> {
    let all = sim.rate_screens().into_iter();
    all.filter(|s| matches!(s.line, PlatformLine::Roll(_)) == rolls)
        .collect()
}

#[test]
fn without_them_there_is_no_fixing_and_no_roll() {
    let mut sim = session(42, (false, false));
    sim.run_until(at(9, 5, 0), false);
    assert!(!sim.fixings_on() && !sim.rolls_on() && sim.rate_screens().is_empty());
    let e = sim.command(cmd("lift feb26 25")).unwrap_err();
    assert!(e.contains("no fixings"), "{e}");
    // One without the other.
    let mut sim = session(42, (true, false));
    sim.run_until(at(9, 5, 0), false);
    assert!(sim.fixings_on() && !sim.rolls_on());
    let e = sim.command(cmd("lift roll10y 25")).unwrap_err();
    assert!(e.contains("no rolls"), "{e}");
}

#[test]
fn the_next_twelve_prints_are_quoted_around_the_curve() {
    let sim = open(42);
    let fixings = screens(&sim, false);
    // On 3 March 2026 the last final HICPxT out is January's (Eurostat release calendar).
    let months: Vec<PlatformLine> = fixings.iter().map(|s| s.line).collect();
    let want: Vec<PlatformLine> = (1..=12)
        .map(|k| PlatformLine::Fixing(ym("2026-01").add_months(k)))
        .collect();
    assert_eq!(months, want);
    for s in &fixings {
        // A euro-area YoY rate of the coming year: between 0% and 5%.
        assert!(
            (0.0..500.0).contains(&s.fair_bp),
            "{}: {}",
            s.line,
            s.fair_bp
        );
    }
    assert!(fixings[11].width_bp > fixings[0].width_bp);
}

#[test]
fn every_pillar_has_a_roll_of_a_few_bp() {
    let sim = open(42);
    let rolls = screens(&sim, true);
    assert_eq!(rolls.len(), sim.pillars().len());
    for s in &rolls {
        // A month of seasonality and curve slope on a ZC rate: a few bp at most.
        assert!(s.fair_bp.abs() < 50.0, "{}: {}", s.line, s.fair_bp);
    }
}

#[test]
fn both_are_quoted_two_sided_on_the_quarter_around_the_curve() {
    let sim = open(42);
    for s in sim.rate_screens() {
        let (bid, offer) = (s.bid.unwrap(), s.offer.unwrap());
        assert!(bid.0 < offer.0, "{}: {bid:?} / {offer:?}", s.line);
        let mid = (bid.0.as_bp() + offer.0.as_bp()) / 2.0;
        assert!((mid - s.fair_bp).abs() <= s.width_bp, "{}", s.line);
        assert!(bid.0.0 % 2 == 0 && offer.0.0 % 2 == 0, "on the quarter");
    }
}

#[test]
fn a_fixing_lifted_is_held_and_marked_at_the_mid() {
    let mut sim = open(42);
    let s = screens(&sim, false)[2].clone();
    let (offer, _) = s.offer.unwrap();
    sim.command(cmd(&format!("lift {} 25", s.line))).unwrap();
    let trades: Vec<Event> = sim
        .take_events()
        .into_iter()
        .map(|r| r.event)
        .filter(|e| matches!(e, Event::RateTrade { .. }))
        .collect();
    let [
        Event::RateTrade {
            line,
            aggressor,
            aggressor_side,
            px,
            size_mm,
            ..
        },
    ] = trades.as_slice()
    else {
        panic!("one trade: {trades:?}");
    };
    assert_eq!(
        (*line, *aggressor, *aggressor_side, *px, *size_mm),
        (s.line, Party::Player, Side::Buy, offer, 25)
    );
    assert_eq!(screens(&sim, false)[2].held_mm, 25);
    assert_eq!(sim.player_rate_trades(), (1, 25));
    // Paid the offer: about half the width less, 100 EUR per bp per mm.
    let pnl = sim.player_rate_pnl();
    assert!(pnl < 0.0 && pnl > -25.0 * 100.0 * s.width_bp * 2.0, "{pnl}");
    assert!((sim.player_total_pnl() - sim.player_pnl() - pnl).abs() < 1e-6);
}

#[test]
fn a_roll_lifted_is_worth_its_pillars_pv01_a_bp() {
    let mut sim = open(42);
    let s = screens(&sim, true)
        .into_iter()
        .find(|s| s.line.to_string() == "roll10y")
        .unwrap();
    sim.command(cmd("lift roll10y 25")).unwrap();
    let held = screens(&sim, true).into_iter().find(|r| r.line == s.line);
    assert_eq!(held.unwrap().held_mm, 25);
    // Paid the offer, about a quarter of a bp from the mid, on 25mm of a 10y's PV01 (several
    // hundred EUR a bp a mm): a loss of some hundreds to a few thousand EUR, no more.
    let pnl = sim.player_rate_pnl();
    assert!(pnl < 0.0 && pnl > -25.0 * 2_000.0 * s.width_bp, "{pnl}");
}

#[test]
fn a_line_not_listed_or_too_large_is_refused() {
    let mut sim = open(42);
    let e = sim.command(cmd("lift mar27 25")).unwrap_err();
    assert!(e.contains("no fixing mar27 (feb26 to jan27)"), "{e}");
    let s = screens(&sim, false)[0].clone();
    let (bid, _) = s.bid.unwrap();
    let px = infl_core::spread_px_text(bid);
    let e = sim
        .command(cmd(&format!("bid feb26 {px} {}", MAX_RATE_MM + 1)))
        .unwrap_err();
    assert!(e.contains("beyond"), "{e}");
    // A bid far through the market is a typo.
    assert!(sim.command(cmd("bid feb26 900 25")).is_err());
}

#[test]
fn a_resting_order_is_cancelled_like_any_other() {
    let mut sim = open(42);
    let s = screens(&sim, true)[3].clone();
    let below = infl_core::spread_px_text(Bp8(s.bid.unwrap().0.0 - 2));
    sim.command(cmd(&format!("bid {} {below} 25", s.line)))
        .unwrap();
    let orders = sim.player_rate_orders();
    assert_eq!(orders.len(), 1);
    assert_eq!(orders[0].0, s.line);
    sim.command(Command::Cancel {
        order_id: orders[0].1.id,
    })
    .unwrap();
    assert!(sim.player_rate_orders().is_empty());
}

#[test]
fn a_day_with_fixings_and_rolls_replays_identically() {
    let mut sim = session(3, (true, true));
    sim.run_until(at(9, 2, 0), false);
    sim.command(cmd("lift feb26 25")).unwrap();
    sim.command(cmd("hit roll5y 25")).unwrap();
    sim.run_until(at(11, 30, 0), false);
    sim.command(cmd("hit dec26 25")).unwrap();
    sim.run_until(at(12, 0, 0), false);
    let events = sim.take_events();
    let commands = infl_sim::player_commands(&events);
    let mut again = session(3, (true, true));
    let replayed = replay_commands(&mut again, &commands, at(12, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replayed));
}
