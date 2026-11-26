//! Positions by line: net and gross, average entry, realised and open PnL, PnL by origin.
//!
//! **Average entry** is the average cost, restarted when the line is flat or changes sign: a
//! trade that adds moves it, one that closes does not, and realises the difference between its
//! price and that average. Realised plus open is the marked PnL of the line whatever the
//! method, so the line sums to the official PnL.
//!
//! **Origins**, from public mids only (the mid of the others' prices just before each trade):
//! what a trade earned against the mid goes to the client when it answers an RFQ, to market
//! making when a price of the player's was hit or lifted, to hedging when the player crossed or
//! dealt in an auction. The move of the mid since then is the position's.

use std::collections::BTreeMap;
use std::ops::AddAssign;

use infl_core::{Side, SimTime};

use crate::line::find;
use crate::{CarryRoll, Channel, Fill, Line, LineId};

/// What the player holds in one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Position {
    pub line: LineId,
    /// EUR mm, + = long inflation.
    pub net_mm: i64,
    pub bought_mm: i64,
    pub sold_mm: i64,
    /// Average entry of what is open; `None`: flat.
    pub avg: Option<f64>,
    /// EUR.
    pub realised: f64,
    /// Since when the line is not flat, and on this side.
    pub since: Option<SimTime>,
    /// Net and gross mm, by how they came.
    pub channels: BTreeMap<Channel, (i64, i64)>,
    /// The fills it comes from.
    pub fills: Vec<usize>,
}

impl Position {
    pub fn new(line: LineId) -> Self {
        Self {
            line,
            net_mm: 0,
            bought_mm: 0,
            sold_mm: 0,
            avg: None,
            realised: 0.0,
            since: None,
            channels: BTreeMap::new(),
            fills: Vec::new(),
        }
    }

    pub fn gross_mm(&self) -> i64 {
        self.bought_mm + self.sold_mm
    }

    /// `value`: EUR per unit of price and mm.
    pub fn add(&mut self, f: &Fill, value: f64) {
        match f.side {
            Side::Buy => self.bought_mm += f.mm,
            Side::Sell => self.sold_mm += f.mm,
        }
        let way = self.channels.entry(f.channel).or_default();
        way.0 += f.signed_mm();
        way.1 += f.mm;
        self.fills.push(f.n);
        let (held, adds) = (self.net_mm, self.net_mm * f.signed_mm() >= 0);
        self.net_mm += f.signed_mm();
        match self.avg {
            Some(avg) if adds => {
                let (a, b) = (held.abs() as f64, f.mm as f64);
                self.avg = Some((avg * a + f.px * b) / (a + b));
            }
            Some(avg) => {
                let closed = f.mm.min(held.abs());
                self.realised += (held.signum() * closed) as f64 * value * (f.px - avg);
                if self.net_mm == 0 {
                    (self.avg, self.since) = (None, None);
                } else if self.net_mm.signum() != held.signum() {
                    (self.avg, self.since) = (Some(f.px), Some(f.t));
                }
            }
            None => (self.avg, self.since) = (Some(f.px), Some(f.t)),
        }
    }

    /// EUR, of what is open.
    pub fn open_pnl(&self, line: &dyn Line, mark: f64) -> f64 {
        let moved = self.avg.map_or(0.0, |avg| mark - avg);
        self.net_mm as f64 * line.value_per_unit() * moved
    }

    /// EUR per bp.
    pub fn dv01(&self, line: &dyn Line) -> f64 {
        self.net_mm as f64 * line.dv01()
    }
}

/// The positions, in the order of `lines`; a line never traded has none.
pub fn positions(fills: &[Fill], lines: &[Box<dyn Line>]) -> Vec<Position> {
    let of = |l: &dyn Line| {
        let mut p = Position::new(l.id().clone());
        for f in fills.iter().filter(|f| f.line == *l.id()) {
            p.add(f, l.value_per_unit());
        }
        p
    };
    let all = lines.iter().map(|l| of(l.as_ref()));
    all.filter(|p| !p.fills.is_empty()).collect()
}

/// PnL by origin, EUR.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Origins {
    /// Earned from clients against the mid.
    pub client: f64,
    /// Earned on prices hit or lifted.
    pub making: f64,
    /// Paid to cross, or earned in an auction.
    pub hedging: f64,
    /// Moves of the mid on what was held.
    pub holding: f64,
}

impl Origins {
    pub fn total(&self) -> f64 {
        self.client + self.making + self.hedging + self.holding
    }

    /// With its name on the desk.
    pub fn named(&self) -> [(&'static str, f64); 4] {
        [
            ("client edge", self.client),
            ("market making", self.making),
            ("hedging", self.hedging),
            ("holding", self.holding),
        ]
    }
}

impl AddAssign for Origins {
    fn add_assign(&mut self, o: Self) {
        self.client += o.client;
        self.making += o.making;
        self.hedging += o.hedging;
        self.holding += o.holding;
    }
}

/// Of one trade.
pub fn origin(f: &Fill, line: &dyn Line, mark: f64) -> Origins {
    let w = f.signed_mm() as f64 * line.value_per_unit();
    let edge = w * (f.mid - f.px);
    let mut o = Origins {
        holding: w * (mark - f.mid),
        ..Origins::default()
    };
    match f.channel {
        Channel::Rfq => o.client = edge,
        Channel::Auction => o.hedging = edge,
        _ if f.taken => o.hedging = edge,
        _ => o.making = edge,
    }
    o
}

/// By line; `mark` in the unit of the line.
pub fn origins(
    fills: &[Fill],
    lines: &[Box<dyn Line>],
    mark: impl Fn(&LineId) -> f64,
) -> BTreeMap<LineId, Origins> {
    let mut out: BTreeMap<LineId, Origins> = BTreeMap::new();
    for f in fills {
        if let Some(l) = find(lines, &f.line) {
            *out.entry(f.line.clone()).or_default() += origin(f, l, mark(&f.line));
        }
    }
    out
}

/// Carry and roll-down of the swaps of one line, EUR per day: of every trade at its own price,
/// since the two legs of a closed position are still two swaps. `None`: not known.
pub fn carry(fills: &[Fill], line: &dyn Line) -> Option<CarryRoll> {
    let mut out = CarryRoll::default();
    for f in fills.iter().filter(|f| f.line == *line.id()) {
        out += line.carry(f.px)?.scaled(f.signed_mm() as f64);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZcLine;
    use crate::fill::testkit::fill;
    use infl_core::Tenor;

    fn lines() -> Vec<Box<dyn Line>> {
        let zc = |n, pv01| -> Box<dyn Line> {
            Box::new(ZcLine::new(Tenor::years(n).unwrap(), pv01, None))
        };
        vec![zc(7, 600.0), zc(10, 900.0)]
    }

    fn at(minute: i64, f: Fill) -> Fill {
        Fill {
            t: SimTime(minute * SimTime::MINUTE),
            ..f
        }
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
    }

    #[test]
    fn golden_average_entry_with_partial_closes_and_a_flip() {
        let l = lines();
        let mut p = Position::new(LineId::new("10y"));
        let mut add = |m, side, mm, px| {
            p.add(&at(m, fill("10y", side, mm, px)), 900.0);
            p.clone()
        };
        // 30mm at 244.0 then 10mm at 246.0: (30·244 + 10·246)/40 = 244.5.
        add(1, Side::Buy, 30, 244.0);
        let q = add(2, Side::Buy, 10, 246.0);
        near(q.avg.unwrap(), 244.5);
        // 25mm sold at 245.5: 25·900·(245.5 − 244.5) = 22,500; the average does not move.
        let q = add(3, Side::Sell, 25, 245.5);
        near(q.realised, 22_500.0);
        near(q.avg.unwrap(), 244.5);
        assert_eq!(
            (q.net_mm, q.bought_mm, q.sold_mm, q.gross_mm()),
            (15, 40, 25, 65)
        );
        assert_eq!(q.since, Some(SimTime(SimTime::MINUTE)));
        // Open at 245.0: 15·900·0.5 = 6,750.
        near(q.open_pnl(l[1].as_ref(), 245.0), 6_750.0);
        near(q.dv01(l[1].as_ref()), 13_500.0);
        // 35mm sold at 244.0: closes 15 (15·900·(−0.5) = −6,750), leaves −20 at 244.0.
        let q = add(4, Side::Sell, 35, 244.0);
        near(q.realised, 15_750.0);
        assert_eq!(q.net_mm, -20);
        near(q.avg.unwrap(), 244.0);
        assert_eq!(q.since, Some(SimTime(4 * SimTime::MINUTE)));
        // Short 20 at 244.0, marked 244.5: −20·900·0.5 = −9,000.
        near(q.open_pnl(l[1].as_ref(), 244.5), -9_000.0);
        // Bought back at 243.0: −20·900·(243 − 244) = +18,000.
        let q = add(5, Side::Buy, 20, 243.0);
        near(q.realised, 33_750.0);
        assert_eq!((q.net_mm, q.avg, q.since), (0, None, None));
        near(q.open_pnl(l[1].as_ref(), 300.0), 0.0);
    }

    #[test]
    fn golden_net_and_gross_by_channel() {
        let l = lines();
        let mut rfq = fill("10y", Side::Sell, 50, 245.0);
        (rfq.channel, rfq.taken) = (Channel::Rfq, false);
        let mut leg = fill("10y", Side::Buy, 20, 244.0);
        (leg.channel, leg.package) = (Channel::Package, Some(3));
        let fills = [
            rfq,
            fill("10y", Side::Buy, 25, 245.5),
            fill("10y", Side::Sell, 5, 245.5),
            leg,
            fill("7y", Side::Buy, 1, 244.0),
        ];
        let p = positions(&fills, &l);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].line.as_str(), p[0].net_mm), ("7y", 1));
        let c = &p[1].channels;
        assert_eq!(c[&Channel::Rfq], (-50, 50));
        assert_eq!(c[&Channel::Idb], (20, 30));
        assert_eq!(c[&Channel::Package], (20, 20));
        assert_eq!((p[1].net_mm, p[1].gross_mm()), (-10, 100));
    }

    #[test]
    fn golden_pnl_by_origin() {
        let l = lines();
        // Bought 50mm of 10y from a client at 244.75, mid 245.0: 45,000·0.25 = 11,250; the mid
        // goes to 244.5: 45,000·(−0.5) = −22,500.
        let mut a = fill("10y", Side::Buy, 50, 244.75);
        (a.mid, a.channel, a.taken) = (245.0, Channel::Rfq, false);
        // 20mm hit at 244.875, mid 245.0: −18,000·0.125 = −2,250; −18,000·(−0.5) = 9,000.
        let mut b = fill("10y", Side::Sell, 20, 244.875);
        b.mid = 245.0;
        // 10mm lifted from the player at 245.25, mid 245.125: −9,000·(−0.125) = 1,125;
        // −9,000·(244.5 − 245.125) = 5,625.
        let mut c = fill("10y", Side::Sell, 10, 245.25);
        (c.mid, c.taken) = (245.125, false);
        // 7y: 25mm sold in an auction at 244.5, mid 244.625: −15,000·0.125 = −1,875; mark 245.5:
        // −15,000·0.875 = −13,125.
        let mut d = fill("7y", Side::Sell, 25, 244.5);
        (d.mid, d.channel, d.taken) = (244.625, Channel::Auction, false);
        let fills = [a, b, c, d];
        let mark = |id: &LineId| if id.as_str() == "10y" { 244.5 } else { 245.5 };
        let o = origins(&fills, &l, mark);
        let ten = o[&LineId::new("10y")];
        for (got, want) in ten
            .named()
            .iter()
            .zip([11_250.0, 1_125.0, -2_250.0, -7_875.0])
        {
            near(got.1, want);
        }
        let seven = o[&LineId::new("7y")];
        near(seven.hedging, -1_875.0);
        near(seven.holding, -13_125.0);
        // Realised and open add up to the origins, line by line.
        for p in positions(&fills, &l) {
            let line = find(&l, &p.line).unwrap();
            let pnl = p.realised + p.open_pnl(line, mark(&p.line));
            near(pnl, o[&p.line].total());
        }
        // 10y by hand from the prices: 45,000·(−0.25) + 18,000·0.375 + 9,000·0.75 = 2,250.
        near(ten.total(), 2_250.0);
    }
}
