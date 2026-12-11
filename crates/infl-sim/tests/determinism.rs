//! Determinism and sanity tests on the shipped 2026-03-03 scenario.

use std::path::Path;

use infl_core::{Command, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_curves::FixingSeries;
use infl_data::ReplaySource;
use infl_scenario::Scenario;
use infl_sim::{Sim, Stop, build_session, hash_events, replay_commands};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn session(seed: u64) -> Sim<ReplaySource> {
    let s = Scenario::load(&root().join("scenarios/2026-03-03")).unwrap();
    let fx = FixingSeries::from_csv_str(
        &std::fs::read_to_string(root().join("data/fixings/hicpxt_ea_i15.csv")).unwrap(),
    )
    .unwrap();
    build_session(&s, seed, &fx, infl_market::MarketParams::default(), false).unwrap()
}

fn headless(seed: u64) -> Vec<EventRecord> {
    let mut sim = session(seed);
    assert_eq!(sim.run_until(SimTime::from_hms(23, 0, 0), false), Stop::End);
    sim.take_events()
}

#[test]
fn same_seed_same_journal_different_seed_differs() {
    let a = headless(42);
    assert_eq!(hash_events(&a), hash_events(&headless(42)));
    assert_ne!(hash_events(&a), hash_events(&headless(43)));
}

/// Hashes of the headless day with auctions off, taken with the market integrity pass (its
/// event streams differ from those of 749db01 and before): a change that should leave the
/// market alone must leave them alone. Seed 7 was taken again with the dealers' RFQ cap: Dealer
/// 2 passes on RFQ #22 instead of quoting it, the rest of the day is the same. Floats come from the platform's libm (exp, ln), so the
/// values hold on the desk's platform only.
#[cfg(target_os = "macos")]
#[test]
fn without_auctions_the_streams_are_the_pinned_ones() {
    for (seed, hash) in [
        (42, 0x197d_5702_fc67_0381_u64),
        (7, 0x4757_7feb_eb5b_15ce),
        (1, 0x3a71_3b34_6233_0b94),
    ] {
        let got = hash_events(&headless(seed));
        assert_eq!(got, hash, "seed {seed}: {got:016x}");
    }
}

/// The same day with auctions on, taken again when they went from 3 to 5 minutes (the first
/// event that differs is the 08:45 opening, whose `closes_at` is 08:50 instead of 08:48), and
/// when the dealers came to judge a frozen mid against their view of a minute before too
/// (2026-12-07: a few interests fewer, see `AUCTION_SLOW_VIEW_MS`).
#[cfg(target_os = "macos")]
#[test]
fn with_auctions_the_stream_is_the_pinned_one() {
    let (_, _, mut sim) = infl_sim::load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        true,
    )
    .unwrap();
    sim.run_until(SimTime::from_hms(23, 0, 0), false);
    let got = hash_events(&sim.take_events());
    assert_eq!(got, 0x7697_8824_9858_d5c1, "{got:016x}");
}

#[test]
fn events_are_totally_ordered_and_bracketed() {
    let ev = headless(42);
    assert!(
        ev.windows(2)
            .all(|w| w[1].seq == w[0].seq + 1 && w[1].t >= w[0].t)
    );
    assert!(matches!(
        ev.first().unwrap().event,
        Event::SessionStart { .. }
    ));
    assert!(matches!(ev.last().unwrap().event, Event::SessionEnd));
}

#[test]
fn the_day_has_flow() {
    let ev = headless(42);
    let rfqs_to_player = ev
        .iter()
        .filter(
            |r| matches!(&r.event, Event::RfqIn { panel, .. } if panel.contains(&Party::Player)),
        )
        .count();
    let idb_trades = ev
        .iter()
        .filter(|r| matches!(r.event, Event::IdbTrade { .. }))
        .count();
    let informed = ev
        .iter()
        .filter(|r| matches!(r.event, Event::AgentIntent { informed: true, .. }))
        .count();
    assert!(
        (10..=80).contains(&rfqs_to_player),
        "{rfqs_to_player} RFQs to the player"
    );
    assert!(idb_trades > 0);
    assert!(
        informed > 0,
        "the informed macro fund should act before the flash"
    );
}

#[test]
fn flash_moves_the_front_end_most() {
    let ev = headless(42);
    let curve_at = |t: &str| {
        let t: SimTime = t.parse().unwrap();
        ev.iter()
            .find_map(|r| match &r.event {
                Event::FairCurveSnapshot { pillars } if r.t == t => Some(pillars.clone()),
                _ => None,
            })
            .unwrap()
    };
    let (a, b) = (curve_at("10:59"), curve_at("11:00"));
    let d1y = (b[0].1 - a[0].1) * 100.0;
    let d30y = (b[11].1 - a[11].1) * 100.0;
    assert!(d1y > 10.0, "1y jump {d1y} bp");
    assert!(d1y > 5.0 * d30y.abs());
}

#[test]
fn played_session_replays_identically() {
    // Play: answer every RFQ near the screen mid, lift 10y once, cancel all at the end.
    let ten = Instrument::HicpZc(Tenor::years(10).unwrap());
    let mut sim = session(7);
    let mut journal = Vec::new();
    let mut commands = Vec::new();
    let mut lifted = false;
    let mut issue = |sim: &mut Sim<ReplaySource>, cmd: Command, journal: &mut Vec<EventRecord>| {
        commands.push((sim.time(), cmd.clone()));
        let _ = sim.command(cmd);
        journal.extend(sim.take_events());
    };
    loop {
        let stop = sim.run_until(SimTime::from_hms(23, 0, 0), true);
        journal.extend(sim.take_events());
        match stop {
            Stop::End => break,
            Stop::Time => unreachable!(),
            Stop::PlayerRfq(id) => {
                let rfq = sim.rfq(id).unwrap().clone();
                let mark = sim.mark_bp(rfq.instr);
                let px = match rfq.client_side {
                    Side::Buy => infl_agents::ceil_tick(mark + 0.25),
                    Side::Sell => infl_agents::floor_tick(mark - 0.25),
                };
                issue(&mut sim, Command::QuoteRfq { rfq_id: id, px }, &mut journal);
                if !lifted && sim.time() > SimTime::from_hms(11, 30, 0) {
                    lifted = true;
                    issue(
                        &mut sim,
                        Command::Aggress {
                            instr: ten,
                            side: Side::Buy,
                            size_mm: 25,
                        },
                        &mut journal,
                    );
                    issue(&mut sim, Command::CancelAll, &mut journal);
                }
            }
        }
    }
    assert!(
        !sim.player_book().trades().is_empty(),
        "player should win some RFQs"
    );
    let end_t = sim.time();

    let mut again = session(7);
    let replayed = replay_commands(&mut again, &commands, end_t).unwrap();
    assert_eq!(hash_events(&replayed), hash_events(&journal));
    assert_eq!(again.player_book().trades(), sim.player_book().trades());
}
