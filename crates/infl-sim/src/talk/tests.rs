use super::*;
use crate::load_session;
use infl_agents::Agents;
use infl_core::{Command, EventRecord, Said, Tenor};
use infl_data::ReplaySource;
use infl_venue::OrderBook;
use infl_venue::workup::{TURN_MS, WORKUP_MS};
use std::path::Path;

const A: Party = Party::Dealer(1);
const B: Party = Party::Dealer(2);
const C: Party = Party::Dealer(3);
const P: Party = Party::Player;
const BOTH: [Side; 2] = [Side::Buy, Side::Sell];
/// The 10y mid of these tests, eighths: 209 bp.
const MID: i64 = 1672;
const ONE: BrokerId = BrokerId(1);

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

fn ten() -> Instrument {
    Instrument::HicpZc(Tenor::years(10).unwrap())
}

fn session(colour: bool) -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let sim = load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        true,
    );
    sim.unwrap().2.with_brokers(true).with_colour(colour)
}

/// A session at `t`: three dealers that do nothing by themselves, empty screens, the 10y last
/// seen at `MID`.
fn room_at(t: SimTime) -> Sim<ReplaySource> {
    let mut sim = session(true);
    sim.run_until(t, false);
    sim.agents = Agents {
        dealers: Vec::new(),
        clients: Vec::new(),
    };
    for book in &mut sim.books {
        *book = OrderBook::default();
    }
    sim.order_owner.clear();
    sim.talk = Talk {
        on: true,
        colour: ColourDesk::new(42),
        ..Talk::default()
    };
    let i = sim.pillar_of(ten()).unwrap();
    sim.last_mid_bp8[i] = MID as f64;
    sim.brokers.end_where(Moot::Withdrawn, |_| true);
    sim.pump_brokers();
    sim.take_events();
    sim
}

fn room() -> Sim<ReplaySource> {
    room_at(at(9, 0, 0))
}

fn wait(sim: &mut Sim<ReplaySource>, s: i64) {
    sim.run_until(sim.time().plus(s * SimTime::SECOND), false);
}

fn events(sim: &mut Sim<ReplaySource>) -> Vec<Event> {
    let recs: Vec<EventRecord> = sim.take_events();
    recs.into_iter().map(|r| r.event).collect()
}

/// `by` gives a price, which crosses the order of another for `mm`.
fn cross(sim: &mut Sim<ReplaySource>, by: Party, side: Side, mm: i64, other: Party) {
    sim.post(other, ten(), side.opposite(), Bp8(MID), mm)
        .unwrap();
    if by == P {
        sim.command(Command::Show {
            broker: ONE,
            instr: ten(),
            side,
            px: Bp8(MID),
            size_mm: mm,
        })
        .unwrap();
    } else {
        sim.show_price(ONE, by, ten(), side, Bp8(MID), mm).unwrap();
        sim.pump_brokers();
    }
}

/// With the dealers `call`ed, none of which acts.
fn called(sim: &mut Sim<ReplaySource>, call: &[Party]) {
    sim.talk.parties = call.to_vec();
}

fn say(sim: &mut Sim<ReplaySource>, who: Party, want: Option<(Side, i64)>) -> bool {
    let id = *sim.talk.workups.keys().next().unwrap();
    let ok = sim.workup_say(who, id, want).is_ok();
    sim.pump_brokers();
    ok
}

fn asked(ev: &[Event]) -> Vec<(Party, Option<Side>)> {
    let ask = |e: &Event| match *e {
        Event::WorkupAsk { who, side, .. } => Some((who, side)),
        _ => None,
    };
    ev.iter().filter_map(ask).collect()
}

fn ends(ev: &[Event]) -> Vec<(i64, WorkupOver)> {
    let end = |e: &Event| match *e {
        Event::WorkupEnd { volume_mm, why, .. } => Some((volume_mm, why)),
        _ => None,
    };
    ev.iter().filter_map(end).collect()
}

// ---------- work-ups ----------

#[test]
fn a_price_that_crosses_opens_a_work_up_and_its_two_sides_are_asked_first() {
    for side in BOTH {
        let mut sim = room();
        called(&mut sim, &[A, B, C, P]);
        cross(&mut sim, A, side, 25, B);
        let ev = events(&mut sim);
        let open = ev.iter().find_map(|e| match *e {
            Event::WorkupOpen {
                instr,
                px,
                ends,
                between,
                broker,
                ..
            } => Some((instr, px, ends, between, broker)),
            _ => None,
        });
        let between = [(A, side), (B, side.opposite())];
        let ends_at = sim.time().plus(WORKUP_MS);
        assert_eq!(open, Some((ten(), Bp8(MID), ends_at, between, ONE)));
        assert_eq!(asked(&ev), [(A, Some(side))]);
        assert!(say(&mut sim, A, None));
        assert!(say(&mut sim, B, None));
        assert_eq!(
            asked(&events(&mut sim)),
            [(B, Some(side.opposite())), (P, None)],
            "the player before C: in order"
        );
        sim.command(Command::NoMore { workup_id: None }).unwrap();
        assert!(say(&mut sim, C, None));
        assert_eq!(ends(&events(&mut sim)), [(0, WorkupOver::NobodyLeft)]);
        assert!(sim.player_workups().is_empty());
    }
}

#[test]
fn a_check_that_is_dealt_opens_one_the_owner_first() {
    let mut sim = room();
    called(&mut sim, &[A, B, P]);
    // B's offer 2 eighths above; A shows a bid below; B deals.
    sim.post(B, ten(), Side::Sell, Bp8(MID + 2), 25).unwrap();
    wait(&mut sim, 61);
    let id = sim
        .show_price(ONE, A, ten(), Side::Buy, Bp8(MID), 25)
        .unwrap();
    sim.pump_brokers();
    sim.answer_check(B, id, infl_venue::Answer::Deal).unwrap();
    sim.pump_brokers();
    let ev = events(&mut sim);
    assert_eq!(asked(&ev), [(B, Some(Side::Sell))]);
    assert_eq!(sim.player_workups()[0].px, Bp8(MID));
}

#[test]
fn the_player_does_more_and_the_tape_has_one_line() {
    for side in BOTH {
        let mut sim = room();
        called(&mut sim, &[A, B, P]);
        cross(&mut sim, P, side, 25, A);
        let s = side.sign();
        assert_eq!(sim.player_book().position(ten()), 25 * s);
        let turn = sim.player_workups()[0].turn;
        let deadline = sim.time().plus(TURN_MS);
        assert_eq!(turn, Some((deadline, Some(side))));
        assert_eq!(sim.player_question().unwrap().next_deadline, deadline);
        let more = Command::More {
            workup_id: None,
            size_mm: 40,
            side: None,
        };
        sim.command(more).unwrap();
        assert_eq!(sim.player_question(), None);
        assert_eq!(sim.player_workups()[0].wants, Some((side, 40)));
        assert_eq!(sim.pending_mm(ten(), side, None, false), 40);
        assert!(say(&mut sim, A, Some((side.opposite(), 30))));
        assert_eq!(sim.player_book().position(ten()), 55 * s);
        assert_eq!(sim.pending_mm(ten(), side, None, false), 10);
        assert!(say(&mut sim, B, Some((side.opposite(), 25))));
        assert_eq!(sim.player_book().position(ten()), 65 * s);
        let ev = events(&mut sim);
        assert_eq!(ends(&ev), [(40, WorkupOver::NobodyLeft)]);
        let on_tape = ev.iter().filter(|e| matches!(e, Event::IdbTrade { .. }));
        assert_eq!(on_tape.count(), 1, "the trade that opened it");
        let trades: Vec<(Party, Party, i64)> = ev
            .iter()
            .filter_map(|e| match *e {
                Event::WorkupTrade {
                    buyer,
                    seller,
                    size_mm,
                    px: Bp8(MID),
                    ..
                } => Some((buyer, seller, size_mm)),
                _ => None,
            })
            .collect();
        let way = |other, mm| match side {
            Side::Buy => (P, other, mm),
            Side::Sell => (other, P, mm),
        };
        assert_eq!(trades, [way(A, 30), way(B, 10)]);
        let last = sim.player_book().trades().last().unwrap();
        assert_eq!((last.side, last.px, last.size_mm), (side, Bp8(MID), 10));
        assert_eq!(last.role, TradeRole::IdbPassive, "it was there first");
    }
}

#[test]
fn the_player_that_arrives_last_is_the_aggressor_and_moves_the_fair() {
    let mut sim = room();
    called(&mut sim, &[A, B, P]);
    cross(&mut sim, A, Side::Buy, 25, B);
    say(&mut sim, A, None);
    say(&mut sim, B, Some((Side::Sell, 25)));
    let i = sim.pillar_of(ten()).unwrap();
    let before = sim.market.fair_bp(i);
    let more = |side| Command::More {
        workup_id: Some(1),
        size_mm: 25,
        side,
    };
    assert!(sim.command(more(None)).is_err(), "either side: which?");
    sim.command(more(Some(Side::Buy))).unwrap();
    let dv01 = 25.0 * sim.pv01[i];
    let want = sim.impact_params().kernel_bp(dv01, 0);
    assert!((sim.market.fair_bp(i) - before - want).abs() < 1e-9);
    let last = sim.player_book().trades().last().unwrap();
    assert_eq!(last.role, TradeRole::IdbAggressive);
}

#[test]
fn only_half_a_clip_opens_one_one_at_a_time_and_every_five_minutes() {
    let opened = |ev: &[Event]| {
        let open = |e: &&Event| matches!(e, Event::WorkupOpen { .. });
        ev.iter().filter(open).count()
    };
    let mut sim = room();
    called(&mut sim, &[A, B, P]);
    // Of 25mm: a bank shows 15 of them.
    cross(&mut sim, A, Side::Buy, 12, B);
    assert_eq!(opened(&events(&mut sim)), 0);
    cross(&mut sim, A, Side::Buy, 13, B);
    assert_eq!(opened(&events(&mut sim)), 1);
    cross(&mut sim, A, Side::Buy, 25, B);
    assert_eq!(opened(&events(&mut sim)), 0, "one is open");
    wait(&mut sim, 299);
    assert!(sim.player_workups().is_empty());
    cross(&mut sim, A, Side::Buy, 25, B);
    assert_eq!(opened(&events(&mut sim)), 0, "too soon");
    wait(&mut sim, 1);
    cross(&mut sim, A, Side::Buy, 25, B);
    assert_eq!(opened(&events(&mut sim)), 1);
}

#[test]
fn a_trade_on_the_screen_opens_none() {
    let mut sim = room();
    called(&mut sim, &[A, B, P]);
    sim.post(A, ten(), Side::Sell, Bp8(MID), 50).unwrap();
    sim.command(Command::Aggress {
        instr: ten(),
        side: Side::Buy,
        size_mm: 50,
    })
    .unwrap();
    assert!(sim.player_workups().is_empty());
}

#[test]
fn who_is_silent_is_passed_over_and_it_ends_after_a_minute_at_most() {
    let mut sim = room();
    called(&mut sim, &[A, B, P, C]);
    cross(&mut sim, A, Side::Buy, 25, B);
    wait(&mut sim, 7);
    assert_eq!(asked(&events(&mut sim)).len(), 1);
    wait(&mut sim, 1);
    assert_eq!(asked(&events(&mut sim)), [(B, Some(Side::Sell))]);
    wait(&mut sim, 30);
    let ev = events(&mut sim);
    assert_eq!(ends(&ev), [(0, WorkupOver::NobodyLeft)]);
    let said = ev
        .iter()
        .filter(|e| matches!(e, Event::WorkupSaid { want: None, .. }));
    assert_eq!(said.count(), 3);
}

#[test]
fn the_player_may_ask_to_be_next_and_take_back_what_it_wants() {
    let mut sim = room();
    called(&mut sim, &[A, B, C, P]);
    cross(&mut sim, A, Side::Buy, 25, B);
    sim.command(Command::Join { workup_id: None }).unwrap();
    say(&mut sim, A, None);
    assert_eq!(sim.player_workups()[0].turn.unwrap().1, None);
    sim.command(Command::More {
        workup_id: None,
        size_mm: 10,
        side: Some(Side::Sell),
    })
    .unwrap();
    assert!(sim.command(Command::Join { workup_id: None }).is_err());
    sim.command(Command::NoMore { workup_id: None }).unwrap();
    assert_eq!(sim.player_workups()[0].wants, None);
    assert!(sim.command(Command::NoMore { workup_id: None }).is_err());
    assert!(sim.command(Command::NoMore { workup_id: Some(9) }).is_err());
}

#[test]
fn cancel_all_and_a_stop_out_take_back_what_the_player_wants() {
    for stop in [false, true] {
        let mut sim = room();
        called(&mut sim, &[A, B, P]);
        cross(&mut sim, P, Side::Buy, 25, A);
        let more = |size_mm| Command::More {
            workup_id: None,
            size_mm,
            side: None,
        };
        assert!(sim.command(more(101)).is_err(), "four clips at most");
        sim.command(more(100)).unwrap();
        if stop {
            sim.cancel_all_of_player();
        } else {
            sim.command(Command::CancelAll).unwrap();
        }
        assert_eq!(sim.player_workups()[0].wants, None);
        assert!(say(&mut sim, A, Some((Side::Sell, 25))));
        assert_eq!(sim.player_book().position(ten()), 25);
    }
}

#[test]
fn a_stopped_out_player_only_reduces() {
    let mut sim = room();
    called(&mut sim, &[A, B, P]);
    cross(&mut sim, A, Side::Buy, 25, B);
    sim.command(Command::Join { workup_id: None }).unwrap();
    say(&mut sim, A, None);
    let buckets = sim.book.dv01_buckets();
    sim.limits.evaluate(&buckets, 0.0, -1e9);
    assert!(sim.limits.stopped_out());
    let more = Command::More {
        workup_id: None,
        size_mm: 10,
        side: Some(Side::Buy),
    };
    let why = sim.command(more).unwrap_err();
    assert!(why.contains("reduce-only"), "{why}");
}

#[test]
fn it_ends_at_a_print_an_auction_the_close_and_when_the_market_leaves_it() {
    let why = |t: SimTime, wait_s: i64, mid: i64| {
        let mut sim = room_at(t);
        called(&mut sim, &[A, B, P, C]);
        // A screen, for the auction to have a mid.
        for side in BOTH {
            let px = Bp8(MID - 8 * side.sign());
            sim.post(C, ten(), side, px, 25).unwrap();
        }
        cross(&mut sim, A, Side::Buy, 25, B);
        let i = sim.pillar_of(ten()).unwrap();
        sim.last_mid_bp8[i] = mid as f64;
        wait(&mut sim, wait_s);
        ends(&events(&mut sim))
    };
    // Dealers leave at 10:59.
    let over = |m| vec![(0, WorkupOver::Moot(m))];
    assert_eq!(why(at(10, 58, 50), 10, MID), over(Moot::Print));
    assert_eq!(why(at(10, 14, 55), 10, MID), over(Moot::Auction));
    let end = session(true).config().end;
    assert_eq!(why(end.plus(-5_000), 10, MID), over(Moot::SessionEnd));
    assert_eq!(why(at(9, 0, 0), 1, MID + 41), [(0, WorkupOver::Moved)]);
    assert_eq!(why(at(9, 0, 0), 1, MID - 41), [(0, WorkupOver::Moved)]);
    assert_eq!(why(at(9, 0, 0), 1, MID + 40), []);
}

#[test]
fn none_opens_near_a_print() {
    let mut sim = room_at(at(10, 59, 30));
    called(&mut sim, &[A, B, P]);
    cross(&mut sim, A, Side::Buy, 25, B);
    assert!(sim.player_workups().is_empty());
}

// ---------- colour ----------

fn ask(sim: &mut Sim<ReplaySource>, b: u8) -> Result<(), String> {
    sim.command(Command::AskColour {
        broker: BrokerId(b),
        instr: ten(),
    })
}

fn told(ev: &[Event]) -> Vec<(Vec<Party>, Said, Vec<u64>)> {
    let told = |e: &Event| match e {
        Event::Colour {
            to, said, trades, ..
        } => Some((to.clone(), *said, trades.clone())),
        _ => None,
    };
    ev.iter().filter_map(told).collect()
}

#[test]
fn the_player_asks_and_is_told_later_alone() {
    let mut any = 0;
    for b in [1, 2, 3] {
        let mut sim = room();
        // Several: a broker does not know of every trade.
        let mut trades = Vec::new();
        for _ in 0..4 {
            sim.post(A, ten(), Side::Sell, Bp8(MID + 1), 25).unwrap();
            sim.aggress(B, ten(), Side::Buy, 25, Bp8(MID + 1)).unwrap();
            trades.push(sim.next_trade_id);
        }
        ask(&mut sim, b).unwrap();
        let ev = events(&mut sim);
        assert!(told(&ev).is_empty(), "not at once");
        let asks = |e: &&Event| matches!(e, Event::ColourAsk { by: P, .. });
        assert_eq!(ev.iter().filter(asks).count(), 1);
        wait(&mut sim, 70);
        let told = told(&events(&mut sim));
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].0, [P]);
        if let Said::Told(c) = told[0].1 {
            assert_eq!(c.side, Some(Side::Buy));
            assert!(!told[0].2.is_empty() && told[0].2.iter().all(|t| trades.contains(t)));
            any += 1;
        }
    }
    assert!(any > 0);
}

#[test]
fn the_player_is_not_told_of_its_own_trades() {
    for b in [1, 2, 3] {
        let mut sim = room();
        sim.post(A, ten(), Side::Sell, Bp8(MID + 1), 25).unwrap();
        sim.command(Command::Aggress {
            instr: ten(),
            side: Side::Buy,
            size_mm: 25,
        })
        .unwrap();
        ask(&mut sim, b).unwrap();
        wait(&mut sim, 70);
        for (_, said, _) in told(&events(&mut sim)) {
            assert!(!matches!(said, Said::Told(_)), "{said:?}");
        }
    }
}

#[test]
fn nobody_talks_around_a_print() {
    let mut sim = room_at(at(10, 59, 30));
    sim.post(A, ten(), Side::Sell, Bp8(MID + 1), 25).unwrap();
    sim.aggress(B, ten(), Side::Buy, 25, Bp8(MID + 1)).unwrap();
    ask(&mut sim, 2).unwrap();
    sim.run_until(at(11, 0, 59), false);
    assert!(told(&events(&mut sim)).is_empty());
    sim.run_until(at(11, 1, 0), false);
    assert_eq!(told(&events(&mut sim))[0].1, Said::Refused);
    // Asked just before, it is answered after.
    let mut sim = room_at(at(10, 58, 59));
    ask(&mut sim, 2).unwrap();
    sim.run_until(at(11, 0, 59), false);
    assert!(told(&events(&mut sim)).is_empty());
    sim.run_until(at(11, 1, 0), false);
    assert_eq!(told(&events(&mut sim)).len(), 1);
}

#[test]
fn without_colour_the_commands_are_refused_and_nothing_is_said() {
    let mut sim = session(false);
    sim.run_until(at(9, 0, 0), false);
    assert!(!sim.colour());
    assert!(ask(&mut sim, 1).is_err());
    for cmd in ["more 25", "no", "in"] {
        assert!(sim.command(cmd.parse().unwrap()).is_err());
    }
    sim.run_until(at(10, 0, 0), false);
    let said = |e: &Event| {
        matches!(
            e,
            Event::ColourAsk { .. } | Event::Colour { .. } | Event::WorkupOpen { .. }
        )
    };
    assert!(!events(&mut sim).iter().any(said));
    // Nor without brokers.
    assert!(!session(true).with_brokers(false).colour());
}

#[test]
fn a_tenor_that_is_not_traded_is_not_asked_about() {
    let mut sim = room();
    let instr = Instrument::HicpZc(Tenor::years(11).unwrap());
    let cmd = Command::AskColour { broker: ONE, instr };
    assert!(sim.command(cmd).is_err());
}
