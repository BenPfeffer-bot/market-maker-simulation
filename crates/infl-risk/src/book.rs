//! The player's book.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use infl_core::{Bp8, Instrument, Party, Side, SimTime, Tenor};
use infl_curves::{CurveError, DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::{Direction, PricingError, Zcis};

/// Risk buckets in years (PLAN_PROMPT.md).
pub const BUCKETS: [u32; 6] = [2, 5, 10, 15, 20, 30];

/// Splits a tenor's risk over the two neighbouring buckets, linearly in years.
/// Tenors at or below 2y go fully to 2y; at or above 30y fully to 30y.
pub fn bucket_weights(years: u32) -> Vec<(usize, f64)> {
    if years <= BUCKETS[0] {
        return vec![(0, 1.0)];
    }
    if years >= BUCKETS[5] {
        return vec![(5, 1.0)];
    }
    let hi = BUCKETS
        .iter()
        .position(|b| *b >= years)
        .expect("inside range");
    if BUCKETS[hi] == years {
        return vec![(hi, 1.0)];
    }
    let (a, b) = (BUCKETS[hi - 1], BUCKETS[hi]);
    let w = f64::from(years - a) / f64::from(b - a);
    vec![(hi - 1, 1.0 - w), (hi, w)]
}

/// EUR per bp for +1 EUR mm long inflation, by tenor.
#[derive(Clone, Debug, PartialEq)]
pub struct Pv01Table {
    per_mm: BTreeMap<Tenor, f64>,
}

impl Pv01Table {
    pub fn from_map(per_mm: BTreeMap<Tenor, f64>) -> Self {
        Self { per_mm }
    }

    /// Builds the table with the full ZCIS pricer: a 1mm par swap per pillar.
    pub fn from_curves(
        trade_date: NaiveDate,
        infl_open: &[(Tenor, f64)],
        disc_open: &[(Tenor, f64)],
        fixings: &FixingSeries,
        seasonality_years: u32,
    ) -> Result<Self, PricingError> {
        let known = fixings.known_as_of(trade_date);
        let (last, _) = known.last().ok_or(CurveError::BadPillars)?;
        let seas = Seasonality::estimate(&known, last, seasonality_years)?;
        let probe = Zcis::spot_start(trade_date, infl_open[0].0, Bp8(0), 1, Direction::PayFixed);
        let infl = InflationCurve::new(probe.base_month(), infl_open.to_vec(), seas, known)?;
        let disc = DiscountCurve::new(trade_date, disc_open.to_vec())?;
        let mut per_mm = BTreeMap::new();
        for (tenor, rate) in infl_open {
            let swap = Zcis::spot_start(
                trade_date,
                *tenor,
                Bp8::from_rate_nearest(*rate),
                1_000_000,
                Direction::PayFixed,
            );
            per_mm.insert(*tenor, swap.risk(&infl, &disc)?.pv01);
        }
        Ok(Self { per_mm })
    }

    pub fn get(&self, t: Tenor) -> f64 {
        *self
            .per_mm
            .get(&t)
            .unwrap_or_else(|| panic!("no PV01 for {t}"))
    }
}

/// Where a trade was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TradeVenue {
    Rfq(u64),
    Idb(u64),
    Auction(u64),
    /// One leg of a package: both legs have its trade id.
    Spread(u64),
}

/// How a trade was done, from the player's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeRole {
    /// Won a client RFQ.
    Rfq,
    /// Crossed the spread on the IDB.
    IdbAggressive,
    /// Was hit or lifted on a resting IDB order.
    IdbPassive,
    /// Crossed at the frozen mid of an auction.
    Auction,
    /// A leg of a spread traded by crossing its bid/offer.
    SpreadAggressive,
    /// A leg of a resting spread order that was hit or lifted.
    SpreadPassive,
}

impl TradeRole {
    /// The player crossed the spread, so the trade may move the market.
    pub fn is_aggressive(self) -> bool {
        matches!(self, Self::IdbAggressive | Self::SpreadAggressive)
    }
}

/// One of the player's trades.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeRecord {
    pub t: SimTime,
    pub instr: Instrument,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub counterparty: Party,
    pub venue: TradeVenue,
    pub role: TradeRole,
    /// IDB mid excluding the player's own orders just before the trade, bp (the last one
    /// seen when the book is not two-sided). Every fill of one order has the same mid.
    pub mid_bp: f64,
    /// Latent fair just before the trade, so without the trade's own impact, bp.
    pub fair_bp: f64,
    /// `mid_bp` is the latent fair, so it already holds the impact of the player's earlier
    /// orders, even at the same time. The session never records it so: its mid is observable.
    pub mid_is_fair: bool,
    /// Position of the order in the session: the same for all its fills, larger for later
    /// orders.
    pub order_seq: u64,
    /// Signed EUR/bp of the trade that moved the latent fair as the player's own flow (+ =
    /// paid): zero unless aggressive, and without what hedges client flow already in the
    /// market.
    pub impact_dv01: f64,
}

/// The player's book.
#[derive(Clone, Debug)]
pub struct Book {
    pv01: Pv01Table,
    trades: Vec<TradeRecord>,
    positions: BTreeMap<Instrument, i64>,
}

impl Book {
    pub fn new(pv01: Pv01Table) -> Self {
        Self {
            pv01,
            trades: Vec::new(),
            positions: BTreeMap::new(),
        }
    }

    pub fn pv01_table(&self) -> &Pv01Table {
        &self.pv01
    }

    pub fn add_trade(&mut self, t: TradeRecord) {
        *self.positions.entry(t.instr).or_insert(0) += t.side.sign() * t.size_mm;
        self.trades.push(t);
    }

    pub fn trades(&self) -> &[TradeRecord] {
        &self.trades
    }

    /// Net position in EUR mm (+ = long inflation).
    pub fn position(&self, instr: Instrument) -> i64 {
        self.positions.get(&instr).copied().unwrap_or(0)
    }

    /// Non-zero positions.
    pub fn positions(&self) -> Vec<(Instrument, i64)> {
        self.positions
            .iter()
            .filter(|(_, v)| **v != 0)
            .map(|(k, v)| (*k, *v))
            .collect()
    }

    /// How much can be traded on `side` before the position is flat, EUR mm.
    pub fn reducible_mm(&self, instr: Instrument, side: Side) -> i64 {
        (-side.sign() * self.position(instr)).max(0)
    }

    /// EUR/bp by instrument.
    pub fn dv01(&self, instr: Instrument) -> f64 {
        self.position(instr) as f64 * self.pv01.get(instr.tenor())
    }

    /// EUR/bp per bucket (2/5/10/15/20/30y).
    pub fn dv01_buckets(&self) -> [f64; 6] {
        let mut out = [0.0; 6];
        for (instr, _) in self.positions() {
            let d = self.dv01(instr);
            for (b, w) in bucket_weights(instr.tenor().n_years()) {
                out[b] += w * d;
            }
        }
        out
    }

    pub fn total_dv01(&self) -> f64 {
        self.dv01_buckets().iter().sum()
    }

    /// Mark-to-market PnL in EUR, `mark_bp(instr)` giving the mark in bp.
    pub fn pnl(&self, mark_bp: impl Fn(Instrument) -> f64) -> f64 {
        self.trades
            .iter()
            .map(|t| {
                t.side.sign() as f64
                    * t.size_mm as f64
                    * self.pv01.get(t.instr.tenor())
                    * (mark_bp(t.instr) - t.px.as_bp())
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    fn table() -> Pv01Table {
        Pv01Table::from_map(
            [(ty(7), 600.0), (ty(10), 900.0), (ty(30), 2000.0)]
                .into_iter()
                .collect(),
        )
    }

    fn trade(n: u32, side: Side, px: i64, size: i64) -> TradeRecord {
        TradeRecord {
            t: SimTime(0),
            instr: Instrument::HicpZc(ty(n)),
            side,
            px: Bp8(px),
            size_mm: size,
            counterparty: Party::Dealer(1),
            venue: TradeVenue::Idb(1),
            role: TradeRole::IdbAggressive,
            mid_bp: 245.0,
            fair_bp: 245.0,
            mid_is_fair: false,
            order_seq: 0,
            impact_dv01: 0.0,
        }
    }

    #[test]
    fn golden_bucket_weights() {
        assert_eq!(bucket_weights(1), vec![(0, 1.0)]);
        assert_eq!(bucket_weights(10), vec![(2, 1.0)]);
        // 7y: between 5y and 10y, 2/5 of the way → 0.6 in 5y, 0.4 in 10y.
        let w = bucket_weights(7);
        assert_eq!((w[0].0, w[1].0), (1, 2));
        assert!((w[0].1 - 0.6).abs() < 1e-12 && (w[1].1 - 0.4).abs() < 1e-12);
        assert_eq!(bucket_weights(30), vec![(5, 1.0)]);
    }

    #[test]
    fn golden_positions_dv01_pnl() {
        let mut b = Book::new(table());
        // Buy 50mm 10y at 245.000 bp (1960 ticks), sell 20mm 10y at 245.25 (1962).
        b.add_trade(trade(10, Side::Buy, 1960, 50));
        b.add_trade(trade(10, Side::Sell, 1962, 20));
        b.add_trade(trade(7, Side::Sell, 1960, 25));
        assert_eq!(b.position(Instrument::HicpZc(ty(10))), 30);
        // DV01: 10y 30·900 = 27,000; 7y −25·600 = −15,000 split 0.6/0.4.
        let bk = b.dv01_buckets();
        assert!((bk[1] - (-9_000.0)).abs() < 1e-9);
        assert!((bk[2] - (27_000.0 - 6_000.0)).abs() < 1e-9);
        // Mark 10y at 246.0, 7y at 245.0:
        // 50·900·(246 − 245) − 20·900·(246 − 245.25) − 25·600·(245 − 245) = 45,000 − 13,500 = 31,500.
        let pnl = b.pnl(|i| if i.tenor() == ty(10) { 246.0 } else { 245.0 });
        assert!((pnl - 31_500.0).abs() < 1e-9);
        // Long 30mm 10y: 30mm can be sold before it flips, nothing bought; the 7y is short.
        assert_eq!(b.reducible_mm(Instrument::HicpZc(ty(10)), Side::Sell), 30);
        assert_eq!(b.reducible_mm(Instrument::HicpZc(ty(10)), Side::Buy), 0);
        assert_eq!(b.reducible_mm(Instrument::HicpZc(ty(7)), Side::Buy), 25);
        assert_eq!(b.reducible_mm(Instrument::HicpZc(ty(30)), Side::Buy), 0);
    }

    #[test]
    fn golden_pv01_table_from_the_real_pricer() {
        let fx =
            FixingSeries::from_csv_str(include_str!("../../../data/fixings/hicpxt_ea_i15.csv"))
                .unwrap();
        let infl: Vec<(Tenor, f64)> = [(1, 0.0245), (10, 0.0209), (30, 0.0224)]
            .iter()
            .map(|(n, r)| (ty(*n), *r))
            .collect();
        let disc = vec![(ty(1), 0.021), (ty(30), 0.0285)];
        let t = Pv01Table::from_curves(
            NaiveDate::from_ymd_opt(2026, 3, 3).unwrap(),
            &infl,
            &disc,
            &fx,
            10,
        )
        .unwrap();
        // Par ZC swap of 1mm: PV = N·DF·((1 + k)^T − (1 + r)^T), so per bp of k it is
        // N·T·(1 + k)^(T−1)·DF·1e-4. 1y: 100·e^{−0.021} = 97.9. 10y, DF log-linear between
        // 1y and 30y: ln DF = −0.021 − 9/29·0.834 = −0.27983, 1000·1.0209^9·e^{−0.27983} =
        // 910.6. 30y: 3000·1.0224^29·e^{−0.855} = 2,426 (2,434 on the sample curves).
        // Day counts and the spot lag are worth under 1%.
        for (n, want) in [(1, 97.9), (10, 910.6), (30, 2_426.0)] {
            let got = t.get(ty(n));
            assert!((got / want - 1.0).abs() < 0.01, "{n}y: {got}, want {want}");
        }
    }
}
