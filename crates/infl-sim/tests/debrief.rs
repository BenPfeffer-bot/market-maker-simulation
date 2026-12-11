//! Debrief recording and reveal (M6, task B).

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::{Bp8, Command, Event, EventRecord, Instrument, Party, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_risk::{TradeRole, TradeVenue};
use infl_sim::debrief::{
    Debrief, FlowOutcome, FlowRow, RevealedFlow, Sample, Timeline, record, reveal,
};
use infl_sim::{Sim, Stop, hash_events, load_session, replay_commands};

const TOL: f64 = 1e-9;

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < TOL
}

// ---------- timeline ----------

/// 2y and 10y pillars, samples at 10 s, 11 s and 12 s.
fn small_timeline() -> Timeline {
    let sample = |t_s: i64, mid_2y: f64, mid_10y: f64| Sample {
        t: SimTime(t_s * SimTime::SECOND),
        mid_bp: vec![mid_2y, mid_10y],
        fair_bp: vec![0.0, 0.0],
        dispersion_bp: Vec::new(),
        positions: vec![0, 0],
        pnl: 0.0,
        fr_mid_bp: Vec::new(),
        fr_positions: Vec::new(),
        quoted: vec![true; 2],
        screen_bp: vec![Some(mid_2y), Some(mid_10y)],
    };
    Timeline {
        pillars: vec![Tenor::years(2).unwrap(), Tenor::years(10).unwrap()],
        samples: vec![
            sample(10, 180.0, 210.0),
            sample(11, 181.0, 211.0),
            sample(12, 182.0, 212.0),
        ],
        fr_tenors: Vec::new(),
    }
}

#[test]
fn at_returns_the_last_sample_not_after_the_time() {
    let tl = small_timeline();
    let at = |ms: i64| tl.at(SimTime(ms)).map(|s| s.t.millis());
    assert_eq!(at(9_999), None, "before the first sample");
    assert_eq!(at(10_000), Some(10_000), "exactly on a sample");
    assert_eq!(at(10_999), Some(10_000), "between two samples");
    assert_eq!(at(11_000), Some(11_000));
    assert_eq!(at(99_000), Some(12_000), "past the end: the last sample");
    assert_eq!(Timeline::default().at(SimTime(0)), None);
}

#[test]
fn mid_at_reads_the_pillar_and_is_none_outside_the_recording() {
    let tl = small_timeline();
    let mid = |years: u32, ms: i64| tl.mid_at(zc(years), SimTime(ms));
    assert!(close(mid(2, 10_000).unwrap(), 180.0));
    assert!(close(mid(10, 11_500).unwrap(), 211.0), "between samples");
    assert!(close(mid(10, 12_000).unwrap(), 212.0), "the last sample");
    assert_eq!(mid(10, 12_001), None, "past the last sample");
    assert_eq!(mid(10, 9_999), None, "before the first sample");
    assert_eq!(mid(7, 11_000), None, "not a pillar");
    assert_eq!(Timeline::default().mid_at(zc(10), SimTime(0)), None);
}

// ---------- recording ----------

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
}

fn lift(years: u32, size_mm: i64) -> Command {
    Command::Aggress {
        instr: zc(years),
        side: Side::Buy,
        size_mm,
    }
}

/// Plays until `end_t`: quotes every RFQ 1/4 bp through the mark, and on every fourth one
/// also lifts the 10y, shows a 5y two-way and later pulls everything (several commands at
/// one time), and sends a command that is rejected. Returns the commands and the journal.
fn play(seed: u64, end_t: SimTime) -> (Vec<(SimTime, Command)>, Vec<EventRecord>) {
    let mut sim = session(seed);
    let mut journal = Vec::new();
    let mut commands = Vec::new();
    let mut rfqs = 0;
    while let Stop::PlayerRfq(id) = sim.run_until(end_t, true) {
        let rfq = sim.rfq(id).unwrap().clone();
        let mark = sim.mark_bp(rfq.instr);
        let px = match rfq.client_side {
            Side::Buy => infl_agents::ceil_tick(mark + 0.25),
            Side::Sell => infl_agents::floor_tick(mark - 0.25),
        };
        let mut batch = vec![Command::QuoteRfq { rfq_id: id, px }];
        if rfqs % 4 == 1 {
            let five = sim.mark_bp(zc(5));
            batch.push(lift(10, 25));
            batch.push(Command::TwoWay {
                instr: zc(5),
                bid: infl_agents::floor_tick(five - 1.0),
                offer: infl_agents::ceil_tick(five + 1.0),
                size_mm: 25,
            });
            batch.push(Command::Cancel { order_id: u64::MAX });
        }
        if rfqs % 4 == 3 {
            batch.push(Command::CancelAll);
        }
        rfqs += 1;
        for cmd in batch {
            commands.push((sim.time(), cmd.clone()));
            let _ = sim.command(cmd);
        }
        journal.extend(sim.take_events());
    }
    journal.extend(sim.take_events());
    assert!(rfqs >= 4, "the script must actually trade ({rfqs} RFQs)");
    (commands, journal)
}

fn assert_records_like_replay(seed: u64, end_t: SimTime) {
    let (commands, journal) = play(seed, end_t);
    assert!(
        journal
            .iter()
            .any(|r| matches!(r.event, Event::CommandRejected { .. })),
        "the script must include a rejected command"
    );
    let mut replayed_sim = session(seed);
    let replayed = replay_commands(&mut replayed_sim, &commands, end_t).unwrap();
    let mut sim = session(seed);
    let rec = record(&mut sim, &commands, end_t).unwrap();

    assert_eq!(rec.events.len(), replayed.len());
    assert!(rec.events == replayed, "events differ from replay_commands");
    assert_eq!(hash_events(&rec.events), hash_events(&journal));

    // One sample per step from the start to the time reached, both included.
    let cfg = sim.config();
    let times: Vec<i64> = rec.timeline.samples.iter().map(|s| s.t.millis()).collect();
    let expected: Vec<i64> = (cfg.start.millis()..=replayed_sim.time().millis())
        .step_by(cfg.step_ms as usize)
        .collect();
    assert!(times == expected, "samples are not one per step");
    assert_eq!(rec.end_t, replayed_sim.time());
    assert_eq!(rec.timeline.pillars, sim.pillars());

    // The last sample is the end state of the replay.
    let last = rec.timeline.samples.last().unwrap();
    for (i, t) in sim.pillars().iter().enumerate() {
        let instr = Instrument::HicpZc(*t);
        assert!(
            close(last.mid_bp[i], replayed_sim.mark_bp(instr)),
            "{t} mid"
        );
        assert!(
            close(last.fair_bp[i], replayed_sim.market().fair_bp(i)),
            "{t} fair"
        );
        assert_eq!(
            last.positions[i],
            replayed_sim.player_book().position(instr),
            "{t} position"
        );
    }
    assert!(close(last.pnl, replayed_sim.player_pnl()));
    assert!(last.pnl.abs() > 1.0, "the script must make or lose money");
}

#[test]
fn records_the_full_day_like_replay_seed_42() {
    assert_records_like_replay(42, SimTime::from_hms(23, 0, 0));
}

#[test]
fn records_the_full_day_like_replay_seed_7() {
    assert_records_like_replay(7, SimTime::from_hms(23, 0, 0));
}

#[test]
fn records_a_mid_day_stop_like_replay_seed_42() {
    assert_records_like_replay(42, SimTime::from_hms(11, 31, 7));
}

#[test]
fn records_a_mid_day_stop_like_replay_seed_7() {
    assert_records_like_replay(7, SimTime::from_hms(12, 30, 0));
}

#[test]
fn a_session_without_commands_records_flat_samples() {
    let mut sim = session(42);
    let end = SimTime(sim.config().start.0 + 60 * SimTime::SECOND);
    let rec = record(&mut sim, &[], end).unwrap();
    let mut other = session(42);
    assert!(rec.events == replay_commands(&mut other, &[], end).unwrap());
    assert_eq!(rec.timeline.samples.len(), 61);
    for s in &rec.timeline.samples {
        assert!(s.positions.iter().all(|p| *p == 0));
        assert!(close(s.pnl, 0.0));
        assert!(s.mid_bp.iter().all(|m| *m > 0.0));
    }
}

/// A stop between two steps ends on the last step reached; a session that never advanced
/// still has its opening sample.
#[test]
fn end_t_is_the_time_actually_reached() {
    let start = session(42).config().start;
    let off_grid = SimTime(start.0 + 2 * SimTime::SECOND + 400);
    let rec = record(&mut session(42), &[], off_grid).unwrap();
    assert_eq!(rec.end_t, SimTime(start.0 + 2 * SimTime::SECOND));
    assert_eq!(rec.timeline.samples.len(), 3);

    let rec = record(&mut session(42), &[], start).unwrap();
    assert_eq!(rec.end_t, start);
    assert_eq!(rec.timeline.samples.len(), 1);
    assert!(
        rec.events
            .iter()
            .any(|r| matches!(r.event, Event::SessionStart { .. }))
    );
}

/// The 10y offers are in the book by 60 s after the open, so the lift trades at once. The
/// state AFTER the command must replace the sample the step had already produced.
#[test]
fn a_command_replaces_the_sample_of_its_time() {
    let start = session(42).config().start;
    let t = SimTime(start.0 + 60 * SimTime::SECOND);
    let end = SimTime(t.0 + 10 * SimTime::SECOND);
    let commands = [(t, lift(10, 10)), (t, lift(10, 5))];
    let mut sim = session(42);
    let rec = record(&mut sim, &commands, end).unwrap();

    let ten = sim.pillar_of(zc(10)).unwrap();
    let at_t: Vec<&Sample> = rec.timeline.samples.iter().filter(|s| s.t == t).collect();
    assert_eq!(at_t.len(), 1, "one sample per time");
    assert_eq!(at_t[0].positions[ten], 15, "both commands are in");
    assert!(at_t[0].pnl < 0.0, "lifting the offer pays the spread");
    let before = rec.timeline.at(SimTime(t.0 - 1)).unwrap();
    assert_eq!(before.positions[ten], 0);
    assert_eq!(rec.timeline.samples.len(), 71);
}

#[test]
fn a_command_at_the_close_is_rejected_like_in_replay() {
    let end = session(42).config().end;
    let commands = [(end, lift(10, 25))];
    let replayed = replay_commands(&mut session(42), &commands, end).unwrap();
    let rec = record(&mut session(42), &commands, end).unwrap();
    assert!(rec.events == replayed);
    assert!(matches!(
        rec.events.last().unwrap().event,
        Event::CommandRejected { .. }
    ));
}

#[test]
fn a_command_time_off_the_step_grid_is_refused() {
    let start = session(42).config().start;
    let off = SimTime(start.0 + 1_500);
    let err = record(&mut session(42), &[(off, Command::CancelAll)], off).unwrap_err();
    assert!(err.contains("cannot reach command time"), "{err}");
    // Times that go backwards cannot come from a journal either.
    let t = |s: i64| SimTime(start.0 + s * SimTime::SECOND);
    let backwards = [(t(5), Command::CancelAll), (t(4), Command::CancelAll)];
    assert!(record(&mut session(42), &backwards, t(6)).is_err());
}

// ---------- reveal ----------

const CLIENT: Party = Party::Client(5);
const DEALER: Party = Party::Dealer(1);

/// Numbers `events` from seq 100, one second apart.
fn stream(events: Vec<Event>) -> Vec<EventRecord> {
    events
        .into_iter()
        .enumerate()
        .map(|(i, event)| EventRecord {
            seq: 100 + i as u64,
            t: SimTime(i as i64 * SimTime::SECOND),
            event,
        })
        .collect()
}

fn intent(agent: Party) -> Event {
    Event::AgentIntent {
        agent,
        archetype: "macro HF".into(),
        informed: true,
        text: "why".into(),
    }
}

/// CLIENT buys 50mm 2y from `panel`.
fn rfq_in(rfq_id: u64, panel: &[Party]) -> Event {
    Event::RfqIn {
        rfq_id,
        client: CLIENT,
        instr: zc(2),
        client_side: Side::Buy,
        size_mm: 50,
        deadline: SimTime(20_000),
        panel: panel.to_vec(),
    }
}

fn quote(rfq_id: u64, by: Party, px: i64) -> Event {
    Event::RfqQuote {
        rfq_id,
        by,
        px: Bp8(px),
    }
}

fn idb_trade(trade_id: u64, aggressor: Party, px: i64, size_mm: i64) -> Event {
    Event::IdbTrade {
        trade_id,
        instr: zc(10),
        aggressor,
        aggressor_side: Side::Sell,
        passive: Party::Dealer(2),
        passive_order: 1,
        px: Bp8(px),
        size_mm,
    }
}

fn reveal_one(events: Vec<Event>) -> RevealedFlow {
    let mut flows = reveal(&stream(events));
    assert_eq!(flows.len(), 1);
    flows.remove(0)
}

#[test]
fn an_rfq_done_carries_the_intent_the_order_the_player_quote_and_the_cover() {
    let flow = reveal_one(vec![
        Event::SessionEnd, // anything before the intent is ignored
        intent(CLIENT),
        rfq_in(7, &[Party::Player, DEALER]),
        quote(7, DEALER, 1450),
        quote(7, Party::Player, 1448),
        Event::RfqDone {
            rfq_id: 7,
            winner: Party::Player,
            px: Bp8(1448),
            cover: Some(Bp8(1450)),
        },
    ]);
    assert_eq!(
        flow,
        RevealedFlow {
            seq: 101,
            t: SimTime(1_000),
            agent: CLIENT,
            archetype: "macro HF".into(),
            informed: true,
            reason: "why".into(),
            order: Some((zc(2).into(), Side::Buy, 50)),
            player_asked: true,
            player_quote: Some(Bp8(1448)),
            player_withdrawn: false,
            outcome: FlowOutcome::RfqDone {
                rfq_id: 7,
                winner: Party::Player,
                px: Bp8(1448),
                cover: Some(Bp8(1450)),
            },
        }
    );
}

#[test]
fn an_rfq_the_player_was_not_asked_has_no_player_quote() {
    let flow = reveal_one(vec![
        intent(CLIENT),
        rfq_in(7, &[DEALER]),
        quote(7, DEALER, 1450),
        Event::RfqDone {
            rfq_id: 7,
            winner: DEALER,
            px: Bp8(1450),
            cover: None,
        },
    ]);
    assert!(!flow.player_asked);
    assert_eq!(flow.player_quote, None);
    assert_eq!(
        flow.outcome,
        FlowOutcome::RfqDone {
            rfq_id: 7,
            winner: DEALER,
            px: Bp8(1450),
            cover: None,
        }
    );
}

#[test]
fn an_rfq_can_end_without_a_trade() {
    let flow = reveal_one(vec![
        intent(CLIENT),
        rfq_in(7, &[Party::Player]),
        quote(7, Party::Player, 1500),
        Event::RfqNoTrade { rfq_id: 7 },
    ]);
    assert_eq!(flow.outcome, FlowOutcome::RfqNoTrade { rfq_id: 7 });
    assert_eq!(flow.player_quote, Some(Bp8(1500)));
    assert_eq!(flow.order, Some((zc(2).into(), Side::Buy, 50)));
}

#[test]
fn an_unsettled_rfq_is_open() {
    let flow = reveal_one(vec![intent(CLIENT), rfq_in(7, &[Party::Player])]);
    assert_eq!(flow.outcome, FlowOutcome::RfqOpen { rfq_id: 7 });
    assert!(flow.player_asked);
    assert_eq!(flow.player_quote, None);
}

#[test]
fn the_last_player_quote_counts_and_a_pass_withdraws_it() {
    let quoted_twice = vec![
        intent(CLIENT),
        rfq_in(7, &[Party::Player]),
        quote(7, Party::Player, 1450),
        quote(7, Party::Player, 1449),
    ];
    assert_eq!(
        reveal_one(quoted_twice.clone()).player_quote,
        Some(Bp8(1449))
    );
    let pass = |by| Event::RfqPass { rfq_id: 7, by };
    let mut dealer_passed = quoted_twice.clone();
    dealer_passed.push(pass(DEALER));
    assert_eq!(reveal_one(dealer_passed).player_quote, Some(Bp8(1449)));
    let mut passed = quoted_twice.clone();
    passed.push(pass(Party::Player));
    assert_eq!(reveal_one(passed).player_quote, None);
    // Withdrawn by a print: a dealer's leaves the player's, the player's is gone.
    let withdrawn = |by| {
        let mut events = quoted_twice.clone();
        events.push(Event::RfqWithdrawn { rfq_id: 7, by });
        reveal_one(events).player_quote
    };
    assert_eq!(withdrawn(DEALER), Some(Bp8(1449)));
    assert_eq!(withdrawn(Party::Player), None);
}

/// A 25mm sell sweeping two resting orders: 10mm at 1700/8 = 212.5 bp and 15mm at
/// 1696/8 = 212.0 bp. Average = (10 × 212.5 + 15 × 212.0) / 25 = 5305 / 25 = 212.2 bp.
#[test]
fn consecutive_idb_trades_of_the_agent_are_one_flow() {
    let flow = reveal_one(vec![
        intent(DEALER),
        idb_trade(31, DEALER, 1700, 10),
        idb_trade(32, DEALER, 1696, 15),
        idb_trade(33, Party::Player, 1690, 5), // someone else's
        idb_trade(34, DEALER, 1690, 5),        // not adjacent any more
    ]);
    assert_eq!(flow.order, Some((zc(10).into(), Side::Sell, 25)));
    assert!(!flow.player_asked);
    assert_eq!(flow.player_quote, None);
    let FlowOutcome::Idb {
        trade_ids,
        avg_px_bp,
    } = flow.outcome
    else {
        panic!("{:?}", flow.outcome)
    };
    assert_eq!(trade_ids, [31, 32]);
    assert!(close(avg_px_bp, 212.2), "{avg_px_bp}");
}

#[test]
fn an_intent_without_liquidity_has_no_flow() {
    for after in [
        vec![],
        vec![idb_trade(31, Party::Dealer(3), 1700, 10)],
        // The dealer's own later trade came from a new quote, not from this intent.
        vec![
            Event::IdbOrder {
                order_id: 9,
                by: DEALER,
                instr: zc(10),
                side: Side::Sell,
                px: Bp8(1700),
                size_mm: 10,
            },
            idb_trade(31, DEALER, 1700, 10),
        ],
        vec![rfq_in(7, &[Party::Player])], // another agent's RFQ
    ] {
        let mut events = vec![intent(DEALER)];
        events.extend(after);
        let flow = reveal_one(events);
        assert_eq!(flow.outcome, FlowOutcome::Nothing);
        assert_eq!(flow.order, None);
        assert!(!flow.player_asked);
    }
}

#[test]
fn back_to_back_intents_and_interleaved_rfqs_stay_apart() {
    let flows = reveal(&stream(vec![
        intent(CLIENT), // no liquidity: the next intent takes over
        intent(CLIENT),
        rfq_in(1, &[Party::Player]),
        intent(CLIENT),
        rfq_in(2, &[Party::Player]),
        quote(2, Party::Player, 1460),
        Event::RfqNoTrade { rfq_id: 2 },
        Event::RfqDone {
            rfq_id: 1,
            winner: DEALER,
            px: Bp8(1450),
            cover: None,
        },
    ]));
    let outcomes: Vec<_> = flows.iter().map(|f| f.outcome.clone()).collect();
    assert_eq!(
        outcomes,
        [
            FlowOutcome::Nothing,
            FlowOutcome::RfqDone {
                rfq_id: 1,
                winner: DEALER,
                px: Bp8(1450),
                cover: None
            },
            FlowOutcome::RfqNoTrade { rfq_id: 2 },
        ]
    );
    let quotes: Vec<_> = flows.iter().map(|f| f.player_quote).collect();
    assert_eq!(quotes, [None, None, Some(Bp8(1460))]);
    assert_eq!(
        flows.iter().map(|f| f.seq).collect::<Vec<_>>(),
        [100, 101, 103]
    );
}

fn interest(interest_id: u64, by: Party, side: Side, size_mm: i64) -> Event {
    Event::AuctionInterest {
        session_id: 1,
        interest_id,
        by,
        instr: zc(10),
        side,
        size_mm,
    }
}

fn cross(trade_id: u64, years: u32, buyer: Party, seller: Party, size_mm: i64) -> Event {
    Event::AuctionTrade {
        session_id: 1,
        trade_id,
        instr: zc(years),
        buyer,
        seller,
        px: Bp8(1960),
        size_mm,
    }
}

#[test]
fn an_auction_interest_collects_its_fills_until_it_ends() {
    let (d1, d2) = (Party::Dealer(1), Party::Dealer(2));
    let close = Event::AuctionClose { session_id: 1 };
    for end in [
        Event::AuctionPull { interest_id: 5 },
        interest(9, d1, Side::Sell, 10),
        close,
    ] {
        let f = reveal_one(vec![
            intent(d1),
            interest(5, d1, Side::Sell, 40),
            cross(11, 10, d2, d1, 10),
            // Not its own: another instrument, other parties, someone else's pull.
            cross(12, 5, d2, d1, 99),
            cross(13, 10, Party::Player, d2, 99),
            interest(6, Party::Player, Side::Buy, 25),
            Event::AuctionPull { interest_id: 4 },
            // Filled later, by the player.
            cross(14, 10, Party::Player, d1, 25),
            end,
            cross(15, 10, d2, d1, 99),
        ]);
        assert_eq!(f.order, Some((zc(10).into(), Side::Sell, 40)));
        assert_eq!(
            f.outcome,
            FlowOutcome::Auction {
                trade_ids: vec![11, 14],
                filled_mm: 35,
                px: Some(Bp8(1960)),
            }
        );
    }
}

#[test]
fn an_auction_interest_may_not_trade_and_may_replace_another() {
    let d1 = Party::Dealer(1);
    for replaced in [false, true] {
        let mut events = vec![intent(d1)];
        if replaced {
            events.push(Event::AuctionPull { interest_id: 2 });
        }
        events.push(interest(5, d1, Side::Buy, 25));
        events.push(Event::AuctionClose { session_id: 1 });
        let f = reveal_one(events);
        assert_eq!(f.order, Some((zc(10).into(), Side::Buy, 25)));
        assert_eq!(
            f.outcome,
            FlowOutcome::Auction {
                trade_ids: vec![],
                filled_mm: 0,
                px: None,
            }
        );
    }
    // Someone else's interest is not this intent's.
    let f = reveal_one(vec![intent(d1), interest(5, Party::Player, Side::Buy, 25)]);
    assert_eq!(f.outcome, FlowOutcome::Nothing);
}

#[test]
fn auction_interests_without_a_trade_are_listed_on_request_only() {
    // One flow of each kind; the second auction interest traded, the two others did not.
    let auction = |filled_mm: i64, informed: bool| {
        let mut f = reveal_one(vec![intent(DEALER), interest(1, DEALER, Side::Buy, 10)]);
        f.informed = informed;
        f.outcome = FlowOutcome::Auction {
            trade_ids: (0..u64::from(filled_mm > 0)).collect(),
            filled_mm,
            px: (filled_mm > 0).then_some(Bp8(1672)),
        };
        f
    };
    let no_trade = RevealedFlow {
        outcome: FlowOutcome::RfqNoTrade { rfq_id: 1 },
        informed: true,
        ..auction(0, false)
    };
    let mut d = debrief(42, SimTime::from_hms(12, 0, 0));
    d.flows = [
        auction(0, false),
        auction(10, false),
        auction(0, true),
        no_trade,
    ]
    .into_iter()
    .map(|flow| FlowRow {
        flow,
        markouts_bp: [None; 5],
        markouts_eur: [None; 5],
        player_trades: Vec::new(),
    })
    .collect();
    let listed = |informed, all| {
        let (rows, hidden) = d.listed_flows(informed, all);
        let at = |r: &FlowRow| d.flows.iter().position(|f| std::ptr::eq(f, r)).unwrap();
        (rows.into_iter().map(at).collect::<Vec<_>>(), hidden)
    };
    assert_eq!(listed(false, false), (vec![1, 3], 2));
    assert_eq!(listed(false, true), (vec![0, 1, 2, 3], 0));
    // Only what the other filter would have shown counts as hidden.
    assert_eq!(listed(true, false), (vec![3], 1));
    assert_eq!(listed(true, true), (vec![2, 3], 0));
}

#[test]
fn no_events_reveal_nothing() {
    assert!(reveal(&[]).is_empty());
}

fn rfq_id(o: &FlowOutcome) -> Option<u64> {
    match o {
        FlowOutcome::RfqDone { rfq_id, .. }
        | FlowOutcome::RfqNoTrade { rfq_id }
        | FlowOutcome::RfqCancelled { rfq_id }
        | FlowOutcome::RfqOpen { rfq_id } => Some(*rfq_id),
        FlowOutcome::Idb { .. }
        | FlowOutcome::Spread { .. }
        | FlowOutcome::Auction { .. }
        | FlowOutcome::Nothing => None,
    }
}

/// On real days every client RFQ and every client IDB trade belongs to exactly one intent.
/// The intent's own text ("macro HF BUY 25mm 2y: …") checks the link independently.
#[test]
fn on_a_real_day_every_client_flow_has_exactly_one_intent() {
    for seed in [42, 7] {
        let (_, events) = play(seed, SimTime::from_hms(23, 0, 0));
        let flows = reveal(&events);

        let intents = events
            .iter()
            .filter(|r| matches!(r.event, Event::AgentIntent { .. }))
            .count();
        assert_eq!(flows.len(), intents);
        assert!(flows.windows(2).all(|w| w[0].seq < w[1].seq));

        let (mut rfqs, mut client_trades) = (0, 0);
        for r in &events {
            match &r.event {
                Event::RfqIn {
                    rfq_id: id,
                    client,
                    instr,
                    client_side,
                    size_mm,
                    panel,
                    ..
                } => {
                    rfqs += 1;
                    let linked: Vec<_> = flows
                        .iter()
                        .filter(|f| rfq_id(&f.outcome) == Some(*id))
                        .collect();
                    assert_eq!(linked.len(), 1, "seed {seed} RFQ {id}");
                    let f = linked[0];
                    assert_eq!((f.agent, f.t, f.seq + 1), (*client, r.t, r.seq));
                    assert_eq!(f.order, Some(((*instr).into(), *client_side, *size_mm)));
                    assert_eq!(f.player_asked, panel.contains(&Party::Player));
                    let text = format!("{} {client_side} {size_mm}mm {instr}: ", f.archetype);
                    assert!(f.reason.starts_with(&text), "{} / {text}", f.reason);
                }
                Event::IdbTrade {
                    trade_id,
                    aggressor: aggressor @ Party::Client(_),
                    aggressor_side,
                    instr,
                    ..
                } => {
                    client_trades += 1;
                    let linked: Vec<_> = flows
                        .iter()
                        .filter(|f| {
                            matches!(&f.outcome, FlowOutcome::Idb { trade_ids, .. }
                                if trade_ids.contains(trade_id))
                        })
                        .collect();
                    assert_eq!(linked.len(), 1, "seed {seed} IDB trade {trade_id}");
                    let f = linked[0];
                    assert_eq!((f.agent, f.t), (*aggressor, r.t));
                    let (i, s, _) = f.order.unwrap();
                    assert_eq!((i, s), ((*instr).into(), *aggressor_side));
                    let text = format!("{} {aggressor_side} ", f.archetype);
                    assert!(f.reason.starts_with(&text), "{}", f.reason);
                    assert!(f.reason.contains(&format!("mm {instr}: ")), "{}", f.reason);
                }
                _ => {}
            }
        }
        assert!(rfqs > 10, "seed {seed}: {rfqs} RFQs");
        assert!(client_trades > 0, "seed {seed}: no client IDB trade");
        assert!(
            flows.iter().any(|f| f.informed),
            "seed {seed}: nobody was informed"
        );
        // The player's quotes, from the commands that were not rejected (the script ends
        // up stopped out, so some are).
        let mut accepted = BTreeMap::new();
        for w in events.windows(2) {
            if let Event::PlayerCommand {
                cmd: Command::QuoteRfq { rfq_id, px },
            } = &w[0].event
                && !matches!(w[1].event, Event::CommandRejected { .. })
            {
                accepted.insert(*rfq_id, *px);
            }
        }
        assert!(!accepted.is_empty());
        for f in &flows {
            let expected = rfq_id(&f.outcome).and_then(|id| accepted.get(&id).copied());
            assert_eq!(f.player_quote, expected, "seed {seed} intent {}", f.seq);
        }
    }
}

// ---------- Debrief::build ----------

fn debrief(seed: u64, end_t: SimTime) -> Debrief {
    let (commands, _) = play(seed, end_t);
    Debrief::run(session(seed), &commands, end_t).unwrap()
}

#[test]
fn debrief_attribution_sums_to_the_pnl_on_played_days() {
    for (seed, end) in [
        (42, SimTime::from_hms(23, 0, 0)),
        (7, SimTime::from_hms(12, 30, 0)),
    ] {
        let d = debrief(seed, end);
        assert!(!d.trades.is_empty());
        assert!((d.attribution.total.total() - d.pnl).abs() < 1e-6);
        let last = d.recording.timeline.samples.last().unwrap();
        assert!((d.pnl - last.pnl).abs() < 1e-9);
        // Closing what is open only costs.
        assert!(last.positions.iter().any(|p| *p != 0) && d.exit_pnl < d.pnl - 1.0);
        let rows: f64 = d.trades.iter().map(|t| t.split.total()).sum();
        assert!((rows - d.pnl).abs() < 1e-6);
        let groups: f64 = d.groups.iter().map(|g| g.split.total()).sum();
        assert!((groups - d.pnl).abs() < 1e-6, "every trade is in one group");
    }
}

#[test]
fn debrief_own_impact_is_felt_across_tenors() {
    // 25mm of 10y lifted, then 25mm of 7y a minute later: at the end the 10y trade holds its
    // own impact and 60% of the 7y's, the 7y trade its own and what the 10y's has gained or
    // lost there since it was lifted.
    let start = session(42).config().start;
    let t = |s: i64| SimTime(start.0 + s * SimTime::SECOND);
    let commands = [(t(60), lift(10, 25)), (t(120), lift(7, 25))];
    let end = t(600);
    let sim = session(42);
    let p = *sim.impact_params();
    let pv01 = |n: u32| sim.player_book().pv01_table().get(zc(n).tenor());
    let (q10, q7) = (25.0 * pv01(10), 25.0 * pv01(7));
    let d = Debrief::run(session(42), &commands, end).unwrap();
    assert_eq!(d.trades.iter().map(|t| t.trade.size_mm).sum::<i64>(), 50);
    let own = |n: u32| -> f64 {
        let rows = d.trades.iter().filter(|t| t.trade.instr == zc(n));
        rows.map(|t| t.split.own_impact).sum()
    };
    let w = p.tenor_weight(zc(10).tenor(), zc(7).tenor());
    assert!((0.55..0.65).contains(&w));
    let want10 = q10 * (p.kernel_bp(q10, 540_000) + w * p.kernel_bp(q7, 480_000));
    let before = w * p.kernel_bp(q10, 60_000);
    let want7 = q7 * (p.kernel_bp(q7, 480_000) + w * p.kernel_bp(q10, 540_000) - before);
    assert!((own(10) - want10).abs() < 1e-6, "{} vs {want10}", own(10));
    assert!((own(7) - want7).abs() < 1e-6, "{} vs {want7}", own(7));
}

#[test]
fn debrief_close_markout_is_edge_plus_impact_plus_market() {
    // Same price, same mark at the close: the close markout is the trade's whole PnL.
    let d = debrief(42, SimTime::from_hms(23, 0, 0));
    for t in &d.trades {
        let close = t.markouts_eur[4].expect("close markout");
        assert!((close - t.split.total()).abs() < 1e-6);
    }
}

#[test]
fn debrief_links_client_trades_to_their_flow() {
    let d = debrief(42, SimTime::from_hms(23, 0, 0));
    for t in &d.trades {
        match (t.trade.venue, t.flow) {
            (TradeVenue::Rfq(id), Some(k)) => {
                assert_eq!(rfq_id(&d.flows[k].flow.outcome), Some(id));
                assert_eq!(d.flows[k].flow.agent, t.trade.counterparty);
                assert_eq!(d.flows[k].player_trades.len(), 1);
                // The player's own flow and trade have the same dealer-side markouts.
                for (a, b) in d.flows[k].markouts_bp.iter().zip(&t.markouts_bp) {
                    assert!(close(a.unwrap_or(0.0), b.unwrap_or(0.0)));
                    assert_eq!(a.is_some(), b.is_some());
                }
            }
            (TradeVenue::Rfq(_), None) => panic!("client trade without a flow"),
            (TradeVenue::Idb(_), None) => {}
            (TradeVenue::Idb(id), Some(k)) => match &d.flows[k].flow.outcome {
                FlowOutcome::Idb { trade_ids, .. } => assert!(trade_ids.contains(&id)),
                o => panic!("{o:?}"),
            },
            (TradeVenue::Auction(_), _) => panic!("no auction in this session"),
            (TradeVenue::Spread(_), _) => panic!("no spreads in this session"),
            (TradeVenue::Fly(_), _) => panic!("no flies in this session"),
            (TradeVenue::Iota(_), _) => panic!("no iotas in this session"),
        }
    }
}

#[test]
fn debrief_flows_without_a_trade_have_no_markout() {
    let d = debrief(7, SimTime::from_hms(12, 30, 0));
    for f in &d.flows {
        let traded = matches!(
            f.flow.outcome,
            FlowOutcome::RfqDone { .. } | FlowOutcome::Idb { .. }
        );
        assert_eq!(f.markouts_bp[4].is_some(), traded);
    }
    assert!(d.flows.iter().any(|f| f.markouts_bp[3].is_none()));
}

#[test]
fn debrief_of_an_idle_session_is_all_zeros() {
    let d = Debrief::run(session(42), &[], SimTime::from_hms(9, 30, 0)).unwrap();
    assert!(d.trades.is_empty() && d.groups.is_empty() && !d.flows.is_empty());
    assert!(d.pnl.abs() < 1e-12 && d.attribution.total.total().abs() < 1e-12);
}

#[test]
fn debrief_detects_a_diverging_journal() {
    let end = SimTime::from_hms(10, 0, 0);
    let (commands, events) = play(42, end);
    let d = Debrief::run(session(42), &commands, end).unwrap();
    assert!(d.verify(&events).is_ok());
    let mut shorter = events.clone();
    shorter.pop();
    assert!(d.verify(&shorter).unwrap_err().contains("diverges"));
    let mut changed = events;
    changed[5].t = changed[5].t.plus(1);
    assert!(d.verify(&changed).unwrap_err().contains("event 5"));
}

#[test]
fn debrief_groups_add_up_their_trades() {
    let d = debrief(42, SimTime::from_hms(23, 0, 0));
    let mut want: BTreeMap<(String, bool), (usize, i64, f64)> = BTreeMap::new();
    for t in &d.trades {
        let key = match t.flow {
            Some(k) => (d.flows[k].flow.archetype.clone(), d.flows[k].flow.informed),
            None if t.trade.role == TradeRole::IdbAggressive => ("own IDB orders".into(), false),
            None => ("dealer quotes".into(), false),
        };
        let g = want.entry(key).or_default();
        g.0 += 1;
        g.1 += t.trade.size_mm;
        g.2 += t.split.total();
    }
    assert_eq!(d.groups.len(), want.len());
    for g in &d.groups {
        let (n, mm, pnl) = want[&(g.label.clone(), g.informed)];
        assert_eq!((g.trades, g.size_mm), (n, mm), "{}", g.label);
        assert!((g.split.total() - pnl).abs() < 1e-6, "{}", g.label);
    }
}

#[test]
fn debrief_own_impact_uses_the_engine_kernel() {
    // One 10y lift, then five minutes: own impact = w·kernel(size·PV01, 5 min) over its fills.
    let at = SimTime::from_hms(9, 0, 0);
    let end = SimTime(at.0 + 5 * SimTime::MINUTE);
    let d = Debrief::run(session(42), &[(at, lift(10, 25))], end).unwrap();
    assert!(!d.trades.is_empty());
    let sim = session(42);
    let pv01 = sim.player_book().pv01_table().get(zc(10).tenor());
    let kernel: f64 = d
        .trades
        .iter()
        .map(|t| {
            let dt = end.0 - t.trade.t.0;
            sim.impact_params()
                .kernel_bp(t.trade.size_mm as f64 * pv01, dt)
        })
        .sum();
    let mm: i64 = d.trades.iter().map(|t| t.trade.size_mm).sum();
    let want = mm as f64 * pv01 * kernel;
    assert!(want > 1.0);
    assert!((d.attribution.total.own_impact - want).abs() < 1e-6);
}

/// Like `play`, but shows bids and offers one tick inside the market on the short tenors,
/// where macro funds trade on the IDB, so that some are hit by agents' flows.
fn play_passive(seed: u64, end_t: SimTime) -> Vec<(SimTime, Command)> {
    let mut sim = session(seed);
    let mut commands = Vec::new();
    let mut t = SimTime::from_hms(7, 1, 0);
    while t < end_t {
        sim.run_until(t, false);
        let mut batch = vec![Command::CancelAll];
        for years in [1, 2, 5] {
            let book = sim.order_book(sim.pillar_of(zc(years)).unwrap());
            if let (Some((b, _)), Some((o, _))) = (book.best(Side::Buy), book.best(Side::Sell))
                && o.0 - b.0 > 3
            {
                batch.push(Command::TwoWay {
                    instr: zc(years),
                    bid: Bp8(b.0 + 1),
                    offer: Bp8(o.0 - 1),
                    size_mm: 10,
                });
            }
        }
        for cmd in batch {
            commands.push((sim.time(), cmd.clone()));
            let _ = sim.command(cmd);
        }
        t = t.plus(5 * SimTime::MINUTE);
    }
    commands
}

#[test]
fn debrief_links_passive_fills_to_the_agents_who_hit_them() {
    let end = SimTime::from_hms(12, 0, 0);
    let mut linked = 0;
    let mut informed = 0;
    for seed in 1..=12 {
        let d = Debrief::run(session(seed), &play_passive(seed, end), end).unwrap();
        for (n, t) in d.trades.iter().enumerate() {
            if t.trade.role != TradeRole::IdbPassive {
                continue;
            }
            // Clients only trade the IDB on an intent; a dealer may also cross by quoting.
            match t.flow {
                Some(k) => {
                    linked += 1;
                    informed += usize::from(d.flows[k].flow.informed);
                    assert_eq!(d.flows[k].flow.agent, t.trade.counterparty);
                    assert!(d.flows[k].player_trades.contains(&n));
                }
                None => assert!(matches!(t.trade.counterparty, Party::Dealer(_))),
            }
        }
    }
    println!("{linked} linked passive fills, {informed} informed");
    assert!(linked > 0, "the script must be hit by agents");
}

#[test]
fn debrief_informed_trades_have_their_own_group() {
    // Informed client flow reaches the player on some seed, and only then is the group there.
    let end = SimTime::from_hms(12, 0, 0);
    let mut seen = 0;
    for seed in 1..=12 {
        let (commands, _) = play(seed, end);
        let d = Debrief::run(session(seed), &commands, end).unwrap();
        let trades = d
            .trades
            .iter()
            .filter(|t| t.flow.is_some_and(|k| d.flows[k].flow.informed))
            .count();
        let grouped: usize = d
            .groups
            .iter()
            .filter(|g| g.informed)
            .map(|g| g.trades)
            .sum();
        assert_eq!(grouped, trades, "seed {seed}");
        seen += trades;
    }
    assert!(
        seen > 0,
        "no informed trade on any seed: the check is vacuous"
    );
}

#[test]
fn debrief_flow_filled_by_several_orders_uses_each_fill() {
    // Independent of `build`: the close markout of an IDB flow from its journaled fills.
    let end = SimTime::from_hms(12, 0, 0);
    let mut several = 0;
    for seed in 1..=6 {
        let d = Debrief::run(session(seed), &play_passive(seed, end), end).unwrap();
        let sim = session(seed);
        for f in &d.flows {
            let FlowOutcome::Idb { trade_ids, .. } = &f.flow.outcome else {
                continue;
            };
            let mut want = 0.0;
            for r in &d.recording.events {
                if let Event::IdbTrade {
                    trade_id,
                    instr,
                    aggressor_side,
                    px,
                    size_mm,
                    ..
                } = &r.event
                    && trade_ids.contains(trade_id)
                {
                    let close = d.recording.timeline.mid_at(*instr, end).unwrap();
                    let pv01 = sim.player_book().pv01_table().get(instr.tenor());
                    // The dealer is on the other side of the aggressor.
                    let sign = -(aggressor_side.sign() as f64);
                    want += sign * (close - px.as_bp()) * *size_mm as f64 * pv01;
                }
            }
            several += usize::from(trade_ids.len() > 1);
            assert!((f.markouts_eur[4].unwrap() - want).abs() < 1e-6);
        }
    }
    assert!(
        several > 0,
        "no flow with several fills: the check is vacuous"
    );
}
