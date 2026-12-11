//! A dealer's bank: its limits, the flow it sees and its temperament. Without one a dealer is
//! anonymous and behaves as before.
//!
//! The limits are rules, whatever the trader believes: no client quote and no resting order
//! that could take it beyond them, per tenor (EUR/bp) and, for clients, in total.

use infl_core::Party;

use crate::Archetype;
use crate::belief::Params;
use crate::params::RFQ_CAP_DV01;

/// What a bank shows of a typical clip: five of them show what three anonymous dealers do. A
/// deeper screen would cost less to move than it pays (the auction pump of `exploits.rs`).
pub(crate) const SCREEN_SHARE: f64 = 0.6;

/// How sure a trader can be of the others' positions (fitted, `belief_calibration.rs`; the sum's
/// 15-30y refitted with the linker supply: 42/145/235k covered 78-83 %).
pub(crate) const BELIEF: Params = Params {
    named_sd: [2_000.0, 3_000.0, 5_000.0, 4_000.0, 10_000.0, 25_000.0],
    market_sd: [
        12_000.0, 42_000.0, 68_000.0, 100_000.0, 200_000.0, 300_000.0,
    ],
    half_life_ms: 24.0 * 3_600_000.0,
    client_aggressor: 0.8,
    quote_sd: 3_000_000.0,
};

/// How a trader behaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Temperament {
    /// Multiple of the typical width.
    pub width: f64,
    pub requote_ms: i64,
    /// Time before it acts on what it sees.
    pub reaction_ms: i64,
    /// 0 to 1: how readily it takes a stale price and shades a hedge it expects.
    pub aggressiveness: f64,
    /// 0 to 1: how far it moves its prices on what it believes of the others' positions.
    pub lean: f64,
}

/// The bank a dealer trades for.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub code: String,
    /// EUR/bp in one tenor.
    pub bucket_dv01: f64,
    /// EUR/bp.
    pub total_dv01: f64,
    pub temperament: Temperament,
}

impl Seat {
    /// The most it may hold in a tenor after a client trade, EUR/bp.
    pub fn rfq_cap_dv01(&self) -> f64 {
        self.bucket_dv01.min(RFQ_CAP_DV01)
    }
}

/// Probability that each kind of client asks a bank.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowMix {
    pub ldi: f64,
    pub insurer: f64,
    pub macro_hf: f64,
    pub rv_hf: f64,
    pub corporate: f64,
}

impl FlowMix {
    pub fn of(&self, client: Archetype) -> f64 {
        match client {
            Archetype::Ldi => self.ldi,
            Archetype::Insurer => self.insurer,
            Archetype::MacroHf => self.macro_hf,
            Archetype::RvHf => self.rv_hf,
            Archetype::Corporate => self.corporate,
            // Linker asset-swap supply goes to the banks that see the pension funds (D).
            Archetype::Supply => self.ldi,
        }
    }
}

/// Who a client asks, and how often, by default: the player and the three anonymous dealers.
pub(crate) fn default_asks() -> Vec<(Party, f64)> {
    let dealers = (1..=3).map(|d| (Party::Dealer(d), 0.75));
    std::iter::once((Party::Player, 0.8))
        .chain(dealers)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::belief::{Grid, Line};
    use crate::seen::{Price, Screen, ScreenLine};
    use crate::trader::Trader;
    use crate::{Action, Dealer, MarketView};
    use infl_core::{Bp8, Event, Instrument, Side, SimTime, Tenor};
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;

    const PV01: f64 = 500.0;

    fn seat() -> Seat {
        Seat {
            code: "TST".into(),
            bucket_dv01: 100_000.0,
            total_dv01: 150_000.0,
            temperament: Temperament {
                width: 1.0,
                requote_ms: 10_000,
                reaction_ms: 2_000,
                aggressiveness: 0.0,
                lean: 0.0,
            },
        }
    }

    /// A dealer of that bank without a private view, at t ≡ 0 s, in the 5y and the 10y.
    fn dealer(seat: Seat) -> Dealer {
        let rng = |s| ChaCha8Rng::seed_from_u64(s);
        let mut d = Dealer::new(0, 2, rng(1), rng(2), &[], &mut rng(3), rng(4));
        let line = |k| Line {
            instr: zc(k),
            pv01: PV01,
            weights: vec![(k + 1, 1.0)],
        };
        let grid = Grid {
            lines: vec![line(0), line(1)],
        };
        let me = Party::Dealer(0);
        d.seat(Trader::new(
            me,
            &[Party::Player],
            seat,
            grid,
            BELIEF,
            SimTime(0),
        ));
        d.without_private_view();
        d
    }

    fn pillars() -> [Tenor; 2] {
        [5, 10].map(|y| Tenor::years(y).unwrap())
    }

    /// Acts at second `t`, fair 200 bp in both tenors, and acknowledges its orders.
    fn step(d: &mut Dealer, t: i64) -> Vec<(Instrument, Side, Bp8)> {
        posts(d, t).into_iter().map(|p| (p.0, p.1, p.2)).collect()
    }

    fn step_sizes(d: &mut Dealer, t: i64) -> Vec<i64> {
        posts(d, t).into_iter().map(|p| p.3).collect()
    }

    fn step_at(d: &mut Dealer, t: i64, fair: f64) {
        posts_at(d, t, fair);
    }

    fn posts(d: &mut Dealer, t: i64) -> Vec<(Instrument, Side, Bp8, i64)> {
        posts_at(d, t, 200.0)
    }

    fn posts_at(d: &mut Dealer, t: i64, fair: f64) -> Vec<(Instrument, Side, Bp8, i64)> {
        let pillars = pillars();
        let view = MarketView {
            t: SimTime(t * 1000),
            pillars: &pillars,
            fair_bp: &[fair; 2],
            open_bp: &[200.0; 2],
            best: &[(None, None); 2],
            pv01: &[PV01; 2],
            brent: None,
            auction: None,
            spreads: &[],
        };
        let mut out = Vec::new();
        d.on_step(&view, 1000, &mut out);
        let mut posts = Vec::new();
        for (k, a) in out.iter().enumerate() {
            match a {
                Action::Cancel { order_id, .. } => d.on_order_closed(*order_id),
                Action::Post {
                    instr,
                    side,
                    px,
                    size_mm,
                    ..
                } => {
                    d.on_order_ack(*instr, *side, (t * 100) as u64 + k as u64, *px);
                    posts.push((*instr, *side, *px, *size_mm));
                }
                _ => {}
            }
        }
        posts
    }

    fn zc(i: usize) -> Instrument {
        Instrument::HicpZc(pillars()[i])
    }

    #[test]
    fn width_is_a_multiple_of_the_typical_one() {
        // 5y and 10y: 1 bp wide, 4 eighths each side of 1600. At 1.5: 6 eighths.
        for (width, half) in [(1.0, 4), (1.5, 6)] {
            let mut s = seat();
            s.temperament.width = width;
            let posts = step(&mut dealer(s), 0);
            assert!(
                posts.contains(&(zc(1), Side::Buy, Bp8(1600 - half))),
                "{posts:?}"
            );
            assert!(
                posts.contains(&(zc(1), Side::Sell, Bp8(1600 + half))),
                "{posts:?}"
            );
        }
    }

    #[test]
    fn a_narrow_dealer_never_bids_above_its_own_view() {
        let mut s = seat();
        s.temperament.width = 0.8;
        let mut d = dealer(s);
        d.on_fill(1, Side::Sell, 190); // short 95k: 1.9 bp of skew, above the half-width
        let posts = step(&mut d, 0);
        let bid = posts
            .iter()
            .find(|p| p.0 == zc(1) && p.1 == Side::Buy)
            .unwrap();
        assert_eq!(bid.2, Bp8(1600));
    }

    /// Five banks show on the screen what the three anonymous dealers do: 0.6 × 25 = 15mm,
    /// half of it after a print.
    #[test]
    fn it_shows_its_share_of_the_screen() {
        let mut d = dealer(seat());
        let sizes = step_sizes(&mut d, 0);
        assert_eq!(sizes, [15; 4]);
        // A package on the 5s10s is linked: 5mm of the offer traded, 10mm are left.
        let mut out = Vec::new();
        d.on_passive_fill(999, &[(zc(1), Side::Sell, 5)], |_| 15, &mut out);
        let posted = out.iter().find_map(|a| match a {
            Action::Post { size_mm, .. } => Some(*size_mm),
            _ => None,
        });
        assert_eq!(posted, Some(10));
    }

    /// And in an auction: 0.6 × 50 = 30mm of interest at most.
    #[test]
    fn it_posts_its_share_in_an_auction() {
        let mut d = dealer(seat());
        d.on_fill(1, Side::Buy, 180);
        let pillars = pillars();
        let line = Some(crate::SeenLine {
            frozen_mid: Bp8(1600),
            flashing: false,
        });
        let sizes: Vec<i64> = (0..200)
            .flat_map(|t| {
                let view = MarketView {
                    t: SimTime(t * 1000),
                    pillars: &pillars,
                    fair_bp: &[200.0; 2],
                    open_bp: &[200.0; 2],
                    best: &[(None, None); 2],
                    pv01: &[PV01; 2],
                    brent: None,
                    auction: Some(crate::AuctionSeen {
                        session_id: 1,
                        lines: &[None, line],
                    }),
                    spreads: &[],
                };
                let mut out = Vec::new();
                d.on_step(&view, 1000, &mut out);
                out
            })
            .filter_map(|a| match a {
                Action::Interest { size_mm, .. } => Some(size_mm),
                _ => None,
            })
            .collect();
        assert!(
            !sizes.is_empty() && sizes.iter().all(|mm| *mm == 30),
            "{sizes:?}"
        );
    }

    /// An axe that buys at 220, 20 bp above its view: it asks, unless it is as short as its
    /// bucket limit (200mm) lets it be.
    #[test]
    fn it_does_not_answer_an_axe_beyond_its_bucket_limit() {
        let asks = |short_mm: i64| {
            let rng = ChaCha8Rng::seed_from_u64(9);
            let mut d = dealer(seat()).with_platforms(rng);
            d.on_fill(1, Side::Sell, short_mm);
            let pillars = pillars();
            let axe = crate::AxeSeen {
                id: 1,
                instr: zc(1),
                side: Side::Buy,
                size_mm: 25,
                px: Some(Bp8(1760)),
            };
            let mut out = Vec::new();
            for t in 0..70 {
                let view = MarketView {
                    t: SimTime(t * 1000),
                    pillars: &pillars,
                    fair_bp: &[200.0; 2],
                    open_bp: &[200.0; 2],
                    best: &[(None, None); 2],
                    pv01: &[PV01; 2],
                    brent: None,
                    auction: None,
                    spreads: &[],
                };
                d.on_platforms(&view, 1000, &[], &[axe], &[], &mut out);
                let takes = d.takes_quote(&view, zc(1), Side::Sell, Bp8(1760), 25);
                assert_eq!(takes, short_mm <= 175);
            }
            out.len()
        };
        assert_eq!((asks(0), asks(175), asks(176)), (1, 1, 0));
    }

    #[test]
    fn it_requotes_at_its_own_pace() {
        let mut s = seat();
        s.temperament.requote_ms = 6_000;
        let mut d = dealer(s);
        assert!(!step(&mut d, 0).is_empty());
        d.on_fill(1, Side::Sell, 50); // 0.5 bp of skew: to requote when its turn comes
        let at: Vec<i64> = (1..20).filter(|t| !step(&mut d, *t).is_empty()).collect();
        assert_eq!(at, [6]);
    }

    fn quotes(d: &mut Dealer, i: usize, side: Side, mm: i64) -> bool {
        let pillars = pillars();
        let view = MarketView {
            t: SimTime(0),
            pillars: &pillars,
            fair_bp: &[200.0; 2],
            open_bp: &[200.0; 2],
            best: &[(None, None); 2],
            pv01: &[PV01; 2],
            brent: None,
            auction: None,
            spreads: &[],
        };
        (0..100).any(|id| {
            let mut out = Vec::new();
            d.on_rfq(&view, id, zc(i), side, mm, 0, &mut out);
            matches!(out[0], Action::QuoteRfq { .. })
        })
    }

    #[test]
    fn it_does_not_quote_a_client_beyond_its_bucket_limit() {
        // 200mm are 100k. A client's buy leaves the dealer short.
        assert!(quotes(&mut dealer(seat()), 1, Side::Buy, 200));
        assert!(!quotes(&mut dealer(seat()), 1, Side::Buy, 201));
        // Never beyond the cap of every dealer either.
        let mut rich = seat();
        rich.bucket_dv01 = 1e6;
        rich.total_dv01 = 1e6;
        assert!(quotes(&mut dealer(rich.clone()), 1, Side::Buy, 600));
        assert!(!quotes(&mut dealer(rich), 1, Side::Buy, 601));
    }

    #[test]
    fn nor_beyond_its_total_limit_but_always_what_reduces() {
        let mut d = dealer(seat());
        d.on_fill(0, Side::Sell, 180); // short 90k in the 5y, 150k allowed in total
        assert!(quotes(&mut d, 1, Side::Buy, 120));
        assert!(!quotes(&mut d, 1, Side::Buy, 121));
        // Beyond its total, what brings it back is quoted.
        d.on_fill(1, Side::Sell, 180);
        assert!(!quotes(&mut d, 0, Side::Buy, 1));
        assert!(quotes(&mut d, 0, Side::Sell, 180));
    }

    #[test]
    fn at_its_limit_it_shows_only_the_side_that_reduces() {
        let mut d = dealer(seat());
        let first = step(&mut d, 0);
        assert_eq!(first.len(), 4);
        d.on_fill(1, Side::Sell, 200); // at the limit
        let posts = step(&mut d, 10);
        let sides: Vec<Side> = posts.iter().filter(|p| p.0 == zc(1)).map(|p| p.1).collect();
        assert_eq!(sides, [Side::Buy]);
        assert!(
            d.resting_on(zc(1), Side::Sell).is_none(),
            "its offer is pulled"
        );
    }

    /// The player sold it 100mm: it believes the market and the player short and tilts both its
    /// prices up, the bid to its own view at most.
    #[test]
    fn tilts_move_its_prices_but_never_through_its_own_view() {
        let first = |lean: f64, aggressiveness: f64, hedged: i64| {
            let mut s = seat();
            s.temperament.lean = lean;
            s.temperament.aggressiveness = aggressiveness;
            let mut d = dealer(s);
            let event = |trade_id, side, mm| Event::IdbTrade {
                trade_id,
                instr: zc(1),
                aggressor: Party::Dealer(0),
                aggressor_side: side,
                passive: Party::Player,
                passive_order: 1,
                px: Bp8(1600),
                size_mm: mm,
            };
            d.on_event(SimTime(0), &event(1, Side::Buy, 200));
            d.on_fill(1, Side::Sell, hedged); // only its own inventory, to skew it
            // It is told to look at the screen first, its reaction later.
            let screen = Screen {
                t: SimTime(10_000),
                lines: &[],
            };
            d.on_screen(&screen, &mut Vec::new());
            let posts = step(&mut d, 10);
            let px = |side| {
                posts
                    .iter()
                    .find(|p| p.0 == zc(1) && p.1 == side)
                    .map(|p| p.2.0)
            };
            (px(Side::Buy).unwrap(), px(Side::Sell).unwrap())
        };
        // 10y: 1596 / 1604 around 1600, half-width 4 eighths.
        assert_eq!(first(0.0, 0.0, 0), (1596, 1604));
        // The market is short 100k of 150k: 2/3 of a half-width, 2.67 eighths up.
        assert_eq!(first(1.0, 0.0, 0), (1598, 1607));
        // The hedge it expects: half a half-width on its offer alone.
        assert_eq!(first(0.0, 1.0, 0), (1596, 1606));
        // Short itself as well (95k): the bid stops at its own view.
        assert_eq!(first(1.0, 1.0, 190).0, 1600);
    }

    /// Dealers that see the same things around two fairs 30 bp apart, with or without a private
    /// view of it: whatever they quote, they take, lean and shade the same.
    #[test]
    fn the_fair_changes_no_decision() {
        let acts = |fair: f64, private_view_bp: f64| {
            let mut s = seat();
            s.temperament.lean = 1.0;
            s.temperament.aggressiveness = 1.0;
            let mut d = dealer(s);
            d.with_private_view(private_view_bp);
            d.on_event(
                SimTime(0),
                &Event::IdbTrade {
                    trade_id: 1,
                    instr: zc(1),
                    aggressor: Party::Dealer(0),
                    aggressor_side: Side::Buy,
                    passive: Party::Player,
                    passive_order: 1,
                    px: Bp8(1600),
                    size_mm: 100,
                },
            );
            let (mut decisions, mut tilts) = (Vec::new(), Vec::new());
            for t in 0..120 {
                let rest = Some((Bp8(1596), Bp8(1604)));
                let price = |px| Some(Price { px: Bp8(px), rest });
                let lines = [0, 1].map(|i| ScreenLine {
                    instr: zc(i),
                    bid: price(1594),
                    offer: price(if t > 60 { 1597 } else { 1604 }),
                });
                let screen = Screen {
                    t: SimTime(t * 1000),
                    lines: &lines,
                };
                let mut out = Vec::new();
                d.on_screen(&screen, &mut out);
                decisions.extend(out);
                tilts.push([d.tilt_bp(0), d.tilt_bp(1)]);
                step_at(&mut d, t, fair);
            }
            let quotes = d.resting_on(zc(1), Side::Buy);
            (decisions, tilts, quotes)
        };
        let a = acts(200.0, 0.0);
        let view = acts(200.0, 50.0);
        assert_eq!((&a.0, &a.1), (&view.0, &view.1));
        assert_ne!(a.2, view.2, "it quotes around its own view");
        let b = acts(230.0, 0.0);
        assert_eq!((&a.0, &a.1), (&b.0, &b.1));
        assert_ne!(a.2, b.2, "they quote around the fair");
        let takes = a.0.iter().filter(|x| matches!(x, Action::Aggress { .. }));
        assert!(
            takes.count() > 0 && a.1.iter().any(|t| t[1][1] > 0.0),
            "{a:?}"
        );
    }

    #[test]
    fn each_kind_of_client_has_its_own_probability() {
        let mix = FlowMix {
            ldi: 0.1,
            insurer: 0.2,
            macro_hf: 0.3,
            rv_hf: 0.4,
            corporate: 0.5,
        };
        let kinds = [
            (Archetype::Ldi, 0.1),
            (Archetype::Insurer, 0.2),
            (Archetype::MacroHf, 0.3),
            (Archetype::RvHf, 0.4),
            (Archetype::Corporate, 0.5),
        ];
        for (kind, p) in kinds {
            assert!((mix.of(kind) - p).abs() < 1e-12);
        }
    }

    // ---------- flow hedging ----------
    //
    // The seat of these tests: bucket limit 100k EUR/bp, so it keeps 30k in a tenor and starts
    // to hedge once it holds a hedging clip (25k) more, 55k. 500 EUR/bp per mm; 10y half-width
    // 0.5 bp: at fair 200, 200.5 bp = 1604 eighths, 199.5 = 1596.

    /// Hedges the dealer sends at second `t`, fair 200 bp, the 10y screen at (`bid`, `offer`)
    /// eighths, 200mm shown: (side, size, limit).
    fn flow_hedges(d: &mut Dealer, t: i64, bid: i64, offer: i64) -> Vec<(Side, i64, Bp8)> {
        flow_hedges_shown(d, t, bid, offer, 200)
    }

    /// The same, the best prices showing `shown` mm.
    fn flow_hedges_shown(
        d: &mut Dealer,
        t: i64,
        bid: i64,
        offer: i64,
        shown: i64,
    ) -> Vec<(Side, i64, Bp8)> {
        let pillars = pillars();
        let top = (Some((Bp8(bid), shown)), Some((Bp8(offer), shown)));
        let view = MarketView {
            t: SimTime(t * 1000),
            pillars: &pillars,
            fair_bp: &[200.0; 2],
            open_bp: &[200.0; 2],
            best: &[(None, None), top],
            pv01: &[PV01; 2],
            brent: None,
            auction: None,
            spreads: &[],
        };
        let mut out = Vec::new();
        d.on_step(&view, 1000, &mut out);
        out.iter()
            .filter_map(|a| match a {
                Action::Aggress {
                    instr,
                    side,
                    size_mm,
                    limit,
                    ..
                } if *instr == zc(1) => Some((*side, *size_mm, *limit)),
                _ => None,
            })
            .collect()
    }

    /// The seconds in `from..to` at which it hedges the 10y.
    fn hedge_times(d: &mut Dealer, from: i64, to: i64, bid: i64, offer: i64) -> Vec<i64> {
        (from..to)
            .filter(|t| !flow_hedges(d, *t, bid, offer).is_empty())
            .collect()
    }

    /// Its first hedges of the 10y in `1..to`.
    fn first_hedge(d: &mut Dealer, to: i64, bid: i64, offer: i64) -> Option<(Side, i64, Bp8)> {
        first_hedge_from(d, 1, to, bid, offer)
    }

    fn first_hedge_from(
        d: &mut Dealer,
        from: i64,
        to: i64,
        bid: i64,
        offer: i64,
    ) -> Option<(Side, i64, Bp8)> {
        (from..to).find_map(|t| flow_hedges(d, t, bid, offer).first().copied())
    }

    /// It wins a client's trade of `mm` 10y at second `t`, the client on `client_side`.
    fn wins_a_client(d: &mut Dealer, t: i64, client_side: Side, mm: i64) {
        let pillars = pillars();
        let view = MarketView {
            t: SimTime(t * 1000),
            pillars: &pillars,
            fair_bp: &[200.0; 2],
            open_bp: &[200.0; 2],
            best: &[(None, None); 2],
            pv01: &[PV01; 2],
            brent: None,
            auction: None,
            spreads: &[],
        };
        let quoted = (1_000 * t as u64..1_000 * t as u64 + 200).find(|id| {
            let mut out = Vec::new();
            d.on_rfq(&view, *id, zc(1), client_side, mm, 0, &mut out);
            matches!(out[0], Action::QuoteRfq { .. })
        });
        let done = Event::RfqDone {
            rfq_id: quoted.expect("it quotes"),
            winner: Party::Dealer(0),
            px: Bp8(1600),
            cover: None,
        };
        d.on_event(SimTime(t * 1000), &done);
        d.on_fill(1, client_side.opposite(), mm);
    }

    /// Short `mm` x 500 EUR/bp of 10y after a client's buy at second 0.
    fn short_after_a_client(aggressiveness: f64, mm: i64) -> Dealer {
        let mut s = seat();
        s.temperament.aggressiveness = aggressiveness;
        let mut d = dealer(s);
        flow_hedges(&mut d, 0, 1596, 1604);
        wins_a_client(&mut d, 0, Side::Buy, mm);
        d
    }

    #[test]
    fn golden_a_flow_hedge_lays_off_what_it_does_not_keep_ten_to_twenty_minutes_later() {
        // Short 120mm = 60k, above 55k: 60k - 30k = 30k = 60mm to lay off, in whole hedging
        // clips of 25k / 500 = 50mm: it buys 50mm, a half-width through its view: 1604.
        let mut d = short_after_a_client(0.0, 120);
        let at = hedge_times(&mut d, 1, 1_300, 1596, 1604);
        // Not at once: 600 to 1200 s after the client, so that other clients may offset it.
        assert!((600..=1_200).contains(&at[0]), "{at:?}");
        let mut e = short_after_a_client(0.0, 120);
        assert_eq!(
            first_hedge(&mut e, 1_300, 1596, 1604),
            Some((Side::Buy, 50, Bp8(1604)))
        );
        // Long after a client's sale, it sells, at 1596.
        let mut l = dealer(seat());
        flow_hedges(&mut l, 0, 1596, 1604);
        wins_a_client(&mut l, 0, Side::Sell, 120);
        assert_eq!(
            first_hedge(&mut l, 1_300, 1596, 1604),
            Some((Side::Sell, 50, Bp8(1596)))
        );
    }

    #[test]
    fn golden_it_pays_through_its_view_only_to_get_back_under_its_bucket_limit() {
        // Inside its limit, whatever its temper: 1604, not 1605.
        let mut d = short_after_a_client(1.0, 120);
        assert_eq!(
            first_hedge(&mut d, 1_300, 1592, 1604),
            Some((Side::Buy, 50, Bp8(1604)))
        );
        let mut d = short_after_a_client(1.0, 120);
        assert!(hedge_times(&mut d, 1, 1_300, 1592, 1605).is_empty());
        // Short 110k, beyond its 100k (another dealer's hedge filled it for 100mm): (1 + 2 x
        // 0.5) = 2 half-widths, 201 bp = 1608; 110k - 30k = 160mm, at most 2 clips, 100mm.
        let beyond = || {
            let mut d = short_after_a_client(0.5, 120);
            d.on_fill(1, Side::Sell, 100);
            d
        };
        assert_eq!(
            first_hedge(&mut beyond(), 1_300, 1592, 1608),
            Some((Side::Buy, 100, Bp8(1608)))
        );
        assert!(hedge_times(&mut beyond(), 1, 1_300, 1592, 1609).is_empty());
    }

    #[test]
    fn golden_its_neighbours_offset_part_of_a_tenor() {
        // Long 200mm of 5y (100k), short 160mm of 10y (80k) from a client. The 5y moves with
        // the 10y with weight exp(-ln(2)^2 / (2 x 0.35^2)) = 0.140735: it holds -80k + 14.07k =
        // -65.93k of 10y risk, 35.93k = 71mm to lay off: one clip, 50mm, and 21mm left for later.
        // Alone it would have had 100mm, two clips.
        let mut d = dealer(seat());
        flow_hedges(&mut d, 0, 1596, 1604);
        d.on_fill(0, Side::Buy, 200);
        wins_a_client(&mut d, 0, Side::Buy, 160);
        assert_eq!(
            first_hedge(&mut d, 1_300, 1596, 1604),
            Some((Side::Buy, 50, Bp8(1604)))
        );
        let mut alone = dealer(seat());
        flow_hedges(&mut alone, 0, 1596, 1604);
        wins_a_client(&mut alone, 0, Side::Buy, 160);
        let first = first_hedge(&mut alone, 1_300, 1596, 1604);
        assert_eq!(first, Some((Side::Buy, 100, Bp8(1604))));
    }

    #[test]
    fn it_hedges_whole_clips_whatever_the_best_price_shows() {
        // 60mm to lay off, 25mm on the offer: a clip of 50mm all the same, within its limit.
        let mut d = short_after_a_client(0.0, 120);
        let all: Vec<_> = (1..1_300)
            .flat_map(|t| flow_hedges_shown(&mut d, t, 1596, 1604, 25))
            .collect();
        assert_eq!(all[0], (Side::Buy, 50, Bp8(1604)));
    }

    #[test]
    fn what_is_left_below_a_clip_waits_for_more() {
        // After its 50mm, 10mm (5k) left above what it keeps: no hedge until a clip is due.
        let mut d = short_after_a_client(0.0, 120);
        let first = hedge_times(&mut d, 1, 1_300, 1596, 1604)[0];
        d.on_fill(1, Side::Buy, 50);
        assert!(hedge_times(&mut d, first + 1, first + 3_000, 1596, 1604).is_empty());
        // Another client: 10mm + 45mm = 55mm, one clip.
        wins_a_client(&mut d, first + 3_000, Side::Buy, 45);
        let next = first_hedge_from(&mut d, first + 3_001, first + 4_300, 1596, 1604);
        assert_eq!(next, Some((Side::Buy, 50, Bp8(1604))));
    }

    #[test]
    fn it_keeps_a_small_risk_and_starts_only_beyond_a_clip_more() {
        // 25k: within what it keeps; 50k: 20k more, less than a clip.
        for mm in [50, 100] {
            let mut d = short_after_a_client(1.0, mm);
            assert!(hedge_times(&mut d, 1, 3_000, 1596, 1600).is_empty(), "{mm}");
        }
        // Another client takes it to 60k: it hedges.
        let mut d = short_after_a_client(0.0, 100);
        wins_a_client(&mut d, 10, Side::Buy, 20);
        assert!(!hedge_times(&mut d, 11, 1_300, 1596, 1604).is_empty());
    }

    #[test]
    fn it_hedges_again_half_a_minute_to_a_minute_and_a_half_later_while_it_holds() {
        for mm in [120, 160, 200] {
            let mut d = short_after_a_client(0.0, mm);
            // Its hedges do not fill here: it goes on.
            let at = hedge_times(&mut d, 1, 3_000, 1596, 1604);
            assert!(at.len() > 5, "{at:?}");
            for w in at.windows(2) {
                assert!((30..=90).contains(&(w[1] - w[0])), "{at:?}");
            }
        }
    }

    #[test]
    fn a_price_it_refuses_leaves_it_to_hedge_as_soon_as_the_screen_comes_back() {
        let mut d = short_after_a_client(0.0, 120);
        assert!(hedge_times(&mut d, 1, 1_300, 1596, 1605).is_empty());
        assert_eq!(hedge_times(&mut d, 1_300, 1_301, 1596, 1604), [1_300]);
    }

    #[test]
    fn more_client_risk_makes_it_wait_again() {
        let mut d = short_after_a_client(0.0, 120);
        let first = hedge_times(&mut d, 1, 1_300, 1596, 1604)[0];
        let mut e = short_after_a_client(0.0, 120);
        hedge_times(&mut e, 1, first + 1, 1596, 1604);
        wins_a_client(&mut e, first + 1, Side::Buy, 20);
        let next = hedge_times(&mut e, first + 1, first + 1_400, 1596, 1604)[0];
        assert!(
            (first + 601..=first + 1_201).contains(&next),
            "{first} {next}"
        );
    }

    #[test]
    fn what_other_dealers_hedges_leave_it_is_hedged_only_beyond_its_limit() {
        // Short 80k from a passive fill, no client: it shows it, it does not hit anyone.
        let mut d = dealer(seat());
        flow_hedges(&mut d, 0, 1596, 1604);
        d.on_fill(1, Side::Sell, 160);
        assert!(hedge_times(&mut d, 1, 3_000, 1596, 1604).is_empty());
    }

    #[test]
    fn once_back_within_what_it_keeps_it_waits_for_the_next_client() {
        let mut d = short_after_a_client(0.0, 120);
        let first = hedge_times(&mut d, 1, 1_300, 1596, 1604)[0];
        d.on_fill(1, Side::Buy, 60); // its hedge filled: 30k left
        flow_hedges(&mut d, first + 1, 1596, 1604);
        d.on_fill(1, Side::Sell, 100); // passive again, 80k: not a client
        assert!(hedge_times(&mut d, first + 2, first + 3_000, 1596, 1604).is_empty());
    }

    #[test]
    fn a_dealer_without_a_bank_hedges_as_before() {
        // The anonymous dealers keep the rule of `dealer.rs`: nothing under 70k EUR/bp.
        let rng = |s| ChaCha8Rng::seed_from_u64(s);
        let mut d = Dealer::new(0, 2, rng(1), rng(2), &[], &mut rng(3), rng(4));
        flow_hedges(&mut d, 0, 1596, 1604);
        d.on_fill(1, Side::Sell, 120);
        assert!(hedge_times(&mut d, 1, 3_000, 1596, 1604).is_empty());
    }
}
