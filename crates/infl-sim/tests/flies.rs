//! ZC flies over whole days: no free lunch against the outright and spread screens, replay of a
//! played session, and the flag off leaving the day as it was.

mod common;

use infl_core::{Bp8, Command, Event, Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_sim::{Sim, hash_events, replay_commands};

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn session(seed: u64) -> Sim<ReplaySource> {
    common::session(seed, true)
        .with_spreads(true)
        .with_flies(true)
}

/// The dealers' resting fly orders that could be traded against the outright and spread screens
/// of those `counted` (given the order's owner) for nothing or better.
fn free_lunches(sim: &Sim<ReplaySource>, counted: impl Fn(Party, Party) -> bool) -> usize {
    let mut n = 0;
    for f in sim.flies() {
        for d in 1..=3 {
            let who = Party::Dealer(d);
            let (bid, offer) = sim.implied_fly(f, |p| counted(who, p));
            for o in sim.fly_book(f).unwrap().orders_of(who) {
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
fn no_dealer_ever_quotes_a_fly_at_or_through_the_screens_of_the_others() {
    for seed in [42, 7, 1] {
        let mut sim = session(seed);
        let (mut quotes, mut steps) = (0, 0);
        while !sim.is_over() {
            let next = sim.time().plus(SimTime::SECOND);
            sim.run_until(next, false);
            let t = sim.time();
            assert_eq!(
                free_lunches(&sim, |owner, p| p != owner),
                0,
                "seed {seed} {t}"
            );
            steps += 1;
            for f in sim.flies() {
                let book = sim.fly_book(f).unwrap();
                quotes += book.levels(Side::Buy).len() + book.levels(Side::Sell).len();
            }
        }
        // Both flies two-sided about half the day at least.
        assert!(
            quotes > 2 * 2 * steps / 2,
            "seed {seed}: {quotes} in {steps} s"
        );
    }
}

#[test]
fn a_played_session_with_flies_replays_identically() {
    let mut sim = session(7);
    let mut journal = Vec::new();
    let mut commands = Vec::new();
    let mut k = 0;
    while !sim.is_over() {
        sim.run_until(sim.time().plus(5 * SimTime::MINUTE), false);
        let f = sim.flies()[k % 2];
        let mid = (sim.fly_mid_bp(f).unwrap() * 8.0) as i64;
        let side = if k.is_multiple_of(3) {
            Side::Sell
        } else {
            Side::Buy
        };
        let cmd = match k % 5 {
            0 => Command::AggressFly {
                fly: f,
                side,
                size_mm: 10,
            },
            1 => Command::PostFly {
                fly: f,
                side,
                px: Bp8(mid),
                size_mm: 10,
            },
            2 => Command::TwoWayFly {
                fly: f,
                bid: Bp8(mid - 3),
                offer: Bp8(mid + 3),
                size_mm: 10,
            },
            3 => "lift 5s10s 10".parse().unwrap(),
            _ => Command::CancelAll,
        };
        k += 1;
        commands.push((sim.time(), cmd.clone()));
        let _ = sim.command(cmd);
        journal.extend(sim.take_events());
    }
    let done = |passive: bool| {
        journal.iter().any(|r| {
            matches!(r.event, Event::FlyTrade { aggressor, passive: p, .. }
                if (if passive { p } else { aggressor }) == Party::Player)
        })
    };
    assert!(done(false) && done(true), "both ways");
    let mut again = session(7);
    let replayed = replay_commands(&mut again, &commands, sim.time()).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
    assert_eq!(again.player_book().trades(), sim.player_book().trades());
    // Without flies the same commands are another session.
    let mut off = common::session(7, true).with_spreads(true);
    let other = replay_commands(&mut off, &commands, sim.time()).unwrap();
    assert_ne!(hash_events(&other), hash_events(&journal));
}

#[test]
fn with_flies_off_the_day_is_the_one_without_them() {
    let day = |sim: Sim<ReplaySource>| {
        let mut sim = sim;
        sim.run_until(at(12, 0, 0), false);
        hash_events(&sim.take_events())
    };
    let off = day(common::session(42, true)
        .with_spreads(true)
        .with_flies(false));
    let before = day(common::session(42, true).with_spreads(true));
    assert_eq!(off, before);
    let on = day(session(42));
    assert_ne!(on, before);
}
