//! Broker auctions on the shipped day: flow, replay, debrief.

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::{Command, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_risk::{TradeRole, TradeVenue};
use infl_sim::debrief::{Debrief, FlowOutcome};
use infl_sim::{Sim, hash_events, load_session, replay_commands};

fn session(seed: u64, auctions: bool) -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(seed),
        auctions,
    )
    .unwrap()
    .2
}

const CLOSE: SimTime = SimTime(23 * SimTime::HOUR);

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

struct Played {
    commands: Vec<(SimTime, Command)>,
    events: Vec<EventRecord>,
    pnl: f64,
    auction_trades: usize,
}

/// Plays every auction until `end`: each 20 s, posts a buying or selling interest on every
/// flashing instrument, pulls it 10 s later, leaves the last ones to rest; lifts the 10y
/// after each auction (own impact on later trades) and tries a command out of a session.
fn play(seed: u64, auctions: bool, end: SimTime) -> Played {
    let mut sim = session(seed, auctions);
    let mut commands = Vec::new();
    let issue = |sim: &mut Sim<ReplaySource>, commands: &mut Vec<_>, cmd: Command| {
        commands.push((sim.time(), cmd.clone()));
        let _ = sim.command(cmd);
    };
    let mut was_open = false;
    while sim.step_toward(end) {
        let second = sim.time().millis() / 1000;
        match sim.auction() {
            Some(v) => {
                was_open = true;
                if second % 20 == 0 {
                    for (n, l) in v.lines.iter().enumerate().filter(|(_, l)| l.flashing) {
                        let side = if (n as i64 + second / 20) % 2 == 0 {
                            Side::Buy
                        } else {
                            Side::Sell
                        };
                        let cmd = Command::Interest {
                            instr: l.instr,
                            side,
                            size_mm: 15,
                        };
                        issue(&mut sim, &mut commands, cmd);
                    }
                } else if second % 20 == 10 && second % 300 != 290 {
                    let instr = None;
                    issue(&mut sim, &mut commands, Command::PullInterest { instr });
                }
            }
            None if was_open => {
                was_open = false;
                let cmd = Command::Aggress {
                    instr: zc(10),
                    side: Side::Buy,
                    size_mm: 25,
                };
                issue(&mut sim, &mut commands, cmd);
                let instr = Some(zc(10));
                issue(&mut sim, &mut commands, Command::PullInterest { instr });
            }
            None if !auctions && second == 10 * 3600 => {
                let cmd = Command::Interest {
                    instr: zc(10),
                    side: Side::Buy,
                    size_mm: 25,
                };
                issue(&mut sim, &mut commands, cmd);
            }
            None => {}
        }
    }
    let auction_trades = sim
        .player_book()
        .trades()
        .iter()
        .filter(|t| t.role == TradeRole::Auction)
        .count();
    Played {
        commands,
        pnl: sim.player_pnl(),
        auction_trades,
        events: sim.take_events(),
    }
}

// ---------- flow ----------

#[test]
fn dealers_post_test_pull_and_cross_in_the_sessions_only() {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in [42, 7, 1] {
        let mut sim = session(seed, true);
        sim.run_until(CLOSE, false);
        let mut open = None;
        for r in sim.take_events() {
            let mut count = |k| *n.entry(k).or_default() += 1;
            match r.event {
                Event::AuctionOpen { closes_at, .. } => {
                    count("open");
                    assert!(open.replace(closes_at).is_none());
                }
                Event::AuctionClose { .. } => {
                    count("close");
                    assert_eq!(open.take(), Some(r.t));
                }
                Event::AuctionInterest { by, .. } => {
                    count("interest");
                    assert!(open.is_some_and(|c| r.t < c));
                    assert!(matches!(by, Party::Dealer(_)), "clients do not take part");
                }
                Event::AuctionPull { .. } => count("pull"),
                Event::AuctionTrade { buyer, seller, .. } => {
                    count("trade");
                    assert!(open.is_some_and(|c| r.t < c));
                    assert_ne!(buyer, seller);
                }
                Event::AgentIntent { text, .. } if text.starts_with("auction: testing") => {
                    count("test")
                }
                Event::AgentIntent { text, .. } if text.starts_with("auction") => {
                    count("inventory")
                }
                _ => {}
            }
        }
        assert!(open.is_none());
    }
    println!("{n:?}");
    assert_eq!((n["open"], n["close"]), (12, 12));
    assert_eq!(n["interest"], n["test"] + n["inventory"], "one intent each");
    for k in ["test", "inventory", "pull", "trade"] {
        assert!(n[k] >= 5, "{k}: {n:?}");
    }
}

#[test]
fn every_interest_comes_right_after_its_intent() {
    let mut sim = session(42, true);
    sim.run_until(CLOSE, false);
    let events = sim.take_events();
    let mut seen = 0;
    for w in events.windows(2) {
        if let Event::AuctionInterest { by, .. } = &w[1].event {
            seen += 1;
            assert!(matches!(&w[0].event, Event::AgentIntent { agent, .. } if agent == by));
        }
    }
    assert!(seen > 0);
}

// ---------- off ----------

#[test]
fn with_auctions_off_there_are_none_and_interests_are_refused() {
    let p = play(42, false, at(11, 0, 0));
    assert!(p.events.iter().all(|r| !matches!(
        r.event,
        Event::AuctionOpen { .. } | Event::AuctionInterest { .. } | Event::AuctionClose { .. }
    )));
    assert_eq!(p.commands.len(), 1);
    assert!(p.events.iter().any(|r| matches!(
        &r.event,
        Event::CommandRejected { reason, .. } if reason == "no auction now"
    )));
}

#[test]
fn auctions_change_nothing_before_the_first_one() {
    let run = |auctions| {
        let mut sim = session(42, auctions);
        sim.run_until(at(8, 44, 59), false);
        hash_events(&sim.take_events())
    };
    assert_eq!(run(true), run(false));
}

// ---------- replay and debrief ----------

#[test]
fn played_sessions_replay_identically_with_and_without_auctions() {
    for (seed, auctions, end) in [
        (42, true, CLOSE),
        (7, true, at(14, 30, 0)),
        (42, false, at(11, 0, 0)),
        // Stopped in the middle of an auction.
        (1, true, at(14, 1, 7)),
    ] {
        let p = play(seed, auctions, end);
        assert_eq!(p.auction_trades > 0, auctions, "seed {seed}");
        let mut again = session(seed, auctions);
        let replayed = replay_commands(&mut again, &p.commands, end).unwrap();
        assert!(replayed == p.events, "seed {seed} to {end}");
        assert_eq!(!again.player_book().trades().is_empty(), auctions);
        // The flag matters: the other setting is another session.
        let mut other = session(seed, !auctions);
        let other = replay_commands(&mut other, &p.commands, end).unwrap();
        assert_ne!(hash_events(&other), hash_events(&p.events));
    }
}

fn debrief(seed: u64, end: SimTime) -> (Played, Debrief) {
    let p = play(seed, true, end);
    let d = Debrief::run(session(seed, true), &p.commands, end).unwrap();
    d.verify(&p.events).unwrap();
    (p, d)
}

#[test]
fn the_attribution_sums_to_the_pnl_with_auction_fills() {
    for (seed, end) in [
        (42, CLOSE),
        (7, CLOSE),
        (1, at(14, 1, 7)),
        (42, at(8, 46, 30)),
    ] {
        let (p, d) = debrief(seed, end);
        assert!(p.auction_trades > 0, "seed {seed}");
        let a = &d.attribution;
        assert!((d.pnl - p.pnl).abs() < 1e-9);
        assert!((a.total.total() - d.pnl).abs() < 1e-6);
        let groups: f64 = d.groups.iter().map(|g| g.split.total()).sum();
        assert!((groups - d.pnl).abs() < 1e-6);
        // The auction component by hand, and nowhere else.
        let pv01 = session(seed, true).player_book().pv01_table().clone();
        let mut want = 0.0;
        for t in &d.trades {
            let k = &t.trade;
            if k.role == TradeRole::Auction {
                let w = k.side.sign() as f64 * k.size_mm as f64 * pv01.get(k.instr.tenor());
                want += w * (k.mid_bp - k.px.as_bp());
                let others =
                    t.split.client_edge + t.split.bid_offer_earned + t.split.bid_offer_paid;
                assert!(others.abs() < 1e-12);
            } else {
                assert!(t.split.auction.abs() < 1e-12);
            }
        }
        assert!((a.total.auction - want).abs() < 1e-6);
    }
}

#[test]
fn every_auction_fill_is_linked_to_the_dealers_interest() {
    let (p, d) = debrief(42, CLOSE);
    let mut linked = 0;
    for (n, t) in d.trades.iter().enumerate() {
        let TradeVenue::Auction(id) = t.trade.venue else {
            continue;
        };
        let f = &d.flows[t.flow.expect("a dealer's interest is behind it")];
        assert!(f.player_trades.contains(&n));
        assert_eq!(f.flow.agent, t.trade.counterparty);
        let FlowOutcome::Auction {
            trade_ids,
            filled_mm,
            px,
        } = &f.flow.outcome
        else {
            panic!("{:?}", f.flow.outcome);
        };
        assert!(trade_ids.contains(&id) && *px == Some(t.trade.px));
        let (what, side, size_mm) = f.flow.order.unwrap();
        assert_eq!(
            (what, side),
            (t.trade.instr.into(), t.trade.side.opposite())
        );
        assert!(*filled_mm <= size_mm && t.trade.size_mm <= *filled_mm);
        linked += 1;
    }
    assert_eq!(linked, p.auction_trades);
    // Untraded interests are revealed too, without markouts.
    let untraded = d
        .flows
        .iter()
        .filter(|f| matches!(&f.flow.outcome, FlowOutcome::Auction { filled_mm: 0, .. }))
        .inspect(|f| assert!(f.markouts_bp[0].is_none() && f.flow.order.is_some()))
        .count();
    assert!(untraded > 0);
}
