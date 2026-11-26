//! Colour and work-ups over whole days: nothing is said without an event behind it, what is done
//! adds up, a played day replays, and without the flag nothing changes.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::bot::{at, zc};
use infl_core::{
    Bp8, BrokerId, Command, Event, EventRecord, Instrument, Party, Said, Side, SimTime,
};
use infl_data::ReplaySource;
use infl_sim::{Sim, hash_events, player_commands, replay_commands};
use infl_venue::colour::{ASKED_LOT, ASKS_MS, LATE_MS, Persona, ROUGH_MM, WINDOW_MS};
use infl_venue::workup::{WORKUP_EVERY_MS, WORKUP_MAX_CLIPS, WORKUP_MS};

const SEEDS: [u64; 4] = [42, 1, 7, 11];

fn session(seed: u64) -> Sim<ReplaySource> {
    common::session(seed, true)
        .with_spreads(true)
        .with_brokers(true)
        .with_colour(true)
}

fn day(seed: u64) -> Vec<EventRecord> {
    let mut sim = session(seed);
    sim.run_until(at(23, 0, 0), false);
    sim.take_events()
}

/// The same with a player that gives prices, asks, and takes part in everything.
fn played(seed: u64) -> Vec<EventRecord> {
    let mut sim = session(seed);
    let mut t = at(8, 0, 0);
    let mut k = 0;
    while !sim.is_over() {
        sim.run_until(t, false);
        for w in sim.player_workups() {
            let cmd = match (w.turn, k % 3) {
                (Some(_), 0) => format!("no #{}", w.id),
                (Some((_, None)), 1) => format!("more #{} 25 buy", w.id),
                (Some((_, None)), _) => format!("more #{} 25 sell", w.id),
                (Some(_), _) => format!("more #{} 50", w.id),
                (None, _) => format!("in #{}", w.id),
            };
            let _ = sim.command(cmd.parse().unwrap());
        }
        if k % 40 == 0 {
            let years = [2, 5, 10, 30][k / 40 % 4];
            let ask = format!("ask {years}y @{}", 1 + k / 40 % 3);
            let _ = sim.command(ask.parse().unwrap());
            let i = sim.pillar_of(zc(years)).unwrap();
            let side = if k % 80 == 0 { Side::Buy } else { Side::Sell };
            if let Some((px, _)) = sim.order_book(i).best(side.opposite()) {
                let show = Command::Show {
                    broker: BrokerId(1),
                    instr: zc(years),
                    side,
                    px,
                    size_mm: 25,
                };
                let _ = sim.command(show);
            }
        }
        k += 1;
        t = t.plus(3 * SimTime::SECOND);
    }
    sim.take_events()
}

fn is_talk(e: &Event) -> bool {
    matches!(
        e,
        Event::ColourAsk { .. }
            | Event::Colour { .. }
            | Event::WorkupOpen { .. }
            | Event::WorkupAsk { .. }
            | Event::WorkupSaid { .. }
            | Event::WorkupTrade { .. }
            | Event::WorkupEnd { .. }
    )
}

#[test]
fn without_colour_there_is_none_of_it_and_the_day_is_the_same_as_ever() {
    let run = |mut sim: Sim<ReplaySource>| {
        sim.run_until(at(23, 0, 0), false);
        sim.take_events()
    };
    let base = || common::session(42, true).with_brokers(true);
    let off = run(base().with_colour(false));
    assert!(!off.iter().any(|r| is_talk(&r.event)));
    assert_eq!(hash_events(&off), hash_events(&run(base())));
    // Colour needs brokers.
    let none = run(common::session(42, true).with_colour(true));
    let ever = run(common::session(42, true));
    assert_eq!(hash_events(&none), hash_events(&ever));
}

#[derive(Clone, Copy)]
struct Trade {
    id: u64,
    t: SimTime,
    instr: Instrument,
    side: Side,
    px: Bp8,
    mm: i64,
    by: Party,
    with: Party,
}

fn trades(events: &[EventRecord]) -> Vec<Trade> {
    let trade = |r: &EventRecord| match r.event {
        Event::IdbTrade {
            trade_id,
            instr,
            aggressor,
            aggressor_side,
            passive,
            px,
            size_mm,
            ..
        } => Some(Trade {
            id: trade_id,
            t: r.t,
            instr,
            side: aggressor_side,
            px,
            mm: size_mm,
            by: aggressor,
            with: passive,
        }),
        _ => None,
    };
    events.iter().filter_map(trade).collect()
}

/// Every part of what a broker says has events of the last half hour behind it, before the
/// question, and none of those trades is the hearer's. Returns how many of each were said.
fn judge_colour(events: &[EventRecord]) -> BTreeMap<&'static str, usize> {
    let all = trades(events);
    let mut asks = BTreeMap::new();
    let mut said_n: BTreeMap<&'static str, usize> = BTreeMap::new();
    for r in events {
        match &r.event {
            Event::ColourAsk {
                ask_id,
                broker,
                by,
                instr,
            } => {
                assert!(
                    asks.insert(*ask_id, (r.t, *broker, *by, *instr, r.seq))
                        .is_none()
                );
            }
            Event::Colour {
                ask_id,
                broker,
                to,
                instr,
                said,
                trades: behind,
            } => {
                let (t, b, by, i, seq) = asks.remove(ask_id).expect("a question behind it");
                assert_eq!((b, vec![by], i), (*broker, to.clone(), *instr));
                let [_, slowest] = Persona::of(b).delay_s;
                // Nobody talks from a minute before the print to a minute after: what falls due
                // then comes at the end of it.
                let (from, over) = (at(10, 59, 0), at(11, 1, 0));
                assert!(r.t < from || r.t >= over);
                let latest = t.plus(slowest * SimTime::SECOND + LATE_MS);
                let latest = if latest >= from && t < over {
                    latest.max(over)
                } else {
                    latest
                };
                assert!(r.t > t && r.t <= latest, "asked at {t}, told at {}", r.t);
                let recent = |x: SimTime| x <= t && t.0 - x.0 <= WINDOW_MS;
                let what = match said {
                    Said::Refused => "refused",
                    Said::Again => "again",
                    Said::Quiet => "quiet",
                    Said::Told(c) if c.side.is_some() => "side",
                    Said::Told(c) if c.both => "both",
                    Said::Told(_) => "asked",
                };
                *said_n.entry(what).or_default() += 1;
                let Said::Told(c) = said else {
                    assert!(behind.is_empty());
                    continue;
                };
                let of: Vec<Trade> = all
                    .iter()
                    .filter(|x| behind.contains(&x.id))
                    .copied()
                    .collect();
                assert_eq!(of.len(), behind.len());
                for x in &of {
                    assert!(x.instr == *instr && recent(x.t) && x.by != by && x.with != by);
                    assert!(c.side.is_none_or(|side| side == x.side));
                }
                assert!(of.iter().all(|x| x.t <= t));
                assert_eq!(c.side.is_some() || c.both, !of.is_empty());
                assert!(c.px.is_none_or(|px| of.iter().any(|x| x.px == px)));
                let mm: i64 = of.iter().map(|x| x.mm).sum();
                if let Some(rough) = c.rough_mm {
                    assert!(
                        rough % ROUGH_MM == 0 && rough < mm + ROUGH_MM,
                        "{rough} of {mm}"
                    );
                    assert!(rough > mm - ROUGH_MM || rough == 100, "{rough} of {mm}");
                }
                let names: BTreeSet<Party> = of.iter().map(|x| x.by).collect();
                assert!(
                    c.involved
                        .is_none_or(|n| usize::from(n) == names.len().min(3))
                );
                if c.behind == Some(true) {
                    // One of them showed a price there, gave one, or wanted more in a work-up.
                    let side = c.side.expect("behind a side");
                    let there = events[..seq as usize].iter().any(|o| match &o.event {
                        Event::IdbOrder {
                            by,
                            instr: i,
                            side: s,
                            ..
                        }
                        | Event::BrokerShow {
                            by,
                            instr: i,
                            side: s,
                            ..
                        } => i == instr && *s == side && names.contains(by),
                        Event::WorkupSaid {
                            who,
                            want: Some((s, _)),
                            ..
                        } => *s == side && names.contains(who),
                        _ => false,
                    });
                    assert!(there, "nothing behind");
                }
                if c.asked {
                    let others: BTreeSet<Party> = events
                        .iter()
                        .filter(|o| o.t <= t && t.0 - o.t.0 <= ASKS_MS && o.seq < seq)
                        .filter_map(|o| match o.event {
                            Event::ColourAsk {
                                broker: b2,
                                by: who,
                                instr: i,
                                ..
                            } if (b2, i) == (b, *instr) && who != by => Some(who),
                            _ => None,
                        })
                        .collect();
                    assert!(others.len() >= ASKED_LOT);
                }
            }
            _ => {}
        }
    }
    said_n
}

#[test]
fn every_part_of_what_a_broker_says_has_events_behind_it() {
    let mut sum: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in SEEDS {
        for events in [day(seed), played(seed)] {
            let said = judge_colour(&events);
            println!("seed {seed}: {said:?}");
            for (k, n) in said {
                *sum.entry(k).or_default() += n;
            }
        }
    }
    for what in ["refused", "quiet", "side", "asked"] {
        assert!(sum.get(what).is_some_and(|n| *n > 0), "{what}: {sum:?}");
    }
}

#[derive(Debug, Default)]
struct Worked {
    opened: usize,
    with_more: usize,
    volume_mm: i64,
    players: i64,
}

/// What is done in a work-up is what both sides said, between those called, at its price.
fn judge_workups(events: &[EventRecord]) -> Worked {
    struct Open {
        t: SimTime,
        instr: Instrument,
        px: Bp8,
        clip: i64,
        turn: Option<(Party, Option<Side>)>,
        asked: Vec<Party>,
        side: BTreeMap<Party, Side>,
        said: BTreeMap<Party, i64>,
        done: BTreeMap<Party, i64>,
        volume: i64,
    }
    let mut w = Worked::default();
    let mut open: BTreeMap<u64, Open> = BTreeMap::new();
    let mut last: BTreeMap<Instrument, SimTime> = BTreeMap::new();
    for (k, r) in events.iter().enumerate() {
        match r.event {
            Event::WorkupOpen {
                workup_id,
                instr,
                px,
                ends,
                between,
                ..
            } => {
                w.opened += 1;
                assert_eq!(ends.0 - r.t.0, WORKUP_MS);
                let soon = last.insert(instr, r.t);
                assert!(soon.is_none_or(|t| r.t.0 - t.0 >= WORKUP_EVERY_MS));
                assert!(open.values().all(|o| o.instr != instr));
                // Right after a trade between those two, at that price.
                let traded = events[..k].iter().rev().take(40).any(|o| match o.event {
                    Event::IdbTrade {
                        instr: i,
                        aggressor,
                        px: p,
                        ..
                    } => o.t == r.t && (i, aggressor, p) == (instr, between[0].0, px),
                    _ => false,
                });
                assert!(traded, "out of nothing");
                assert_eq!(between[0].1, between[1].1.opposite());
                let clip = if instr.tenor().n_years() <= 12 {
                    25
                } else {
                    10
                };
                open.insert(
                    workup_id,
                    Open {
                        t: r.t,
                        instr,
                        px,
                        clip,
                        turn: None,
                        asked: Vec::new(),
                        side: between.into_iter().collect(),
                        said: BTreeMap::new(),
                        done: BTreeMap::new(),
                        volume: 0,
                    },
                );
            }
            Event::WorkupAsk {
                workup_id,
                who,
                side,
                deadline,
            } => {
                let o = open.get_mut(&workup_id).unwrap();
                assert!(o.turn.is_none() && deadline > r.t);
                assert!(!matches!(who, Party::Client(_)));
                assert_eq!(side, o.side.get(&who).copied());
                // Both sides first, unless somebody asked to be.
                o.asked.push(who);
                o.turn = Some((who, side));
            }
            Event::WorkupSaid {
                workup_id,
                who,
                want,
            } => {
                let o = open.get_mut(&workup_id).unwrap();
                match want {
                    Some((side, mm)) => {
                        let (turn, may) = o.turn.take().unwrap();
                        assert!(turn == who && may.is_none_or(|s| s == side));
                        assert!(mm > 0 && mm <= WORKUP_MAX_CLIPS * o.clip);
                        assert_eq!(*o.side.entry(who).or_insert(side), side);
                        *o.said.entry(who).or_default() += mm;
                    }
                    None => {
                        if o.turn.is_some_and(|t| t.0 == who) {
                            o.turn = None;
                        } else {
                            // Taken back: no more of it.
                            let done = o.done.get(&who).copied().unwrap_or(0);
                            o.said.insert(who, done);
                        }
                    }
                }
            }
            Event::WorkupTrade {
                workup_id,
                instr,
                buyer,
                seller,
                px,
                size_mm,
                ..
            } => {
                let o = open.get_mut(&workup_id).unwrap();
                assert!((instr, px) == (o.instr, o.px) && buyer != seller && size_mm > 0);
                for (who, side) in [(buyer, Side::Buy), (seller, Side::Sell)] {
                    assert_eq!(o.side[&who], side);
                    *o.done.entry(who).or_default() += size_mm;
                    assert!(o.done[&who] <= o.said[&who], "more than it wanted");
                    if who == Party::Player {
                        w.players += size_mm;
                    }
                }
                o.volume += size_mm;
            }
            Event::WorkupEnd {
                workup_id,
                volume_mm,
                ..
            } => {
                let o = open.remove(&workup_id).unwrap();
                assert_eq!(volume_mm, o.volume);
                assert!(r.t.0 - o.t.0 <= WORKUP_MS);
                w.with_more += usize::from(volume_mm > 0);
                w.volume_mm += volume_mm;
            }
            _ => {}
        }
    }
    assert!(open.is_empty(), "all end");
    w
}

#[test]
fn what_is_done_in_a_work_up_is_what_both_sides_said() {
    let mut all = Worked::default();
    for seed in SEEDS {
        for (what, events) in [("alone", day(seed)), ("played", played(seed))] {
            let w = judge_workups(&events);
            println!("seed {seed} {what}: {w:?}");
            all.opened += w.opened;
            all.with_more += w.with_more;
            all.players += w.players;
        }
    }
    assert!(
        all.opened > 20 && all.with_more > 5 && all.players > 0,
        "{all:?}"
    );
}

#[test]
fn a_played_day_replays_identically() {
    let events = played(42);
    let commands = player_commands(&events);
    assert!(commands.len() > 100);
    let mut again = session(42);
    let replay = replay_commands(&mut again, &commands, at(23, 0, 0)).unwrap();
    assert_eq!(hash_events(&events), hash_events(&replay));
    // Without the flag the commands are refused and the day is another: the header has it.
    let mut off = common::session(42, true)
        .with_spreads(true)
        .with_brokers(true);
    let other = replay_commands(&mut off, &commands, at(23, 0, 0)).unwrap();
    assert_ne!(hash_events(&events), hash_events(&other));
}

/// Nobody but those it is told to hears it: what the others do is the same, whatever the player
/// asks, as long as it trades nothing. (Their "asked a lot" may differ, which they do not act on.)
#[test]
fn what_the_player_asks_moves_nothing() {
    let quiet = day(7);
    let mut sim = session(7);
    let mut t = at(8, 0, 0);
    while !sim.is_over() {
        sim.run_until(t, false);
        for years in [2, 5, 10, 30] {
            let _ = sim.command(format!("ask {years}y @2").parse().unwrap());
        }
        t = t.plus(60 * SimTime::SECOND);
    }
    let asked = sim.take_events();
    let market = |events: &[EventRecord]| -> Vec<(SimTime, String)> {
        let keep = |e: &Event| {
            matches!(
                e,
                Event::IdbTrade { .. } | Event::IdbOrder { .. } | Event::WorkupTrade { .. }
            )
        };
        let kept = events.iter().filter(|r| keep(&r.event));
        kept.map(|r| (r.t, format!("{:?}", r.event))).collect()
    };
    assert_eq!(market(&quiet), market(&asked));
}
