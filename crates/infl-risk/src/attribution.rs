//! PnL attribution of the player's book.
//!
//! Per trade k, with w = side·size·PV01 and linear marking at T (end of session):
//!
//! - RFQ client edge, IDB bid/offer earned or paid, auction, spread: w·(mid_k − px), by role
//!   (the legs of a package are two trades, its whole edge on the long one);
//! - own impact: w·(I(T) − I(t_k)), where I is the impact on the trade's pillar of the
//!   player's aggressive IDB and spread trades only, in any tenor, less what hedges client flow (it
//!   moved the market when the client traded: see `TradeRecord::impact_dv01`). I(t_k) is what the reference already holds:
//!   trades strictly earlier than t_k, plus, when the reference is the latent fair, the
//!   player's earlier orders at t_k (the fair moves at once, the IDB mid does not). The
//!   fills of one order never impact each other: they share one reference. Client
//!   flow won by RFQ would have traded with another dealer, so it is not own impact, and
//!   an auction cross leaves no net flow;
//! - market: w·(mark_T − mid_k) − own impact;
//! - carry and basis: zero (intraday, linear, ZC outrights only).
//!
//! The components sum to `Book::pnl` exactly. The own impact / market split is
//! approximate: impact acts on the latent fair, which the IDB mid follows loosely.

use std::collections::BTreeMap;
use std::ops::AddAssign;

use infl_core::{Instrument, SimTime};

use crate::{Book, TradeRecord, TradeRole};

/// PnL by cause, EUR. Costs are negative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PnlSplit {
    pub client_edge: f64,
    pub bid_offer_earned: f64,
    pub bid_offer_paid: f64,
    pub own_impact: f64,
    pub market: f64,
    pub carry: f64,
    pub basis: f64,
    /// Auction fills at the frozen mid, against the IDB mid when they traded.
    pub auction: f64,
    /// Packages against the mids of their legs: earned when passive, paid when aggressive. It
    /// sits on the long leg, the short one trades at its mid (up to the rounding).
    pub spread: f64,
}

impl PnlSplit {
    /// Sum of all the components.
    pub fn total(&self) -> f64 {
        self.client_edge
            + self.bid_offer_earned
            + self.bid_offer_paid
            + self.own_impact
            + self.market
            + self.carry
            + self.basis
            + self.auction
            + self.spread
    }
}

impl AddAssign for PnlSplit {
    fn add_assign(&mut self, o: Self) {
        self.client_edge += o.client_edge;
        self.bid_offer_earned += o.bid_offer_earned;
        self.bid_offer_paid += o.bid_offer_paid;
        self.own_impact += o.own_impact;
        self.market += o.market;
        self.carry += o.carry;
        self.basis += o.basis;
        self.auction += o.auction;
        self.spread += o.spread;
    }
}

/// Attribution of a book's PnL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attribution {
    pub total: PnlSplit,
    /// Same order as `Book::trades`.
    pub by_trade: Vec<PnlSplit>,
    pub by_instr: BTreeMap<Instrument, PnlSplit>,
}

/// Splits the PnL of `book` by cause. `end` must not be earlier than the last trade.
/// `mark_bp` gives the mark at `end`; `impact_bp(from, onto, q, dt)` the impact in bp on
/// `onto` of a signed flow of q EUR/bp (+ = paid) in `from`, dt ms after it traded.
pub fn attribute(
    book: &Book,
    end: SimTime,
    mark_bp: impl Fn(Instrument) -> f64,
    impact_bp: impl Fn(
        Instrument,
        Instrument,
        f64, /* signed EUR/bp */
        i64, /* ms since */
    ) -> f64,
) -> Attribution {
    // Impact at `at` on `instr` of the player's aggressive trades accepted by `counts`.
    let impact = |instr: Instrument, at: SimTime, counts: &dyn Fn(&TradeRecord) -> bool| -> f64 {
        book.trades()
            .iter()
            .filter(|j| j.role.is_aggressive() && counts(j))
            .map(|j| impact_bp(j.instr, instr, j.impact_dv01, at.0 - j.t.0))
            .sum()
    };
    let mut out = Attribution::default();
    for k in book.trades() {
        let w = k.side.sign() as f64 * k.size_mm as f64 * book.pv01_table().get(k.instr.tenor());
        let edge = w * (k.mid_bp - k.px.as_bp());
        let before = |j: &TradeRecord| {
            j.t < k.t || (k.mid_is_fair && j.t == k.t && j.order_seq < k.order_seq)
        };
        let own_impact = w * (impact(k.instr, end, &|_| true) - impact(k.instr, k.t, &before));
        let mut split = PnlSplit {
            own_impact,
            market: w * (mark_bp(k.instr) - k.mid_bp) - own_impact,
            ..PnlSplit::default()
        };
        match k.role {
            TradeRole::Rfq => split.client_edge = edge,
            TradeRole::IdbPassive => split.bid_offer_earned = edge,
            TradeRole::IdbAggressive => split.bid_offer_paid = edge,
            TradeRole::Auction => split.auction = edge,
            TradeRole::SpreadAggressive | TradeRole::SpreadPassive => split.spread = edge,
        }
        out.total += split;
        *out.by_instr.entry(k.instr).or_default() += split;
        out.by_trade.push(split);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pv01Table, TradeVenue};
    use infl_core::{Bp8, Party, Side, Tenor};

    fn instr(n: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(n).unwrap())
    }

    fn book() -> Book {
        Book::new(Pv01Table::from_map(
            [(instr(7).tenor(), 600.0), (instr(10).tenor(), 900.0)]
                .into_iter()
                .collect(),
        ))
    }

    /// `px` in bp8 ticks, `mid` in bp.
    fn trade(
        t_s: i64,
        n: u32,
        role: TradeRole,
        side: Side,
        size_mm: i64,
        px: i64,
        mid: f64,
    ) -> TradeRecord {
        TradeRecord {
            t: SimTime(t_s * SimTime::SECOND),
            instr: instr(n),
            side,
            px: Bp8(px),
            size_mm,
            counterparty: Party::Dealer(1),
            venue: match role {
                TradeRole::Rfq => TradeVenue::Rfq(1),
                TradeRole::Auction => TradeVenue::Auction(1),
                TradeRole::SpreadAggressive | TradeRole::SpreadPassive => TradeVenue::Spread(1),
                _ => TradeVenue::Idb(1),
            },
            role,
            mid_bp: mid,
            fair_bp: mid,
            mid_is_fair: false,
            order_seq: t_s as u64,
            // What an aggressive trade moves the market with; the 7y has 600, the 10y 900.
            impact_dv01: match role {
                TradeRole::IdbAggressive | TradeRole::SpreadAggressive => {
                    side.sign() as f64 * size_mm as f64 * if n == 7 { 600.0 } else { 900.0 }
                }
                _ => 0.0,
            },
        }
    }

    /// Toy kernel: 0.02 bp per 900 EUR/bp (per mm of 10y), halved from 10 minutes on, half
    /// of it on the other tenor.
    fn kernel(from: Instrument, onto: Instrument, dv01: f64, dt_ms: i64) -> f64 {
        let cross = if from == onto { 1.0 } else { 0.5 };
        cross * 0.02 * dv01 / 900.0 * if dt_ms >= 600_000 { 0.5 } else { 1.0 }
    }

    /// [client edge, earned, paid, own impact, market, carry, basis], no auction.
    #[track_caller]
    fn assert_split(s: &PnlSplit, want: [f64; 7]) {
        assert!(s.auction.abs() < 1e-6, "auction {}", s.auction);
        assert_split_ex_auction(s, want);
    }

    #[track_caller]
    fn assert_split_ex_auction(s: &PnlSplit, want: [f64; 7]) {
        let got = [
            s.client_edge,
            s.bid_offer_earned,
            s.bid_offer_paid,
            s.own_impact,
            s.market,
            s.carry,
            s.basis,
        ];
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6),
            "got {got:?}, want {want:?}"
        );
    }

    #[test]
    fn golden_split_of_rfq_hedge_and_passive_fill() {
        let mut b = book();
        // A: RFQ, buy 50mm 10y at 244.75, mid 245.0. B: one minute in, hedge 20mm by
        // hitting 244.875, mid 245.0. C: at two minutes, 10mm lifted on a 245.25 offer,
        // mid 245.125. D: RFQ, sell 25mm 7y at 245.0, mid 244.5.
        b.add_trade(trade(0, 10, TradeRole::Rfq, Side::Buy, 50, 1958, 245.0));
        b.add_trade(trade(
            60,
            10,
            TradeRole::IdbAggressive,
            Side::Sell,
            20,
            1959,
            245.0,
        ));
        b.add_trade(trade(
            120,
            10,
            TradeRole::IdbPassive,
            Side::Sell,
            10,
            1962,
            245.125,
        ));
        b.add_trade(trade(180, 7, TradeRole::Rfq, Side::Sell, 25, 1960, 244.5));
        // T = 11 min; marks: 10y 244.5, 7y 245.5.
        let mark = |i: Instrument| if i == instr(10) { 244.5 } else { 245.5 };
        let a = attribute(&b, SimTime(660_000), mark, kernel);

        // Only B impacts, 10y: I(T) = 0.02·(−20)·0.5 = −0.2 bp (10 min old).
        // I(A) = I(B) = 0; I(C) = 0.02·(−20) = −0.4 bp (1 min old).
        assert_eq!(a.by_trade.len(), 4);
        // A: w = 50·900 = 45,000. Edge 45,000·0.25 = 11,250. Impact 45,000·(−0.2) = −9,000.
        // Market 45,000·(244.5 − 245) + 9,000 = −13,500.
        assert_split(
            &a.by_trade[0],
            [11_250.0, 0.0, 0.0, -9_000.0, -13_500.0, 0.0, 0.0],
        );
        // B: w = −18,000. Paid −18,000·0.125 = −2,250. Impact −18,000·(−0.2) = 3,600.
        // Market −18,000·(−0.5) − 3,600 = 5,400.
        assert_split(
            &a.by_trade[1],
            [0.0, 0.0, -2_250.0, 3_600.0, 5_400.0, 0.0, 0.0],
        );
        // C: w = −9,000. Earned −9,000·(−0.125) = 1,125. Impact −9,000·(−0.2 + 0.4) =
        // −1,800. Market −9,000·(244.5 − 245.125) + 1,800 = 7,425.
        assert_split(
            &a.by_trade[2],
            [0.0, 1_125.0, 0.0, -1_800.0, 7_425.0, 0.0, 0.0],
        );
        // D: w = −15,000. Edge −15,000·(−0.5) = 7,500. B is felt in the 7y by half: I(D) =
        // −0.2 (2 min old), I(T) = −0.1. Impact −15,000·(−0.1 + 0.2) = −1,500.
        // Market −15,000·1 + 1,500 = −13,500.
        assert_split(
            &a.by_trade[3],
            [7_500.0, 0.0, 0.0, -1_500.0, -13_500.0, 0.0, 0.0],
        );
        // 10y = A + B + C; 7y = D; the total is their sum.
        assert_eq!(a.by_instr.len(), 2);
        assert_split(
            &a.by_instr[&instr(10)],
            [11_250.0, 1_125.0, -2_250.0, -7_200.0, -675.0, 0.0, 0.0],
        );
        assert_split(
            &a.by_instr[&instr(7)],
            [7_500.0, 0.0, 0.0, -1_500.0, -13_500.0, 0.0, 0.0],
        );
        assert_split(
            &a.total,
            [18_750.0, 1_125.0, -2_250.0, -8_700.0, -14_175.0, 0.0, 0.0],
        );
        // 18,750 + 1,125 − 2,250 − 8,700 − 14,175 = −5,250, and by hand from the prices:
        // A −11,250, B 6,750, C 6,750, D −7,500.
        assert!((a.total.total() + 5_250.0).abs() < 1e-6);
        assert!((a.total.total() - b.pnl(mark)).abs() < 1e-6);
    }

    #[test]
    fn fills_of_one_order_do_not_impact_each_other() {
        // A 30mm sweep of two levels: 10mm at 245.125, 20mm at 245.25, one mid 245.0.
        let mut b = book();
        for (size, px) in [(10, 1961), (20, 1962)] {
            b.add_trade(trade(
                0,
                10,
                TradeRole::IdbAggressive,
                Side::Buy,
                size,
                px,
                245.0,
            ));
        }
        let a = attribute(&b, SimTime(60_000), |_| 246.0, kernel);
        // I(T) = 0.02·30 = 0.6 bp, I at both fills = 0.
        // First: w = 9,000; paid −1,125; impact 5,400; market 9,000 − 5,400.
        assert_split(
            &a.by_trade[0],
            [0.0, 0.0, -1_125.0, 5_400.0, 3_600.0, 0.0, 0.0],
        );
        // Second: w = 18,000; paid −4,500; impact 10,800; market 18,000 − 10,800.
        assert_split(
            &a.by_trade[1],
            [0.0, 0.0, -4_500.0, 10_800.0, 7_200.0, 0.0, 0.0],
        );
    }

    #[test]
    fn the_hedge_of_client_flow_is_not_own_impact() {
        // A: sell 20mm to a client. B: lift 30mm, 20mm of which hedge that flow, already in
        // the market: only 10mm (9,000 EUR/bp) are the player's own impact.
        let mut b = book();
        b.add_trade(trade(0, 10, TradeRole::Rfq, Side::Sell, 20, 1961, 245.0));
        let mut lift = trade(60, 10, TradeRole::IdbAggressive, Side::Buy, 30, 1961, 245.0);
        lift.impact_dv01 = 9_000.0;
        b.add_trade(lift);
        let mark = |_| 245.5;
        let a = attribute(&b, SimTime(120_000), mark, kernel);
        // I(T) = 0.02·10 = 0.2 bp. A: w = −18,000 → −3,600. B: w = 27,000 → 5,400.
        assert!((a.by_trade[0].own_impact + 3_600.0).abs() < 1e-6);
        assert!((a.by_trade[1].own_impact - 5_400.0).abs() < 1e-6);
        assert!((a.total.total() - b.pnl(mark)).abs() < 1e-6);
    }

    #[test]
    fn golden_split_of_an_auction_fill() {
        let mut b = book();
        // A: lift 20mm 10y at 245.125, mid 245.0. B: one minute in, an auction cross sells
        // 10mm at the frozen 245.5, mid 245.25. Both marked at 246.0, two minutes in.
        b.add_trade(trade(
            0,
            10,
            TradeRole::IdbAggressive,
            Side::Buy,
            20,
            1961,
            245.0,
        ));
        b.add_trade(trade(
            60,
            10,
            TradeRole::Auction,
            Side::Sell,
            10,
            1964,
            245.25,
        ));
        let mark = |_| 246.0;
        let a = attribute(&b, SimTime(120_000), mark, kernel);
        // The cross leaves no net flow: only A impacts, I = 0.02·20 = 0.4 bp throughout.
        // A: w = 18,000. Paid −18,000·0.125 = −2,250. Impact 7,200. Market 18,000 − 7,200.
        assert_split(
            &a.by_trade[0],
            [0.0, 0.0, -2_250.0, 7_200.0, 10_800.0, 0.0, 0.0],
        );
        // B: w = −9,000. Auction −9,000·(245.25 − 245.5) = 2,250. Impact −9,000·(0.4 − 0.4).
        // Market −9,000·(246 − 245.25) = −6,750.
        assert!((a.by_trade[1].auction - 2_250.0).abs() < 1e-6);
        assert_split_ex_auction(&a.by_trade[1], [0.0, 0.0, 0.0, 0.0, -6_750.0, 0.0, 0.0]);
        // By hand from the prices: 18,000·0.875 − 9,000·0.5 = 11,250.
        assert!((a.total.total() - 11_250.0).abs() < 1e-6);
        assert!((a.total.total() - b.pnl(mark)).abs() < 1e-6);
        assert!((a.by_instr[&instr(10)].auction - 2_250.0).abs() < 1e-6);
    }

    /// A 7s10s bought at 5.5 bp: 20mm of 10y (18,000 EUR/bp) against 30mm of 7y. The 7y leg is
    /// at its mid, 240.0 (1920 eighths); the 10y leg at 245.5, its mid being 245.0.
    fn package(role: TradeRole) -> Book {
        let mut b = book();
        b.add_trade(trade(0, 7, role, Side::Sell, 30, 1920, 240.0));
        b.add_trade(trade(0, 10, role, Side::Buy, 20, 1964, 245.0));
        b
    }

    /// Two minutes in: 7y 240.25, 10y 246.0.
    fn package_mark(i: Instrument) -> f64 {
        if i == instr(7) { 240.25 } else { 246.0 }
    }

    #[test]
    fn golden_split_of_an_aggressive_spread() {
        let b = package(TradeRole::SpreadAggressive);
        let a = attribute(&b, SimTime(120_000), package_mark, kernel);
        // Legs of −18,000 and +18,000 EUR/bp: 0.4 bp on themselves, 0.2 bp on each other, so
        // I(7y) = −0.2 and I(10y) = +0.2 throughout.
        // 7y: no edge. Impact −18,000·−0.2 = 3,600. Market −18,000·0.25 − 3,600 = −8,100.
        assert!(a.by_trade[0].spread.abs() < 1e-6);
        assert_split(&a.by_trade[0], [0.0, 0.0, 0.0, 3_600.0, -8_100.0, 0.0, 0.0]);
        // 10y: spread line 18,000·(245 − 245.5) = −9,000. Impact 3,600. Market 18,000 − 3,600.
        assert!((a.by_trade[1].spread + 9_000.0).abs() < 1e-6);
        assert_split(&a.by_trade[1], [0.0, 0.0, 0.0, 3_600.0, 14_400.0, 0.0, 0.0]);
        // By hand from the prices: 18,000·(246 − 245.5) − 18,000·(240.25 − 240) = 4,500.
        assert!((a.total.total() - 4_500.0).abs() < 1e-6);
        assert!((a.total.total() - b.pnl(package_mark)).abs() < 1e-6);
        assert!((a.total.spread + 9_000.0).abs() < 1e-6);
        assert!((a.by_instr[&instr(10)].spread + 9_000.0).abs() < 1e-6);
    }

    #[test]
    fn golden_split_of_a_passive_spread() {
        let b = package(TradeRole::SpreadPassive);
        let a = attribute(&b, SimTime(120_000), package_mark, kernel);
        // Nothing of it moved the market as the player's own.
        assert!((a.total.spread + 9_000.0).abs() < 1e-6);
        assert_split(&a.total, [0.0, 0.0, 0.0, 0.0, 13_500.0, 0.0, 0.0]);
        assert!((a.total.total() - b.pnl(package_mark)).abs() < 1e-6);
    }

    #[test]
    fn empty_book_is_all_zeros() {
        let a = attribute(&book(), SimTime(660_000), |_| 245.0, kernel);
        assert_split(&a.total, [0.0; 7]);
        assert!(a.by_trade.is_empty() && a.by_instr.is_empty());
        assert!(a.total.total().abs() < 1e-12);
    }

    #[test]
    fn golden_split_total_and_add_assign() {
        let mut s = PnlSplit {
            client_edge: 1.0,
            bid_offer_earned: 2.0,
            bid_offer_paid: -4.0,
            own_impact: 8.0,
            market: 16.0,
            carry: 32.0,
            basis: 64.0,
            auction: 128.0,
            spread: 256.0,
        };
        // 1 + 2 − 4 + 8 + 16 + 32 + 64 + 128 + 256 = 503.
        assert!((s.total() - 503.0).abs() < 1e-12);
        s += s;
        assert!((s.auction - 256.0).abs() < 1e-12);
        assert!((s.spread - 512.0).abs() < 1e-12);
        assert_split_ex_auction(&s, [2.0, 4.0, -8.0, 16.0, 32.0, 64.0, 128.0]);
    }
}
