use std::path::{Path, PathBuf};

use super::*;
use crate::{Inputs, Stop, hash_events, player_commands, replay_commands};
use infl_core::{AxeEnd, Command, EnquiryEnd, EventRecord, Tenor};
use infl_data::ReplaySource;

type Session = Sim<ReplaySource>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn session_with(seed: u64, platforms: bool) -> Session {
    let dir = root().join("scenarios");
    let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
    let inputs = Inputs::load(&dir, "2026-03-03", &fixings);
    let inputs = inputs.and_then(|i| i.with_platforms(&dir, platforms));
    let (_, _, sim) = inputs.and_then(|i| i.session(Some(seed), true)).unwrap();
    sim.with_spreads(true)
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

/// A session at `t`, events so far dropped.
fn run_to(t: SimTime) -> Session {
    let mut sim = session_with(42, true);
    sim.run_until(t, false);
    sim.take_events();
    sim
}

/// The front platform (#1, flash, 1y to 5y) just opened, the dealers on it: no step is taken
/// after this, so what happens there is the test's.
fn opened() -> Session {
    opened_at(at(7, 45, 0))
}

fn opened_at(t: SimTime) -> Session {
    let mut sim = run_to(t);
    let open = |r: &&mut Run| r.phase == PlatformPhase::Open;
    for r in sim.platforms.runs.iter_mut().filter(open) {
        r.joined = [1, 2, 3].map(Party::Dealer).into();
    }
    sim
}

fn line(s: &str) -> PlatformLine {
    s.parse().unwrap()
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn say(sim: &mut Session, text: &str) -> Result<(), String> {
    sim.command(text.parse().unwrap())
}

fn view(sim: &Session, id: u64) -> PlatformView {
    sim.platforms().into_iter().find(|p| p.id == id).unwrap()
}

fn row(sim: &Session, id: u64, l: &str) -> PlatformRow {
    let window = view(sim, id).window.unwrap();
    *window.iter().find(|r| r.line == line(l)).unwrap()
}

fn dealer_posts(sim: &mut Session, d: u8, id: u64, l: &str, side: Side, mm: i64) {
    sim.post_on_platform(Party::Dealer(d), id, line(l), side, mm)
        .unwrap();
}

fn count(events: &[EventRecord], f: impl Fn(&Event) -> bool) -> usize {
    events.iter().filter(|r| f(&r.event)).count()
}

// ---------- the flag ----------

#[test]
fn without_the_flag_nothing_of_it_exists() {
    let mut sim = session_with(42, false);
    assert!(!sim.has_platforms() && sim.platforms().is_empty());
    assert_eq!(sim.auction_windows().len(), 4);
    sim.run_until(at(7, 50, 0), false);
    for text in ["join 1", "int #1 2y buy 25", "axe 10y buy 25"] {
        let e = say(&mut sim, text).unwrap_err();
        assert!(e.starts_with("no "), "{text}: {e}");
    }
    assert_eq!(
        say(&mut sim, "int 10y buy 25").unwrap_err(),
        "no auction now"
    );
}

#[test]
fn with_it_the_platforms_replace_the_auctions() {
    let mut sim = session_with(42, true);
    assert!(sim.auction_windows().is_empty());
    assert_eq!(sim.platforms().len(), 10);
    sim.run_until(at(8, 46, 0), false);
    assert!(sim.auction().is_none());
    let opens = |e: &Event| matches!(e, Event::AuctionOpen { .. });
    assert_eq!(count(&sim.take_events(), opens), 0);
}

#[test]
fn the_inputs_pin_the_schedule_only_when_it_is_used() {
    let dir = root().join("scenarios");
    let fixings = root().join("data/fixings/hicpxt_ea_i15.csv");
    let pinned = |on| {
        let i = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
        let i = i.with_platforms(&dir, on).unwrap();
        i.fingerprint().to_owned()
    };
    let plain = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
    assert_eq!(pinned(false), plain.fingerprint());
    assert_ne!(pinned(true), plain.fingerprint());
}

// ---------- the day of a platform ----------

#[test]
fn it_invites_opens_and_closes_on_time() {
    let mut sim = session_with(42, true);
    let mut seen = Vec::new();
    for (t, phase) in [
        (at(7, 39, 59), PlatformPhase::Planned),
        (at(7, 40, 0), PlatformPhase::Invited),
        (at(7, 44, 59), PlatformPhase::Invited),
        (at(7, 45, 0), PlatformPhase::Open),
        (at(7, 49, 59), PlatformPhase::Open),
        (at(7, 50, 0), PlatformPhase::Closed),
    ] {
        sim.run_until(t, false);
        assert_eq!(view(&sim, 1).phase, phase, "{t}");
        seen.extend(sim.take_events());
    }
    let when = |f: fn(&Event) -> bool| -> Vec<SimTime> {
        let on = seen.iter().filter(|r| f(&r.event));
        on.map(|r| r.t).collect()
    };
    let invite = when(|e| matches!(e, Event::PlatformInvite { platform_id: 1, .. }));
    let open = when(|e| matches!(e, Event::PlatformOpen { platform_id: 1, .. }));
    let close = when(|e| matches!(e, Event::PlatformClose { platform_id: 1 }));
    assert_eq!(
        (invite, open, close),
        (vec![at(7, 40, 0)], vec![at(7, 45, 0)], vec![at(7, 50, 0)])
    );
}

#[test]
fn every_platform_of_the_day_opens_and_closes() {
    let mut sim = session_with(7, true);
    assert_eq!(sim.run_until(at(23, 0, 0), false), Stop::End);
    let events = sim.take_events();
    assert_eq!(
        count(&events, |e| matches!(e, Event::PlatformOpen { .. })),
        10
    );
    assert_eq!(
        count(&events, |e| matches!(e, Event::PlatformClose { .. })),
        10
    );
    assert!(
        sim.platforms()
            .iter()
            .all(|p| p.phase == PlatformPhase::Closed)
    );
}

#[test]
fn the_mids_are_those_of_the_screen_without_the_player() {
    let frozen = |post: bool| {
        let mut sim = run_to(at(7, 44, 59));
        say(&mut sim, "join 1").unwrap();
        let i = sim.pillar_of(zc(5)).unwrap();
        let mid = sim.order_book(i).mid_excluding_bp8(Party::Player).unwrap();
        if post {
            let bid = sim.order_book(i).best(Side::Buy).unwrap().0;
            let (instr, side, size_mm) = (zc(5), Side::Buy, 25);
            let px = Bp8(bid.0 + 1);
            let cmd = Command::Post {
                instr,
                side,
                px,
                size_mm,
            };
            sim.command(cmd).unwrap();
        }
        sim.run_until(at(7, 45, 0), false);
        let frozen = row(&sim, 1, "5y").mid;
        assert_eq!(frozen, Bp8(mid.round() as i64));
        frozen
    };
    assert_eq!(frozen(true), frozen(false));
}

#[test]
fn a_spread_is_frozen_at_the_mid_of_its_own_screen() {
    let mut sim = run_to(at(9, 29, 59));
    say(&mut sim, "join 3").unwrap();
    let spread = "5s10s".parse().unwrap();
    let mid = sim.spread_book(spread).unwrap().mid_bp8().unwrap();
    sim.run_until(at(9, 30, 0), false);
    assert_eq!(row(&sim, 3, "5s10s").mid, Bp8(mid.round() as i64));
    // Without the broker's spreads there is nothing to freeze: no window.
    let mut sim = session_with(42, true).with_spreads(false);
    sim.run_until(at(9, 30, 1), false);
    assert_eq!(view(&sim, 3).phase, PlatformPhase::Closed);
    let opened = |e: &Event| matches!(e, Event::PlatformOpen { platform_id: 3, .. });
    assert_eq!(count(&sim.take_events(), opened), 0);
}

// ---------- joining ----------

#[test]
fn who_has_not_joined_sees_nothing_of_it_but_its_name_and_results() {
    let mut sim = opened();
    let before = view(&sim, 1);
    assert_eq!(before.status, PlatformStatus::None);
    assert!(before.window.is_none());
    dealer_posts(&mut sim, 1, 1, "2y", Side::Buy, 25);
    dealer_posts(&mut sim, 2, 1, "2y", Side::Sell, 10);
    assert_eq!(view(&sim, 1), before, "not even that it trades");
    let e = say(&mut sim, "int #1 2y buy 25").unwrap_err();
    assert_eq!(e, "join 1 first");
    assert!(say(&mut sim, "int 2y buy 25").is_err());
    assert!(say(&mut sim, "pull all").is_err());
    sim.run_until(at(7, 50, 0), false);
    let r = view(&sim, 1).results;
    let twos: Vec<i64> = r
        .iter()
        .filter(|r| r.line == line("2y"))
        .map(|r| r.size_mm)
        .collect();
    assert!(twos.len() == 1 && twos[0] >= 10, "{r:?}");
}

#[test]
fn one_may_accept_before_or_during_the_window_and_change_ones_mind() {
    let mut sim = run_to(at(7, 39, 0));
    let e = say(&mut sim, "join 1").unwrap_err();
    assert_eq!(e, "platform #1 invites at 07:40:00");
    assert!(say(&mut sim, "join 99").is_err());
    sim.run_until(at(7, 41, 0), false);
    say(&mut sim, "decline 1").unwrap();
    assert_eq!(view(&sim, 1).status, PlatformStatus::Declined);
    say(&mut sim, "join 1").unwrap();
    assert!(say(&mut sim, "join 1").is_err(), "already");
    assert!(say(&mut sim, "decline 1").is_err(), "leave instead");
    // Before the window one leaves and comes back.
    say(&mut sim, "leave 1").unwrap();
    assert_eq!(view(&sim, 1).status, PlatformStatus::None);
    assert!(say(&mut sim, "leave 1").is_err());
    assert!(sim.joined_windows().is_empty());
    let e = {
        say(&mut sim, "join 1").unwrap();
        say(&mut sim, "int 2y buy 25").unwrap_err()
    };
    assert!(e.contains("not on an open platform"), "{e}");
    assert_eq!(
        say(&mut sim, "int #1 2y buy 25").unwrap_err(),
        "platform #1 opens at 07:45:00"
    );
    assert_eq!(sim.joined_windows(), [(at(7, 45, 0), at(7, 50, 0))]);
    // Late, for another.
    sim.run_until(at(8, 33, 0), false);
    assert!(sim.joined_windows().is_empty(), "it is over");
    say(&mut sim, "join 2").unwrap();
    assert!(view(&sim, 2).window.is_some());
    say(&mut sim, "int 10y buy 25").unwrap();
    assert!(say(&mut sim, "join 1").unwrap_err().contains("closed"));
}

#[test]
fn leaving_the_window_pulls_everything_and_is_for_good() {
    let mut sim = opened();
    say(&mut sim, "join 1").unwrap();
    say(&mut sim, "int 2y buy 25").unwrap();
    say(&mut sim, "int 5y sell 25").unwrap();
    sim.take_events();
    say(&mut sim, "leave 1").unwrap();
    let pulls = |e: &Event| matches!(e, Event::PlatformPull { .. });
    assert_eq!(count(&sim.take_events(), pulls), 2);
    let v = view(&sim, 1);
    assert_eq!((v.status, v.window), (PlatformStatus::Left, None));
    let e = say(&mut sim, "join 1").unwrap_err();
    assert!(e.contains("not again"), "{e}");
}

// ---------- interests ----------

#[test]
fn the_player_posts_raises_and_pulls() {
    let mut sim = opened();
    say(&mut sim, "join 1").unwrap();
    assert!(!row(&sim, 1, "2y").flashing);
    say(&mut sim, "int 2y buy 25").unwrap();
    let r = row(&sim, 1, "2y");
    assert_eq!((r.own, r.flashing), (Some((Side::Buy, 25)), true));
    say(&mut sim, "int #1 2y buy 40").unwrap();
    assert!(say(&mut sim, "int 2y sell 25").is_err(), "opposite");
    assert!(say(&mut sim, "int 2y buy 5").is_err(), "below the minimum");
    assert!(say(&mut sim, "int 10y buy 25").is_err(), "not on it");
    let e = say(&mut sim, "pull 2y").unwrap_err();
    assert!(e.contains("rests until 07:45:10"), "{e}");
    assert!(say(&mut sim, "pull all").is_err());
    assert_eq!(row(&sim, 1, "2y").own, Some((Side::Buy, 40)));
}

#[test]
fn a_dark_platform_shows_no_interest() {
    for (t, id, flashes) in [(at(8, 30, 0), 2, false), (at(14, 30, 0), 7, true)] {
        let mut sim = opened_at(t);
        say(&mut sim, &format!("join {id}")).unwrap();
        dealer_posts(&mut sim, 1, id, "10y", Side::Sell, 25);
        assert_eq!(row(&sim, id, "10y").flashing, flashes, "{id}");
        let seen = sim.platforms_seen(Party::Dealer(2));
        let seen = seen.iter().find(|p| p.id == id).unwrap();
        let l = seen.window.as_ref().unwrap().iter();
        let ten: Vec<bool> = l
            .filter(|l| l.line == line("10y"))
            .map(|l| l.flashing)
            .collect();
        assert_eq!(ten, [flashes]);
        say(&mut sim, "int 10y buy 10").unwrap();
        assert_eq!(sim.player_book().position(zc(10)), 10);
    }
}

#[test]
fn nothing_is_visible_but_the_flash_and_ones_own_interest() {
    let seen_after = |posts: &[(u8, Side, i64)]| {
        let mut sim = opened();
        say(&mut sim, "join 1").unwrap();
        for (d, side, mm) in posts {
            dealer_posts(&mut sim, *d, 1, "2y", *side, *mm);
        }
        (view(&sim, 1), sim.platforms_seen(Party::Dealer(3)))
    };
    let one = seen_after(&[(1, Side::Buy, 25)]);
    for posts in [
        &[(2, Side::Buy, 25)][..],
        &[(1, Side::Buy, 100)],
        &[(1, Side::Sell, 25)],
        &[(1, Side::Sell, 10), (2, Side::Sell, 50)],
        // A partial cross leaves a seller.
        &[(1, Side::Buy, 10), (2, Side::Sell, 25)],
    ] {
        assert_eq!(seen_after(posts), one, "{posts:?}");
    }
    let flashing = one.0.window.unwrap().iter().filter(|r| r.flashing).count();
    assert_eq!(flashing, 1);
}

#[test]
fn reduce_only_when_stopped_out() {
    let mut sim = opened();
    say(&mut sim, "join 1").unwrap();
    dealer_posts(&mut sim, 1, 1, "2y", Side::Sell, 25);
    say(&mut sim, "int 2y buy 25").unwrap();
    assert_eq!(sim.player_book().position(zc(2)), 25);
    say(&mut sim, "int 5y buy 25").unwrap();
    sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
    sim.cancel_all_of_player();
    assert_eq!(row(&sim, 1, "5y").own, None, "pulled, resting or not");
    for text in ["int 2y buy 10", "int 5y sell 10", "int 2y sell 30"] {
        let e = say(&mut sim, text).unwrap_err();
        assert_eq!(e, "stopped out: reduce-only", "{text}");
    }
    say(&mut sim, "int 2y sell 20").unwrap();
    // What rests already counts, but for what is replaced.
    say(&mut sim, "int 2y sell 25").unwrap();
    assert!(say(&mut sim, "offer 2y 226 10").is_err());
    let mut sim = opened_at(at(9, 30, 0));
    say(&mut sim, "join 3").unwrap();
    sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
    let e = say(&mut sim, "int #3 5s10s buy 10").unwrap_err();
    assert!(e.contains("outrights only"), "{e}");
}

// ---------- fills ----------

#[test]
fn a_fill_goes_to_both_books_at_the_frozen_mid_without_impact() {
    for side in [Side::Buy, Side::Sell] {
        let mut sim = opened();
        say(&mut sim, "join 1").unwrap();
        let i = sim.pillar_of(zc(5)).unwrap();
        let (fair, mid) = (sim.market().fair_bp(i), sim.mark_bp(zc(5)));
        let frozen = row(&sim, 1, "5y").mid;
        let before = sim.agents.dealers[0].inventory()[i];
        dealer_posts(&mut sim, 1, 1, "5y", side.opposite(), 10);
        sim.take_events();
        say(
            &mut sim,
            &format!("int 5y {} 25", infl_core::side_word(side)),
        )
        .unwrap();
        let t = &sim.player_book().trades()[0];
        assert_eq!((t.role, t.side, t.px), (TradeRole::Auction, side, frozen));
        assert_eq!((t.size_mm, t.counterparty), (10, Party::Dealer(1)));
        assert!((t.mid_bp - mid).abs() < 1e-9 && (t.fair_bp - fair).abs() < 1e-9);
        assert!((sim.market().fair_bp(i) - fair).abs() < 1e-12);
        let held = sim.agents.dealers[0].inventory()[i];
        assert_eq!(held, before - side.sign() * 10);
        assert_eq!(row(&sim, 1, "5y").own, Some((side, 15)), "the rest stays");
        let trades = |e: &Event| matches!(e, Event::PlatformTrade { legs: None, .. });
        assert_eq!(count(&sim.take_events(), trades), 1);
    }
}

#[test]
fn an_incoming_interest_is_shared_pro_rata() {
    // Two dealers sell 50 and 25, the player 25: a buyer of 40 is shared 20, 10, 10.
    let mut sim = opened();
    say(&mut sim, "join 1").unwrap();
    dealer_posts(&mut sim, 1, 1, "5y", Side::Sell, 50);
    dealer_posts(&mut sim, 2, 1, "5y", Side::Sell, 25);
    say(&mut sim, "int 5y sell 25").unwrap();
    dealer_posts(&mut sim, 3, 1, "5y", Side::Buy, 40);
    assert_eq!(sim.player_book().position(zc(5)), -10);
    assert_eq!(row(&sim, 1, "5y").own, Some((Side::Sell, 15)));
    sim.run_until(at(7, 50, 0), false);
    let results = view(&sim, 1).results;
    let five = results.iter().find(|r| r.line == line("5y")).unwrap();
    assert!(five.size_mm >= 40, "{five:?}");
}

#[test]
fn a_spread_lands_as_its_two_legs_dv01_neutral() {
    let mut sim = opened_at(at(9, 30, 0));
    say(&mut sim, "join 3").unwrap();
    let frozen = row(&sim, 3, "5s10s").mid;
    let pv01 = |sim: &Session, y| {
        let t = Tenor::years(y).unwrap();
        sim.player_book().pv01_table().get(t)
    };
    let short_mm = spread_legs(20, pv01(&sim, 5), pv01(&sim, 10));
    let short_mid = sim.mark_bp(zc(5));
    dealer_posts(&mut sim, 1, 3, "5s10s", Side::Sell, 20);
    let held = |sim: &Session, y| {
        let i = sim.pillar_of(zc(y)).unwrap();
        sim.agents.dealers[0].inventory()[i]
    };
    let before = (held(&sim, 5), held(&sim, 10));
    say(&mut sim, "int #3 5s10s buy 20").unwrap();
    // Long the 10y, short the 5y, at the frozen spread exactly.
    let book = sim.player_book();
    assert_eq!(
        (book.position(zc(5)), book.position(zc(10))),
        (-short_mm, 20)
    );
    let [short, long] = book.trades() else {
        panic!("{:?}", book.trades())
    };
    assert_eq!(long.px.0 - short.px.0, frozen.0);
    assert_eq!(short.px, Bp8((short_mid * 8.0).round() as i64));
    assert_eq!(short.venue, long.venue);
    assert_eq!(
        (held(&sim, 5) - before.0, held(&sim, 10) - before.1),
        (short_mm, -20)
    );
    let lines = crate::debrief::trade_lines(book.trades());
    assert!(lines.len() == 1 && lines[0].is_package(), "{lines:?}");
}

// ---------- dealers ----------

#[test]
fn dealers_join_and_trade_there_on_most_days() {
    let (mut joins, mut interests, mut mm) = (0, 0, 0);
    for seed in 1..=5 {
        let mut sim = session_with(seed, true);
        sim.run_until(at(23, 0, 0), false);
        for r in sim.take_events() {
            match r.event {
                Event::PlatformJoin { .. } => joins += 1,
                Event::PlatformInterest { .. } => interests += 1,
                Event::PlatformTrade { size_mm, .. } => mm += size_mm,
                _ => {}
            }
        }
    }
    println!("{joins} joins, {interests} interests, {mm}mm in 5 days");
    assert!(
        joins > 40 && interests > 10 && mm > 0,
        "{joins} {interests} {mm}"
    );
}

/// What a dealer sees of a dark platform, and so what it does there, does not depend on what the
/// others rest.
#[test]
fn what_the_others_rest_on_a_dark_platform_changes_no_decision() {
    let decisions = |others: &[(u8, Side, i64)]| {
        let mut sim = opened_at(at(8, 30, 0));
        for (d, side, mm) in others {
            dealer_posts(&mut sim, *d, 2, "10y", *side, *mm);
        }
        let seen = sim.platforms_seen(Party::Dealer(3));
        let seen: Vec<PlatformSeen> = seen.into_iter().filter(|p| p.id == 2).collect();
        assert_eq!(seen.len(), 1);
        seen
    };
    let none = decisions(&[]);
    assert_eq!(decisions(&[(1, Side::Buy, 50)]), none);
    assert_eq!(decisions(&[(1, Side::Sell, 50), (2, Side::Sell, 10)]), none);
}

// ---------- journal ----------

#[test]
fn a_session_with_platforms_and_axes_replays_exactly() {
    let mut sim = session_with(42, true);
    for (t, text) in [
        (at(7, 41, 0), "join 1"),
        (at(7, 45, 30), "int 2y buy 25"),
        (at(7, 46, 0), "int 2y buy 40"),
        (at(7, 46, 30), "axe 10y sell 25"),
        (at(7, 47, 0), "pull 2y"),
        (at(8, 26, 0), "decline 2"),
        (at(9, 31, 0), "join 3"),
        (at(9, 31, 10), "int #3 5s10s sell 20"),
        (at(9, 32, 0), "leave 3"),
        (at(9, 32, 1), "join 3"),
    ] {
        sim.run_until(t, false);
        let _ = say(&mut sim, text);
    }
    let end = at(12, 0, 0);
    sim.run_until(end, false);
    let events = sim.take_events();
    let commands = player_commands(&events);
    assert_eq!(commands.len(), 10);
    let again = replay_commands(&mut session_with(42, true), &commands, end).unwrap();
    assert_eq!(hash_events(&again), hash_events(&events));
}

#[test]
fn the_debrief_links_the_interests_to_their_trades() {
    let mut sim = session_with(42, true);
    sim.run_until(at(18, 30, 0), false);
    let events = sim.take_events();
    let d = crate::debrief::Debrief::run(session_with(42, true), &[], at(18, 30, 0)).unwrap();
    d.verify(&events).unwrap();
    let mut filled: Vec<u64> = Vec::new();
    for f in &d.flows {
        if let crate::debrief::FlowOutcome::Auction { trade_ids, .. } = &f.flow.outcome {
            assert!(f.flow.order.is_some());
            filled.extend(trade_ids);
        }
    }
    let of = |e: &Event| match e {
        Event::PlatformTrade { trade_id, .. } => Some(*trade_id),
        _ => None,
    };
    // Every trade had a buyer's and a seller's interest behind it.
    let mut twice: Vec<u64> = events.iter().filter_map(|r| of(&r.event)).collect();
    twice.extend(twice.clone());
    twice.sort();
    filled.sort();
    assert!(!filled.is_empty());
    assert_eq!(filled, twice);
}

// ---------- axes ----------

/// A session at 08:00 with an axe, in a tenor the first dealer holds a lot of.
fn axed(text: &str, inventory_10y: i64) -> Session {
    let mut sim = run_to(at(8, 0, 0));
    let i = sim.pillar_of(zc(10)).unwrap();
    let held = sim.agents.dealers[0].inventory()[i];
    let mm = inventory_10y - held;
    let side = if mm > 0 { Side::Buy } else { Side::Sell };
    sim.agents.on_fill(Party::Dealer(1), i, side, mm.abs());
    say(&mut sim, text).unwrap();
    sim
}

/// Steps until an enquiry waits for the player, for at most a minute.
fn enquiry(sim: &mut Session) -> Option<crate::EnquiryView> {
    for _ in 0..61 {
        if let Some(e) = sim.player_enquiries().first() {
            return Some(*e);
        }
        let next = sim.time().plus(SimTime::SECOND);
        sim.run_until(next, false);
    }
    None
}

#[test]
fn an_axe_is_shown_anonymously_and_taken_down() {
    let mut sim = run_to(at(8, 0, 0));
    for bad in ["axe 10y buy 5", "axe 10y buy 25 @300", "axe 6y buy 25"] {
        assert!(say(&mut sim, bad).is_err(), "{bad}");
    }
    say(&mut sim, "axe 10y buy 25").unwrap();
    let [a] = sim.axes()[..] else { panic!() };
    assert_eq!(
        (a.instr, a.side, a.size_mm, a.px),
        (zc(10), Side::Buy, 25, None)
    );
    assert!(a.mine && a.until == at(8, 30, 0));
    let before = sim.pending_mm(zc(10), Side::Buy, None, false);
    assert_eq!(before, 0, "indicative: it is not an order");
    assert!(sim.player_orders().is_empty());
    assert!(say(&mut sim, "axe 10y sell 25").is_err(), "one by tenor");
    say(&mut sim, "axe 5y sell 25").unwrap();
    // What a dealer sees of it has no name.
    let seen = sim.axes_seen(Party::Dealer(1));
    assert_eq!(seen.len(), 2);
    say(&mut sim, "axe off 1").unwrap();
    assert!(say(&mut sim, "axe off 1").is_err());
    say(&mut sim, "axe 10y sell 25").unwrap();
    sim.run_until(at(8, 30, 0), false);
    let ends: Vec<AxeEnd> = sim
        .take_events()
        .iter()
        .filter_map(|r| match r.event {
            Event::AxeClose { end, .. } => Some(end),
            _ => None,
        })
        .collect();
    assert_eq!(ends.len(), 3);
    assert_eq!(ends[0], AxeEnd::Withdrawn);
    assert!(sim.axes().is_empty());
}

#[test]
fn a_dealer_that_is_long_asks_for_a_price_and_takes_a_good_one() {
    let mut sim = axed("axe 10y buy 40", 120);
    let e = enquiry(&mut sim).expect("it wants to sell");
    assert_eq!((e.instr, e.side, e.px), (zc(10), Side::Buy, None));
    assert!(e.size_mm <= 40 && e.deadline > sim.time());
    assert!(say(&mut sim, "axe deal 1").is_err(), "a price first");
    let i = sim.pillar_of(zc(10)).unwrap();
    let offer = sim.order_book(i).best(Side::Sell).unwrap().0;
    let before = sim.market().fair_bp(i);
    let held = |sim: &Session| -> i64 {
        let dealers = sim.agents.dealers.iter();
        dealers.map(|d| d.inventory()[i]).sum()
    };
    let all = held(&sim);
    sim.take_events();
    say(&mut sim, &format!("axe quote {} {offer}", e.id)).unwrap();
    assert_eq!(sim.player_book().position(zc(10)), e.size_mm);
    let t = &sim.player_book().trades()[0];
    assert_eq!((t.px, t.role), (offer, TradeRole::IdbPassive));
    assert_eq!(held(&sim), all - e.size_mm, "whoever it is");
    assert!((sim.market().fair_bp(i) - before).abs() < 1e-12, "no flow");
    let ends = |e: &Event| {
        matches!(
            e,
            Event::AxeEnquiryClose {
                end: EnquiryEnd::Dealt,
                ..
            }
        )
    };
    assert_eq!(count(&sim.take_events(), ends), 1);
}

#[test]
fn a_price_it_would_not_pay_is_away_and_the_axe_is_gone_for_a_while() {
    let mut sim = axed("axe 10y buy 40", 120);
    let e = enquiry(&mut sim).unwrap();
    let i = sim.pillar_of(zc(10)).unwrap();
    let bid = sim.order_book(i).best(Side::Buy).unwrap().0;
    let low = Bp8(bid.0 - 16);
    say(&mut sim, &format!("axe quote {} {low}", e.id)).unwrap();
    assert!(sim.player_book().trades().is_empty() && sim.axes().is_empty());
    let again = say(&mut sim, "axe 10y buy 40").unwrap_err();
    assert!(again.contains("again at"), "{again}");
    say(&mut sim, "axe 5y buy 40").unwrap();
    let later = sim.time().plus(5 * SimTime::MINUTE);
    sim.run_until(later, false);
    say(&mut sim, "axe 10y buy 40").unwrap();
}

#[test]
fn a_check_of_a_priced_axe_is_dealt_passed_or_missed() {
    let priced = || {
        let sim = run_to(at(8, 0, 0));
        let i = sim.pillar_of(zc(10)).unwrap();
        let offer = sim.order_book(i).best(Side::Sell).unwrap().0;
        (axed(&format!("axe 10y buy 60 @{offer}"), 120), offer)
    };
    let (mut sim, offer) = priced();
    let e = enquiry(&mut sim).unwrap();
    assert_eq!(e.px, Some(offer), "at the price of the axe");
    let quote = say(&mut sim, &format!("axe quote {} {offer}", e.id));
    assert!(quote.unwrap_err().contains("axe deal"));
    say(&mut sim, &format!("axe deal {}", e.id)).unwrap();
    assert_eq!(sim.player_book().position(zc(10)), e.size_mm);
    let left = sim.axes().first().map(|a| a.size_mm);
    assert_eq!(left, Some(60 - e.size_mm).filter(|mm| *mm >= 10));

    let (mut sim, _) = priced();
    let e = enquiry(&mut sim).unwrap();
    say(&mut sim, &format!("axe pass {}", e.id)).unwrap();
    assert!(sim.axes().is_empty() && sim.player_enquiries().is_empty());
    assert!(say(&mut sim, &format!("axe deal {}", e.id)).is_err());

    let (mut sim, _) = priced();
    let e = enquiry(&mut sim).unwrap();
    sim.run_until(e.deadline, false);
    assert!(sim.axes().is_empty() && sim.player_enquiries().is_empty());
    assert!(sim.player_book().trades().is_empty());
}

#[test]
fn no_axe_around_a_print_and_none_is_left_to_one_stopped_out() {
    let mut sim = run_to(at(10, 58, 30));
    say(&mut sim, "axe 10y buy 25").unwrap();
    sim.run_until(at(10, 59, 0), false);
    assert!(sim.axes().is_empty());
    let e = say(&mut sim, "axe 10y buy 25").unwrap_err();
    assert!(e.contains("print"), "{e}");
    let mut sim = run_to(at(8, 0, 0));
    say(&mut sim, "axe 10y buy 25").unwrap();
    sim.limits.evaluate(&[0.0; 6], 0.0, -1e9);
    sim.cancel_all_of_player();
    assert!(sim.axes().is_empty());
    assert!(say(&mut sim, "axe 10y buy 25").is_err(), "reduce-only");
}
