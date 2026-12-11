//! The debrief of packages: lines, groups, markouts, reveal; and RFQs cancelled at a print.

use std::path::Path;

use infl_core::{
    Bp8, Command, Event, EventRecord, Instrument, MacroPrint, Party, PrintKind, Side, SimTime,
    SpreadId, Tenor,
};
use infl_data::ReplaySource;
use infl_risk::{TradeRecord, TradeRole, TradeVenue};
use infl_sim::debrief::{
    Counts, Debrief, FlowOutcome, Product, RevealedFlow, TradeLine, reveal, trade_lines,
};
use infl_sim::{Sim, load_session};

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

fn id(s: &str) -> SpreadId {
    s.parse().unwrap()
}

fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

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
    .with_spreads(true)
}

// ---------- lines ----------

fn record(years: u32, side: Side, px: i64, size_mm: i64, venue: TradeVenue) -> TradeRecord {
    TradeRecord {
        t: at(9, 0, 0),
        instr: zc(years),
        side,
        px: Bp8(px),
        size_mm,
        counterparty: Party::Dealer(1),
        venue,
        role: match venue {
            TradeVenue::Rfq(_) => TradeRole::Rfq,
            TradeVenue::Idb(_) => TradeRole::IdbAggressive,
            TradeVenue::Auction(_) => TradeRole::Auction,
            TradeVenue::Spread(_) | TradeVenue::Fly(_) | TradeVenue::Iota(_) => {
                TradeRole::SpreadPassive
            }
        },
        mid_bp: 0.0,
        fair_bp: 0.0,
        mid_is_fair: false,
        order_seq: 0,
        impact_dv01: 0.0,
    }
}

// 5y at 1656 eighths, 10y at 1672: the package is at 16 eighths = 2 bp, on the side and in the
// size of its long leg. 2s5s sold: 2y bought at 1792, 5y sold at 1622, -170 eighths = -21.25 bp.
#[test]
fn golden_lines_of_two_packages_between_outrights() {
    let trades = [
        record(10, Side::Buy, 1672, 25, TradeVenue::Idb(1)),
        record(5, Side::Sell, 1656, 46, TradeVenue::Spread(2)),
        record(10, Side::Buy, 1672, 25, TradeVenue::Spread(2)),
        record(2, Side::Buy, 1792, 62, TradeVenue::Spread(3)),
        record(5, Side::Sell, 1622, 25, TradeVenue::Spread(3)),
        record(10, Side::Sell, 1670, 10, TradeVenue::Rfq(2)),
    ];
    let got: Vec<_> = trade_lines(&trades)
        .into_iter()
        .map(|l| (l.what, l.side, l.px, l.size_mm, l.legs))
        .collect();
    let spread = |s| Product::Spread(id(s));
    assert_eq!(
        got,
        [
            (zc(10).into(), Side::Buy, Bp8(1672), 25, vec![0]),
            (spread("5s10s"), Side::Buy, Bp8(16), 25, vec![1, 2]),
            (spread("2s5s"), Side::Sell, Bp8(-170), 25, vec![3, 4]),
            (zc(10).into(), Side::Sell, Bp8(1670), 10, vec![5]),
        ]
    );
    let of_package = &trade_lines(&trades)[1];
    assert_eq!(of_package.role, TradeRole::SpreadPassive);
    assert_eq!(of_package.counterparty, Party::Dealer(1));
    assert!(of_package.is_package() && !trade_lines(&trades)[0].is_package());
}

// 25mm and 10mm outright; 25mm and 25mm of packages, whose legs are not volume.
#[test]
fn packages_are_counted_apart_from_outright_volume() {
    let trades = [
        record(10, Side::Buy, 1672, 25, TradeVenue::Idb(1)),
        record(5, Side::Sell, 1656, 46, TradeVenue::Spread(2)),
        record(10, Side::Buy, 1672, 25, TradeVenue::Spread(2)),
        record(2, Side::Buy, 1792, 62, TradeVenue::Spread(3)),
        record(5, Side::Sell, 1622, 25, TradeVenue::Spread(3)),
        record(10, Side::Sell, 1670, 10, TradeVenue::Rfq(2)),
    ];
    let count = |t: &[TradeRecord]| Counts::of(&trade_lines(t)).to_string();
    assert_eq!(
        count(&trades),
        "2 trades, volume 35mm, 2 packages, size 50mm"
    );
    assert_eq!(count(&trades[..1]), "1 trade, volume 25mm");
    assert_eq!(
        count(&trades[1..3]),
        "0 trades, volume 0mm, 1 package, size 25mm"
    );
}

// Two fills of one order are two packages, whatever they share.
#[test]
fn each_fill_is_a_package() {
    let trades = [
        record(5, Side::Sell, 1656, 18, TradeVenue::Spread(2)),
        record(10, Side::Buy, 1672, 10, TradeVenue::Spread(2)),
        record(5, Side::Sell, 1656, 28, TradeVenue::Spread(3)),
        record(10, Side::Buy, 1672, 15, TradeVenue::Spread(3)),
    ];
    let legs: Vec<_> = trade_lines(&trades).into_iter().map(|l| l.legs).collect();
    assert_eq!(legs, [vec![0, 1], vec![2, 3]]);
}

#[test]
fn products_read_like_the_desk() {
    let spread = Product::Spread(id("2s5s"));
    assert_eq!(
        (spread.to_string(), spread.px_text(Bp8(-170))),
        ("2s5s".into(), "-21.25 bp".into())
    );
    let outright = Product::from(zc(10));
    assert_eq!(
        (outright.to_string(), outright.px_text(Bp8(1672))),
        ("10y".into(), "209.000".into())
    );
}

// ---------- reveal ----------

const RV: Party = Party::Client(4);

/// Numbers `events` from seq 100; `t` in seconds.
fn stream(events: Vec<(i64, Event)>) -> Vec<EventRecord> {
    let numbered = events.into_iter().enumerate();
    numbered
        .map(|(i, (t, event))| EventRecord {
            seq: 100 + i as u64,
            t: SimTime(t * SimTime::SECOND),
            event,
        })
        .collect()
}

fn intent() -> Event {
    Event::AgentIntent {
        agent: RV,
        archetype: "RV HF".into(),
        informed: false,
        text: "why".into(),
    }
}

fn package(trade_id: u64, aggressor: Party, px: i64, size_mm: i64) -> Event {
    Event::SpreadTrade {
        trade_id,
        spread: id("2s10s"),
        aggressor,
        aggressor_side: Side::Sell,
        passive: Party::Player,
        passive_order: 1,
        px: Bp8(px),
        size_mm,
        short_mm: 4 * size_mm,
        short_px: Bp8(1792),
        long_px: Bp8(1792 + px),
    }
}

/// A 25mm sell sweeping two resting orders: 10mm at -120/8 = -15 bp and 15mm at -124/8 =
/// -15.5 bp. Average = -(10 x 15 + 15 x 15.5) / 25 = -382.5 / 25 = -15.3 bp.
#[test]
fn consecutive_packages_of_the_agent_are_one_flow() {
    let flows = reveal(&stream(vec![
        (0, intent()),
        (0, package(31, RV, -120, 10)),
        (0, package(32, RV, -124, 15)),
        (0, package(33, Party::Dealer(1), -130, 5)), // someone else's
        (0, package(34, RV, -130, 5)),               // not adjacent any more
    ]));
    let [flow] = &flows[..] else {
        panic!("{flows:?}")
    };
    let order = (Product::Spread(id("2s10s")), Side::Sell, 25);
    assert_eq!(flow.order, Some(order));
    let FlowOutcome::Spread {
        trade_ids,
        avg_px_bp,
    } = &flow.outcome
    else {
        panic!("{:?}", flow.outcome)
    };
    assert_eq!(trade_ids, &[31, 32]);
    assert!((avg_px_bp + 15.3).abs() < 1e-9, "{avg_px_bp}");
}

#[test]
fn an_intent_without_a_package_has_no_flow() {
    let other = package(31, Party::Dealer(1), -120, 10);
    let flows = reveal(&stream(vec![(0, intent()), (0, other)]));
    assert_eq!(flows[0].outcome, FlowOutcome::Nothing);
    assert_eq!(flows[0].order, None);
}

fn rfq(rfq_id: u64) -> Event {
    Event::RfqIn {
        rfq_id,
        client: RV,
        instr: zc(2),
        client_side: Side::Buy,
        size_mm: 50,
        deadline: SimTime(30_000),
        panel: vec![Party::Player, Party::Dealer(1)],
    }
}

fn print() -> Event {
    Event::MacroRelease(MacroPrint {
        id: "EA flash HICP".into(),
        kind: PrintKind::HicpFlashHeadline,
        actual: 1.9,
        consensus: 1.7,
        prior: 1.8,
    })
}

fn quote(rfq_id: u64, by: Party) -> Event {
    Event::RfqQuote {
        rfq_id,
        by,
        px: Bp8(1450),
    }
}

/// The RFQ of `events` (after its intent), which must be the only flow.
fn rfq_flow(mut events: Vec<(i64, Event)>) -> RevealedFlow {
    events.insert(0, (0, intent()));
    let mut flows = reveal(&stream(events));
    assert_eq!(flows.len(), 1);
    flows.remove(0)
}

#[test]
fn an_rfq_ended_by_a_print_is_cancelled_not_without_a_trade() {
    let no_trade = || Event::RfqNoTrade { rfq_id: 7 };
    let withdrawn = |by| Event::RfqWithdrawn { rfq_id: 7, by };
    let (me, dealer) = (Party::Player, Party::Dealer(1));
    // The sim's order: the print, the quotes withdrawn, the RFQs ended; then a second print.
    let f = rfq_flow(vec![
        (0, rfq(7)),
        (3, quote(7, dealer)),
        (5, quote(7, me)),
        (9, print()),
        (9, withdrawn(me)),
        (9, withdrawn(dealer)),
        (9, no_trade()),
        (9, print()),
    ]);
    assert_eq!(f.outcome, FlowOutcome::RfqCancelled { rfq_id: 7 });
    assert_eq!((f.player_quote, f.player_withdrawn), (None, true));
    // Nobody had quoted.
    let f = rfq_flow(vec![(0, rfq(7)), (9, print()), (9, no_trade())]);
    assert_eq!(f.outcome, FlowOutcome::RfqCancelled { rfq_id: 7 });
    assert!(!f.player_withdrawn);
    // A print a second before: the RFQ came after it and had its time.
    let f = rfq_flow(vec![
        (0, rfq(7)),
        (5, quote(7, me)),
        (8, print()),
        (9, no_trade()),
    ]);
    assert_eq!(f.outcome, FlowOutcome::RfqNoTrade { rfq_id: 7 });
    assert_eq!(
        (f.player_quote, f.player_withdrawn),
        (Some(Bp8(1450)), false)
    );
}

// A stop-out withdraws too, and may be followed by another quote; a pass is the player's.
#[test]
fn a_withdrawn_quote_is_not_a_refusal_to_quote() {
    let me = Party::Player;
    let withdrawn = || Event::RfqWithdrawn { rfq_id: 7, by: me };
    let f = rfq_flow(vec![(0, rfq(7)), (5, quote(7, me)), (6, withdrawn())]);
    assert_eq!((f.player_quote, f.player_withdrawn), (None, true));
    let f = rfq_flow(vec![
        (0, rfq(7)),
        (5, quote(7, me)),
        (6, withdrawn()),
        (7, quote(7, me)),
    ]);
    assert_eq!(
        (f.player_quote, f.player_withdrawn),
        (Some(Bp8(1450)), false)
    );
    let pass = Event::RfqPass { rfq_id: 7, by: me };
    let f = rfq_flow(vec![
        (0, rfq(7)),
        (5, quote(7, me)),
        (6, withdrawn()),
        (7, pass),
    ]);
    assert_eq!((f.player_quote, f.player_withdrawn), (None, false));
}

// ---------- Debrief::build ----------

/// Buys 10mm of 5s10s at 09:00, lifts 25mm of 10y at 09:05, and at 09:10 bids 100mm of 5s10s
/// 3 bp above its mid: it lifts what is offered, and the rest is richer than the legs, so
/// dealers take it, on an intent or by quoting through it.
fn script(seed: u64) -> Vec<(SimTime, Command)> {
    let spread = id("5s10s");
    let mut sim = session(seed);
    sim.run_until(at(9, 10, 0), false);
    let mid = sim.spread_mid_bp(spread).unwrap();
    vec![
        (
            at(9, 0, 0),
            Command::AggressSpread {
                spread,
                side: Side::Buy,
                size_mm: 10,
            },
        ),
        (
            at(9, 5, 0),
            Command::Aggress {
                instr: zc(10),
                side: Side::Buy,
                size_mm: 25,
            },
        ),
        (
            at(9, 10, 0),
            Command::PostSpread {
                spread,
                side: Side::Buy,
                px: infl_agents::floor_tick(mid + 3.0),
                size_mm: 100,
            },
        ),
    ]
}

fn debrief(seed: u64) -> Debrief {
    Debrief::run(session(seed), &script(seed), END).unwrap()
}

const END: SimTime = SimTime(10 * SimTime::HOUR);

fn spread_lines(d: &Debrief, role: TradeRole) -> Vec<&TradeLine> {
    let lines = d.lines.iter().map(|l| &l.line);
    lines.filter(|l| l.role == role).collect()
}

#[test]
fn own_packages_are_a_group_and_packages_hit_by_dealers_are_theirs() {
    for seed in [42, 7, 1] {
        let d = debrief(seed);
        let group = |label: &str| {
            let g = d.groups.iter().find(|g| g.label == label);
            g.unwrap_or_else(|| panic!("seed {seed}: no `{label}` in {:?}", d.groups))
        };
        let own = spread_lines(&d, TradeRole::SpreadAggressive);
        let hit = spread_lines(&d, TradeRole::SpreadPassive);
        assert!(!own.is_empty() && !hit.is_empty(), "seed {seed}");
        let mm = |l: &[&TradeLine]| l.iter().map(|l| l.size_mm).sum::<i64>();
        // Outrights and packages are not added up.
        let g = group("own spread orders");
        assert_eq!((g.packages, g.packages_mm), (own.len(), mm(&own)));
        assert_eq!((g.trades, g.size_mm), (0, 0));
        assert!((g.split.spread - g.split.total()).abs() > 1.0);
        assert!(g.split.spread < 0.0, "crossing costs");
        let g = group("own IDB orders");
        assert_eq!((g.packages, g.packages_mm), (0, 0));
        assert_eq!(g.size_mm, 25);
        // The rich bid was hit on an intent, or by a dealer's own new offer.
        let behind: usize = d
            .groups
            .iter()
            .filter(|g| ["dealer", "dealer quotes"].contains(&g.label.as_str()))
            .map(|g| g.packages)
            .sum();
        assert_eq!(behind, hit.len(), "seed {seed}: {:?}", d.groups);
        let sum: f64 = d.groups.iter().map(|g| g.split.total()).sum();
        assert!((sum - d.pnl).abs() < 1e-6);
    }
}

/// Shows 2s10s a tick inside the dealers every five minutes, where the RV fund trades.
fn show_2s10s(seed: u64, end: SimTime) -> Vec<(SimTime, Command)> {
    let spread = id("2s10s");
    let mut sim = session(seed);
    let mut commands = Vec::new();
    let mut t = at(9, 0, 0);
    while t < end {
        sim.run_until(t, false);
        let book = sim.spread_book(spread).unwrap();
        let best = |side| book.best_against(side, Party::Player);
        let mut batch = vec![Command::CancelAll];
        if let (Some(b), Some(o)) = (best(Side::Buy), best(Side::Sell))
            && o.0 - b.0 > 3
        {
            batch.push(Command::TwoWaySpread {
                spread,
                bid: Bp8(b.0 + 1),
                offer: Bp8(o.0 - 1),
                size_mm: 10,
            });
        }
        for cmd in batch {
            commands.push((t, cmd.clone()));
            let _ = sim.command(cmd);
        }
        t = t.plus(5 * SimTime::MINUTE);
    }
    commands
}

#[test]
fn a_package_taken_on_an_intent_is_linked_to_it() {
    let end = at(16, 0, 0);
    let mut linked = 0;
    for seed in [42, 7, 1] {
        let d = Debrief::run(session(seed), &show_2s10s(seed, end), end).unwrap();
        let mut rv_packages = 0;
        for l in d.lines.iter().filter(|l| l.line.is_package()) {
            for k in &l.line.legs {
                assert_eq!(d.trades[*k].flow, l.flow, "both legs have its flow");
            }
            // Clients only trade a spread on an intent; a dealer may also cross by quoting.
            let Some(k) = l.flow else {
                assert!(matches!(l.line.counterparty, Party::Dealer(_)));
                continue;
            };
            assert_eq!(l.line.role, TradeRole::SpreadPassive);
            let f = &d.flows[k];
            assert_eq!(f.flow.agent, l.line.counterparty);
            assert!(l.line.legs.iter().all(|n| f.player_trades.contains(n)));
            rv_packages += usize::from(f.flow.archetype == "RV HF");
            linked += 1;
        }
        let of_rv = d.groups.iter().filter(|g| g.label == "RV HF");
        assert_eq!(of_rv.map(|g| g.packages).sum::<usize>(), rv_packages);
    }
    assert!(linked > 0, "the script must be hit by agents");
}

// A package's markout is that of the spread: the mid of B less the mid of A against its
// price, in bp; in EUR the sum of its legs', each at its own size and PV01.
#[test]
fn a_package_is_marked_out_as_both_legs() {
    let d = debrief(42);
    let sim = session(42);
    let pv01 = |i: Instrument| sim.player_book().pv01_table().get(i.tenor());
    let mut checked = 0;
    for l in d.lines.iter().filter(|l| l.line.is_package()) {
        let Product::Spread(s) = l.line.what else {
            unreachable!()
        };
        let [short, long] = [l.line.legs[0], l.line.legs[1]].map(|k| &d.trades[k].trade);
        for (h, after) in [(0, 1), (1, 5), (2, 15), (3, 30)] {
            let t = l.line.t.plus(after * SimTime::MINUTE);
            let mid = |i| d.recording.timeline.mid_at(i, t);
            let (Some(a), Some(b)) = (mid(s.short_leg()), mid(s.long_leg())) else {
                assert_eq!((l.markouts_bp[h], l.markouts_eur[h]), (None, None));
                continue;
            };
            let sign = l.line.side.sign() as f64;
            let bp = sign * (b - a - l.line.px.as_bp());
            assert!((l.markouts_bp[h].unwrap() - bp).abs() < 1e-9);
            let eur = sign * (b - long.px.as_bp()) * long.size_mm as f64 * pv01(long.instr)
                - sign * (a - short.px.as_bp()) * short.size_mm as f64 * pv01(short.instr);
            assert!((l.markouts_eur[h].unwrap() - eur).abs() < 1e-6);
            checked += 1;
        }
        // To the close, the markout is its whole PnL.
        assert!((l.markouts_eur[4].unwrap() - l.split.total()).abs() < 1e-6);
    }
    assert!(checked >= 8, "{checked}");
}

#[test]
fn lines_are_the_trades_each_package_once() {
    let d = debrief(42);
    let legs: Vec<usize> = d.lines.iter().flat_map(|l| l.line.legs.clone()).collect();
    assert_eq!(legs, (0..d.trades.len()).collect::<Vec<_>>());
    let records: Vec<TradeRecord> = d.trades.iter().map(|t| t.trade.clone()).collect();
    let lines: Vec<TradeLine> = d.lines.iter().map(|l| l.line.clone()).collect();
    assert_eq!(lines, trade_lines(&records));
    let sum: f64 = d.lines.iter().map(|l| l.split.total()).sum();
    assert!((sum - d.pnl).abs() < 1e-6);
    // Outright lines repeat their record.
    for l in d.lines.iter().filter(|l| !l.line.is_package()) {
        let row = &d.trades[l.line.legs[0]];
        assert_eq!(l.split, row.split);
        assert_eq!(l.markouts_bp, row.markouts_bp);
        assert_eq!(l.markouts_eur, row.markouts_eur);
    }
}

/// On real days each client package belongs to the RV fund's intent right before it, whose
/// text names the spread, and its markout is the dealer's on both legs, from the journal.
#[test]
fn the_rv_funds_packages_are_revealed_with_their_intent() {
    let end = at(18, 0, 0);
    let mut packages = 0;
    for seed in [42, 7, 1] {
        let sim = session(seed);
        let pv01 = |i: Instrument| sim.player_book().pv01_table().get(i.tenor());
        let d = Debrief::run(session(seed), &[], end).unwrap();
        for r in &d.recording.events {
            let Event::SpreadTrade {
                trade_id,
                spread,
                aggressor: aggressor @ Party::Client(_),
                aggressor_side,
                ..
            } = &r.event
            else {
                continue;
            };
            packages += 1;
            let of = |f: &&infl_sim::debrief::FlowRow| {
                matches!(&f.flow.outcome, FlowOutcome::Spread { trade_ids, .. }
                    if trade_ids.contains(trade_id))
            };
            let linked: Vec<_> = d.flows.iter().filter(of).collect();
            assert_eq!(linked.len(), 1, "seed {seed} package {trade_id}");
            let f = &linked[0].flow;
            assert_eq!((f.agent, f.t), (*aggressor, r.t));
            let (what, side, _) = f.order.unwrap();
            assert_eq!((what, side), (Product::Spread(*spread), *aggressor_side));
            // As much risk as the 25mm of 2y it trades outright.
            let mm = 25.0 * pv01(spread.short_leg()) / pv01(spread.long_leg());
            let text = format!("RV HF {side} {mm:.0}mm {spread}: fading");
            assert!(f.reason.starts_with(&text), "{}", f.reason);
        }
        for f in &d.flows {
            let FlowOutcome::Spread { trade_ids, .. } = &f.flow.outcome else {
                continue;
            };
            let close = |i| d.recording.timeline.mid_at(i, d.recording.end_t).unwrap();
            let (mut eur, mut bp_mm, mut mm) = (0.0, 0.0, 0);
            for r in &d.recording.events {
                if let Event::SpreadTrade {
                    trade_id,
                    spread,
                    aggressor_side,
                    px,
                    size_mm,
                    short_mm,
                    short_px,
                    long_px,
                    ..
                } = &r.event
                    && trade_ids.contains(trade_id)
                {
                    let (a, b) = (spread.short_leg(), spread.long_leg());
                    let sign = -(aggressor_side.sign() as f64);
                    eur += sign
                        * ((close(b) - long_px.as_bp()) * *size_mm as f64 * pv01(b)
                            - (close(a) - short_px.as_bp()) * *short_mm as f64 * pv01(a));
                    bp_mm += sign * (close(b) - close(a) - px.as_bp()) * *size_mm as f64;
                    mm += size_mm;
                }
            }
            assert!((f.markouts_eur[4].unwrap() - eur).abs() < 1e-6);
            assert!((f.markouts_bp[4].unwrap() - bp_mm / mm as f64).abs() < 1e-9);
        }
    }
    assert!(packages > 3, "{packages}");
}
