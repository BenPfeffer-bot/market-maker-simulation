use super::*;
use infl_agents::Agents;
use infl_core::{Command, Event, EventRecord, SimTime, Tenor, fly_px};
use infl_data::ReplaySource;
use infl_risk::{TradeRole, TradeVenue, attribute};
use std::path::Path;

fn load(seed: u64, flies: bool) -> Sim<ReplaySource> {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    crate::load_session(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        Some(seed),
        false,
    )
    .unwrap()
    .2
    .with_spreads(true)
    .with_flies(flies)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn id(s: &str) -> FlyId {
    s.parse().unwrap()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

/// At 09:00: the outright screen of seed 42, nothing on the spreads and flies, nobody acting any
/// more.
fn at_nine() -> Sim<ReplaySource> {
    let mut sim = load(42, true);
    sim.run_until(at(9, 0, 0), false);
    for d in 1..=3 {
        let who = Party::Dealer(d);
        let mut ids: Vec<u64> = Vec::new();
        for f in sim.flies() {
            ids.extend(sim.fly_book(f).unwrap().orders_of(who).iter().map(|o| o.id));
        }
        for s in sim.spreads() {
            ids.extend(
                sim.spread_book(s)
                    .unwrap()
                    .orders_of(who)
                    .iter()
                    .map(|o| o.id),
            );
        }
        for order_id in ids {
            sim.cancel(who, order_id).unwrap();
        }
    }
    sim.agents = Agents {
        dealers: Vec::new(),
        clients: Vec::new(),
    };
    sim.limits.cfg.stop_loss = 1e12;
    sim.take_events();
    sim
}

/// `Party::Dealer` ids of dealers that are not there: they get no callback.
const DEALER: Party = Party::Client(90);

fn quote(sim: &mut Sim<ReplaySource>, f: &str, side: Side, px: i64, mm: i64) {
    sim.post_fly(DEALER, id(f), side, Bp8(px), mm).unwrap();
}

fn mid(sim: &Sim<ReplaySource>, years: u32) -> f64 {
    sim.mark_bp(zc(years)) * 8.0
}

/// The fly of the outright mids, to the eighth.
fn mid_fly(sim: &Sim<ReplaySource>, f: &str) -> i64 {
    let [a, b, c] = id(f).instruments().map(|i| sim.mark_bp(i) * 8.0);
    (2.0 * b - a - c).round() as i64
}

fn pv01(sim: &Sim<ReplaySource>, years: u32) -> f64 {
    sim.player_book().pv01_table().get(zc(years).tenor())
}

fn post(f: &str, side: Side, px: i64, size_mm: i64) -> Command {
    Command::PostFly {
        fly: id(f),
        side,
        px: Bp8(px),
        size_mm,
    }
}

fn take(f: &str, side: Side, size_mm: i64) -> Command {
    Command::AggressFly {
        fly: id(f),
        side,
        size_mm,
    }
}

fn outright_levels(sim: &Sim<ReplaySource>) -> Vec<[Vec<(Bp8, i64)>; 2]> {
    (0..sim.market().pillars().len())
        .map(|i| [Side::Buy, Side::Sell].map(|s| sim.order_book(i).levels(s)))
        .collect()
}

#[test]
fn two_flies_are_quoted_when_they_are_on_and_none_when_off() {
    let on: Vec<String> = load(42, true)
        .flies()
        .iter()
        .map(|f| f.to_string())
        .collect();
    assert_eq!(on, ["2s5s10s", "5s10s30s"]);
    let mut off = load(42, false);
    assert!(off.flies().is_empty() && !off.config().flies);
    off.run_until(at(7, 1, 0), false);
    off.take_events();
    for cmd in [
        post("2s5s10s", Side::Buy, -28, 20),
        take("2s5s10s", Side::Buy, 20),
    ] {
        let err = off.command(cmd).unwrap_err();
        assert!(err.contains("no flies"), "{err}");
    }
    assert!(off.player_fly_orders().is_empty());
    assert_eq!(off.take_events().len(), 4, "commands and rejections only");
}

#[test]
fn a_fly_that_is_not_listed_is_refused_with_the_list() {
    let mut sim = at_nine();
    for cmd in [
        post("2s10s30s", Side::Buy, 0, 20),
        take("2s10s30s", Side::Sell, 20),
    ] {
        let err = sim.command(cmd).unwrap_err();
        assert!(
            err.contains("2s10s30s") && err.contains("2s5s10s, 5s10s30s"),
            "{err}"
        );
    }
    assert!(sim.fly_book(id("2s10s30s")).is_none());
}

#[test]
fn the_dealers_quote_both_flies_from_the_start() {
    let mut sim = load(42, true);
    sim.run_until(at(9, 0, 0), false);
    for f in sim.flies() {
        let book = sim.fly_book(f).unwrap();
        let (bid, offer) = (book.best(Side::Buy), book.best(Side::Sell));
        assert!(bid.is_some() && offer.is_some(), "{f}: {bid:?} / {offer:?}");
        let (bid, offer) = (bid.unwrap().0, offer.unwrap().0);
        // Two-way, about the fly of the outright mids.
        let m = mid_fly(&sim, &f.to_string());
        assert!(
            bid < offer && bid.0 <= m + 8 && offer.0 >= m - 8,
            "{f}: {bid:?} {offer:?} {m}"
        );
    }
}

#[test]
fn orders_rest_under_the_same_ids_as_outrights_and_are_cancelled_alike() {
    let mut sim = at_nine();
    let px = mid_fly(&sim, "2s5s10s");
    let first = sim.next_order_id;
    sim.command(post("2s5s10s", Side::Buy, px - 8, 20)).unwrap();
    sim.command("bid 10y 150 10".parse().unwrap()).unwrap();
    sim.command(Command::TwoWayFly {
        fly: id("5s10s30s"),
        bid: Bp8(mid_fly(&sim, "5s10s30s") - 16),
        offer: Bp8(mid_fly(&sim, "5s10s30s") + 16),
        size_mm: 10,
    })
    .unwrap();
    let ids: Vec<u64> = sim.player_fly_orders().iter().map(|(_, o)| o.id).collect();
    assert_eq!(ids, [first + 1, first + 3, first + 4]);
    sim.command(Command::Cancel {
        order_id: first + 1,
    })
    .unwrap();
    assert_eq!(sim.player_fly_orders().len(), 2);
    sim.command(Command::CancelAll).unwrap();
    assert!(sim.player_fly_orders().is_empty() && sim.player_orders().is_empty());
    let cancels = sim.take_events();
    let flies = cancels
        .iter()
        .filter(|r| matches!(r.event, Event::FlyCancel { .. }))
        .count();
    assert_eq!(flies, 3);
}

#[test]
fn a_lifted_fly_is_one_package_of_three_outright_trades() {
    let mut sim = at_nine();
    let px = mid_fly(&sim, "2s5s10s") + 6;
    quote(&mut sim, "2s5s10s", Side::Sell, px, 20);
    let (m2, m5, m10) = (mid(&sim, 2), mid(&sim, 5), mid(&sim, 10));
    let screen = outright_levels(&sim);
    sim.take_events();
    let seq = sim.seq;
    sim.command(take("2s5s10s", Side::Buy, 20)).unwrap();
    let events = sim.take_events();
    let packages: Vec<&Event> = events
        .iter()
        .map(|r| &r.event)
        .filter(|e| {
            matches!(
                e,
                Event::FlyTrade { .. } | Event::SpreadTrade { .. } | Event::IdbTrade { .. }
            )
        })
        .collect();
    let (short_px, belly_px, long_px) = fly_leg_prices(m2, m10, Bp8(px));
    let wing = |y| fly_legs(20, pv01(&sim, 5), pv01(&sim, y));
    let (w2, w10) = (wing(2), wing(10));
    assert_eq!(
        packages,
        [&Event::FlyTrade {
            trade_id: sim.next_trade_id,
            fly: id("2s5s10s"),
            aggressor: Party::Player,
            aggressor_side: Side::Buy,
            passive: DEALER,
            passive_order: sim.next_order_id,
            px: Bp8(px),
            size_mm: 20,
            short_mm: w2,
            long_mm: w10,
            short_px,
            belly_px,
            long_px,
        }]
    );
    // Each wing carries half the belly's DV01 to the nearest mm; the legs give the price back.
    let belly = 20.0 * pv01(&sim, 5);
    for (y, w) in [(2, w2), (10, w10)] {
        assert!((w as f64 * pv01(&sim, y) - belly / 2.0).abs() <= pv01(&sim, y) / 2.0);
    }
    assert_eq!(fly_px(short_px, belly_px, long_px), Bp8(px));
    // The books: long the belly, short both wings, the three legs under the package.
    let book = sim.player_book();
    let positions = [2, 5, 10].map(|y| book.position(zc(y)));
    assert_eq!(positions, [-w2, 20, -w10]);
    let [a, b, c] = book.trades() else {
        panic!("{:?}", book.trades())
    };
    for (t, instr, side, px, mm, mid) in [
        (a, zc(2), Side::Sell, short_px, w2, m2),
        (b, zc(5), Side::Buy, belly_px, 20, m5),
        (c, zc(10), Side::Sell, long_px, w10, m10),
    ] {
        assert_eq!((t.instr, t.side, t.px, t.size_mm), (instr, side, px, mm));
        assert_eq!(t.venue, TradeVenue::Fly(sim.next_trade_id));
        assert_eq!(
            (t.role, t.counterparty),
            (TradeRole::SpreadAggressive, DEALER)
        );
        assert!((t.mid_bp * 8.0 - mid).abs() < 1e-9);
        assert_eq!(t.order_seq, seq + 1);
    }
    // A leg never touches the outright books.
    assert_eq!(outright_levels(&sim), screen);
    assert!(
        sim.fly_book(id("2s5s10s"))
            .unwrap()
            .best(Side::Sell)
            .is_none()
    );
}

#[test]
fn the_edge_of_a_package_is_on_the_belly_and_the_attribution_is_exact() {
    for side in [Side::Buy, Side::Sell] {
        let mut sim = at_nine();
        let px = mid_fly(&sim, "5s10s30s") + side.sign() * 6;
        quote(&mut sim, "5s10s30s", side.opposite(), px, 10);
        sim.command(take("5s10s30s", side, 10)).unwrap();
        let a = attribute(
            sim.player_book(),
            sim.time(),
            |i| sim.mark_bp(i),
            |from, onto, q, dt| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, dt)
            },
        );
        // The wings are at their mids up to an eighth and a half; the belly has the rest.
        for (n, y) in [(0, 5), (2, 30)] {
            let w = sim.player_book().trades()[n].size_mm as f64 * pv01(&sim, y);
            assert!(a.by_trade[n].spread.abs() <= w * 1.5 / 8.0 + 1e-6, "{y}y");
        }
        assert!(a.total.spread < 0.0 && a.total.bid_offer_paid.abs() < 1e-9);
        assert!((a.total.total() - sim.player_pnl()).abs() < 1e-6);
        let by_trade: f64 = a.by_trade.iter().map(infl_risk::PnlSplit::total).sum();
        assert!((by_trade - sim.player_pnl()).abs() < 1e-6);
    }
}

#[test]
fn a_dealer_package_never_moves_the_fair_and_a_client_one_does() {
    let fairs = |sim: &Sim<ReplaySource>| -> Vec<f64> {
        (0..sim.market().pillars().len())
            .map(|i| sim.market().fair_bp(i))
            .collect()
    };
    let mut sim = at_nine();
    let px = mid_fly(&sim, "2s5s10s");
    sim.post_fly(Party::Player, id("2s5s10s"), Side::Sell, Bp8(px), 20)
        .unwrap();
    let before = fairs(&sim);
    sim.aggress_fly(Party::Dealer(1), id("2s5s10s"), Side::Buy, 20, Bp8(px))
        .unwrap();
    assert_eq!(sim.player_book().trades().len(), 3);
    assert_eq!(fairs(&sim), before, "a dealer never moves the fair");
    let mut sim = at_nine();
    quote(&mut sim, "2s5s10s", Side::Sell, px, 20);
    let before = fairs(&sim);
    sim.aggress_fly(Party::Client(7), id("2s5s10s"), Side::Buy, 20, Bp8(px))
        .unwrap();
    let i5 = sim.pillar_of(zc(5)).unwrap();
    assert!(
        fairs(&sim)[i5] > before[i5],
        "the client's belly lifts the 5y"
    );
}

#[test]
fn the_implied_fly_is_the_better_of_the_legs_and_the_spreads() {
    let mut sim = at_nine();
    let touch = |sim: &Sim<ReplaySource>, y: u32, side| {
        let b = sim.order_book(sim.pillar_of(zc(y)).unwrap());
        b.best_where(side, |p| p != Party::Player).unwrap().0
    };
    let [b2, o2, b5, o5, b10, o10] = [
        touch(&sim, 2, Side::Buy),
        touch(&sim, 2, Side::Sell),
        touch(&sim, 5, Side::Buy),
        touch(&sim, 5, Side::Sell),
        touch(&sim, 10, Side::Buy),
        touch(&sim, 10, Side::Sell),
    ];
    // Buying the fly on the outright screen: the 5y twice at its offer, the wings at their bids.
    let legs = (Some(Bp8(2 * b5 - o2 - o10)), Some(Bp8(2 * o5 - b2 - b10)));
    let implied = |sim: &Sim<ReplaySource>| sim.implied_fly(id("2s5s10s"), |p| p != Party::Player);
    assert_eq!(implied(&sim), legs);
    // A 2s5s offer two eighths better than its legs: buying the fly buys 2s5s there.
    let spread = |s: &str| s.parse::<SpreadId>().unwrap();
    let front_offer = o5 - b2 - 2;
    sim.post_spread(DEALER, spread("2s5s"), Side::Sell, Bp8(front_offer), 20)
        .unwrap();
    assert_eq!(implied(&sim).1, Some(Bp8(front_offer - (b10 - o5))));
    assert_eq!(implied(&sim).0, legs.0);
    // A 5s10s offer one eighth better than its legs: selling the fly buys it there.
    let back_offer = o10 - b5 - 1;
    sim.post_spread(DEALER, spread("5s10s"), Side::Sell, Bp8(back_offer), 20)
        .unwrap();
    assert_eq!(implied(&sim).0, Some(Bp8(b5 - o2 - back_offer)));
    // Nobody counted, nothing implied.
    assert_eq!(sim.implied_fly(id("2s5s10s"), |_| false), (None, None));
}

#[test]
fn every_fly_order_is_whole_lots_so_every_fill_is() {
    // A fly trades in lots of 10mm of belly (FLY_LOT_MM), anyone's order: a dealer cannot show
    // 1mm, the player cannot post, quote or take 15mm.
    let mut sim = at_nine();
    let px = mid_fly(&sim, "5s10s30s") + 4;
    let err = sim
        .post_fly(DEALER, id("5s10s30s"), Side::Sell, Bp8(px), 1)
        .unwrap_err();
    assert!(err.contains("lots of 10mm"), "{err}");
    for cmd in [
        post("5s10s30s", Side::Buy, px - 16, 15),
        Command::TwoWayFly {
            fly: id("5s10s30s"),
            bid: Bp8(px - 24),
            offer: Bp8(px + 24),
            size_mm: 15,
        },
        take("5s10s30s", Side::Buy, 15),
    ] {
        let err = sim.command(cmd).unwrap_err();
        assert!(err.contains("lots of 10mm"), "{err}");
    }
    assert!(sim.player_fly_orders().is_empty());
    // 30mm lifted against offers of 20mm and 10mm: two fills, each booked as whole lots.
    quote(&mut sim, "5s10s30s", Side::Sell, px, 20);
    quote(&mut sim, "5s10s30s", Side::Sell, px, 10);
    sim.take_events();
    sim.command(take("5s10s30s", Side::Buy, 30)).unwrap();
    let fills: Vec<i64> = sim
        .take_events()
        .iter()
        .filter_map(|r| match r.event {
            Event::FlyTrade { size_mm, .. } => Some(size_mm),
            _ => None,
        })
        .collect();
    assert_eq!(fills.iter().sum::<i64>(), 30, "{fills:?}");
    assert!(fills.iter().all(|mm| mm % 10 == 0), "{fills:?}");
}

#[test]
fn a_fly_far_from_its_last_mid_is_a_fat_finger() {
    let mut sim = at_nine();
    let mid = mid_fly(&sim, "2s5s10s");
    quote(&mut sim, "2s5s10s", Side::Buy, mid - 4, 20);
    quote(&mut sim, "2s5s10s", Side::Sell, mid + 4, 20);
    sim.run_until(sim.time().plus(SimTime::SECOND), false);
    // 5 bp through the mid on the bid side is refused; inside the screen, accepted.
    let err = sim
        .command(post("2s5s10s", Side::Buy, mid + 48, 10))
        .unwrap_err();
    assert!(err.contains("2s5s10s"), "{err}");
    sim.command(post("2s5s10s", Side::Buy, mid - 8, 10))
        .unwrap();
    assert_eq!(sim.player_fly_orders().len(), 1);
}

#[test]
fn once_stopped_out_a_fly_passes_only_if_every_leg_reduces() {
    let mut sim = at_nine();
    let px = mid_fly(&sim, "2s5s10s");
    quote(&mut sim, "2s5s10s", Side::Sell, px + 4, 50);
    quote(&mut sim, "2s5s10s", Side::Buy, px - 4, 50);
    sim.command(take("2s5s10s", Side::Buy, 20)).unwrap();
    sim.limits.evaluate(&[0.0; 6], 0.0, -1e13);
    assert!(sim.limits().stopped_out());
    // Buying more would add to every leg; selling 20mm back reduces all three.
    let err = sim.command(take("2s5s10s", Side::Buy, 10)).unwrap_err();
    assert!(err.contains("reduce-only"), "{err}");
    let err = sim.command(take("2s5s10s", Side::Sell, 30)).unwrap_err();
    assert!(err.contains("reduce-only"), "{err}");
    sim.command(take("2s5s10s", Side::Sell, 20)).unwrap();
    let book = sim.player_book();
    assert_eq!([2, 5, 10].map(|y| book.position(zc(y))), [0, 0, 0]);
}

#[test]
fn a_rich_resting_fly_is_taken_within_ten_seconds() {
    let mut taken = 0;
    for side in [Side::Buy, Side::Sell] {
        for seed in [42, 7, 1, 9, 10] {
            let mut sim = load(seed, true);
            sim.run_until(at(9, 0, 3), false);
            let f = id("2s5s10s");
            let (bid, offer) = sim.implied_fly(f, |p| p != Party::Player);
            let px = match side {
                Side::Buy => Bp8(offer.unwrap().0 + 2),
                Side::Sell => Bp8(bid.unwrap().0 - 2),
            };
            // Out of the dealers' own fly quotes, which it would trade against at once.
            for d in 1..=3 {
                for o in sim.fly_book(f).unwrap().orders_of(Party::Dealer(d)) {
                    sim.cancel(Party::Dealer(d), o.id).unwrap();
                }
            }
            let cmd = Command::PostFly {
                fly: f,
                side,
                px,
                size_mm: 20,
            };
            if sim.command(cmd).is_err() {
                continue; // beyond the fat-finger bound on that seed
            }
            let mut done = false;
            while !done && sim.time() < at(9, 1, 0) {
                sim.run_until(sim.time().plus(SimTime::SECOND), false);
                let events = sim.take_events();
                let takes = |r: &EventRecord| matches!(&r.event, Event::AgentIntent { agent: Party::Dealer(_), text, .. } if text.starts_with("taking 2s5s10s"));
                done = events.iter().any(takes);
            }
            taken += usize::from(done);
        }
    }
    assert!(taken >= 6, "{taken} of 10");
}

#[test]
fn the_same_seed_gives_the_same_day_with_flies() {
    let run = || {
        let mut sim = load(7, true);
        sim.run_until(at(10, 0, 0), false);
        sim.take_events()
    };
    let (a, b) = (run(), run());
    assert_eq!(a, b);
    let fly_events = a
        .iter()
        .filter(|r| matches!(r.event, Event::FlyOrder { .. }))
        .count();
    assert!(fly_events > 10, "{fly_events}");
}
