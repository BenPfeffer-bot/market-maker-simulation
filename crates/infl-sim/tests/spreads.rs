//! ZC spreads over whole days: no free lunch, the RV fund, replay, pinned streams.

mod common;

use infl_core::{Bp8, Command, Event, Party, Side, SimTime, SpreadId};
use infl_data::ReplaySource;
use infl_sim::{Sim, hash_events, replay_commands};

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn id(s: &str) -> SpreadId {
    s.parse().unwrap()
}

fn session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
    common::session(seed, auctions).with_spreads(true)
}

/// The dealers' resting spread orders that could be traded against the outright screen of
/// those `counted` (given the order's owner) for nothing or better.
fn free_lunches(sim: &Sim<ReplaySource>, counted: impl Fn(Party, Party) -> bool) -> usize {
    let mut n = 0;
    for s in sim.spreads() {
        for d in 1..=3 {
            let who = Party::Dealer(d);
            let (bid, offer) = sim.implied_spread(s, |p| counted(who, p));
            for o in sim.spread_book(s).unwrap().orders_of(who) {
                n += usize::from(match o.side {
                    Side::Buy => offer.is_some_and(|x| o.px >= x),
                    Side::Sell => bid.is_some_and(|x| o.px <= x),
                });
            }
        }
    }
    n
}

#[test]
fn no_dealer_ever_quotes_a_spread_at_or_through_the_outright_screen_of_the_others() {
    for seed in [42, 7, 1] {
        let mut sim = session(seed, true);
        let (mut quotes, mut steps) = (0, 0);
        while !sim.is_over() {
            let next = sim.time().plus(SimTime::SECOND);
            sim.run_until(next, false);
            assert_eq!(
                free_lunches(&sim, |owner, p| p != owner),
                0,
                "seed {seed} {}",
                sim.time()
            );
            // Not even against its own outrights.
            assert_eq!(
                free_lunches(&sim, |_, _| true),
                0,
                "seed {seed} {}",
                sim.time()
            );
            steps += 1;
            for s in sim.spreads() {
                let book = sim.spread_book(s).unwrap();
                quotes += book.levels(Side::Buy).len() + book.levels(Side::Sell).len();
            }
        }
        assert!(
            quotes > 4 * 2 * steps / 2,
            "seed {seed}: {quotes} in {steps} s"
        );
    }
}

#[test]
fn no_spread_quote_is_a_free_lunch_when_the_player_leans_on_the_outrights() {
    // Legs shown at much better prices than the dealers', one side of the screens swept: the
    // implied prices come into the spread quotes.
    let mut pressed = 0;
    for seed in [42, 7, 1] {
        let mut sim = session(seed, false);
        sim.run_until(at(9, 0, 3), false);
        let touch = |sim: &Sim<ReplaySource>, i: usize, on: Side| {
            sim.order_book(i).best_where(on, |p| p != Party::Player)
        };
        for k in 0..400 {
            let _ = sim.command(Command::CancelAll);
            let s = sim.spreads()[k % 4];
            let side = if k % 8 < 4 { Side::Buy } else { Side::Sell };
            for (instr, on) in s.legs(side.opposite()) {
                let i = sim.pillar_of(instr).unwrap();
                if k % 40 == 0 {
                    let _ = sim.command(Command::Aggress {
                        instr,
                        side: on.opposite(),
                        size_mm: 5,
                    });
                }
                // One tick from what it would trade against.
                if let Some(px) = touch(&sim, i, on.opposite()) {
                    let _ = sim.command(Command::Post {
                        instr,
                        side: on,
                        px: Bp8(px.0 - on.sign()),
                        size_mm: 1,
                    });
                }
            }
            pressed += free_lunches(&sim, |owner, p| p != owner);
            sim.run_until(sim.time().plus(SimTime::SECOND), false);
            let left = free_lunches(&sim, |owner, p| p != owner);
            assert_eq!(left, 0, "seed {seed} {}", sim.time());
        }
    }
    assert!(pressed > 100, "{pressed}: no pressure");
}

#[test]
fn the_rv_fund_trades_the_spread_and_not_the_2y() {
    let (mut trades, mut intents) = (0, 0);
    for seed in [42, 7, 1, 9, 10] {
        let mut sim = session(seed, true);
        sim.run_until(at(23, 0, 0), false);
        let events = sim.take_events();
        let rv = Party::Client(7);
        for r in &events {
            match &r.event {
                Event::AgentIntent { agent, text, .. } if *agent == rv => {
                    assert!(text.contains("2s10s"), "{text}");
                    intents += 1;
                }
                Event::SpreadTrade {
                    aggressor,
                    spread,
                    size_mm,
                    ..
                } if *aggressor == rv => {
                    assert_eq!(*spread, id("2s10s"));
                    // 25mm of 2y are 5mm of 10y.
                    assert!(*size_mm <= 5);
                    trades += 1;
                }
                Event::IdbTrade { aggressor, .. } => assert_ne!(*aggressor, rv),
                Event::RfqIn { client, .. } => assert_ne!(*client, rv),
                _ => {}
            }
        }
    }
    assert!(trades > 5 && trades <= intents, "{trades} of {intents}");
}

// ---------- determinism ----------

/// The pinned hashes below are of this platform's floats only.
#[cfg(target_os = "macos")]
fn day(seed: u64, auctions: bool) -> Vec<infl_core::EventRecord> {
    let mut sim = session(seed, auctions);
    sim.run_until(at(23, 0, 0), false);
    sim.take_events()
}

#[test]
fn a_played_session_with_spreads_replays_identically() {
    let mut sim = session(7, true);
    let mut journal = Vec::new();
    let mut commands = Vec::new();
    let mut k = 0;
    while !sim.is_over() {
        sim.run_until(sim.time().plus(5 * SimTime::MINUTE), false);
        let s = sim.spreads()[k % 4];
        let mid = (sim.spread_mid_bp(s).unwrap() * 8.0) as i64;
        let side = if k.is_multiple_of(3) {
            Side::Sell
        } else {
            Side::Buy
        };
        let cmd = match k % 5 {
            0 => Command::AggressSpread {
                spread: s,
                side,
                size_mm: 10,
            },
            1 => Command::PostSpread {
                spread: s,
                side,
                px: Bp8(mid),
                size_mm: 5,
            },
            2 => Command::TwoWaySpread {
                spread: s,
                bid: Bp8(mid - 3),
                offer: Bp8(mid + 3),
                size_mm: 5,
            },
            3 => "lift 10y 10".parse().unwrap(),
            _ => Command::CancelAll,
        };
        k += 1;
        commands.push((sim.time(), cmd.clone()));
        let _ = sim.command(cmd);
        journal.extend(sim.take_events());
    }
    let done = |passive: bool| {
        journal.iter().any(|r| {
            matches!(r.event, Event::SpreadTrade { aggressor, passive: p, .. }
                if (if passive { p } else { aggressor }) == Party::Player)
        })
    };
    assert!(done(false) && done(true), "both ways");
    let mut again = session(7, true);
    let replayed = replay_commands(&mut again, &commands, sim.time()).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
    assert_eq!(again.player_book().trades(), sim.player_book().trades());
    // Without spreads the same commands are another session.
    let mut off = common::session(7, true);
    let other = replay_commands(&mut off, &commands, sim.time()).unwrap();
    assert_ne!(hash_events(&other), hash_events(&journal));
}

/// Hashes of the headless day with spreads on, taken when their quotes were linked
/// (and whole again at each requote); the one with auctions again when they went from 3 to 5
/// minutes; again when a partly filled spread quote came back whole at the next requote, and
/// when the dealers came to judge a frozen mid against their view of a minute before too. The
/// floats are those of the desk's platform (see determinism.rs).
#[cfg(target_os = "macos")]
#[test]
fn with_spreads_the_streams_are_the_pinned_ones() {
    for (seed, auctions, hash) in [
        (42, false, 0x12a9_1c5b_a175_b978_u64),
        (7, false, 0x540e_f78c_9b72_3011),
        (1, false, 0x5ba9_5dbe_db4d_1835),
        (42, true, 0x1323_5f15_c508_204d),
    ] {
        let got = hash_events(&day(seed, auctions));
        assert_eq!(got, hash, "seed {seed} auctions {auctions}: {got:016x}");
    }
}

// ---------- statistics ----------

#[derive(Default)]
struct Stats {
    rfqs_done: usize,
    idb_trades: usize,
    spread_trades: usize,
    by_clients: usize,
    /// Largest inventory of a dealer in a tenor, EUR/bp, and at the close on average.
    inventory_max: f64,
    inventory_close: Vec<f64>,
    /// (spread, width on its screen, implied width), bp.
    widths: Vec<(SpreadId, f64, f64)>,
    /// Seconds each screen is two-sided, and seconds in all.
    two_sided: std::collections::BTreeMap<String, usize>,
    seconds: usize,
}

/// Runs to `until` and counts every second which screens are two-sided.
fn watch(sim: &mut infl_sim::Sim<infl_data::ReplaySource>, until: SimTime, out: &mut Stats) {
    while sim.time() < until && !sim.is_over() {
        sim.run_until(sim.time().plus(SimTime::SECOND), false);
        out.seconds += 1;
        let spreads = sim.spreads().into_iter();
        let spreads = spreads.map(|s| (s.to_string(), sim.spread_book(s).unwrap()));
        let pillars = sim.pillars().iter().enumerate();
        let outrights = pillars.map(|(i, t)| (t.to_string(), sim.order_book(i)));
        for (what, book) in spreads.chain(outrights) {
            if book.mid_bp8().is_some() {
                *out.two_sided.entry(what).or_default() += 1;
            }
        }
    }
}

fn statistics(seed: u64, on: bool, out: &mut Stats) {
    let mut sim = common::session(seed, true).with_spreads(on);
    let pillars = sim.pillars().to_vec();
    let pv01: Vec<f64> = pillars
        .iter()
        .map(|t| sim.player_book().pv01_table().get(*t))
        .collect();
    let mut held = std::collections::BTreeMap::new();
    let mut rfqs = std::collections::BTreeMap::new();
    while !sim.is_over() {
        let until = sim.time().plus(5 * SimTime::MINUTE);
        watch(&mut sim, until, out);
        for s in sim.spreads() {
            let book = sim.spread_book(s).unwrap();
            let screen = book.best(Side::Buy).zip(book.best(Side::Sell));
            let (bid, offer) = sim.implied_spread(s, |_| true);
            if let (Some((b, o)), Some((x, y))) = (screen, bid.zip(offer)) {
                let bp = |a: Bp8, b: Bp8| (b.0 - a.0) as f64 / 8.0;
                out.widths.push((s, bp(b.0, o.0), bp(x, y)));
            }
        }
        for r in sim.take_events() {
            let mut fill = |who: Party, instr: infl_core::Instrument, side: Side, mm: i64| {
                if let Party::Dealer(_) = who {
                    let i = pillars.iter().position(|t| *t == instr.tenor()).unwrap();
                    let inv = held.entry((who, i)).or_insert(0.0_f64);
                    *inv += side.sign() as f64 * mm as f64 * pv01[i];
                    out.inventory_max = out.inventory_max.max(inv.abs());
                }
            };
            match r.event {
                Event::RfqIn {
                    rfq_id,
                    instr,
                    client_side,
                    size_mm,
                    ..
                } => {
                    rfqs.insert(rfq_id, (instr, client_side, size_mm));
                }
                Event::RfqDone { rfq_id, winner, .. } => {
                    let (instr, side, mm) = rfqs[&rfq_id];
                    fill(winner, instr, side.opposite(), mm);
                    out.rfqs_done += 1;
                }
                Event::IdbTrade {
                    instr,
                    aggressor,
                    aggressor_side,
                    passive,
                    size_mm,
                    ..
                } => {
                    fill(aggressor, instr, aggressor_side, size_mm);
                    fill(passive, instr, aggressor_side.opposite(), size_mm);
                    out.idb_trades += 1;
                }
                Event::AuctionTrade {
                    instr,
                    buyer,
                    seller,
                    size_mm,
                    ..
                } => {
                    fill(buyer, instr, Side::Buy, size_mm);
                    fill(seller, instr, Side::Sell, size_mm);
                }
                Event::SpreadTrade {
                    spread,
                    aggressor,
                    aggressor_side,
                    passive,
                    size_mm,
                    short_mm,
                    ..
                } => {
                    let legs = spread.legs(aggressor_side).into_iter();
                    for ((instr, side), mm) in legs.zip([short_mm, size_mm]) {
                        fill(aggressor, instr, side, mm);
                        fill(passive, instr, side.opposite(), mm);
                    }
                    out.spread_trades += 1;
                    out.by_clients += usize::from(matches!(aggressor, Party::Client(_)));
                }
                _ => {}
            }
        }
    }
    let total: f64 = held.values().map(|x: &f64| x.abs()).sum();
    out.inventory_close.push(total / 3.0);
}

#[test]
#[ignore = "forty days, prints statistics: cargo test --release -- --ignored --nocapture"]
fn the_market_with_and_without_spreads() {
    for on in [false, true] {
        let mut s = Stats::default();
        for seed in 1..=20 {
            statistics(seed, on, &mut s);
        }
        let close = s.inventory_close.iter().sum::<f64>() / 20.0;
        println!(
            "spreads {on}: per day {:.1} RFQs done, {:.1} IDB trades, {:.1} spread trades ({:.1} by clients); \
             dealer inventory max {:.0} EUR/bp in a tenor, at the close {close:.0} gross per dealer",
            s.rfqs_done as f64 / 20.0,
            s.idb_trades as f64 / 20.0,
            s.spread_trades as f64 / 20.0,
            s.by_clients as f64 / 20.0,
            s.inventory_max,
        );
        let share = |what: &str| {
            s.two_sided
                .get(what)
                .map_or(0.0, |n| *n as f64 / s.seconds as f64)
        };
        for id in SpreadId::listed() {
            let legs = [id.short(), id.long()].map(|t| share(&t.to_string()));
            println!(
                "  {id}: two-sided {:.3}% of the day, its legs {:.3}% and {:.3}%",
                100.0 * share(&id.to_string()),
                100.0 * legs[0],
                100.0 * legs[1],
            );
            if on {
                // Not empty more than the outrights.
                assert!(share(&id.to_string()) >= legs[0].min(legs[1]), "{id}");
            }
            let of: Vec<_> = s.widths.iter().filter(|w| w.0 == id).collect();
            if of.is_empty() {
                assert!(!on);
                continue;
            }
            let n = of.len() as f64;
            let screen = of.iter().map(|w| w.1).sum::<f64>() / n;
            let implied = of.iter().map(|w| w.2).sum::<f64>() / n;
            println!(
                "  {id}: {screen:.2} bp wide, implied {implied:.2} ({} samples)",
                of.len()
            );
            assert!(screen < implied, "{id}");
        }
    }
}
