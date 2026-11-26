use super::*;
use crate::load_session;
use infl_agents::Agents;
use infl_core::{BrokerId, Command, EventRecord, Tenor};
use infl_data::ReplaySource;
use infl_risk::TradeRole;
use infl_venue::OrderBook;
use std::path::Path;

const A: Party = Party::Dealer(1);
const B: Party = Party::Dealer(2);
const P: Party = Party::Player;
const BOTH: [Side; 2] = [Side::Buy, Side::Sell];
/// The 10y mid of these tests, eighths: 209 bp.
const MID: i64 = 1672;

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn session(seed: u64, auctions: bool, brokers: bool) -> Sim<ReplaySource> {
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
    .with_brokers(brokers)
}

/// A session at `t` with nobody in it and empty screens; the 10y was last seen at `MID`. The
/// orders of the dealers are the tests'.
fn room_at(t: SimTime) -> Sim<ReplaySource> {
    let mut sim = session(42, true, true);
    sim.run_until(t, false);
    sim.agents = Agents {
        dealers: Vec::new(),
        clients: Vec::new(),
    };
    for book in &mut sim.books {
        *book = OrderBook::default();
    }
    sim.order_owner.clear();
    let i = sim.pillar_of(zc(10)).unwrap();
    sim.last_mid_bp8[i] = MID as f64;
    sim.take_events();
    sim
}

fn room() -> Sim<ReplaySource> {
    room_at(at(9, 0, 0))
}

fn wait(sim: &mut Sim<ReplaySource>, s: i64) {
    sim.run_until(sim.time().plus(s * SimTime::SECOND), false);
}

/// Rests a 10y order and lets it age; its number.
fn rest(sim: &mut Sim<ReplaySource>, by: Party, side: Side, px: i64, mm: i64) -> u64 {
    sim.post(by, zc(10), side, Bp8(px), mm).unwrap();
    sim.next_order_id
}

/// A price on `side` `off` eighths from the mid, away from a trade.
fn px(side: Side, off: i64) -> i64 {
    MID - side.sign() * off
}

fn show_cmd(side: Side, px: i64, size_mm: i64) -> Command {
    Command::Show {
        broker: BrokerId::DEFAULT,
        instr: zc(10),
        side,
        px: Bp8(px),
        size_mm,
    }
}

/// The player's show of 10y; its number.
fn show(sim: &mut Sim<ReplaySource>, side: Side, px: i64, size_mm: i64) -> u64 {
    sim.command(show_cmd(side, px, size_mm)).unwrap();
    sim.brokers.last_id()
}

/// A dealer's show of 10y; its number.
fn dealer_show(sim: &mut Sim<ReplaySource>, by: Party, side: Side, px: i64, mm: i64) -> u64 {
    let show = sim.show_price(BrokerId::DEFAULT, by, zc(10), side, Bp8(px), mm);
    sim.pump_brokers();
    show.unwrap()
}

/// B's show of 10y on the buy side, in answer to its own order there killed before: checked
/// beyond the cap, so it waits for the check before it; its number.
fn answer_killed(sim: &mut Sim<ReplaySource>, px: i64) -> u64 {
    sim.brokers.killed(B, zc(10), Side::Buy, sim.t);
    dealer_show(sim, B, Side::Buy, px, 25)
}

/// The best price of 10y on `side`.
fn best(sim: &Sim<ReplaySource>, side: Side) -> Option<(i64, i64)> {
    let i = sim.pillar_of(zc(10)).unwrap();
    sim.books[i].best(side).map(|(px, mm)| (px.0, mm))
}

/// Broker events and the orders and trades around them.
fn events(sim: &mut Sim<ReplaySource>) -> Vec<Event> {
    let recs: Vec<EventRecord> = sim.take_events();
    recs.into_iter()
        .map(|r| r.event)
        .filter(|e| {
            matches!(
                e,
                Event::BrokerShow { .. }
                    | Event::BrokerCheck { .. }
                    | Event::BrokerCheckEnd { .. }
                    | Event::BrokerRepeat { .. }
                    | Event::BrokerShowEnd { .. }
                    | Event::IdbOrder { .. }
                    | Event::IdbCancel { .. }
                    | Event::IdbTrade { .. }
            )
        })
        .collect()
}

fn check_ends(events: &[Event]) -> Vec<CheckEnd> {
    let end = |e: &Event| match e {
        Event::BrokerCheckEnd { end, .. } => Some(*end),
        _ => None,
    };
    events.iter().filter_map(end).collect()
}

fn show_ends(events: &[Event]) -> Vec<ShowEnd> {
    let end = |e: &Event| match e {
        Event::BrokerShowEnd { end, .. } => Some(end.clone()),
        _ => None,
    };
    events.iter().filter_map(end).collect()
}

/// A's 25mm order opposite to `side`, 4 eighths off the mid, two minutes old, and the player's
/// 25mm price on `side`, 1 eighth off the mid, being checked: (the sim, show, order).
fn checked(side: Side) -> (Sim<ReplaySource>, u64, u64) {
    let mut sim = room();
    let order = rest(&mut sim, A, side.opposite(), px(side.opposite(), 4), 25);
    wait(&mut sim, 120);
    sim.take_events();
    let id = show(&mut sim, side, px(side, 1), 25);
    (sim, id, order)
}

/// The player's 25mm order opposite to `side`, as old, and A's price being checked.
fn asked(side: Side) -> (Sim<ReplaySource>, u64, u64) {
    let mut sim = room();
    let order = rest(&mut sim, P, side.opposite(), px(side.opposite(), 4), 25);
    wait(&mut sim, 120);
    sim.take_events();
    let id = dealer_show(&mut sim, A, side, px(side, 1), 25);
    (sim, id, order)
}

// ---------- off ----------

#[test]
fn without_brokers_every_broker_command_is_refused() {
    let mut sim = session(42, true, false);
    sim.run_until(at(9, 0, 0), false);
    for text in [
        "show 10y 209 bid",
        "deal 1",
        "mine",
        "repeat 1",
        "private 1",
        "spin 1",
        "withdraw 1",
    ] {
        let e = sim.command(text.parse().unwrap()).unwrap_err();
        assert!(e.contains("no brokers in this session"), "{text}: {e}");
    }
    assert!(sim.player_checks().is_empty() && sim.player_shows().is_empty());
}

// ---------- rule 1 ----------

#[test]
fn a_show_that_crosses_is_dealt_there_and_the_rest_opened() {
    for side in BOTH {
        let mut sim = room();
        rest(&mut sim, A, side.opposite(), px(side, 1), 10);
        wait(&mut sim, 120);
        sim.take_events();
        let id = show(&mut sim, side, px(side, 1), 25);
        let ev = events(&mut sim);
        assert!(
            matches!(&ev[..], [
                Event::BrokerShow { show_id: s1, by: P, .. },
                Event::IdbOrder { by: P, size_mm: 25, order_id: o1, .. },
                Event::IdbTrade { aggressor: P, passive: A, size_mm: 10, .. },
                Event::BrokerShowEnd { show_id: s2, by: P, end: ShowEnd::Opened { order_id: o2 } },
            ] if *s1 == id && s1 == s2 && o1 == o2),
            "{ev:?}"
        );
        assert_eq!(best(&sim, side), Some((px(side, 1), 15)));
        assert_eq!(sim.player_book().position(zc(10)), side.sign() * 10);
    }
}

#[test]
fn a_show_without_an_old_order_near_is_opened_at_once() {
    for side in BOTH {
        // None; a young one; one 3 bp and an eighth away.
        for (other, age) in [(None, 0), (Some(4), 59), (Some(24), 120)] {
            let mut sim = room();
            if let Some(off) = other {
                rest(&mut sim, A, side.opposite(), px(side.opposite(), off), 25);
            }
            wait(&mut sim, age);
            sim.take_events();
            show(&mut sim, side, px(side, 1), 25);
            assert_eq!(best(&sim, side), Some((px(side, 1), 25)), "{other:?}");
            let ev = events(&mut sim);
            assert!(check_ends(&ev).is_empty());
            assert!(matches!(show_ends(&ev)[..], [ShowEnd::Opened { .. }]));
            // One of the player's orders like any other.
            let order = sim.player_orders()[0].1.id;
            sim.command(Command::Cancel { order_id: order }).unwrap();
        }
    }
}

#[test]
fn a_price_below_a_clip_is_opened_at_once_and_kills_nobody() {
    // A clip is 25mm in the 10y, 10mm in the 30y, whoever gives the price.
    for (years, clip) in [(10, 25), (30, 10)] {
        for (by, owner) in [(P, A), (A, P), (A, B)] {
            for side in BOTH {
                for mm in [1, clip - 1, clip] {
                    let mut sim = room();
                    let i = sim.pillar_of(zc(years)).unwrap();
                    sim.last_mid_bp8[i] = MID as f64;
                    let other = side.opposite();
                    let order_px = Bp8(px(other, 4));
                    sim.post(owner, zc(years), other, order_px, 25).unwrap();
                    let order = sim.next_order_id;
                    wait(&mut sim, 120);
                    sim.take_events();
                    let shown = Bp8(px(side, 1));
                    sim.show_price(BrokerId::DEFAULT, by, zc(years), side, shown, mm)
                        .unwrap();
                    sim.pump_brokers();
                    let what = format!("{years}y {by} {side} {mm}");
                    let asked = sim.brokers.shows().count() == 1;
                    assert_eq!(asked, mm == clip, "{what}");
                    if asked {
                        continue;
                    }
                    wait(&mut sim, 30);
                    let ev = events(&mut sim);
                    assert!(check_ends(&ev).is_empty(), "{what}");
                    assert!(matches!(show_ends(&ev)[..], [ShowEnd::Opened { .. }]));
                    assert!(sim.books[i].get(order).is_some(), "{what}");
                    // The best price of its side, which trades first.
                    assert_eq!(sim.books[i].best(side), Some((shown, mm)), "{what}");
                    sim.aggress(Party::Dealer(3), zc(years), other, mm, shown)
                        .unwrap();
                    let passive = events(&mut sim).into_iter().find_map(|e| match e {
                        Event::IdbTrade { passive, .. } => Some(passive),
                        _ => None,
                    });
                    assert_eq!(passive, Some(by), "{what}");
                }
            }
        }
    }
}

// ---------- rules 2 and 3 ----------

#[test]
fn a_check_is_not_on_the_screen_and_names_nobody_to_the_other() {
    for side in BOTH {
        let (mut sim, id, order) = checked(side);
        assert_eq!(best(&sim, side), None);
        assert_eq!(sim.player_orders().len(), 0);
        let shows = sim.player_shows();
        assert_eq!(shows.len(), 1);
        assert_eq!(
            (shows[0].id, shows[0].px, shows[0].size_mm, shows[0].told),
            (id, Bp8(px(side, 1)), 25, None)
        );
        assert!(sim.player_checks().is_empty());
        let ev = events(&mut sim);
        assert!(matches!(&ev[..], [
            Event::BrokerShow { by: P, .. },
            Event::BrokerCheck { show_id, owner: A, order_id, deadline, .. },
        ] if *show_id == id && *order_id == order && *deadline == sim.time().plus(10_000)));

        let (sim, id, order) = asked(side);
        let checks = sim.player_checks();
        assert_eq!(checks.len(), 1);
        let c = &checks[0];
        assert_eq!((c.id, c.order_id, c.side), (id, order, side));
        assert_eq!((c.px, c.size_mm), (Bp8(px(side, 1)), 25));
        assert_eq!(c.deadline, sim.time().plus(10_000));
        // Its debug form is all there is in it.
        assert!(!format!("{c:?}").contains("Dealer"));
        assert!(sim.player_shows().is_empty());
    }
}

#[test]
fn no_answer_by_the_deadline_kills_the_order_and_opens_the_price() {
    for side in BOTH {
        let (mut sim, _, order) = asked(side);
        wait(&mut sim, 9);
        assert_eq!(best(&sim, side), None);
        sim.take_events();
        wait(&mut sim, 1);
        let ev = events(&mut sim);
        assert!(
            matches!(&ev[..], [
                Event::BrokerCheckEnd { owner: P, end: CheckEnd::NoAnswer, .. },
                Event::IdbCancel { order_id },
                Event::IdbOrder { by: A, size_mm: 25, .. },
                Event::BrokerShowEnd { by: A, end: ShowEnd::Opened { .. }, .. },
            ] if *order_id == order),
            "{ev:?}"
        );
        assert!(sim.player_orders().is_empty() && sim.player_checks().is_empty());
        assert_eq!(best(&sim, side), Some((px(side, 1), 25)));
    }
}

#[test]
fn a_deal_trades_at_the_shown_price_the_smaller_size() {
    // (order, show): left of each.
    for (order_mm, show_mm, order_left, show_left) in
        [(25, 25, 0, 0), (40, 25, 15, 0), (10, 25, 0, 15)]
    {
        for side in BOTH {
            let mut sim = room();
            let order = rest(
                &mut sim,
                P,
                side.opposite(),
                px(side.opposite(), 4),
                order_mm,
            );
            wait(&mut sim, 120);
            let id = dealer_show(&mut sim, A, side, px(side, 1), show_mm);
            sim.take_events();
            let i = sim.pillar_of(zc(10)).unwrap();
            let (mid, fair) = (sim.mark_bp(zc(10)), sim.market().fair_bp(i));
            sim.command(Command::Deal { check_id: id }).unwrap();

            let done = order_mm.min(show_mm);
            let me = side.opposite();
            assert_eq!(sim.player_book().position(zc(10)), me.sign() * done);
            let t = &sim.player_book().trades()[0];
            assert_eq!((t.px, t.role), (Bp8(px(side, 1)), TradeRole::IdbAggressive));
            assert_eq!(t.counterparty, A);
            assert!((t.mid_bp - mid).abs() < 1e-9 && (t.fair_bp - fair).abs() < 1e-9);
            // It hit the price shown: its impact is that of any aggression.
            let moved = sim.market().fair_bp(i) - fair;
            let want = sim.impact_params().kernel_bp(
                me.sign() as f64 * done as f64 * sim.player_book().pv01_table().get(zc(10).tenor()),
                0,
            );
            assert!((moved - want).abs() < 1e-9 && want.abs() > 1e-3);

            let left: i64 = sim.player_orders().iter().map(|(_, o)| o.size_mm).sum();
            assert_eq!(left, order_left);
            assert!(order_left == 0 || sim.player_orders()[0].1.id == order);
            let shown = (show_left > 0).then_some((px(side, 1), show_left));
            assert_eq!(best(&sim, side), shown);
            let ev = events(&mut sim);
            assert_eq!(check_ends(&ev), [CheckEnd::Dealt]);
            match show_ends(&ev)[..] {
                [ShowEnd::Dealt] => assert_eq!(show_left, 0),
                [ShowEnd::Opened { .. }] => assert!(show_left > 0),
                ref other => panic!("{other:?}"),
            }
            // The trade is with an order of the event stream.
            let orders: Vec<u64> = ev
                .iter()
                .filter_map(|e| match e {
                    Event::IdbOrder { order_id, .. } => Some(*order_id),
                    _ => None,
                })
                .collect();
            assert!(ev.iter().any(|e| matches!(e, Event::IdbTrade {
                aggressor: P, passive: A, passive_order, aggressor_side, ..
            } if orders.contains(passive_order) && *aggressor_side == me)));
        }
    }
}

#[test]
fn a_dealer_may_deal_on_the_players_price() {
    for side in BOTH {
        let (mut sim, id, _) = checked(side);
        let i = sim.pillar_of(zc(10)).unwrap();
        let fair = sim.market().fair_bp(i);
        sim.answer_check(A, id, Answer::Deal).unwrap();
        sim.pump_brokers();
        let t = &sim.player_book().trades()[0];
        assert_eq!((t.side, t.px, t.size_mm), (side, Bp8(px(side, 1)), 25));
        assert_eq!((t.role, t.counterparty), (TradeRole::IdbPassive, A));
        assert!((sim.market().fair_bp(i) - fair).abs() < 1e-12);
        let ev = events(&mut sim);
        assert_eq!(show_ends(&ev), [ShowEnd::Dealt]);
    }
}

#[test]
fn mine_and_yours_answer_the_only_check_on_their_side() {
    let say = |text: &str| text.parse::<Command>().unwrap();
    for side in BOTH {
        // A bid is shown against the player's offer: yours.
        let (right, wrong) = match side {
            Side::Buy => ("yours", "mine"),
            Side::Sell => ("mine", "yours"),
        };
        let (mut sim, ..) = asked(side);
        let e = sim.command(say(wrong)).unwrap_err();
        assert!(e.contains("no open check"), "{e}");
        sim.command(say(right)).unwrap();
        assert_eq!(sim.player_book().position(zc(10)), -side.sign() * 25);
        let e = sim.command(say(right)).unwrap_err();
        assert!(e.contains("no open check"), "{e}");
    }
    // Two on the same side, two instruments: which one?
    let (mut sim, first, _) = asked(Side::Buy);
    let five = sim.pillar_of(zc(5)).unwrap();
    let level = sim.last_mid_bp8[five] as i64;
    sim.post(P, zc(5), Side::Sell, Bp8(level + 4), 25).unwrap();
    wait(&mut sim, 5);
    let i = sim.pillar_of(zc(5)).unwrap();
    let order = sim.next_order_id;
    // Old enough.
    sim.books[i].cancel(order).unwrap();
    let t = sim.time().plus(-120_000);
    let aged = infl_venue::Order {
        id: order,
        owner: P,
        side: Side::Sell,
        px: Bp8(level + 4),
        size_mm: 25,
        t,
    };
    sim.books[i].add(aged).unwrap();
    sim.show_price(BrokerId(2), A, zc(5), Side::Buy, Bp8(level - 1), 25)
        .unwrap();
    sim.pump_brokers();
    assert_eq!(sim.player_checks().len(), 2);
    let e = sim.command(say("yours")).unwrap_err();
    assert!(e.contains("2 open checks") && e.contains("deal"), "{e}");
    sim.command(Command::Deal { check_id: first }).unwrap();
    sim.command(say("yours")).unwrap();
    assert_eq!(sim.player_book().positions().len(), 2);
}

// ---------- rule 4 ----------

#[test]
fn after_a_repeat_private_or_silence_shows_nothing_and_spin_opens() {
    for side in BOTH {
        for (reply, shown) in [
            (Some("private"), false),
            (None, false),
            (Some("spin"), true),
        ] {
            let (mut sim, id, _) = checked(side);
            wait(&mut sim, 2);
            sim.answer_check(A, id, Answer::Repeat).unwrap();
            sim.pump_brokers();
            let until = sim.time().plus(10_000);
            assert_eq!(sim.player_shows()[0].told, Some(until));
            let ev = events(&mut sim);
            assert!(
                ev.iter()
                    .any(|e| matches!(e, Event::BrokerRepeat { by: P, deadline, .. }
                if *deadline == until))
            );
            assert_eq!(check_ends(&ev), [CheckEnd::Repeated]);
            match reply {
                Some(word) => sim
                    .command(format!("{word} {id}").parse().unwrap())
                    .unwrap(),
                None => wait(&mut sim, 10),
            }
            assert!(sim.player_shows().is_empty());
            assert_eq!(best(&sim, side).is_some(), shown);
            assert_eq!(
                best(&sim, side.opposite()),
                Some((px(side.opposite(), 4), 25)),
                "kept"
            );
            let ends = show_ends(&events(&mut sim));
            if shown {
                assert!(matches!(ends[..], [ShowEnd::Opened { .. }]));
            } else {
                assert_eq!(ends, [ShowEnd::Private]);
            }
        }
    }
}

#[test]
fn the_player_repeats_and_the_dealer_is_told() {
    let (mut sim, id, order) = asked(Side::Buy);
    sim.command(Command::Repeat { check_id: id }).unwrap();
    assert!(sim.player_checks().is_empty());
    assert_eq!(sim.player_orders()[0].1.id, order);
    sim.reply_show(A, id, Reply::Spin).unwrap();
    sim.pump_brokers();
    assert_eq!(best(&sim, Side::Buy), Some((px(Side::Buy, 1), 25)));
}

// ---------- rule 5 ----------

#[test]
fn the_players_order_filled_or_pulled_during_its_check() {
    for (pull, end) in [(true, CheckEnd::Pulled), (false, CheckEnd::Filled)] {
        let (mut sim, id, order) = asked(Side::Buy);
        sim.take_events();
        if pull {
            sim.command(Command::Cancel { order_id: order }).unwrap();
        } else {
            let limit = Bp8(px(Side::Sell, 4));
            sim.aggress(B, zc(10), Side::Buy, 25, limit).unwrap();
            sim.pump_brokers();
        }
        let ev = events(&mut sim);
        assert_eq!(check_ends(&ev), [end]);
        assert!(matches!(show_ends(&ev)[..], [ShowEnd::Opened { .. }]));
        assert_eq!(best(&sim, Side::Buy), Some((px(Side::Buy, 1), 25)));
        let e = sim.command(Command::Deal { check_id: id }).unwrap_err();
        assert!(e.contains("no open check"), "{e}");
    }
}

#[test]
fn the_shower_withdraws_and_the_order_stays() {
    let (mut sim, id, order) = checked(Side::Buy);
    sim.take_events();
    sim.command(Command::Withdraw { show_id: id }).unwrap();
    let ev = events(&mut sim);
    assert_eq!(check_ends(&ev), [CheckEnd::Moot(Moot::Withdrawn)]);
    assert_eq!(show_ends(&ev), [ShowEnd::Moot(Moot::Withdrawn)]);
    wait(&mut sim, 30);
    let i = sim.pillar_of(zc(10)).unwrap();
    assert!(sim.books[i].get(order).is_some());
    assert!(sim.command(Command::Withdraw { show_id: id }).is_err());
}

#[test]
fn cancel_all_takes_back_the_shows_too() {
    let (mut sim, ..) = checked(Side::Buy);
    sim.command(Command::CancelAll).unwrap();
    assert!(sim.player_shows().is_empty());
}

#[test]
fn shows_end_a_minute_before_a_print_and_none_is_checked_until_a_minute_after() {
    let mut sim = room_at(at(10, 56, 0));
    rest(&mut sim, A, Side::Sell, px(Side::Sell, 4), 25);
    rest(&mut sim, A, Side::Buy, px(Side::Buy, 4), 25);
    sim.run_until(at(10, 58, 50), false);
    let checked = show(&mut sim, Side::Buy, px(Side::Buy, 1), 25);
    let told = show(&mut sim, Side::Sell, px(Side::Sell, 1), 25);
    sim.answer_check(A, told, Answer::Repeat).unwrap();
    sim.pump_brokers();
    // B answers its own killed order, so it waits.
    let queued = answer_killed(&mut sim, px(Side::Buy, 0));
    assert_eq!(sim.brokers.shows().count(), 3);
    sim.run_until(at(10, 58, 59), false);
    assert_eq!(sim.brokers.shows().count(), 3, "{checked} {queued}");
    sim.take_events();
    sim.run_until(at(10, 59, 0), false);
    let ev = events(&mut sim);
    assert_eq!(show_ends(&ev), vec![ShowEnd::Moot(Moot::Print); 3]);
    assert_eq!(check_ends(&ev), [CheckEnd::Moot(Moot::Print)]);
    assert!(
        best(&sim, Side::Buy) == Some((px(Side::Buy, 4), 25)),
        "kept"
    );
    // In the window a price is opened at once.
    for t in [at(10, 59, 30), at(11, 0, 59)] {
        sim.run_until(t, false);
        let id = show(&mut sim, Side::Buy, px(Side::Buy, 1), 25);
        assert!(sim.player_shows().is_empty(), "{id}");
        sim.command(Command::CancelAll).unwrap();
    }
    sim.run_until(at(11, 1, 0), false);
    // The last check of that side was too recent for another price.
    answer_killed(&mut sim, px(Side::Buy, 1));
    assert_eq!(sim.brokers.shows().count(), 1);
}

#[test]
fn an_auction_of_the_instrument_ends_its_shows_and_no_check_starts_in_it() {
    let mut sim = room_at(at(13, 57, 0));
    // Both sides, so that the 10y has a mid to freeze.
    rest(&mut sim, A, Side::Sell, px(Side::Sell, 4), 25);
    rest(&mut sim, A, Side::Buy, px(Side::Buy, 4), 25);
    sim.run_until(at(13, 59, 55), false);
    show(&mut sim, Side::Buy, px(Side::Buy, 1), 25);
    sim.run_until(at(13, 59, 59), false);
    assert_eq!(sim.player_shows().len(), 1);
    sim.take_events();
    sim.run_until(at(14, 0, 0), false);
    let ev = events(&mut sim);
    assert_eq!(show_ends(&ev), [ShowEnd::Moot(Moot::Auction)]);
    assert_eq!(check_ends(&ev), [CheckEnd::Moot(Moot::Auction)]);
    show(&mut sim, Side::Buy, px(Side::Buy, 1), 25);
    assert_eq!(best(&sim, Side::Buy), Some((px(Side::Buy, 1), 25)));
}

#[test]
fn the_end_of_the_session_ends_everything_before_it() {
    let mut sim = room_at(at(18, 25, 0));
    rest(&mut sim, A, Side::Sell, px(Side::Sell, 4), 25);
    let end = sim.config().end;
    sim.run_until(end.plus(-5_000), false);
    show(&mut sim, Side::Buy, px(Side::Buy, 1), 25);
    answer_killed(&mut sim, px(Side::Buy, 0));
    assert_eq!(sim.brokers.shows().count(), 2);
    sim.take_events();
    sim.run_until(end, false);
    let ev = sim.take_events();
    assert!(matches!(ev.last().unwrap().event, Event::SessionEnd));
    let all: Vec<Event> = ev.into_iter().map(|r| r.event).collect();
    assert_eq!(show_ends(&all), vec![ShowEnd::Moot(Moot::SessionEnd); 2]);
    assert!(sim.player_shows().is_empty() && sim.player_checks().is_empty());
    assert!(sim.command(show_cmd(Side::Buy, MID, 1)).is_err());
}

// ---------- a question for the player ----------

#[test]
fn a_check_of_the_players_order_and_a_repeat_on_its_price_are_questions() {
    // Checked, until the deadline or the answer.
    let (mut sim, ..) = asked(Side::Buy);
    let t = sim.time();
    let until = |first: SimTime, last: SimTime| {
        Some(PlayerQuestion {
            next_deadline: first,
            last_deadline: last,
        })
    };
    assert_eq!(sim.player_question(), until(t.plus(10_000), t.plus(10_000)));
    wait(&mut sim, 9);
    assert!(sim.player_question().is_some());
    wait(&mut sim, 1);
    assert_eq!(sim.player_question(), None, "expired");
    let (mut sim2, id2, _) = asked(Side::Buy);
    sim2.command(Command::Repeat { check_id: id2 }).unwrap();
    assert_eq!(sim2.player_question(), None, "answered");

    // Its own price is no question while the broker checks, then "repeat" is.
    let (mut sim, id, _) = checked(Side::Buy);
    assert_eq!(sim.player_question(), None);
    wait(&mut sim, 4);
    sim.answer_check(A, id, Answer::Repeat).unwrap();
    sim.pump_brokers();
    let told = sim.time().plus(10_000);
    assert_eq!(sim.player_question(), until(told, told));
    // Asked too, on another order: the first deadline and the last.
    let five = sim.pillar_of(zc(5)).unwrap();
    let level = sim.last_mid_bp8[five] as i64;
    let order = infl_venue::Order {
        id: 900_000,
        owner: P,
        side: Side::Sell,
        px: Bp8(level + 4),
        size_mm: 25,
        t: sim.time().plus(-120_000),
    };
    sim.order_owner.insert(order.id, (P, five));
    sim.books[five].add(order).unwrap();
    wait(&mut sim, 3);
    sim.show_price(BrokerId(2), A, zc(5), Side::Buy, Bp8(level - 1), 25)
        .unwrap();
    sim.pump_brokers();
    assert_eq!(sim.player_question(), until(told, sim.time().plus(10_000)));
    // The others' questions are not the player's.
    let mut sim = room();
    rest(&mut sim, A, Side::Sell, px(Side::Sell, 4), 25);
    wait(&mut sim, 120);
    let id = dealer_show(&mut sim, B, Side::Buy, px(Side::Buy, 1), 25);
    assert_eq!(sim.player_question(), None);
    sim.answer_check(A, id, Answer::Repeat).unwrap();
    sim.pump_brokers();
    assert_eq!(sim.player_question(), None);
}

// ---------- how often ----------

#[test]
fn a_price_that_comes_within_five_minutes_of_its_partys_check_asks_and_kills_nobody() {
    for side in BOTH {
        let (mut sim, id, order) = checked(side);
        wait(&mut sim, 10);
        let i = sim.pillar_of(zc(10)).unwrap();
        assert!(sim.books[i].get(order).is_none(), "killed, {id}");
        let mine = sim.player_orders()[0].1.id;
        wait(&mut sim, 10);
        sim.cancel(P, mine).unwrap();
        // Another old order, and the same again, by the same: opened at once, and it is not firm.
        let other = rest(&mut sim, B, side.opposite(), px(side.opposite(), 4), 25);
        wait(&mut sim, 60);
        sim.take_events();
        let shown = Bp8(px(side, 1));
        sim.show_price(BrokerId(2), P, zc(10), side, shown, 25)
            .unwrap();
        sim.pump_brokers();
        let ev = events(&mut sim);
        assert!(check_ends(&ev).is_empty() && sim.brokers.shows().count() == 0);
        assert_eq!(best(&sim, side), Some((px(side, 1), 25)));
        wait(&mut sim, 20);
        assert!(sim.books[i].get(other).is_some());
        sim.cancel(P, sim.next_order_id).unwrap();
        // Another party has not spent its own.
        let theirs = dealer_show(&mut sim, Party::Dealer(3), side, px(side, 0), 25);
        assert_eq!(sim.brokers.shows().count(), 1, "{theirs}");
        sim.brokers.withdraw(theirs, Party::Dealer(3)).unwrap();
        sim.pump_brokers();
        // A, whose order was killed, answers it: the broker asks for it, though nobody else would.
        let used = px(side, 0);
        sim.post(B, zc(10), side, Bp8(used - side.sign() * 8), 25)
            .unwrap();
        wait(&mut sim, 60);
        sim.brokers.killed(A, zc(10), side.opposite(), sim.t);
        let back = side.opposite();
        let first = dealer_show(&mut sim, A, back, px(back, 2), 25);
        assert_eq!(sim.brokers.shows().count(), 1, "{first}");
        sim.brokers.withdraw(first, A).unwrap();
        sim.pump_brokers();
        dealer_show(&mut sim, A, back, px(back, 1), 25);
        assert_eq!(sim.brokers.shows().count(), 1);
    }
}

#[test]
fn a_refused_kill_gives_nobody_an_answer() {
    // The mid has left the price behind: A's order stays, so A has nothing to answer.
    for killed in [false, true] {
        let (mut sim, _, order) = checked(Side::Buy);
        let i = sim.pillar_of(zc(10)).unwrap();
        // Those of the morning before the room was emptied.
        let before = sim.brokers.killed_count();
        if !killed {
            sim.last_mid_bp8[i] = (px(Side::Buy, 1) - 41) as f64;
        }
        wait(&mut sim, 10);
        assert_eq!(sim.books[i].get(order).is_none(), killed);
        let now = sim.brokers.killed_count();
        let since = now - before;
        assert_eq!(since, usize::from(killed));
    }
}

// ---------- firm once opened ----------

/// A price of `by` on `side` opened after a check, in one of four ways (nobody answered, the
/// order checked was pulled, spun after a repeat, the rest of a deal), and its order.
fn opened_after_a_check(by: Party, side: Side, how: usize) -> (Sim<ReplaySource>, u64) {
    let owner = if by == P { A } else { P };
    let mm = if how == 3 { 5 } else { 25 };
    let mut sim = room();
    let other = side.opposite();
    let order = rest(&mut sim, owner, other, px(other, 4), mm);
    wait(&mut sim, 120);
    let shown = Bp8(px(side, 1));
    let id = sim
        .show_price(BrokerId::DEFAULT, by, zc(10), side, shown, 25)
        .unwrap();
    sim.pump_brokers();
    match how {
        0 => wait(&mut sim, 10),
        1 => sim.cancel(owner, order).unwrap(),
        2 => {
            sim.answer_check(owner, id, Answer::Repeat).unwrap();
            sim.reply_show(by, id, Reply::Spin).unwrap();
        }
        _ => sim.answer_check(owner, id, Answer::Deal).unwrap(),
    }
    sim.pump_brokers();
    sim.take_events();
    let opened = sim.books[sim.pillar_of(zc(10)).unwrap()].orders_of(by);
    assert_eq!(opened.len(), 1, "{how}");
    assert_eq!(opened[0].size_mm, if how == 3 { 20 } else { 25 });
    let order = opened[0].id;
    (sim, order)
}

#[test]
fn a_price_opened_after_a_check_is_firm_for_ten_seconds() {
    for side in BOTH {
        for by in [P, A] {
            for how in 0..4 {
                let (mut sim, order) = opened_after_a_check(by, side, how);
                let until = sim.time().plus(10_000);
                let what = format!("{side} {by} {how}");
                for s in [0, 9] {
                    wait(&mut sim, s);
                    let e = sim.cancel(by, order).unwrap_err().to_string();
                    let why = format!("order #{order} is firm until {until}");
                    assert!(
                        e.contains(&why) && e.contains("after a check"),
                        "{what}: {e}"
                    );
                    assert_eq!(best(&sim, side).map(|b| b.0), Some(px(side, 1)), "{what}");
                }
                wait(&mut sim, 1);
                sim.cancel(by, order).unwrap();
                assert_eq!(best(&sim, side), None, "{what}");
            }
        }
    }
}

#[test]
fn a_price_opened_without_a_check_is_not_firm() {
    for side in BOTH {
        for by in [P, A] {
            // No old order opposite; too small a size.
            for mm in [25, 24] {
                let mut sim = room();
                if mm == 24 {
                    let owner = if by == P { A } else { P };
                    rest(&mut sim, owner, side.opposite(), px(side.opposite(), 4), 25);
                    wait(&mut sim, 120);
                }
                let shown = Bp8(px(side, 1));
                sim.show_price(BrokerId::DEFAULT, by, zc(10), side, shown, mm)
                    .unwrap();
                sim.pump_brokers();
                assert_eq!(best(&sim, side), Some((shown.0, mm)));
                sim.cancel(by, sim.next_order_id).unwrap();
            }
        }
    }
}

#[test]
fn cancel_all_leaves_what_is_firm_and_cancels_the_rest() {
    let cancelled = |ev: &[Event]| -> Vec<u64> {
        let id = |e: &Event| match e {
            Event::IdbCancel { order_id } => Some(*order_id),
            _ => None,
        };
        ev.iter().filter_map(id).collect()
    };
    let (mut sim, order) = opened_after_a_check(P, Side::Buy, 0);
    // Nothing but the firm price: a refusal, which changes nothing.
    sim.take_events();
    let e = sim.command(Command::CancelAll).unwrap_err();
    assert!(e.contains(&format!("order #{order} is firm until")), "{e}");
    assert!(cancelled(&events(&mut sim)).is_empty());
    // With an order beside it and a price waiting: those go, the firm one stays, and neither is
    // it called cancelled nor is the command refused.
    let far = Bp8(px(Side::Buy, 20));
    let other = sim.post(P, zc(10), Side::Buy, far, 5).unwrap();
    sim.command(Command::CancelAll).unwrap();
    assert_eq!(cancelled(&events(&mut sim)), [other]);
    let left: Vec<u64> = sim.player_orders().iter().map(|(_, o)| o.id).collect();
    assert_eq!(left, [order]);
    let one = sim.command(Command::Cancel { order_id: order });
    assert!(one.unwrap_err().contains("firm"));
    wait(&mut sim, 10);
    sim.command(Command::CancelAll).unwrap();
    assert!(sim.player_orders().is_empty());
}

#[test]
fn at_the_close_a_firm_price_is_still_there_and_free_of_nobody() {
    // Opened after a check 5 s before the close: not pulled until then, and the session ends.
    for by in [P, A] {
        let mut sim = room_at(at(18, 25, 0));
        let owner = if by == P { A } else { P };
        rest(&mut sim, owner, Side::Sell, px(Side::Sell, 4), 25);
        let end = sim.config().end;
        sim.run_until(end.plus(-15_000), false);
        sim.show_price(
            BrokerId::DEFAULT,
            by,
            zc(10),
            Side::Buy,
            Bp8(px(Side::Buy, 1)),
            25,
        )
        .unwrap();
        sim.pump_brokers();
        wait(&mut sim, 10);
        let i = sim.pillar_of(zc(10)).unwrap();
        let order = sim.books[i].orders_of(by)[0].id;
        assert!(sim.firm_until(order).is_some(), "{by}");
        assert!(
            sim.cancel(by, order)
                .unwrap_err()
                .to_string()
                .contains("firm")
        );
        assert!(!sim.is_over());
        sim.take_events();
        sim.run_until(end, false);
        assert!(sim.is_over());
        // The end frees nothing that anyone could use: the book is not touched, and every command
        // is refused as the session is over, not as the price is firm.
        assert!(sim.firm_until(order).is_none());
        assert!(
            events(&mut sim)
                .iter()
                .all(|e| !matches!(e, Event::IdbCancel { .. }))
        );
        let e = sim
            .command(Command::Cancel { order_id: order })
            .unwrap_err();
        assert!(e.contains("session is over"), "{e}");
    }
}

#[test]
fn a_firm_price_trades_and_is_improved_and_the_better_price_is_firm_as_long() {
    for side in BOTH {
        for by in [P, A] {
            // Dealt.
            let (mut sim, order) = opened_after_a_check(by, side, 0);
            let at = Bp8(px(side, 1));
            sim.aggress(B, zc(10), side.opposite(), 10, at).unwrap();
            assert!(sim.cancel(by, order).is_err(), "what is left");
            sim.aggress(B, zc(10), side.opposite(), 15, at).unwrap();
            assert_eq!(best(&sim, side), None);

            // Worse, equal or smaller does not free it; better does, and is firm in its place.
            for (off, mm, frees) in [
                (2, 25, false),
                (1, 25, false),
                (0, 24, false),
                (0, 25, true),
            ] {
                let (mut sim, order) = opened_after_a_check(by, side, 0);
                let until = sim.time().plus(10_000);
                wait(&mut sim, 4);
                let better = sim.post(by, zc(10), side, Bp8(px(side, off)), mm).unwrap();
                assert_eq!(sim.cancel(by, order).is_ok(), frees, "{off} {mm}");
                if frees {
                    let e = sim.cancel(by, better).unwrap_err().to_string();
                    assert!(e.contains(&format!("firm until {until}")), "{e}");
                    wait(&mut sim, 6);
                    sim.cancel(by, better).unwrap();
                }
            }
        }
    }
}

#[test]
fn a_dealer_neither_pulls_nor_worsens_its_firm_price() {
    for side in BOTH {
        for (off, mm, replaced) in [
            (3, 25, false),
            (1, 10, false),
            (0, 10, false),
            (0, 25, true),
        ] {
            let (mut sim, order) = opened_after_a_check(A, side, 0);
            let requote = vec![
                infl_agents::Action::Cancel {
                    by: A,
                    order_id: order,
                },
                infl_agents::Action::Post {
                    by: A,
                    instr: zc(10),
                    side,
                    px: Bp8(px(side, off)),
                    size_mm: mm,
                },
            ];
            sim.apply_agent_actions(requote.clone());
            let i = sim.pillar_of(zc(10)).unwrap();
            let orders = sim.books[i].orders_of(A);
            assert_eq!(orders.len(), 1, "one price, {off} {mm}");
            assert_eq!(orders[0].id != order, replaced, "{off} {mm}");
            let want = if replaced {
                (px(side, 0), 25)
            } else {
                (px(side, 1), 25)
            };
            assert_eq!(best(&sim, side), Some(want));
            // The better price is as firm.
            let id = orders[0].id;
            assert!(sim.cancel(A, id).is_err());
            wait(&mut sim, 10);
            if !replaced {
                sim.apply_agent_actions(requote);
                assert_eq!(best(&sim, side), Some((px(side, off), mm)));
            }
        }
    }
}

#[test]
fn a_dealers_next_price_may_improve_its_firm_one_not_replace_it() {
    // B's, as a real dealer shows one price on a side.
    let (mut sim, i, _) = with_old_order(Side::Sell);
    let top = sim.books[i].best(Side::Buy).unwrap().0.0;
    let id = dealer_show(&mut sim, B, Side::Buy, top + 1, 25);
    sim.answer_check(A, id, Answer::Repeat).unwrap();
    sim.reply_show(B, id, Reply::Spin).unwrap();
    sim.pump_brokers();
    let bids = |sim: &Sim<ReplaySource>| -> Vec<(i64, i64)> {
        let orders = sim.books[i].orders_of(B).into_iter();
        let bids = orders.filter(|o| o.side == Side::Buy);
        bids.map(|o| (o.px.0, o.size_mm)).collect()
    };
    assert_eq!(bids(&sim), [(top + 1, 25)]);
    sim.take_events();
    // Not better, or smaller: it stays.
    for (px, mm) in [(top, 25), (top + 1, 25), (top + 2, 10)] {
        dealer_show(&mut sim, B, Side::Buy, px, mm);
        let ends = show_ends(&events(&mut sim));
        assert!(
            matches!(&ends[..], [ShowEnd::Refused { reason }] if reason.contains("firm")),
            "{ends:?}"
        );
        assert_eq!(bids(&sim), [(top + 1, 25)]);
    }
    // Better: in its place, and firm.
    let offer = sim.books[i]
        .best(Side::Sell)
        .map(|_| sim.books[i].orders_of(A));
    let offer = offer.unwrap().into_iter().find(|o| o.side == Side::Sell);
    sim.books[i].cancel(offer.unwrap().id).unwrap();
    dealer_show(&mut sim, B, Side::Buy, top + 2, 25);
    assert_eq!(bids(&sim), [(top + 2, 25)]);
    let own = sim.books[i]
        .orders_of(B)
        .into_iter()
        .find(|o| o.side == Side::Buy);
    assert!(sim.cancel(B, own.unwrap().id).is_err());
}

#[test]
fn a_stop_out_a_print_and_the_5_bp_out_free_a_firm_price() {
    for side in BOTH {
        // Through the mid by 5 bp and an eighth, and by 5 bp.
        for by in [P, A] {
            for (off, out) in [(41, true), (40, false)] {
                let (mut sim, order) = opened_after_a_check(by, side, 0);
                let i = sim.pillar_of(zc(10)).unwrap();
                sim.last_mid_bp8[i] = (px(side, 1) - side.sign() * off) as f64;
                assert_eq!(sim.cancel(by, order).is_ok(), out, "{side} {by} {off}");
            }
        }
        let (mut sim, _) = opened_after_a_check(P, side, 0);
        stop_out(&mut sim);
        assert!(sim.player_orders().is_empty());
    }
    // A dealer's is not freed by the player's stop-out.
    let (mut sim, order) = opened_after_a_check(A, Side::Buy, 0);
    stop_out(&mut sim);
    assert!(sim.cancel(A, order).is_err());
    // A minute before the print.
    for by in [P, A] {
        let mut sim = room_at(at(10, 56, 0));
        let owner = if by == P { A } else { P };
        rest(&mut sim, owner, Side::Sell, px(Side::Sell, 4), 25);
        sim.run_until(at(10, 58, 45), false);
        sim.show_price(
            BrokerId::DEFAULT,
            by,
            zc(10),
            Side::Buy,
            Bp8(px(Side::Buy, 1)),
            25,
        )
        .unwrap();
        sim.pump_brokers();
        wait(&mut sim, 10);
        let order = sim.next_order_id;
        assert!(sim.cancel(by, order).is_err());
        sim.run_until(at(10, 58, 59), false);
        assert!(sim.cancel(by, order).is_err());
        sim.run_until(at(10, 59, 0), false);
        sim.cancel(by, order).unwrap();
    }
}

// ---------- limits ----------

/// Loses enough for a stop-out, short 100mm of 10y.
fn stop_out(sim: &mut Sim<ReplaySource>) {
    sim.book.add_trade(infl_risk::TradeRecord {
        t: sim.t,
        instr: zc(10),
        side: Side::Sell,
        px: Bp8(MID - 80),
        size_mm: 100,
        counterparty: A,
        venue: infl_risk::TradeVenue::Idb(0),
        role: TradeRole::IdbPassive,
        mid_bp: MID as f64 / 8.0,
        fair_bp: MID as f64 / 8.0,
        mid_is_fair: false,
        order_seq: 0,
        impact_dv01: 0.0,
    });
    sim.check_risk();
    assert!(sim.limits().stopped_out());
}

#[test]
fn a_stop_out_ends_the_players_shows_and_kills_nobody() {
    let (mut sim, _, order) = checked(Side::Buy);
    let other = answer_killed(&mut sim, px(Side::Buy, 0));
    sim.take_events();
    stop_out(&mut sim);
    assert!(sim.player_shows().is_empty());
    let ev = events(&mut sim);
    assert_eq!(show_ends(&ev), [ShowEnd::Moot(Moot::StoppedOut)]);
    assert!(check_ends(&ev).contains(&CheckEnd::Moot(Moot::StoppedOut)));
    let i = sim.pillar_of(zc(10)).unwrap();
    assert!(sim.books[i].get(order).is_some());
    // The next one is asked at once.
    assert!(
        ev.iter()
            .any(|e| matches!(e, Event::BrokerCheck { show_id, .. } if *show_id == other))
    );
}

#[test]
fn a_stop_out_while_the_player_is_asked_pulls_its_order_and_opens_the_price() {
    let (mut sim, id, _) = asked(Side::Buy);
    stop_out(&mut sim);
    assert!(sim.player_checks().is_empty());
    assert!(sim.command(Command::Deal { check_id: id }).is_err());
    let ev = events(&mut sim);
    assert_eq!(check_ends(&ev), [CheckEnd::Pulled]);
    assert_eq!(best(&sim, Side::Buy), Some((px(Side::Buy, 1), 25)));
}

#[test]
fn once_stopped_out_shows_and_deals_only_reduce() {
    let mut sim = room();
    rest(&mut sim, A, Side::Sell, px(Side::Sell, 4), 200);
    wait(&mut sim, 120);
    stop_out(&mut sim);
    // Short 100mm: 60 shown, then at most 40 more, in any form.
    show(&mut sim, Side::Buy, px(Side::Buy, 1), 60);
    assert_eq!(sim.player_shows().len(), 1);
    for cmd in [
        show_cmd(Side::Buy, px(Side::Buy, 0), 41),
        show_cmd(Side::Sell, px(Side::Sell, 1), 1),
        "bid 10y 200 41".parse().unwrap(),
        "lift 10y 41".parse().unwrap(),
    ] {
        let e = sim.command(cmd.clone()).unwrap_err();
        assert!(e.contains("reduce-only"), "{cmd:?}: {e}");
    }
    show(&mut sim, Side::Buy, px(Side::Buy, 0), 40);
    assert!(sim.command("bid 10y 200 1".parse().unwrap()).is_err());
    // All of it may trade: exactly flat.
    let ids: Vec<u64> = sim.player_shows().iter().map(|s| s.id).collect();
    for id in ids {
        sim.answer_check(A, id, Answer::Deal).unwrap();
        sim.pump_brokers();
    }
    // The second came too soon to be asked about: it is on the screen.
    let second = Bp8(px(Side::Buy, 0));
    sim.aggress(B, zc(10), Side::Sell, 100, second).unwrap();
    assert_eq!(sim.player_book().position(zc(10)), 0);

    // Asked while stopped out: its reducing order may deal, and no further than flat.
    let mut sim = room();
    stop_out(&mut sim);
    sim.command("bid 10y 208.5 70".parse().unwrap()).unwrap();
    wait(&mut sim, 120);
    let id = dealer_show(&mut sim, A, Side::Sell, px(Side::Sell, 1), 500);
    assert_eq!(sim.player_checks().len(), 1);
    sim.command(Command::Deal { check_id: id }).unwrap();
    assert_eq!(sim.player_book().position(zc(10)), -30);

    // The position has shrunk since the order was accepted: no further than flat.
    let mut sim = room();
    stop_out(&mut sim);
    sim.command("bid 10y 208.5 70".parse().unwrap()).unwrap();
    wait(&mut sim, 120);
    let mut cut = sim.book.trades()[0].clone();
    (cut.side, cut.size_mm) = (Side::Buy, 60);
    sim.book.add_trade(cut);
    let id = dealer_show(&mut sim, A, Side::Sell, px(Side::Sell, 1), 70);
    let e = sim.command(Command::Deal { check_id: id }).unwrap_err();
    assert!(e.contains("reduce-only"), "{e}");
    assert_eq!(sim.player_book().position(zc(10)), -40);
}

#[test]
fn the_fat_finger_bound_holds_for_shows_deals_and_openings() {
    for side in BOTH {
        // 5 bp are 40 eighths.
        let mut sim = room();
        let e = sim
            .command(show_cmd(side, MID + side.sign() * 41, 25))
            .unwrap_err();
        assert!(e.contains("fat finger"), "{e}");
        show(&mut sim, side, MID + side.sign() * 40, 25);

        // Asked at a price far through the mid.
        let (mut sim, id, _) = asked(side);
        let i = sim.pillar_of(zc(10)).unwrap();
        sim.last_mid_bp8[i] = (px(side, 1) + side.sign() * 41) as f64;
        let e = sim.command(Command::Deal { check_id: id }).unwrap_err();
        assert!(e.contains("fat finger"), "{e}");
        assert_eq!(sim.player_checks().len(), 1, "still asked");
        sim.last_mid_bp8[i] = (px(side, 1) + side.sign() * 40) as f64;
        sim.command(Command::Deal { check_id: id }).unwrap();

        // The mid leaves the price shown behind: neither dealt, nor opened, nobody killed.
        for how in 0..3 {
            let (mut sim, id, order) = checked(side);
            sim.last_mid_bp8[i] = (px(side, 1) - side.sign() * 41) as f64;
            match how {
                0 => {
                    sim.answer_check(A, id, Answer::Deal).unwrap();
                    sim.pump_brokers();
                }
                1 => wait(&mut sim, 10),
                _ => {
                    sim.answer_check(A, id, Answer::Repeat).unwrap();
                    sim.pump_brokers();
                    sim.command(Command::Spin { show_id: id }).unwrap();
                }
            }
            assert!(sim.player_book().trades().is_empty(), "{how}");
            assert!(sim.player_orders().is_empty(), "{how}");
            assert!(sim.books[i].get(order).is_some(), "{how}");
            let ev = events(&mut sim);
            let ends = show_ends(&ev);
            assert!(
                matches!(&ends[..], [ShowEnd::Refused { reason }] if reason.contains("fat finger")),
                "{how}: {ends:?}"
            );
            let checks = check_ends(&ev);
            let last = if how == 2 {
                CheckEnd::Repeated
            } else {
                CheckEnd::Refused
            };
            assert_eq!(checks.last(), Some(&last), "{how}");
        }
    }
}

#[test]
fn a_dealer_has_the_same_out_once_the_mid_has_left_its_price_behind() {
    for side in BOTH {
        // Through the mid by 5 bp and an eighth, and by 5 bp.
        for (off, out) in [(41, true), (40, false)] {
            // Dealt by the player, or by a dealer; not answered; spun.
            for how in 0..4 {
                let (mut sim, id, order) = if how == 1 {
                    let mut sim = room();
                    let order = rest(&mut sim, B, side.opposite(), px(side.opposite(), 4), 25);
                    wait(&mut sim, 120);
                    sim.take_events();
                    let id = dealer_show(&mut sim, A, side, px(side, 1), 25);
                    (sim, id, order)
                } else {
                    asked(side)
                };
                let i = sim.pillar_of(zc(10)).unwrap();
                sim.last_mid_bp8[i] = (px(side, 1) - side.sign() * off) as f64;
                match how {
                    0 => sim.command(Command::Deal { check_id: id }).unwrap(),
                    1 => {
                        sim.answer_check(B, id, Answer::Deal).unwrap();
                        sim.pump_brokers();
                    }
                    2 => wait(&mut sim, 10),
                    _ => {
                        sim.command(Command::Repeat { check_id: id }).unwrap();
                        sim.reply_show(A, id, Reply::Spin).unwrap();
                        sim.pump_brokers();
                    }
                }
                let what = format!("{side} {off} {how}");
                let ev = events(&mut sim);
                let traded = ev.iter().any(|e| matches!(e, Event::IdbTrade { .. }));
                assert_eq!(traded, how < 2 && !out, "{what}");
                assert_eq!(best(&sim, side).is_some(), how >= 2 && !out, "{what}");
                // Nobody loses an order for a price that is off.
                let stays = out || how == 3;
                assert_eq!(sim.books[i].get(order).is_some(), stays, "{what}");
                let ends = show_ends(&ev);
                let refused = matches!(&ends[..], [ShowEnd::Refused { reason }]
                    if reason.contains("fat finger"));
                assert_eq!(refused, out, "{what}: {ends:?}");
                if out && how < 3 {
                    assert_eq!(check_ends(&ev), [CheckEnd::Refused], "{what}");
                }
                let position = if traded && how == 0 {
                    -side.sign() * 25
                } else {
                    0
                };
                assert_eq!(sim.player_book().position(zc(10)), position, "{what}");
            }
        }
    }
}

#[test]
fn a_price_through_ones_own_order_is_refused_and_kills_nobody() {
    let mut sim = room();
    rest(&mut sim, P, Side::Sell, px(Side::Sell, 4), 25);
    let e = sim
        .command(show_cmd(Side::Buy, px(Side::Sell, 4), 25))
        .unwrap_err();
    assert!(e.contains("own resting order"), "{e}");
    // The own order comes after the show.
    let (mut sim, _, order) = checked(Side::Buy);
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Sell,
        px: Bp8(px(Side::Buy, 1)),
        size_mm: 1,
    })
    .unwrap();
    wait(&mut sim, 10);
    let i = sim.pillar_of(zc(10)).unwrap();
    assert!(sim.books[i].get(order).is_some());
    let ev = events(&mut sim);
    assert!(matches!(&show_ends(&ev)[..], [ShowEnd::Refused { reason }]
        if reason.contains("own resting order")));
}

#[test]
fn refusals_say_why() {
    let mut sim = room();
    for (text, says) in [
        ("deal 4", "no open check #4"),
        ("repeat 4", "no open check #4"),
        ("private 4", "show #4 is not waiting"),
        ("spin 4", "show #4 is not waiting"),
        ("withdraw 4", "no show #4"),
        ("mine", "no open check"),
        ("show 11y 209 bid", "nothing to trade against"),
    ] {
        let e = sim.command(text.parse().unwrap()).unwrap_err();
        assert!(e.contains(says), "{text}: {e}");
    }
    let e = sim.command(show_cmd(Side::Buy, MID, 0)).unwrap_err();
    assert!(e.contains("positive"), "{e}");
    // A check is its owner's, a show its party's: the numbers of the others do nothing.
    let (mut sim, id, _) = checked(Side::Buy);
    for text in ["deal", "repeat"] {
        assert!(
            sim.command(format!("{text} {id}").parse().unwrap())
                .is_err()
        );
    }
    let (mut sim, id, _) = asked(Side::Buy);
    for text in ["private", "spin", "withdraw"] {
        assert!(
            sim.command(format!("{text} {id}").parse().unwrap())
                .is_err()
        );
    }
}

/// 09:00 with the real dealers, A's 10y order on `side` alone on its side and old.
fn with_old_order(side: Side) -> (Sim<ReplaySource>, usize, infl_venue::Order) {
    let mut sim = session(42, false, true).with_spreads(true);
    sim.run_until(at(9, 0, 0), false);
    let i = sim.pillar_of(zc(10)).unwrap();
    let orders: Vec<infl_venue::Order> = [A, B, Party::Dealer(3)]
        .into_iter()
        .flat_map(|who| sim.books[i].orders_of(who))
        .filter(|o| o.side == side)
        .collect();
    for o in &orders {
        if o.owner == A {
            sim.books[i].cancel(o.id).unwrap();
        } else {
            sim.cancel(o.owner, o.id).unwrap();
        }
    }
    let t = sim.time().plus(-120_000);
    let own = orders.into_iter().find(|o| o.owner == A).unwrap();
    // 5mm more than a clip.
    let size_mm = own.size_mm + 5;
    let own = infl_venue::Order { t, size_mm, ..own };
    sim.books[i].add(own.clone()).unwrap();
    (sim, i, own)
}

#[test]
fn what_a_dealer_deals_on_a_check_shrinks_its_linked_orders() {
    let (mut sim, i, own) = with_old_order(Side::Sell);
    assert_eq!(own.size_mm, 30);
    let k = sim
        .spreads
        .iter()
        .position(|s| s.book().orders_of(A).len() == 2);
    let k = k.expect("quoted");
    let spread = sim.spreads()[k];
    let sold = |sim: &Sim<ReplaySource>| -> i64 {
        // The orders of A that would sell 10y.
        sim.spreads
            .iter()
            .zip(sim.spreads())
            .flat_map(|(m, id)| m.book().orders_of(A).into_iter().map(move |o| (id, o)))
            .filter(|(id, o)| id.legs(o.side).contains(&(zc(10), Side::Sell)))
            .map(|(_, o)| o.size_mm)
            .sum()
    };
    let before = sold(&sim);
    assert!(before > 0, "{spread}");
    let bid = sim.books[i].best(Side::Buy).unwrap().0;
    let id = show(&mut sim, Side::Buy, bid.0 + 1, 25);
    sim.answer_check(A, id, Answer::Deal).unwrap();
    sim.pump_brokers();
    assert_eq!(sim.books[i].get(own.id).unwrap().size_mm, 5);
    assert!(sold(&sim) < before, "{} of {before}", sold(&sim));
}

#[test]
fn a_dealers_price_once_opened_is_its_price_on_the_screen() {
    let (mut sim, i, _) = with_old_order(Side::Sell);
    let bids = |sim: &Sim<ReplaySource>| -> Vec<Bp8> {
        let orders = sim.books[i].orders_of(B).into_iter();
        orders
            .filter(|o| o.side == Side::Buy)
            .map(|o| o.px)
            .collect()
    };
    assert_eq!(bids(&sim).len(), 1);
    let best = sim.books[i].best(Side::Buy).unwrap().0;
    let shown = Bp8(best.0 + 1);
    let id = dealer_show(&mut sim, B, Side::Buy, shown.0, 25);
    assert_eq!(bids(&sim).len(), 1);
    sim.answer_check(A, id, Answer::Repeat).unwrap();
    sim.reply_show(B, id, Reply::Spin).unwrap();
    sim.pump_brokers();
    assert_eq!(bids(&sim), [shown]);
}

#[test]
fn a_dealers_linked_orders_shrink_when_its_price_is_dealt() {
    // With the real dealers: D1's show is dealt by the player, and counts in its budget.
    let mut sim = session(42, false, true);
    sim.run_until(at(9, 0, 0), false);
    let i = sim.pillar_of(zc(10)).unwrap();
    let bid = sim.books[i].orders_of(A);
    let own: i64 = bid
        .iter()
        .filter(|o| o.side == Side::Buy)
        .map(|o| o.size_mm)
        .sum();
    assert_eq!(own, 25);
    let offer = sim.books[i].best(Side::Sell).unwrap().0;
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Sell,
        px: Bp8(offer.0 - 1),
        size_mm: 25,
    })
    .unwrap();
    // Aged by hand.
    let mine = sim.player_orders()[0].1.clone();
    sim.books[i].cancel(mine.id).unwrap();
    let t = sim.time().plus(-120_000);
    sim.books[i].add(infl_venue::Order { t, ..mine }).unwrap();
    let best_bid = sim.books[i].best(Side::Buy).unwrap().0;
    let held = sim.agents.dealers[0].inventory()[i];
    let id = dealer_show(&mut sim, A, Side::Buy, best_bid.0 + 1, 25);
    assert_eq!(sim.player_checks().len(), 1);
    sim.command(Command::Deal { check_id: id }).unwrap();
    let left: i64 = sim.books[i]
        .orders_of(A)
        .iter()
        .filter(|o| o.side == Side::Buy)
        .map(|o| o.size_mm)
        .sum();
    assert_eq!(left, 0);
    assert_eq!(sim.agents.dealers[0].inventory()[i], held + 25);
}
