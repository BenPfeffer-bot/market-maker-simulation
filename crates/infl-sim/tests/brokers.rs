//! Prices given to brokers over whole days: the protocol holds, replay, pinned streams, how many
//! calls there are.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::bot::at;
use infl_core::{
    Bp8, BrokerId, CheckEnd, Command, Event, EventRecord, Instrument, LimitState, Moot, Party,
    ShowEnd, Side, SimTime,
};
use infl_data::ReplaySource;
use infl_sim::{Sim, hash_events, player_commands, replay_commands};

fn session(seed: u64, auctions: bool, spreads: bool) -> Sim<ReplaySource> {
    common::session(seed, auctions)
        .with_spreads(spreads)
        .with_brokers(true)
}

fn day(seed: u64, auctions: bool, spreads: bool) -> Vec<EventRecord> {
    let mut sim = session(seed, auctions, spreads);
    sim.run_until(at(23, 0, 0), false);
    sim.take_events()
}

fn is_broker_event(e: &Event) -> bool {
    matches!(
        e,
        Event::BrokerShow { .. }
            | Event::BrokerCheck { .. }
            | Event::BrokerCheckEnd { .. }
            | Event::BrokerRepeat { .. }
            | Event::BrokerShowEnd { .. }
    )
}

#[test]
fn without_brokers_there_is_no_broker_event_and_the_day_is_the_same_as_ever() {
    let run = |sim: Sim<ReplaySource>| {
        let mut sim = sim;
        sim.run_until(at(23, 0, 0), false);
        sim.take_events()
    };
    let off = run(common::session(42, true).with_brokers(false));
    assert!(!off.iter().any(|r| is_broker_event(&r.event)));
    assert_eq!(
        hash_events(&off),
        hash_events(&run(common::session(42, true)))
    );
    let on = day(42, true, false);
    assert!(on.iter().any(|r| is_broker_event(&r.event)));
}

/// Hashes of the headless day with brokers on (and auctions), taken when they were written, and
/// again when checks came to need a clip and were capped (2026-11-25), and when a partly filled
/// spread quote came back whole at the next requote (2026-11-29), and when the dealers came to
/// judge a frozen mid against their view of a minute before too (2026-12-07). The floats are those of the
/// desk's platform (see determinism.rs).
#[cfg(target_os = "macos")]
#[test]
fn with_brokers_the_streams_are_the_pinned_ones() {
    for (seed, spreads, hash) in [
        (42, false, 0x2883_ca95_dd46_6810_u64),
        (42, true, 0x9a71_19cf_20c6_8d44_u64),
        (7, true, 0xd0f0_fb3c_67e8_e63c_u64),
    ] {
        let got = hash_events(&day(seed, true, spreads));
        assert_eq!(got, hash, "seed {seed} spreads {spreads}: {got:016x}");
    }
}

// ---------- the protocol, from the event stream ----------

#[derive(Clone, Copy, Debug)]
struct Open {
    by: Party,
    size_mm: i64,
    side: Side,
    /// (owner, order, deadline) while it is checked.
    check: Option<(Party, u64, SimTime)>,
    told: Option<SimTime>,
    dealt: bool,
}

/// Follows every show of a day to its end and checks the rules; how checks and shows ended.
fn follow(events: &[EventRecord]) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let mut shows: BTreeMap<u64, Open> = BTreeMap::new();
    let mut orders: BTreeMap<u64, (Party, SimTime)> = BTreeMap::new();
    let (mut checks, mut ends) = (BTreeMap::new(), BTreeMap::new());
    let name = |e: &dyn std::fmt::Debug| {
        let s = format!("{e:?}");
        s.split([' ', '{']).next().unwrap().to_string()
    };
    for r in events {
        // Nothing is past its deadline.
        for (id, s) in &shows {
            let due = s.check.map(|c| c.2).or(s.told);
            assert!(due.is_none_or(|d| r.t <= d), "show {id} at {}", r.t);
        }
        match &r.event {
            Event::IdbOrder { order_id, by, .. } => {
                orders.insert(*order_id, (*by, r.t));
            }
            Event::BrokerShow {
                show_id,
                by,
                side,
                size_mm,
                ..
            } => {
                let open = Open {
                    by: *by,
                    size_mm: *size_mm,
                    side: *side,
                    check: None,
                    told: None,
                    dealt: false,
                };
                assert!(shows.insert(*show_id, open).is_none());
            }
            Event::BrokerCheck {
                show_id,
                owner,
                order_id,
                deadline,
                side,
                instr,
                ..
            } => {
                let (party, given) = orders[order_id];
                assert!(party == *owner && r.t.0 - given.0 >= 60_000);
                assert_eq!(deadline.0 - r.t.0, 10_000);
                let _ = instr;
                let s = shows.get_mut(show_id).unwrap();
                assert!(s.by != *owner && s.side == *side && s.check.is_none());
                s.check = Some((*owner, *order_id, *deadline));
            }
            Event::BrokerCheckEnd {
                show_id,
                owner,
                end,
            } => {
                let s = shows.get_mut(show_id).unwrap();
                let (who, _, deadline) = s.check.take().expect("checked");
                assert_eq!(who, *owner);
                match end {
                    CheckEnd::NoAnswer => assert_eq!(r.t, deadline),
                    CheckEnd::Dealt | CheckEnd::Repeated => assert!(r.t < deadline),
                    _ => {}
                }
                s.dealt = *end == CheckEnd::Dealt;
                *checks.entry(name(end)).or_insert(0) += 1;
            }
            Event::BrokerRepeat {
                show_id,
                by,
                deadline,
            } => {
                let s = shows.get_mut(show_id).unwrap();
                assert!(s.by == *by && deadline.0 - r.t.0 == 10_000);
                s.told = Some(*deadline);
            }
            Event::BrokerShowEnd { show_id, by, end } => {
                let s = shows.remove(show_id).unwrap();
                assert_eq!(s.by, *by);
                assert!(s.check.is_none(), "the check ends first");
                if *end == ShowEnd::Dealt {
                    assert!(s.dealt && s.size_mm > 0);
                }
                if let ShowEnd::Opened { order_id } = end {
                    assert_eq!(orders[order_id].0, *by);
                }
                *ends.entry(name(end)).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    assert!(shows.is_empty(), "left pending: {shows:?}");
    (checks, ends)
}

#[test]
fn the_protocol_holds_over_whole_days() {
    let (mut checks, mut ends) = (BTreeMap::new(), BTreeMap::new());
    for seed in [42, 1, 7, 9, 10] {
        let (c, e) = follow(&day(seed, true, true));
        for (k, n) in c {
            *checks.entry(k).or_insert(0) += n;
        }
        for (k, n) in e {
            *ends.entry(k).or_insert(0) += n;
        }
    }
    println!("checks: {checks:?}\nshows: {ends:?}");
    for end in ["Dealt", "Repeated", "NoAnswer", "Pulled"] {
        assert!(checks.contains_key(end), "{end}: {checks:?}");
    }
    for end in ["Dealt", "Opened", "Private"] {
        assert!(ends.contains_key(end), "{end}: {ends:?}");
    }
}

// ---------- calls per hour ----------

/// Hours of each phase of the shipped day, with its one print at 11:00.
fn phase(t: SimTime) -> &'static str {
    match t.0 - at(11, 0, 0).0 {
        -1_800_000..0 => "pre-print (10:30-11:00)",
        0..1_800_000 => "after print (11:00-11:30)",
        _ => "calm",
    }
}

#[test]
fn dealers_call_more_after_a_print() {
    let seeds: Vec<u64> = (1..=10).collect();
    let days: Vec<Vec<EventRecord>> = std::thread::scope(|scope| {
        let handles: Vec<_> = seeds
            .iter()
            .map(|s| scope.spawn(|| day(*s, true, true)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    // (shows, checks, deals) by phase.
    let mut n: BTreeMap<&str, [f64; 3]> = BTreeMap::new();
    for r in days.iter().flatten() {
        let k = match &r.event {
            Event::BrokerShow { .. } => 0,
            Event::BrokerCheck { .. } => 1,
            Event::BrokerCheckEnd {
                end: CheckEnd::Dealt,
                ..
            } => 2,
            _ => continue,
        };
        n.entry(phase(r.t)).or_default()[k] += 1.0;
    }
    let days = seeds.len() as f64;
    let mut rates = BTreeMap::new();
    for (phase, counts) in &n {
        // 07:00 to 18:30.
        let hours = if *phase == "calm" { 10.5 } else { 0.5 };
        let per_hour = counts.map(|c| c / hours / days);
        println!(
            "{phase}: {:.1} shows, {:.1} checks, {:.1} deals per hour",
            per_hour[0], per_hour[1], per_hour[2]
        );
        rates.insert(*phase, per_hour[0]);
    }
    let (calm, after) = (rates["calm"], rates["after print (11:00-11:30)"]);
    assert!(calm > 2.0 && after > 1.5 * calm, "{rates:?}");
}

// ---------- replay ----------

/// Plays a day with every broker command.
fn played(seed: u64) -> (Vec<EventRecord>, Vec<(SimTime, Command)>, Sim<ReplaySource>) {
    let mut sim = session(seed, true, true);
    let (mut journal, mut commands) = (Vec::new(), Vec::new());
    let mut k = 0_usize;
    while !sim.is_over() {
        sim.run_until(sim.time().plus(3 * SimTime::SECOND), false);
        let mut todo: Vec<Command> = Vec::new();
        for c in sim.player_checks() {
            k += 1;
            todo.push(match k % 3 {
                0 => Command::Deal { check_id: c.id },
                1 => Command::Repeat { check_id: c.id },
                _ => continue,
            });
        }
        for s in sim.player_shows() {
            k += 1;
            todo.push(match (s.told.is_some(), k % 3) {
                (true, 0) => Command::Spin { show_id: s.id },
                (true, 1) => Command::Private { show_id: s.id },
                (false, 0) => Command::Withdraw { show_id: s.id },
                _ => continue,
            });
        }
        // Every two minutes, a clip one eighth inside the 2y and the 3y; every ten, orders of the
        // 10y or the 5y.
        let s = sim.time().0 / 1000;
        let text = match s % 600 {
            0..3 => Some(["10y", "5y"][k % 2]),
            _ => None,
        };
        if s % 120 < 3 {
            for (years, side) in [("2y", Side::Buy), ("3y", Side::Sell)] {
                let instr = Instrument::HicpZc(years.parse().unwrap());
                let book = sim.order_book(sim.pillar_of(instr).unwrap());
                if let Some((px, _)) = book.best(side) {
                    todo.push(Command::Show {
                        broker: BrokerId(1 + (k % 3) as u8),
                        instr,
                        side,
                        px: Bp8(px.0 + side.sign()),
                        size_mm: 25,
                    });
                }
            }
        }
        if let Some(years) = text {
            let instr = Instrument::HicpZc(years.parse().unwrap());
            let book = sim.order_book(sim.pillar_of(instr).unwrap());
            if let Some((bid, offer)) = book.best(Side::Buy).zip(book.best(Side::Sell)) {
                todo.push(Command::CancelAll);
                todo.push(Command::TwoWay {
                    instr,
                    bid: bid.0,
                    offer: offer.0,
                    size_mm: 10,
                });
            }
        }
        for cmd in todo {
            commands.push((sim.time(), cmd.clone()));
            let _ = sim.command(cmd);
            journal.extend(sim.take_events());
        }
        journal.extend(sim.take_events());
    }
    (journal, commands, sim)
}

#[test]
fn a_played_session_with_brokers_replays_identically() {
    let (journal, commands, sim) = played(7);
    let (checks, ends) = follow(&journal);
    println!("{checks:?} {ends:?}");
    let mine = |f: &dyn Fn(&Event) -> bool| journal.iter().filter(|r| f(&r.event)).count();
    let asked = mine(&|e| {
        matches!(
            e,
            Event::BrokerCheck {
                owner: Party::Player,
                ..
            }
        )
    });
    let dealt = mine(&|e| {
        matches!(
            e,
            Event::BrokerCheckEnd {
                owner: Party::Player,
                end: CheckEnd::Dealt,
                ..
            }
        )
    });
    let told = mine(&|e| {
        matches!(
            e,
            Event::BrokerRepeat {
                by: Party::Player,
                ..
            }
        )
    });
    let spun = mine(&|e| {
        matches!(
            e,
            Event::PlayerCommand {
                cmd: Command::Spin { .. }
            }
        )
    });
    println!("asked {asked}, dealt {dealt}, told {told}, spun {spun}");
    assert!(asked > 0 && dealt > 0 && told > 0 && spun > 0);

    let mut again = session(7, true, true);
    let replayed = replay_commands(&mut again, &commands, sim.time()).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
    assert_eq!(again.player_book().trades(), sim.player_book().trades());
    // Without brokers the same commands are another session.
    let mut off = common::session(7, true).with_spreads(true);
    let other = replay_commands(&mut off, &commands, sim.time()).unwrap();
    assert_ne!(hash_events(&other), hash_events(&journal));
}

// ---------- pacing ----------

/// Runs to `end` as the desk does, at ×60 in frames of 0.25 s of wall time, and gives a price
/// inside the 10y every `every` minutes; the journal, the commands, and how long (wall seconds)
/// each question waited before it expired.
fn paced(end: SimTime, ask: bool) -> (Vec<EventRecord>, Vec<(SimTime, Command)>, Vec<f64>) {
    use infl_sim::Pacer;
    let frame_s = 0.25;
    let mut sim = session(7, true, true);
    sim.run_until(at(8, 0, 0), false);
    let mut pacer = Pacer::new(sim.time(), &[]);
    pacer.set_accel(60);
    let (mut journal, mut commands, mut waits) = (sim.take_events(), Vec::new(), Vec::new());
    let mut waited: Option<f64> = None;
    let mut next = sim.time();
    while sim.time() < end {
        // The player's side of a frame.
        if sim.time() >= next && sim.player_question().is_none() {
            next = sim.time().plus(2 * SimTime::MINUTE);
            // Another instrument each time: a check every five minutes on one.
            let years = ["2y", "3y", "5y", "7y", "10y"][commands.len() % 5];
            let instr = Instrument::HicpZc(years.parse().unwrap());
            let book = sim.order_book(sim.pillar_of(instr).unwrap());
            if let Some((px, _)) = book.best(Side::Buy) {
                let cmd = Command::Show {
                    broker: BrokerId(1),
                    instr,
                    side: Side::Buy,
                    px: Bp8(px.0 + 1),
                    size_mm: 25,
                };
                commands.push((sim.time(), cmd.clone()));
                let _ = sim.command(cmd);
                journal.extend(sim.take_events());
            }
        }
        // The desk's: the two calls.
        pacer.advance(frame_s);
        while sim.step_toward(pacer.released().min(end)) {
            journal.extend(sim.take_events());
            if ask {
                let until = sim.player_question().map(|q| q.last_deadline);
                pacer.set_question(sim.time(), until);
            }
        }
        match (sim.player_question(), waited) {
            (Some(_), w) => waited = Some(w.unwrap_or(0.0) + frame_s),
            (None, Some(w)) => {
                waits.push(w);
                waited = None;
            }
            (None, None) => {}
        }
    }
    (journal, commands, waits)
}

#[test]
fn at_x60_the_player_has_ten_seconds_of_wall_time_to_answer() {
    let (journal, commands, waits) = paced(at(9, 0, 0), true);
    println!("{waits:?}");
    assert!(waits.len() >= 5, "{waits:?}");
    for w in &waits {
        // Less a frame at each end.
        assert!((9.25..=10.5).contains(w), "{waits:?}");
    }
    // A repeat on its price, or a check of an order of its own that was opened.
    let asked = journal
        .iter()
        .filter(|r| {
            matches!(
                r.event,
                Event::BrokerRepeat {
                    by: Party::Player,
                    ..
                } | Event::BrokerCheck {
                    owner: Party::Player,
                    ..
                }
            )
        })
        .count();
    assert_eq!(asked, waits.len());
    // Pacing is wall time only: the same commands at the same times, the same journal.
    let mut again = session(7, true, true);
    let replayed = replay_commands(&mut again, &commands, at(9, 0, 0)).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
}

#[test]
fn the_player_sees_prices_and_never_who() {
    // The debug form of everything the player is given.
    let mut sim = session(7, true, true);
    let mut seen = 0;
    let (_, commands, _) = played(7);
    let mut next = commands.into_iter().peekable();
    while !sim.is_over() {
        sim.run_until(sim.time().plus(SimTime::SECOND), false);
        while next.peek().is_some_and(|(t, _)| *t == sim.time()) {
            let _ = sim.command(next.next().unwrap().1);
        }
        let text = format!("{:?}{:?}", sim.player_checks(), sim.player_shows());
        assert!(
            !text.contains("Dealer") && !text.contains("Client"),
            "{text}"
        );
        seen += sim.player_checks().len();
        // A refusal names nobody either.
        for r in sim.take_events() {
            if let Event::CommandRejected { reason, .. } = r.event {
                assert!(
                    !reason.contains("DLR") && !reason.contains("Dealer"),
                    "{reason}"
                );
            }
        }
    }
    assert!(seen > 0);
}

// ---------- around prints and auctions ----------

#[test]
fn nothing_is_checked_around_a_print_or_in_an_auction() {
    for seed in [42, 1, 7] {
        let events = day(seed, true, true);
        let mut open = None;
        for r in &events {
            match &r.event {
                Event::AuctionOpen { mids, .. } => {
                    open = Some(mids.iter().map(|(i, _)| *i).collect::<Vec<_>>());
                }
                Event::AuctionClose { .. } => open = None,
                Event::BrokerCheck { instr, .. } => {
                    assert!(open.as_ref().is_none_or(|o| !o.contains(instr)));
                    let off = r.t.0 - at(11, 0, 0).0;
                    assert!(!(-60_000..60_000).contains(&off), "{}", r.t);
                }
                Event::BrokerShowEnd {
                    end: ShowEnd::Moot(Moot::Print),
                    ..
                } => assert!((-60_000..60_000).contains(&(r.t.0 - at(11, 0, 0).0))),
                _ => {}
            }
        }
    }
}

// ---------- how often, and how long it stays, over whole days ----------

/// The rules a day must show, from the event stream alone, whatever the code thinks: a check asks
/// for a clip at least, and for one party, instrument and side at most every `CAP_MS`, but for a
/// dealer that answers its own killed order; a price opened after a check is not pulled within
/// `FIRM_FOR_MS`, but in a print window, after the player's stop-out, or for a better one of its
/// owner of as much. What was counted: checks of the player's prices, checks beyond the cap, and
/// firm prices.
const CAP_MS: i64 = 5 * SimTime::MINUTE;
const YEARS: [u32; 12] = [1, 2, 3, 4, 5, 7, 10, 12, 15, 20, 25, 30];
const FIRM_FOR_MS: i64 = 10 * SimTime::SECOND;

#[derive(Clone, Copy, Debug)]
struct Order {
    by: Party,
    instr: Instrument,
    side: Side,
    px: Bp8,
    mm: i64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Counted {
    player_checks: usize,
    beyond_the_cap: usize,
    firm: usize,
    killed: usize,
}

fn judge(seed: u64, events: &[EventRecord]) -> Counted {
    let mut n = Counted::default();
    let mut shows: BTreeMap<u64, (Party, Instrument, Side, i64)> = BTreeMap::new();
    let mut asked: BTreeSet<u64> = BTreeSet::new();
    let mut last: BTreeMap<(Party, Instrument, Side), SimTime> = BTreeMap::new();
    let mut killed: BTreeMap<(Party, Instrument, Side), SimTime> = BTreeMap::new();
    // Of the orders still on a book, what is left of each; and the orders firm until then.
    let mut live: BTreeMap<u64, Order> = BTreeMap::new();
    let mut firm: BTreeMap<u64, SimTime> = BTreeMap::new();
    let mut stopped = false;
    let print = at(11, 0, 0);
    for (k, r) in events.iter().enumerate() {
        match &r.event {
            Event::LimitStatus {
                limit,
                state: LimitState::Breach,
                ..
            } if limit == "stop_loss" => stopped = true,
            Event::IdbOrder {
                order_id,
                by,
                instr,
                side,
                px,
                size_mm,
            } => {
                let order = Order {
                    by: *by,
                    instr: *instr,
                    side: *side,
                    px: *px,
                    mm: *size_mm,
                };
                live.insert(*order_id, order);
            }
            Event::IdbTrade {
                passive_order,
                size_mm,
                ..
            } => {
                if let Some(o) = live.get_mut(passive_order) {
                    o.mm -= size_mm;
                    if o.mm <= 0 {
                        live.remove(passive_order);
                    }
                }
            }
            Event::IdbCancel { order_id } => {
                let until = firm.get(order_id).copied().filter(|until| r.t < *until);
                if let (Some(until), Some(o)) = (until, live.get(order_id).copied()) {
                    let improves = |p: &Order| {
                        (p.by, p.instr, p.side) == (o.by, o.instr, o.side)
                            && o.side.opposite().prefers(p.px, o.px)
                            && p.mm >= o.mm
                    };
                    let others = live.iter().filter(|(id, _)| *id != order_id);
                    let better: Vec<u64> = others
                        .filter(|(_, p)| improves(p))
                        .map(|(id, _)| *id)
                        .collect();
                    // Replaced by a new price, posted at once.
                    let next = match events.get(k + 1).map(|e| &e.event) {
                        Some(Event::IdbOrder {
                            by,
                            instr,
                            side,
                            px,
                            size_mm,
                            ..
                        }) => improves(&Order {
                            by: *by,
                            instr: *instr,
                            side: *side,
                            px: *px,
                            mm: *size_mm,
                        }),
                        _ => false,
                    };
                    let window = (-60_000..60_000).contains(&(r.t.0 - print.0));
                    let stop = o.by == Party::Player && stopped;
                    assert!(
                        window || stop || next || !better.is_empty(),
                        "seed {seed} {}: {:?}'s order #{order_id}, firm until {until}, was pulled",
                        r.t,
                        o.by
                    );
                    // What takes its place is as firm.
                    if let [id] = better[..] {
                        let e = firm.entry(id).or_insert(until);
                        *e = (*e).max(until);
                    }
                }
                live.remove(order_id);
            }
            Event::BrokerShow {
                show_id,
                by,
                instr,
                side,
                size_mm,
                ..
            } => {
                shows.insert(*show_id, (*by, *instr, *side, *size_mm));
            }
            Event::BrokerCheck { show_id, .. } => {
                let (by, instr, side, mm) = shows[show_id];
                let clip = infl_agents::params::check_min_mm(instr.tenor().n_years());
                assert!(mm >= clip, "seed {seed}: a check for {mm}mm of {instr}");
                asked.insert(*show_id);
                let key = (by, instr, side);
                if by == Party::Player {
                    n.player_checks += 1;
                }
                let soon = last.get(&key).is_some_and(|t| r.t.0 - t.0 < CAP_MS);
                if !soon {
                    last.insert(key, r.t);
                    continue;
                }
                let answers = matches!(by, Party::Dealer(_))
                    && killed.get(&key).is_some_and(|t| r.t.0 - t.0 < CAP_MS);
                assert!(
                    answers,
                    "seed {seed} {}: {by:?} asks about {instr} {side} again within the cap",
                    r.t
                );
                n.beyond_the_cap += 1;
                killed.remove(&key);
            }
            Event::BrokerCheckEnd {
                show_id,
                owner,
                end: CheckEnd::NoAnswer,
            } => {
                let (_, instr, side, _) = shows[show_id];
                n.killed += 1;
                if matches!(owner, Party::Dealer(_)) {
                    killed.insert((*owner, instr, side.opposite()), r.t);
                }
            }
            Event::BrokerShowEnd {
                show_id,
                end: ShowEnd::Opened { order_id },
                ..
            } if asked.contains(show_id) => {
                firm.insert(*order_id, r.t.plus(FIRM_FOR_MS));
                n.firm += 1;
            }
            _ => {}
        }
    }
    n
}

/// A small deterministic stream of numbers: 0 to `n` - 1.
fn pick(x: &mut u64, n: u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x % n
}

/// A day of a player that shows at every broker, on both sides of every tenor, one mm below a clip,
/// a clip, more, withdraws, keeps private, spins, pulls, replaces and improves, as it likes.
fn fuzzed(seed: u64) -> (Vec<EventRecord>, Sim<ReplaySource>, usize) {
    let mut x = seed * 6_007 + 11;
    let mut sim = session(seed, true, true);
    let mut events = Vec::new();
    let mut refused_as_firm = 0;
    while !sim.is_over() {
        sim.run_until(sim.time().plus(SimTime::SECOND), false);
        if sim.is_over() {
            break;
        }
        // Flat, so as not to be stopped out.
        if sim.time().0 % 60_000 == 0 {
            for (instr, mm) in sim.player_book().positions() {
                let side = if mm > 0 { Side::Sell } else { Side::Buy };
                let size_mm = mm.abs().min(50);
                let _ = sim.command(Command::Aggress {
                    instr,
                    side,
                    size_mm,
                });
            }
        }
        for _ in 0..4 {
            let years = YEARS[pick(&mut x, 12) as usize];
            let instr = Instrument::HicpZc(infl_core::Tenor::years(years).unwrap());
            let side = if pick(&mut x, 2) == 0 {
                Side::Buy
            } else {
                Side::Sell
            };
            let book = sim.order_book(sim.pillar_of(instr).unwrap());
            let Some(best) = book.best_against(side, Party::Player) else {
                continue;
            };
            let clip = infl_agents::params::check_min_mm(years);
            let size_mm = [clip - 1, clip, clip, clip + 1, 3 * clip][pick(&mut x, 5) as usize];
            let px = Bp8(best.0 + side.sign() * (1 + pick(&mut x, 3) as i64));
            let _ = sim.command(Command::Show {
                broker: BrokerId(1 + pick(&mut x, 3) as u8),
                instr,
                side,
                px,
                size_mm,
            });
        }
        for s in sim.player_shows() {
            let show_id = s.id;
            let cmd = match (s.told.is_some(), pick(&mut x, 4)) {
                (true, 0 | 1) => Command::Private { show_id },
                (true, _) => Command::Spin { show_id },
                (false, 0) => Command::Withdraw { show_id },
                _ => continue,
            };
            let _ = sim.command(cmd);
        }
        for (instr, o) in sim.player_orders() {
            let better = Command::Post {
                instr,
                side: o.side,
                px: Bp8(o.px.0 + o.side.sign()),
                size_mm: o.size_mm - i64::from(pick(&mut x, 2) == 0 && o.size_mm > 1),
            };
            if pick(&mut x, 2) == 0 {
                let _ = sim.command(better);
            }
            let pulled = sim.command(Command::Cancel { order_id: o.id });
            refused_as_firm += usize::from(pulled.is_err_and(|e| e.contains("firm")));
        }
        if pick(&mut x, 20) == 0 {
            let _ = sim.command(Command::CancelAll);
        }
        events.extend(sim.take_events());
    }
    events.extend(sim.take_events());
    (events, sim, refused_as_firm)
}

#[test]
fn on_a_fuzzed_day_no_party_is_asked_more_often_than_the_cap_and_no_firm_price_is_pulled() {
    for seed in [701, 702, 703] {
        let (events, _, refused_as_firm) = fuzzed(seed);
        let n = judge(seed, &events);
        println!("seed {seed}: {n:?}, {refused_as_firm} pulls refused as firm");
        // It exercised what it judges.
        assert!(n.player_checks > 20 && n.firm > 20 && n.killed > 0, "{n:?}");
        assert!(refused_as_firm > 0, "seed {seed}");
    }
    // And the dealers among themselves.
    for seed in [801, 802] {
        judge(seed, &day(seed, true, true));
    }
}

#[test]
fn a_fuzzed_day_replays_identically() {
    let (events, ..) = fuzzed(704);
    let mut again = session(704, true, true);
    let commands = player_commands(&events);
    let replayed = replay_commands(&mut again, &commands, at(23, 0, 0)).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&events));
}
