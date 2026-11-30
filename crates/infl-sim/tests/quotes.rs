//! The quote-driven market, through a session: what moves the curves and the marks, and what does
//! not (reference/assumptions.md, "Acceptance").

pub mod common;

use common::bot::{at, zc};
use infl_core::{
    Bp8, BrokerId, Command, Event, EventRecord, Party, Side, SimTime, hash_record, rng::StreamHash,
};
use infl_data::ReplaySource;
use infl_sim::Sim;

/// The shipped day, quote-driven, with everything on.
fn session(seed: u64) -> Sim<ReplaySource> {
    common::session(seed, true)
        .with_spreads(true)
        .with_brokers(true)
        .with_quotes(true)
}

/// Nobody but the player.
fn alone() -> Sim<ReplaySource> {
    let mut sim = common::no_flow_session(42)
        .with_spreads(true)
        .with_quotes(true);
    sim.run_until(at(9, 0, 0), false);
    sim
}

fn post(sim: &mut Sim<ReplaySource>, years: u32, side: Side, bp: f64) {
    let cmd = Command::Post {
        instr: zc(years),
        side,
        px: Bp8((bp * 8.0) as i64),
        size_mm: 25,
    };
    sim.command(cmd).unwrap();
}

fn post_spread(sim: &mut Sim<ReplaySource>, spread: &str, side: Side, bp: f64) {
    let cmd = Command::PostSpread {
        spread: spread.parse().unwrap(),
        side,
        px: Bp8((bp * 8.0) as i64),
        size_mm: 20,
    };
    sim.command(cmd).unwrap();
}

fn second(sim: &mut Sim<ReplaySource>) {
    let t = sim.time().plus(SimTime::SECOND);
    sim.run_until(t, false);
}

#[test]
fn golden_a_two_way_is_the_curve_and_never_the_players_mark() {
    let mut sim = alone();
    let i = sim.pillar_of(zc(10)).unwrap();
    let open = sim.composite_bp().unwrap().to_vec();
    assert!((open[i] - 209.0).abs() < 1e-9, "{}", open[i]);
    // 210 / 210.5: 210.25, at the player's broker and, as nobody else quotes, everywhere.
    post(&mut sim, 10, Side::Buy, 210.0);
    post(&mut sim, 10, Side::Sell, 210.5);
    second(&mut sim);
    let now = sim.composite_bp().unwrap().to_vec();
    assert!((now[i] - 210.25).abs() < 1e-9, "{}", now[i]);
    for b in 1..=3 {
        let level = sim.broker_curve_bp(BrokerId(b), i).unwrap();
        assert!((level - 210.25).abs() < 1e-9, "broker {b}: {level}");
    }
    // Nothing else has moved, and the books are marked without the player's prices.
    for (k, (a, b)) in open.iter().zip(&now).enumerate() {
        assert!(k == i || (a - b).abs() < 1e-12, "pillar {k}: {a} {b}");
    }
    assert!((sim.mark_bp(zc(10)) - 209.0).abs() < 1e-9);
    // A quiet hour: nothing moves.
    sim.run_until(at(10, 0, 0), false);
    assert!((sim.composite_bp().unwrap()[i] - 210.25).abs() < 1e-12);
}

#[test]
fn the_mark_of_the_close_is_the_average_of_the_last_half_hour() {
    let mut sim = session(42);
    sim.run_until(at(9, 0, 4), false);
    for years in [2, 10, 30] {
        let cmd = Command::Aggress {
            instr: zc(years),
            side: Side::Buy,
            size_mm: 25,
        };
        sim.command(cmd).unwrap();
    }
    let end = sim.config().end;
    sim.run_until(end.plus(-30 * SimTime::MINUTE), false);
    let n = sim.pillars().len();
    let tenors: Vec<u32> = sim.pillars().iter().map(|t| t.n_years()).collect();
    let (mut sums, mut steps) = (vec![0.0; n], 0.0);
    // The last step, seen from a twin that stops short of the end: the mark of now until then.
    while sim.time() < end.plus(-SimTime::SECOND) {
        second(&mut sim);
        for (sum, y) in sums.iter_mut().zip(&tenors) {
            *sum += sim.mark_bp(zc(*y));
        }
        steps += 1.0;
    }
    let exit_before = sim.player_exit_pnl();
    second(&mut sim);
    assert!(sim.is_over());
    let last = sim.composite_bp().unwrap().to_vec();
    for (i, y) in tenors.iter().enumerate() {
        // The player shows nothing: the mark of the last step is the public composite.
        let want = (sums[i] + last[i]) / (steps + 1.0);
        let got = sim.mark_bp(zc(*y));
        assert!((got - want).abs() < 1e-9, "{y}y: {got}, want {want}");
    }
    // What closing would cost is of now, not of the average.
    let book = sim.player_book();
    let moved: f64 = (book.positions().iter())
        .map(|(i, _)| book.dv01(*i) * (sim.mark_bp(*i) - last[sim.pillar_of(*i).unwrap()]))
        .sum();
    let at_now = sim.player_pnl() - moved;
    assert!(sim.player_exit_pnl() <= at_now, "{exit_before}");
}

#[test]
fn golden_a_10s30s_bid_moves_the_30y() {
    let mut sim = alone();
    let [ten, thirty] = [10, 30].map(|y| sim.pillar_of(zc(y)).unwrap());
    let before = sim.composite_bp().unwrap()[thirty];
    assert!((before - 224.0).abs() < 1e-9, "{before}");
    // 10y 209.5 / 210.5. 10s30s bid at 15: the 30y is at least 210 + 15 = 225.
    post(&mut sim, 10, Side::Buy, 209.5);
    post(&mut sim, 10, Side::Sell, 210.5);
    post_spread(&mut sim, "10s30s", Side::Buy, 15.0);
    second(&mut sim);
    let now = sim.composite_bp().unwrap();
    assert!((now[ten] - 210.0).abs() < 1e-3, "{now:?}");
    assert!((now[thirty] - 225.0).abs() < 1e-3, "{now:?}");
    // Offered at 15.5: 15.25 over.
    post_spread(&mut sim, "10s30s", Side::Sell, 15.5);
    second(&mut sim);
    let now = sim.composite_bp().unwrap();
    assert!((now[thirty] - 225.25).abs() < 1e-3, "{now:?}");
}

/// Who acted on the screen: an order, a cancel, a trade, a quote, a price given to a broker.
fn actor(events: &[EventRecord], k: usize) -> Option<Party> {
    match &events[k].event {
        Event::IdbOrder { by, .. }
        | Event::SpreadOrder { by, .. }
        | Event::RfqQuote { by, .. }
        | Event::RfqPass { by, .. }
        | Event::BrokerShow { by, .. }
        | Event::AuctionInterest { by, .. } => Some(*by),
        Event::IdbTrade { aggressor, .. } | Event::SpreadTrade { aggressor, .. } => {
            Some(*aggressor)
        }
        Event::AgentIntent { agent, .. } => Some(*agent),
        Event::BrokerCheckEnd { owner, .. } => Some(*owner),
        Event::IdbCancel { order_id } => events[..k].iter().find_map(|r| match r.event {
            Event::IdbOrder {
                order_id: id, by, ..
            } if id == *order_id => Some(by),
            _ => None,
        }),
        Event::SpreadCancel { order_id } => events[..k].iter().find_map(|r| match r.event {
            Event::SpreadOrder {
                order_id: id, by, ..
            } if id == *order_id => Some(by),
            _ => None,
        }),
        _ => None,
    }
}

#[test]
fn one_dealers_private_view_shows_only_once_it_quotes_or_trades() {
    for (seed, dealer, bp) in [(42, 1, 1.0), (7, 2, -1.0), (9, 3, 0.5), (1, 1, -0.5)] {
        let who = Party::Dealer(dealer);
        let run = |bp: f64| {
            let mut sim = session(seed);
            sim.run_until(at(9, 0, 0), false);
            sim.nudge_opinion(who, bp);
            sim.run_until(at(9, 30, 0), false);
            let curve = sim.composite_bp().unwrap().to_vec();
            (sim.take_events(), curve)
        };
        let ((a, _), (b, _)) = (run(0.0), run(bp));
        let first = a.iter().zip(&b).position(|(x, y)| x != y);
        let first = first.unwrap_or_else(|| panic!("seed {seed}: it never showed"));
        // The first thing that differs is something that dealer did, in one session or the other.
        let by = [actor(&a, first), actor(&b, first)];
        assert!(
            by.contains(&Some(who)),
            "seed {seed}, {who}: {:?} / {:?}",
            a[first],
            b[first]
        );
    }
}

#[test]
fn same_seed_and_commands_same_journal_and_another_seed_another() {
    let run = |seed| {
        let mut sim = session(seed);
        sim.run_until(at(9, 0, 4), false);
        for years in [2, 10, 30] {
            let _ = sim.command(Command::Aggress {
                instr: zc(years),
                side: Side::Buy,
                size_mm: 25,
            });
        }
        sim.run_until(at(23, 0, 0), false);
        let mut h = StreamHash::default();
        for r in &sim.take_events() {
            hash_record(&mut h, r);
        }
        (h.finish(), sim.player_pnl().to_bits())
    };
    assert_eq!(run(42), run(42));
    assert_ne!(run(42), run(43));
}

#[test]
fn the_players_prices_never_mark_its_book_and_its_trades_do() {
    for seed in [42, 1, 7] {
        let (mut sim, mut other) = (session(seed), session(seed));
        for s in [&mut sim, &mut other] {
            s.run_until(at(9, 0, 4), false);
        }
        // The same trades in both, and in one a bid just inside the screen, every tenor, for a
        // second: at the end of that second the marks are the same in both.
        for y in [2, 5, 10, 30] {
            let i = sim.pillar_of(zc(y)).unwrap();
            let offer = sim.order_book(i).best(Side::Sell).unwrap().0;
            let cmd = Command::Post {
                instr: zc(y),
                side: Side::Buy,
                px: Bp8(offer.0 - 1),
                size_mm: 100,
            };
            sim.command(cmd).unwrap();
        }
        let marks = |s: &Sim<ReplaySource>| -> Vec<f64> {
            s.pillars()
                .iter()
                .map(|t| s.mark_bp(zc(t.n_years())))
                .collect()
        };
        assert_eq!(marks(&sim).len(), marks(&other).len());
        let before = marks(&sim);
        for (a, b) in before.iter().zip(marks(&other)) {
            assert!((a - b).abs() < 1e-12);
        }
        // What the player trades does count: it lifts every offer it can of the 10y.
        let i = sim.pillar_of(zc(10)).unwrap();
        for _ in 0..8 {
            let _ = other.command(Command::Aggress {
                instr: zc(10),
                side: Side::Buy,
                size_mm: 200,
            });
        }
        second(&mut other);
        let moved = other.mark_bp(zc(10)) - before[i];
        assert!(moved > 0.0, "seed {seed}: {moved}");
        // Within a second the mark has not moved by more than the sweep itself cost.
        let paid = other.player_book().trades().iter().map(|t| t.px.as_bp());
        let last = paid.fold(f64::MIN, f64::max);
        assert!(other.mark_bp(zc(10)) <= last + 1e-9, "seed {seed}");
    }
}
