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

/// How sure a trader can be of the others' positions (fitted, `belief_calibration.rs`).
pub(crate) const BELIEF: Params = Params {
    named_sd: [2_000.0, 3_000.0, 5_000.0, 4_000.0, 10_000.0, 25_000.0],
    market_sd: [12_000.0, 42_000.0, 68_000.0, 42_000.0, 145_000.0, 235_000.0],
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
                d.on_platforms(&view, 1000, &[], &[axe], &mut out);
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
}
