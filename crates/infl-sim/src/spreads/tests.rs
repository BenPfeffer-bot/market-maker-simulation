use super::*;
use infl_agents::{Action, Agents};
use infl_core::{Command, Event, EventRecord, Instrument, SimTime, Tenor, leg_prices, spread_legs};
use infl_data::ReplaySource;
use infl_risk::{TradeRole, TradeVenue, attribute};
use std::collections::BTreeMap;
use std::path::Path;

fn load(seed: u64, spreads: bool) -> Sim<ReplaySource> {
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
    .with_spreads(spreads)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn id(s: &str) -> SpreadId {
    s.parse().unwrap()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

/// At 09:00: the outright screen of seed 42, nothing on the spreads, nobody acting any more.
fn at_nine() -> Sim<ReplaySource> {
    let mut sim = load(42, true);
    sim.run_until(at(9, 0, 0), false);
    clear(&mut sim);
    sim.agents = Agents {
        dealers: Vec::new(),
        clients: Vec::new(),
    };
    sim.limits.cfg.stop_loss = 1e12;
    sim.take_events();
    sim
}

/// The dealers pull their spread quotes.
fn clear(sim: &mut Sim<ReplaySource>) {
    for s in sim.spreads() {
        for d in 1..=3 {
            for o in sim.spread_book(s).unwrap().orders_of(Party::Dealer(d)) {
                sim.cancel(Party::Dealer(d), o.id).unwrap();
            }
        }
    }
}

/// `Party::Dealer` ids of dealers that are not there: they get no callback.
const DEALER: Party = Party::Client(90);
const OTHER: Party = Party::Client(91);

fn quote(sim: &mut Sim<ReplaySource>, s: &str, side: Side, px: i64, mm: i64) {
    sim.post_spread(DEALER, id(s), side, Bp8(px), mm).unwrap();
}

fn mid(sim: &Sim<ReplaySource>, years: u32) -> f64 {
    sim.mark_bp(zc(years)) * 8.0
}

/// The spread of the outright mids, to the eighth.
fn mid_spread(sim: &Sim<ReplaySource>, s: &str) -> i64 {
    let s = id(s);
    let m = |i| sim.mark_bp(i) * 8.0;
    (m(s.long_leg()) - m(s.short_leg())).round() as i64
}

fn pv01(sim: &Sim<ReplaySource>, years: u32) -> f64 {
    sim.player_book().pv01_table().get(zc(years).tenor())
}

fn short_mm(sim: &Sim<ReplaySource>, s: &str, mm: i64) -> i64 {
    let s = id(s);
    let p = |t| sim.player_book().pv01_table().get(t);
    spread_legs(mm, p(s.short()), p(s.long()))
}

fn post(s: &str, side: Side, px: i64, size_mm: i64) -> Command {
    Command::PostSpread {
        spread: id(s),
        side,
        px: Bp8(px),
        size_mm,
    }
}

fn take(s: &str, side: Side, size_mm: i64) -> Command {
    Command::AggressSpread {
        spread: id(s),
        side,
        size_mm,
    }
}

fn fairs(sim: &Sim<ReplaySource>) -> Vec<f64> {
    (0..sim.pillars().len())
        .map(|i| sim.market().fair_bp(i))
        .collect()
}

/// What flows of (years, EUR/bp) do to every pillar at once, bp.
fn kernels(sim: &Sim<ReplaySource>, flows: &[(u32, f64)]) -> Vec<f64> {
    sim.pillars()
        .iter()
        .map(|t| {
            flows
                .iter()
                .map(|(y, q)| sim.impact_params().cross_bp(zc(*y).tenor(), *t, *q, 0))
                .sum()
        })
        .collect()
}

#[track_caller]
fn assert_moved(sim: &Sim<ReplaySource>, before: &[f64], want: &[f64]) {
    for (i, t) in sim.pillars().iter().enumerate() {
        let got = sim.market().fair_bp(i) - before[i];
        assert!((got - want[i]).abs() < 1e-9, "{t}: {got} vs {}", want[i]);
    }
}

fn outright_levels(sim: &Sim<ReplaySource>) -> Vec<[Vec<(Bp8, i64)>; 2]> {
    let levels = |i| [Side::Buy, Side::Sell].map(|s| sim.order_book(i).levels(s));
    (0..sim.pillars().len()).map(levels).collect()
}

// ---------- listing ----------

#[test]
fn four_spreads_are_quoted_when_they_are_on_and_none_when_off() {
    let on: Vec<String> = load(42, true)
        .spreads()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(on, ["2s5s", "2s10s", "5s10s", "10s30s"]);
    let mut off = load(42, false);
    assert!(off.spreads().is_empty());
    off.run_until(at(7, 1, 0), false);
    off.take_events();
    for cmd in [
        post("5s10s", Side::Buy, 68, 25),
        take("5s10s", Side::Buy, 25),
    ] {
        let err = off.command(cmd).unwrap_err();
        assert!(err.contains("no spreads"), "{err}");
    }
    assert!(off.player_spread_orders().is_empty());
    let events = off.take_events();
    assert_eq!(events.len(), 4, "commands and rejections only");
}

#[test]
fn a_spread_that_is_not_listed_is_refused_with_the_list() {
    let mut sim = at_nine();
    for cmd in [
        post("5s30s", Side::Buy, 68, 25),
        take("5s30s", Side::Buy, 25),
        Command::TwoWaySpread {
            spread: id("5s30s"),
            bid: Bp8(0),
            offer: Bp8(8),
            size_mm: 1,
        },
    ] {
        let err = sim.command(cmd).unwrap_err();
        assert!(
            err.contains("5s30s") && err.contains("2s5s, 2s10s, 5s10s, 10s30s"),
            "{err}"
        );
    }
    assert!(sim.spread_book(id("5s30s")).is_none());
}

// ---------- orders ----------

#[test]
fn orders_rest_under_the_same_ids_as_outrights_and_are_cancelled_alike() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    let first = sim.next_order_id;
    sim.command(post("5s10s", Side::Buy, px - 8, 25)).unwrap();
    sim.command("bid 10y 150 10".parse().unwrap()).unwrap();
    sim.command(Command::TwoWaySpread {
        spread: id("10s30s"),
        bid: Bp8(mid_spread(&sim, "10s30s") - 16),
        offer: Bp8(mid_spread(&sim, "10s30s") + 16),
        size_mm: 5,
    })
    .unwrap();
    let ids = |sim: &Sim<ReplaySource>| -> Vec<u64> {
        let mut ids: Vec<u64> = sim
            .player_spread_orders()
            .iter()
            .map(|(_, o)| o.id)
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(ids(&sim), [first + 1, first + 3, first + 4]);
    assert_eq!(sim.player_orders().len(), 1, "the outright ones only");
    let (spread, o) = sim.player_spread_orders()[0].clone();
    assert_eq!((spread, o.px, o.size_mm), (id("5s10s"), Bp8(px - 8), 25));
    let orders = |events: &[EventRecord]| {
        events
            .iter()
            .filter_map(|r| match r.event {
                Event::SpreadOrder {
                    order_id,
                    by: Party::Player,
                    ..
                } => Some(order_id),
                _ => None,
            })
            .collect::<Vec<u64>>()
    };
    assert_eq!(orders(&sim.take_events()), ids(&sim));
    // By id, by its owner only, then all of them.
    let of_a_dealer = first + 5;
    quote(&mut sim, "2s5s", Side::Sell, 400, 25);
    let err = sim
        .command(Command::Cancel {
            order_id: of_a_dealer,
        })
        .unwrap_err();
    assert!(err.contains("not yours"), "{err}");
    sim.command(Command::Cancel {
        order_id: first + 1,
    })
    .unwrap();
    assert_eq!(ids(&sim), [first + 3, first + 4]);
    assert!(
        sim.command(Command::Cancel {
            order_id: first + 1
        })
        .is_err()
    );
    sim.command(Command::CancelAll).unwrap();
    assert!(ids(&sim).is_empty() && sim.player_orders().is_empty());
    let cancels =
        |f: fn(&Event) -> bool, e: &[EventRecord]| e.iter().filter(|r| f(&r.event)).count();
    let events = sim.take_events();
    assert_eq!(
        cancels(|e| matches!(e, Event::SpreadCancel { .. }), &events),
        3
    );
    assert_eq!(
        cancels(|e| matches!(e, Event::IdbCancel { .. }), &events),
        1
    );
    assert!(sim.player_book().trades().is_empty());
    assert_eq!(
        sim.spread_book(id("2s5s")).unwrap().best(Side::Sell),
        Some((Bp8(400), 25))
    );
}

// ---------- packages ----------

#[test]
fn a_lifted_spread_is_one_package_of_two_outright_trades() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s") + 6;
    quote(&mut sim, "5s10s", Side::Sell, px, 25);
    let (m5, m10) = (mid(&sim, 5), mid(&sim, 10));
    let (f5, f10) = (
        sim.market().fair_bp(sim.pillar_of(zc(5)).unwrap()),
        sim.market().fair_bp(sim.pillar_of(zc(10)).unwrap()),
    );
    let screen = outright_levels(&sim);
    sim.take_events();
    let seq = sim.seq;
    sim.command(take("5s10s", Side::Buy, 25)).unwrap();
    let events = sim.take_events();
    let packages: Vec<&Event> = events
        .iter()
        .map(|r| &r.event)
        .filter(|e| matches!(e, Event::SpreadTrade { .. } | Event::IdbTrade { .. }))
        .collect();
    let (short_px, long_px) = leg_prices(m5, Bp8(px));
    let shorts = short_mm(&sim, "5s10s", 25);
    assert_eq!(
        packages,
        [&Event::SpreadTrade {
            trade_id: sim.next_trade_id,
            spread: id("5s10s"),
            aggressor: Party::Player,
            aggressor_side: Side::Buy,
            passive: DEALER,
            passive_order: sim.next_order_id,
            px: Bp8(px),
            size_mm: 25,
            short_mm: shorts,
            short_px,
            long_px,
        }]
    );
    // DV01-neutral to the nearest mm, and the prices differ by the spread.
    assert!(pv01(&sim, 5) * 0.5 >= (pv01(&sim, 5) * shorts as f64 - pv01(&sim, 10) * 25.0).abs());
    assert_eq!(long_px.0 - short_px.0, px);
    // The books: short 5y, long 10y, both legs under the package.
    let book = sim.player_book();
    assert_eq!((book.position(zc(5)), book.position(zc(10))), (-shorts, 25));
    let [a, b] = book.trades() else {
        panic!("{:?}", book.trades())
    };
    for (t, instr, side, px, mm, mid, fair) in [
        (a, zc(5), Side::Sell, short_px, shorts, m5, f5),
        (b, zc(10), Side::Buy, long_px, 25, m10, f10),
    ] {
        assert_eq!((t.instr, t.side, t.px, t.size_mm), (instr, side, px, mm));
        assert_eq!(t.venue, TradeVenue::Spread(sim.next_trade_id));
        assert_eq!(
            (t.role, t.counterparty),
            (TradeRole::SpreadAggressive, DEALER)
        );
        assert!((t.mid_bp * 8.0 - mid).abs() < 1e-9 && (t.fair_bp - fair).abs() < 1e-9);
        // Just before the command was journaled there was `seq`, the command itself is one.
        assert_eq!(t.order_seq, seq + 1);
        let dv01 = t.side.sign() as f64 * mm as f64 * book.pv01_table().get(instr.tenor());
        assert!((t.impact_dv01 - dv01).abs() < 1e-9);
    }
    // A leg never touches the outright books.
    assert_eq!(outright_levels(&sim), screen);
    assert!(
        sim.spread_book(id("5s10s"))
            .unwrap()
            .best(Side::Sell)
            .is_none()
    );
}

#[test]
fn the_edge_of_a_package_is_on_the_long_leg_and_the_attribution_is_exact() {
    for side in [Side::Buy, Side::Sell] {
        let mut sim = at_nine();
        let px = mid_spread(&sim, "10s30s") + side.sign() * 6;
        quote(&mut sim, "10s30s", side.opposite(), px, 10);
        let (m10, m30) = (mid(&sim, 10), mid(&sim, 30));
        sim.command(take("10s30s", side, 10)).unwrap();
        let a = attribute(
            sim.player_book(),
            sim.time(),
            |i| sim.mark_bp(i),
            |from, onto, q, dt| {
                sim.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, dt)
            },
        );
        // The short leg is at its mid up to half an eighth, the long leg has the rest.
        let w30 = side.sign() as f64 * 10.0 * pv01(&sim, 30);
        let long = w30 * (m30 - (m10.round() + px as f64)) / 8.0;
        assert!((a.by_trade[1].spread - long).abs() < 1e-6);
        let shorts = short_mm(&sim, "10s30s", 10) as f64 * pv01(&sim, 10);
        assert!(a.by_trade[0].spread.abs() <= shorts / 16.0 + 1e-6);
        assert!(a.total.spread < 0.0 && a.total.bid_offer_paid.abs() < 1e-9);
        assert!((a.total.total() - sim.player_pnl()).abs() < 1e-6);
        let by_trade: f64 = a.by_trade.iter().map(infl_risk::PnlSplit::total).sum();
        assert!((by_trade - sim.player_pnl()).abs() < 1e-6);
    }
}

#[test]
fn a_one_sided_short_leg_is_priced_at_its_last_mid() {
    let mut sim = at_nine();
    let m5 = mid(&sim, 5);
    let i = sim.pillar_of(zc(5)).unwrap();
    for d in 1..=3 {
        for o in sim.books[i].orders_of(Party::Dealer(d)) {
            if o.side == Side::Buy {
                sim.books[i].cancel(o.id);
            }
        }
    }
    // The player's own bid does not make a mid.
    sim.command("bid 5y 150 10".parse().unwrap()).unwrap();
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, px, 25);
    sim.command(take("5s10s", Side::Buy, 25)).unwrap();
    assert_eq!(sim.player_book().trades()[0].px, leg_prices(m5, Bp8(px)).0);
}

#[test]
fn the_fills_of_one_order_share_one_reference() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "2s10s");
    for k in 0..3 {
        quote(&mut sim, "2s10s", Side::Sell, px + k, 10);
    }
    let before = fairs(&sim);
    // A crossing limit sweeps the three levels, then rests.
    sim.command(post("2s10s", Side::Buy, px + 2, 40)).unwrap();
    let trades = sim.player_book().trades();
    assert_eq!(trades.len(), 6);
    for t in trades {
        assert_eq!(t.order_seq, trades[0].order_seq);
        let same = trades.iter().find(|o| o.instr == t.instr).unwrap();
        assert!((t.mid_bp - same.mid_bp).abs() < 1e-12 && (t.fair_bp - same.fair_bp).abs() < 1e-12);
    }
    let ids: Vec<TradeVenue> = trades.iter().map(|t| t.venue).collect();
    assert!(ids.chunks(2).all(|c| c[0] == c[1]) && ids[0] != ids[2]);
    let left: Vec<i64> = sim
        .player_spread_orders()
        .iter()
        .map(|(_, o)| o.size_mm)
        .collect();
    assert_eq!(left, [10]);
    // Once, leg by leg, for the whole order.
    let shorts = 3 * short_mm(&sim, "2s10s", 10);
    let flows = [
        (2, -(shorts as f64) * pv01(&sim, 2)),
        (10, 30.0 * pv01(&sim, 10)),
    ];
    let want = kernels(&sim, &flows);
    assert!(want.iter().any(|w| w.abs() > 0.01));
    assert_moved(&sim, &before, &want);
}

// ---------- impact ----------

#[test]
fn a_client_moves_the_fair_by_both_legs_and_a_dealer_never() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, px, 50);
    let before = fairs(&sim);
    sim.aggress_spread(Party::Client(7), id("5s10s"), Side::Buy, 25, Bp8(px))
        .unwrap();
    let shorts = short_mm(&sim, "5s10s", 25) as f64;
    let flows = [(5, -shorts * pv01(&sim, 5)), (10, 25.0 * pv01(&sim, 10))];
    let want = kernels(&sim, &flows);
    assert_moved(&sim, &before, &want);

    // Dealers pass risk on: real ones, so that their books take the legs.
    let mut sim = load(42, true);
    sim.run_until(at(9, 0, 0), false);
    clear(&mut sim);
    sim.post_spread(Party::Dealer(1), id("5s10s"), Side::Sell, Bp8(px), 25)
        .unwrap();
    let inventory = |sim: &Sim<ReplaySource>, d: usize, years: u32| {
        sim.agents.dealers[d - 1].inventory()[sim.pillar_of(zc(years)).unwrap()]
    };
    let held = |sim: &Sim<ReplaySource>| {
        [(1, 5), (1, 10), (2, 5), (2, 10)].map(|(d, y)| inventory(sim, d, y))
    };
    let (before, was) = (fairs(&sim), held(&sim));
    sim.aggress_spread(Party::Dealer(2), id("5s10s"), Side::Buy, 25, Bp8(px))
        .unwrap();
    assert_moved(&sim, &before, &vec![0.0; before.len()]);
    let now = held(&sim);
    let changes: Vec<i64> = now.iter().zip(was).map(|(a, b)| a - b).collect();
    let s = short_mm(&sim, "5s10s", 25);
    assert_eq!(changes, [s, -25, -s, 25]);
}

#[test]
fn a_spread_leg_that_hedges_client_flow_does_not_move_the_fair_again() {
    let mut sim = at_nine();
    // A client bought 100mm of 10y from the player: 25 of it hedged by buying 5s10s.
    let (i5, i10) = (
        sim.pillar_of(zc(5)).unwrap(),
        sim.pillar_of(zc(10)).unwrap(),
    );
    sim.flows[i10].client_trade(100);
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, px, 25);
    let before = fairs(&sim);
    sim.command(take("5s10s", Side::Buy, 25)).unwrap();
    let shorts = short_mm(&sim, "5s10s", 25) as f64;
    let five = [(5, -shorts * pv01(&sim, 5))];
    let want = kernels(&sim, &five);
    assert_moved(&sim, &before, &want);
    assert_eq!(sim.flows[i10].unhedged(), 75);
    let t = sim.player_book().trades();
    assert!((t[0].impact_dv01 - five[0].1).abs() < 1e-9 && t[1].impact_dv01.abs() < 1e-12);
    let _ = i5;
}

#[test]
fn a_resting_spread_hit_by_a_client_or_a_dealer_is_passive() {
    for by in [Party::Client(7), Party::Dealer(1)] {
        let mut sim = load(42, true);
        sim.run_until(at(9, 0, 0), false);
        clear(&mut sim);
        let px = mid_spread(&sim, "5s10s");
        sim.command(post("5s10s", Side::Buy, px, 25)).unwrap();
        let before = fairs(&sim);
        sim.aggress_spread(by, id("5s10s"), Side::Sell, 10, Bp8(px))
            .unwrap();
        let shorts = short_mm(&sim, "5s10s", 10);
        let book = sim.player_book();
        assert_eq!((book.position(zc(5)), book.position(zc(10))), (-shorts, 10));
        for t in book.trades() {
            assert_eq!((t.role, t.counterparty), (TradeRole::SpreadPassive, by));
            assert!(t.impact_dv01.abs() < 1e-12);
        }
        assert_eq!(sim.player_spread_orders()[0].1.size_mm, 15);
        let i10 = sim.pillar_of(zc(10)).unwrap();
        let i5 = sim.pillar_of(zc(5)).unwrap();
        // A client's package is client flow the player may hedge, a dealer's is not.
        if matches!(by, Party::Client(_)) {
            let flows = [
                (5, shorts as f64 * pv01(&sim, 5)),
                (10, -10.0 * pv01(&sim, 10)),
            ];
            assert_moved(&sim, &before, &kernels(&sim, &flows));
            assert_eq!(sim.flows[i10].unhedged(), -10);
            assert_eq!(sim.flows[i5].unhedged(), shorts);
        } else {
            assert_moved(&sim, &before, &vec![0.0; before.len()]);
            assert_eq!(sim.flows[i10].unhedged(), 0);
            // The player's: bought 10mm of 10y from a dealer, silently.
            sim.flows[i10].client_trade(10);
            assert_eq!(
                sim.flows[i10].unhedged(),
                0,
                "what it holds meets the client's"
            );
        }
    }
}

#[test]
fn nobody_trades_a_spread_beyond_the_limit_of_its_order() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, px, 25);
    let lift = |limit| Action::AggressSpread {
        by: Party::Client(7),
        spread: id("5s10s"),
        side: Side::Buy,
        size_mm: 5,
        limit: Bp8(limit),
    };
    sim.apply_agent_actions(vec![lift(px - 1)]);
    assert_eq!(
        sim.spread_book(id("5s10s")).unwrap().best(Side::Sell),
        Some((Bp8(px), 25))
    );
    sim.apply_agent_actions(vec![lift(px)]);
    assert_eq!(
        sim.spread_book(id("5s10s")).unwrap().best(Side::Sell),
        Some((Bp8(px), 20))
    );
}

// ---------- mids and implied prices ----------

#[test]
fn the_mid_of_a_spread_is_that_of_the_others_else_the_last_one() {
    let mut sim = load(42, true);
    // Before any quote: the difference of the opening levels, 10y 209.0.
    let open = sim.mark_bp(zc(10)) - sim.mark_bp(zc(5));
    assert!((sim.spread_mid_bp(id("5s10s")).unwrap() - open).abs() < 1e-9);
    assert_eq!(sim.spread_mid_bp(id("5s30s")), None);
    sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Buy, px - 4, 25);
    quote(&mut sim, "5s10s", Side::Sell, px + 7, 25);
    let m = |sim: &Sim<ReplaySource>| sim.spread_mid_bp(id("5s10s")).unwrap() * 8.0;
    assert!((m(&sim) - (px as f64 + 1.5)).abs() < 1e-9);
    sim.command(post("5s10s", Side::Buy, px, 25)).unwrap();
    assert!(
        (m(&sim) - (px as f64 + 1.5)).abs() < 1e-9,
        "not the player's"
    );
    sim.run_until(at(9, 0, 1), false);
    sim.command(take("5s10s", Side::Buy, 25)).unwrap();
    assert!(
        (m(&sim) - (px as f64 + 1.5)).abs() < 1e-9,
        "one-sided: the last one"
    );
}

#[test]
fn the_implied_spread_is_the_touch_of_the_legs() {
    let mut sim = at_nine();
    let touch = |sim: &Sim<ReplaySource>, y: u32, side| {
        let b = sim.order_book(sim.pillar_of(zc(y)).unwrap());
        b.best_where(side, |p| p != Party::Player).unwrap()
    };
    let [b5, o5, b10, o10] = [
        touch(&sim, 5, Side::Buy),
        touch(&sim, 5, Side::Sell),
        touch(&sim, 10, Side::Buy),
        touch(&sim, 10, Side::Sell),
    ];
    let want = (Some(Bp8(b10.0 - o5.0)), Some(Bp8(o10.0 - b5.0)));
    let all = |sim: &Sim<ReplaySource>| sim.implied_spread(id("5s10s"), |_| true);
    let others = |sim: &Sim<ReplaySource>| sim.implied_spread(id("5s10s"), |p| p != Party::Player);
    assert_eq!((all(&sim), others(&sim)), (want, want));
    // The player improves the 10y bid: the others' implied price is unchanged.
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: Bp8(b10.0 + 1),
        size_mm: 1,
    })
    .unwrap();
    assert_eq!(others(&sim), want);
    assert_eq!(all(&sim).0, Some(Bp8(b10.0 + 1 - o5.0)));
    assert_eq!(sim.implied_spread(id("5s10s"), |_| false), (None, None));
}

#[test]
fn the_players_outright_quotes_are_no_hedge_for_a_dealer() {
    let mut sim = at_nine();
    let of = |sim: &Sim<ReplaySource>| sim.spreads_seen(Party::Dealer(1))[2];
    let before = of(&sim);
    assert_eq!(before.id, id("5s10s"));
    assert_eq!(before.implied, before.hedge);
    let bid = before.implied.0.unwrap();
    // A 10y bid and a 5y offer just inside the screen of the others.
    let i10 = sim.pillar_of(zc(10)).unwrap();
    let offer = sim
        .order_book(i10)
        .best_where(Side::Sell, |p| p != Party::Player);
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: Bp8(offer.unwrap().0 - 1),
        size_mm: 1,
    })
    .unwrap();
    let after = of(&sim);
    assert!(
        after.implied.0.unwrap() > bid,
        "everyone else's, the player's included"
    );
    assert_eq!(after.hedge, before.hedge);
    assert_eq!(after.implied.1, before.implied.1);
}

// ---------- rich orders ----------

#[test]
fn a_rich_resting_spread_is_taken_within_ten_seconds() {
    let mut taken = 0;
    for side in [Side::Buy, Side::Sell] {
        for seed in [42, 7, 1, 9, 10] {
            let mut sim = load(seed, true);
            sim.run_until(at(9, 0, 3), false);
            let s = id("5s10s");
            let (bid, offer) = sim.implied_spread(s, |p| p != Party::Player);
            // Two ticks richer than the legs of the dealers, whose spread quotes are out: those
            // it took would cut the same dealers' legs, so the implied price.
            clear(&mut sim);
            let px = match side {
                Side::Buy => Bp8(offer.unwrap().0 + 2),
                Side::Sell => Bp8(bid.unwrap().0 - 2),
            };
            let cmd = Command::PostSpread {
                spread: s,
                side,
                px,
                size_mm: 25,
            };
            sim.command(cmd).unwrap();
            assert_eq!(sim.player_spread_orders().len(), 1);
            assert!(sim.player_book().trades().is_empty());
            // Seconds each dealer has seen it richer than the legs of the others and no worse
            // than the fair.
            let mut rich_s = [0; 3];
            let mut done = false;
            while !done && sim.time() < at(9, 1, 0) {
                sim.take_events();
                sim.run_until(sim.time().plus(SimTime::SECOND), false);
                let events = sim.take_events();
                done = events.iter().any(|r| {
                    matches!(
                        r.event,
                        Event::SpreadTrade {
                            passive: Party::Player,
                            ..
                        }
                    )
                });
                let takes = |r: &EventRecord| matches!(&r.event, Event::AgentIntent { agent: Party::Dealer(_), text, .. } if text.starts_with("taking 5s10s"));
                taken += usize::from(done && events.iter().any(takes));
                let fair = |i| sim.market().fair_bp(sim.pillar_of(i).unwrap()) * 8.0;
                let own = fair(s.long_leg()) - fair(s.short_leg());
                for d in 1..=3_u8 {
                    let others = |p| p != Party::Player && p != Party::Dealer(d);
                    let (bid, offer) = sim.implied_spread(s, others);
                    let rich = match side {
                        Side::Buy => offer.is_some_and(|x| px > x) && px.0 as f64 >= own,
                        Side::Sell => bid.is_some_and(|x| px < x) && px.0 as f64 <= own,
                    };
                    let seen = &mut rich_s[usize::from(d) - 1];
                    *seen = if rich { *seen + 1 } else { 0 };
                }
                // First seen, then ten seconds at most.
                assert!(
                    done || rich_s.iter().all(|n| *n <= 10),
                    "{side} seed {seed}: {rich_s:?}"
                );
            }
        }
    }
    assert!(taken >= 8, "{taken} of 10");
}

// ---------- limits ----------

#[test]
fn a_spread_far_from_its_last_mid_is_a_fat_finger() {
    let mut sim = at_nine();
    let mid = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Buy, mid - 4, 25);
    quote(&mut sim, "5s10s", Side::Sell, mid + 4, 25);
    sim.run_until(at(9, 0, 1), false);
    for side in [Side::Buy, Side::Sell] {
        // 5 bp = 40 eighths through the mid.
        let err = sim
            .command(post("5s10s", side, mid + 41 * side.sign(), 1))
            .unwrap_err();
        assert!(err.contains("fat finger") && err.contains("5s10s"), "{err}");
        assert!(!err.contains('%'), "a spread price is in bp: {err}");
        sim.command(post("5s10s", side, mid - 200 * side.sign(), 1))
            .unwrap();
    }
    let err = sim
        .command(Command::TwoWaySpread {
            spread: id("5s10s"),
            bid: Bp8(mid - 80),
            offer: Bp8(mid - 41),
            size_mm: 1,
        })
        .unwrap_err();
    assert!(err.contains("fat finger"), "{err}");
    assert_eq!(
        sim.player_spread_orders().len(),
        2,
        "no side of the two-way"
    );
    // A market order against the only price left, too far.
    clear_book(&mut sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, mid + 41, 25);
    let err = sim.command(take("5s10s", Side::Buy, 1)).unwrap_err();
    assert!(err.contains("fat finger"), "{err}");
    quote(&mut sim, "5s10s", Side::Sell, mid + 40, 25);
    sim.command(take("5s10s", Side::Buy, 1)).unwrap();
}

/// Everyone's orders on a spread are gone.
fn clear_book(sim: &mut Sim<ReplaySource>, s: &str) {
    let k = sim.spreads().iter().position(|x| *x == id(s)).unwrap();
    sim.spreads[k].book = OrderBook::default();
}

#[test]
fn after_a_print_the_first_spread_price_is_not_bound_to_the_mid_of_before() {
    let mut sim = load(42, true);
    sim.run_until(at(11, 0, 1), false);
    let s = "2s10s";
    let k = sim.spreads().iter().position(|x| *x == id(s)).unwrap();
    assert!(sim.spreads[k].book.mid_bp8().is_none(), "nobody quotes");
    let (last, fair) = (
        sim.spreads[k].last_mid_bp8 as i64,
        (8.0 * (fairs(&sim)[6] - fairs(&sim)[1])) as i64,
    );
    let moved = fair - last;
    assert!(moved < -50, "2s10s fell {moved} eighths");
    sim.command(post(s, Side::Sell, fair + 4, 10)).unwrap();
    // What would trade at once is still bound.
    sim.post_spread(DEALER, id(s), Side::Buy, Bp8(fair), 10)
        .unwrap();
    for cmd in [post(s, Side::Sell, fair, 10), take(s, Side::Sell, 10)] {
        let err = sim.command(cmd).unwrap_err();
        assert!(err.contains("fat finger"), "{err}");
    }
    assert!(sim.player_book().trades().is_empty());
    // Once there is a new mid, it binds.
    sim.command(Command::CancelAll).unwrap();
    sim.post_spread(DEALER, id(s), Side::Sell, Bp8(fair + 20), 10)
        .unwrap();
    sim.run_until(at(11, 0, 2), false);
    let err = sim.command(post(s, Side::Sell, fair - 40, 1)).unwrap_err();
    assert!(err.contains("fat finger"), "{err}");
    sim.command(take(s, Side::Sell, 10)).unwrap();
}

#[test]
fn once_the_dealers_are_back_after_a_print_resting_spreads_are_bound_closely_again() {
    let mut sim = load(42, true);
    sim.run_until(at(11, 2, 0), false);
    for s in ["2s10s", "5s10s"] {
        let k = sim.spreads().iter().position(|x| *x == id(s)).unwrap();
        assert!(sim.spreads[k].book.mid_bp8().is_some(), "they are back");
        let last = sim.spreads[k].last_mid_bp8.round() as i64;
        // Nothing to trade at once.
        clear_book(&mut sim, s);
        for side in [Side::Buy, Side::Sell] {
            let err = sim
                .command(post(s, side, last + side.sign() * 42, 1))
                .unwrap_err();
            assert!(err.contains("the limit is 5 bp"), "{err}");
        }
    }
}

#[test]
fn a_filled_spread_order_can_no_longer_be_cancelled() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Sell, px, 10);
    let offer = sim.next_order_id;
    sim.command(take("5s10s", Side::Buy, 10)).unwrap();
    sim.command(post("5s10s", Side::Buy, px - 8, 10)).unwrap();
    let mine = sim.next_order_id;
    sim.aggress_spread(OTHER, id("5s10s"), Side::Sell, 10, Bp8(px - 8))
        .unwrap();
    sim.take_events();
    for (who, order_id) in [(DEALER, offer), (Party::Player, mine)] {
        let err = sim.cancel(who, order_id).unwrap_err();
        assert!(matches!(err, VenueError::UnknownOrder(_)), "{err}");
    }
    assert!(sim.command(Command::Cancel { order_id: mine }).is_err());
    let events = sim.take_events();
    let cancels = |r: &EventRecord| matches!(r.event, Event::SpreadCancel { .. });
    assert!(!events.iter().any(cancels));
    // A partial fill leaves the rest to cancel.
    quote(&mut sim, "5s10s", Side::Sell, px, 10);
    sim.command(take("5s10s", Side::Buy, 4)).unwrap();
    sim.cancel(DEALER, sim.next_order_id).unwrap();
}

#[test]
fn in_the_print_window_a_spread_typo_is_refused_on_both_sides() {
    let mut sim = load(42, true);
    sim.run_until(at(11, 0, 1), false);
    for (s, k) in [("2s10s", 1), ("5s10s", 2)] {
        let last = sim.spreads[k].last_mid_bp8.round() as i64;
        for side in [Side::Buy, Side::Sell] {
            let off = |bp: i64| last + side.sign() * bp * 8;
            for bp in [51, 100, 500] {
                let err = sim.command(post(s, side, off(bp), 25)).unwrap_err();
                assert!(err.contains("fat finger"), "{err}");
                assert!(err.contains("the limit is 50 bp"), "{err}");
            }
            for bp in [49, -100] {
                sim.command(post(s, side, off(bp), 25)).unwrap();
                sim.command(Command::CancelAll).unwrap();
            }
        }
        for (bid, offer) in [(800, 810), (-810, -800)] {
            let err = sim
                .command(Command::TwoWaySpread {
                    spread: id(s),
                    bid: Bp8(last + bid),
                    offer: Bp8(last + offer),
                    size_mm: 25,
                })
                .unwrap_err();
            assert!(err.contains("fat finger"), "{err}");
        }
    }
    assert!(sim.player_spread_orders().is_empty());
    sim.run_until(at(11, 2, 0), false);
    assert!(sim.player_book().trades().is_empty());
}

#[test]
fn nothing_out_of_range_reaches_a_spread_book_and_nothing_overflows() {
    let mut sim = load(42, true);
    // In the print window, where the review saw an order at i64::MAX panic.
    sim.run_until(at(11, 0, 1), false);
    let two_way = |bid, offer, size_mm| Command::TwoWaySpread {
        spread: id("5s10s"),
        bid: Bp8(bid),
        offer: Bp8(offer),
        size_mm,
    };
    for px in [i64::MAX, i64::MIN, 8_001, -8_001] {
        for cmd in [
            post("5s10s", Side::Buy, px, 1),
            post("5s10s", Side::Sell, px, 1),
            two_way(px, 60, 1),
            two_way(60, px, 1),
        ] {
            assert!(sim.command(cmd).unwrap_err().contains("beyond"));
        }
    }
    for mm in [10_001, i64::MAX] {
        for cmd in [
            post("5s10s", Side::Buy, 60, mm),
            take("5s10s", Side::Buy, mm),
            two_way(60, 70, mm),
        ] {
            assert!(sim.command(cmd).unwrap_err().contains("size"));
        }
    }
    assert!(sim.player_spread_orders().is_empty());
    sim.run_until(at(11, 2, 0), false);
}

#[test]
fn a_crossed_two_way_is_refused_whole() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    for offer in [px - 10, px - 11] {
        let err = sim
            .command(Command::TwoWaySpread {
                spread: id("5s10s"),
                bid: Bp8(px - 10),
                offer: Bp8(offer),
                size_mm: 10,
            })
            .unwrap_err();
        assert!(err.contains("below"), "{err}");
        assert!(sim.player_spread_orders().is_empty(), "its bid stays");
    }
}

#[test]
fn a_stop_out_cancels_the_spread_orders() {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "5s10s");
    sim.command(post("5s10s", Side::Buy, px - 8, 25)).unwrap();
    let offer = mid_spread(&sim, "10s30s") + 8;
    quote(&mut sim, "10s30s", Side::Sell, offer, 10);
    sim.limits.cfg.stop_loss = 1.0;
    sim.take_events();
    sim.command(take("10s30s", Side::Buy, 10)).unwrap();
    assert!(sim.limits().stopped_out());
    assert!(sim.player_spread_orders().is_empty());
    let events = sim.take_events();
    assert!(
        events
            .iter()
            .any(|r| matches!(r.event, Event::SpreadCancel { .. }))
    );
}

/// Long 10mm of 10s30s (26mm short of 10y, 10mm long of 30y), stopped out, its spread screen
/// deep at `px` on both sides.
fn stopped_with_a_package() -> (Sim<ReplaySource>, i64, i64) {
    let mut sim = at_nine();
    let px = mid_spread(&sim, "10s30s");
    quote(&mut sim, "10s30s", Side::Sell, px, 10);
    sim.command(take("10s30s", Side::Buy, 10)).unwrap();
    let shorts = -sim.player_book().position(zc(10));
    assert_eq!(shorts, short_mm(&sim, "10s30s", 10));
    sim.limits.evaluate(&[0.0; 6], 0.0, -1e13);
    assert!(sim.limits().stopped_out());
    (sim, px, shorts)
}

#[track_caller]
fn refused(r: Result<(), String>) {
    assert_eq!(r.unwrap_err(), "stopped out: reduce-only");
}

#[test]
fn reduce_only_accepts_a_spread_only_when_both_legs_reduce() {
    let (mut sim, px, _) = stopped_with_a_package();
    quote(&mut sim, "10s30s", Side::Buy, px - 1, 100);
    quote(&mut sim, "10s30s", Side::Sell, px + 1, 100);
    let five = mid_spread(&sim, "5s10s");
    quote(&mut sim, "5s10s", Side::Buy, five, 25);
    quote(&mut sim, "5s10s", Side::Sell, five + 1, 25);
    refused(sim.command(take("10s30s", Side::Buy, 1)));
    refused(sim.command(take("10s30s", Side::Sell, 11)));
    refused(sim.command(post("10s30s", Side::Sell, px + 20, 11)));
    // Buying 5s10s would cut the short 10y but open a 5y leg; selling it adds to the short.
    refused(sim.command(take("5s10s", Side::Buy, 1)));
    refused(sim.command(take("5s10s", Side::Sell, 1)));
    refused(sim.command(Command::TwoWaySpread {
        spread: id("10s30s"),
        bid: Bp8(px - 20),
        offer: Bp8(px + 20),
        size_mm: 1,
    }));
    sim.command(take("10s30s", Side::Sell, 10)).unwrap();
    assert!(sim.player_book().positions().is_empty());
}

#[test]
fn reduce_only_counts_pending_spreads_leg_by_leg() {
    let (mut sim, px, shorts) = stopped_with_a_package();
    let bid = |size_mm| Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: Bp8(1_200),
        size_mm,
    };
    // The resting spread would buy its short leg and sell its long leg.
    sim.command(post("10s30s", Side::Sell, px + 20, 4)).unwrap();
    let leg = short_mm(&sim, "10s30s", 4);
    refused(sim.command(bid(shorts - leg + 1)));
    sim.command(bid(shorts - leg)).unwrap();
    refused(sim.command(Command::Post {
        instr: zc(30),
        side: Side::Sell,
        px: Bp8(2_500),
        size_mm: 7,
    }));
    // The 10y is spoken for, so no other spread on it, by order or at once.
    quote(&mut sim, "10s30s", Side::Buy, px - 1, 100);
    refused(sim.command(post("10s30s", Side::Sell, px + 20, 1)));
    refused(sim.command(take("10s30s", Side::Sell, 1)));
    // An RFQ quote would buy the 10y too.
    let t = sim.t;
    let rfq_id = sim.rfqs.open(
        Party::Client(0),
        zc(10),
        Side::Sell,
        1,
        t,
        t.plus(60_000),
        vec![Party::Player],
        Bp8(0),
    );
    refused(sim.command(Command::QuoteRfq {
        rfq_id,
        px: Bp8(1_600),
    }));
    sim.command(Command::CancelAll).unwrap();
    sim.command(post("10s30s", Side::Sell, px + 20, 10))
        .unwrap();
}

#[test]
fn a_resting_spread_filled_bit_by_bit_never_takes_a_leg_past_flat() {
    // 10mm of 10s30s are 26mm of 10y, but ten fills of 1mm are ten times 3mm.
    let (mut sim, px, shorts) = stopped_with_a_package();
    assert!(10 * short_mm(&sim, "10s30s", 1) > shorts);
    sim.command(post("10s30s", Side::Sell, px, 10)).unwrap();
    for _ in 0..10 {
        let _ = sim.aggress_spread(OTHER, id("10s30s"), Side::Buy, 1, Bp8(px));
        assert!(sim.player_book().position(zc(10)) <= 0);
        assert!(sim.player_book().position(zc(30)) >= 0);
    }
    assert!(sim.player_book().position(zc(30)) < 10, "some of it trades");
    // The same against many small prices at once: known beforehand, so refused.
    let (mut sim, px, _) = stopped_with_a_package();
    for _ in 0..10 {
        quote(&mut sim, "10s30s", Side::Buy, px, 1);
    }
    refused(sim.command(take("10s30s", Side::Sell, 10)));
    refused(sim.command(post("10s30s", Side::Sell, px, 10)));
    sim.command(take("10s30s", Side::Sell, 8)).unwrap();
    assert!(sim.player_book().position(zc(10)) <= 0);
}

// ---------- replay ----------

#[test]
fn with_spreads_off_there_is_no_spread_event_and_with_them_the_dealers_quote() {
    // That nothing else changes is proved by the pinned hashes of tests/determinism.rs.
    let orders = |on| {
        let mut sim = load(42, on);
        sim.run_until(at(7, 1, 0), false);
        let events = sim.take_events();
        let spread = |e: &Event| {
            matches!(
                e,
                Event::SpreadOrder { .. } | Event::SpreadCancel { .. } | Event::SpreadTrade { .. }
            )
        };
        events.iter().filter(|r| spread(&r.event)).count()
    };
    assert_eq!(orders(false), 0);
    assert!(orders(true) >= 24, "three dealers, four spreads, two sides");
}

// ---------- linked orders ----------

/// The dealers' resting orders on tenors in spreads and on the spreads, EUR mm by (owner, what,
/// side).
fn dealer_orders(sim: &Sim<ReplaySource>) -> BTreeMap<(Party, String, Side), i64> {
    let mut all = BTreeMap::new();
    let mut add = |what: String, book: &OrderBook| {
        for d in (1..=3).map(Party::Dealer) {
            for o in book.orders_of(d) {
                let twice = all.insert((d, what.clone(), o.side), o.size_mm);
                assert!(twice.is_none(), "two orders on {what}");
            }
        }
    };
    for (i, t) in sim.pillars().iter().enumerate() {
        if [2, 5, 10, 30].contains(&t.n_years()) {
            add(t.to_string(), sim.order_book(i));
        }
    }
    for s in sim.spreads() {
        add(s.to_string(), sim.spread_book(s).unwrap());
    }
    all
}

/// 09:00:04, every dealer quoting everything, nobody due before 09:00:11.
fn linked_session() -> Sim<ReplaySource> {
    let mut sim = load(42, true);
    sim.run_until(at(9, 0, 4), false);
    sim.agents.clients.clear();
    sim.limits.cfg.stop_loss = 1e12;
    assert_eq!(dealer_orders(&sim).len(), 3 * 2 * 8);
    sim.take_events();
    sim
}

/// The dealer whose order trades first on `side`.
fn first_dealer(book: &OrderBook, side: Side) -> Party {
    let best = book.best(side).unwrap().0;
    let mut at_best: Vec<Order> = (1..=3)
        .flat_map(|d| book.orders_of(Party::Dealer(d)))
        .filter(|o| o.side == side && o.px == best)
        .collect();
    at_best.sort_by_key(|o| o.id);
    at_best[0].owner
}

/// `who` now shows this much there, and every other order is as `before`.
#[track_caller]
fn assert_left(
    sim: &Sim<ReplaySource>,
    before: &BTreeMap<(Party, String, Side), i64>,
    who: Party,
    left: &[(&str, Side, i64)],
) {
    let mut want = before.clone();
    for (what, side, mm) in left {
        let key = (who, what.to_string(), *side);
        assert!(want.remove(&key).is_some(), "{key:?}");
        if *mm > 0 {
            want.insert(key, *mm);
        }
    }
    assert_eq!(dealer_orders(sim), want);
}

/// EUR mm of `years` the risk of a clip is: the largest of what its quotes trade in it, then
/// what is left of it after `used` mm, in mm of `per`.
fn left_mm(sim: &Sim<ReplaySource>, years: u32, used: i64, per: u32) -> i64 {
    let clip = match years {
        // 20mm of 2s10s, of 5s10s, 10mm of 10s30s (or 25mm of 10y), 10mm of 30y.
        2 | 5 => 20.0 * pv01(sim, 10),
        10 => (10.0 * pv01(sim, 30)).max(25.0 * pv01(sim, 10)),
        _ => 10.0 * pv01(sim, 30),
    };
    let left = clip - used as f64 * pv01(sim, years);
    (left / pv01(sim, per) + 1e-6).floor() as i64
}

#[test]
fn a_filled_spread_cuts_the_dealers_orders_that_would_add_to_its_legs() {
    for side in [Side::Buy, Side::Sell] {
        // Whoever trades: the player, a client, another dealer.
        for by in 0..3 {
            for mm in [1, 10, 20] {
                let mut sim = linked_session();
                let book = sim.spread_book(id("5s10s")).unwrap();
                let (adds, back) = (side.opposite(), side);
                let who = first_dealer(book, adds);
                let before = dealer_orders(&sim);
                let px = book.best(adds).unwrap().0;
                if by == 0 {
                    sim.command(take("5s10s", side, mm)).unwrap();
                } else {
                    let other = (1..=3).map(Party::Dealer).find(|d| *d != who).unwrap();
                    let by = if by == 1 { OTHER } else { other };
                    sim.aggress_spread(by, id("5s10s"), side, mm, px).unwrap();
                }
                // Its 5s10s `adds` filled: it trades 10y on that side, 5y on the other.
                let used_5y = short_mm(&sim, "5s10s", mm);
                let ten = |per| left_mm(&sim, 10, mm, per);
                let five = |per| left_mm(&sim, 5, used_5y, per);
                // 2s5s is DV01-neutral in mm of its 5y.
                let left = [
                    ("5s10s", adds, 20 - mm),
                    ("10y", adds, ten(10).min(25)),
                    ("2s10s", adds, ten(10).min(20)),
                    ("10s30s", back, ten(30).min(10)),
                    ("5y", back, five(5).min(25)),
                    ("2s5s", back, five(5).min(20)),
                ];
                assert_left(&sim, &before, who, &left);
                if mm == 1 {
                    assert!(left.iter().all(|(_, _, left)| *left >= 9), "{left:?}");
                }
                // Published at once, after the trade.
                let events = sim.take_events();
                let trade = events
                    .iter()
                    .position(|r| matches!(r.event, Event::SpreadTrade { .. }));
                let first_cut = events.iter().position(|r| {
                    let e = &r.event;
                    matches!(e, Event::SpreadCancel { .. } | Event::IdbCancel { .. })
                });
                assert!(first_cut.unwrap() > trade.unwrap());
            }
        }
    }
}

#[test]
fn a_filled_outright_cuts_the_dealers_spreads_that_would_add_to_it() {
    let mut sim = linked_session();
    let ten = sim.pillar_of(zc(10)).unwrap();
    let who = first_dealer(sim.order_book(ten), Side::Sell);
    let before = dealer_orders(&sim);
    let lift = |years, size_mm| Command::Aggress {
        instr: zc(years),
        side: Side::Buy,
        size_mm,
    };
    sim.command(lift(10, 10)).unwrap();
    let left = [
        ("10y", Side::Sell, 15),
        ("5s10s", Side::Sell, left_mm(&sim, 10, 10, 10)),
        ("2s10s", Side::Sell, left_mm(&sim, 10, 10, 10)),
        ("10s30s", Side::Buy, left_mm(&sim, 10, 10, 30)),
    ];
    assert!((4..20).contains(&left[1].2) && (4..9).contains(&left[3].2));
    assert_left(&sim, &before, who, &left);
    // Its spreads are whole again at its next requote, and not before.
    let Party::Dealer(n) = who else { panic!() };
    let due = at(9, 0, 10 + i64::from(n));
    sim.run_until(due.plus(-SimTime::SECOND), false);
    let mine = |sim: &Sim<ReplaySource>| -> Vec<i64> {
        left[1..]
            .iter()
            .map(|(what, side, _)| dealer_orders(sim)[&(who, what.to_string(), *side)])
            .collect()
    };
    assert_eq!(
        mine(&sim),
        left[1..].iter().map(|l| l.2).collect::<Vec<_>>()
    );
    sim.run_until(due, false);
    assert_eq!(mine(&sim), [20, 20, 10]);
    // A tenor in no spread cuts nothing.
    let before = dealer_orders(&sim);
    sim.command(lift(7, 25)).unwrap();
    assert_eq!(dealer_orders(&sim), before);
}

#[test]
fn clips_of_1mm_do_not_empty_the_other_screens_and_add_up_to_one_clip() {
    let shows = |clips: usize, mm: i64| {
        let mut sim = linked_session();
        let who = first_dealer(sim.spread_book(id("5s10s")).unwrap(), Side::Sell);
        let others = (1..=3).map(Party::Dealer).filter(|d| *d != who);
        // Only that dealer is on the 5s10s.
        for d in others.collect::<Vec<_>>() {
            for o in sim.spread_book(id("5s10s")).unwrap().orders_of(d) {
                sim.cancel(d, o.id).unwrap();
            }
        }
        for _ in 0..clips {
            sim.command(take("5s10s", Side::Buy, mm)).unwrap();
        }
        assert_eq!(sim.player_book().position(zc(10)), clips as i64 * mm);
        let mut left = dealer_orders(&sim);
        left.retain(|(d, ..), _| *d == who);
        (left, who)
    };
    let (whole, _) = shows(0, 1);
    let (one, _) = shows(1, 1);
    assert_eq!(
        one.keys().collect::<Vec<_>>(),
        whole.keys().collect::<Vec<_>>()
    );
    for (key, mm) in &one {
        assert!(*mm >= whole[key] - 1, "{key:?}: {mm} of {}", whole[key]);
    }
    // 20 of them leave what one clip of 20 leaves.
    let (clips, who) = shows(20, 1);
    assert_eq!(clips, shows(1, 20).0);
    // 6mm of 10y, none of 5y.
    for (what, side, mm) in [
        ("10y", Side::Sell, 6),
        ("2s10s", Side::Sell, 6),
        ("5y", Side::Buy, 0),
    ] {
        let left = clips.get(&(who, what.to_string(), side)).copied();
        assert_eq!(left.unwrap_or(0), mm, "{what}");
    }
}

#[test]
fn one_clip_per_dealer_is_all_the_risk_there_is_in_a_tenor_at_once() {
    // Not a clip of 10y from each of three dealers on the 10y, 5s10s, 2s10s and 10s30s.
    for side in [Side::Buy, Side::Sell] {
        let mut sim = linked_session();
        for _ in 0..12 {
            for s in ["5s10s", "2s10s"] {
                let _ = sim.command(take(s, side, 25));
            }
            let _ = sim.command(take("10s30s", side.opposite(), 10));
            let _ = sim.command(Command::Aggress {
                instr: zc(10),
                side,
                size_mm: 25,
            });
        }
        let bought = side.sign() * sim.player_book().position(zc(10));
        let clip = left_mm(&sim, 10, 0, 10);
        assert_eq!(clip, 26, "10mm of 10s30s are 26.4mm of 10y");
        assert!((50..=3 * clip).contains(&bought), "{side} {bought}mm");
    }
}

#[test]
fn a_sweep_cuts_for_every_dealer_it_fills_and_never_for_the_player() {
    let mut sim = linked_session();
    let ten = sim.pillar_of(zc(10)).unwrap();
    // The player rests on both sides of the 5s10s; its 10y bid is filled.
    let s = mid_spread(&sim, "5s10s");
    sim.command(post("5s10s", Side::Buy, s - 30, 25)).unwrap();
    sim.command(post("5s10s", Side::Sell, s + 30, 25)).unwrap();
    let bid = sim.order_book(ten).best(Side::Buy).unwrap().0;
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: Bp8(bid.0 + 1),
        size_mm: 25,
    })
    .unwrap();
    sim.aggress(OTHER, zc(10), Side::Sell, 25, bid).unwrap();
    assert_eq!(sim.player_book().position(zc(10)), 25);
    let resting = |sim: &Sim<ReplaySource>| -> Vec<i64> {
        let orders = sim.player_spread_orders().into_iter();
        orders.map(|(_, o)| o.size_mm).collect()
    };
    assert_eq!(resting(&sim), [25, 25]);
    // Every 10y offer: 1mm of 5s10s and 2s10s stay offered, 10s30s is not bid.
    let offers = sim.order_book(ten).levels(Side::Sell);
    sim.command(Command::Post {
        instr: zc(10),
        side: Side::Buy,
        px: offers.last().unwrap().0,
        size_mm: offers.iter().map(|(_, mm)| mm).sum(),
    })
    .unwrap();
    let after = dealer_orders(&sim);
    let left = |what: &str, side| -> i64 {
        let of = after.iter().filter(|(k, _)| k.1 == what && k.2 == side);
        of.map(|(_, mm)| mm).sum()
    };
    assert_eq!(left("10y", Side::Sell), 0);
    assert_eq!(
        (left("5s10s", Side::Sell), left("2s10s", Side::Sell)),
        (3, 3)
    );
    assert_eq!(left("10s30s", Side::Buy), 0);
    assert_eq!(left("5s10s", Side::Buy), 60);
    assert_eq!(resting(&sim), [25, 25]);
}
