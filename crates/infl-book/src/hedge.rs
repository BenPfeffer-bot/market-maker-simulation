//! What each trade offsets, what is left over, and since when risk is open.
//!
//! Every trade opens a lot of DV01. A trade first **closes** its own line, oldest lot first.
//! What is left of it is new risk; if the player crossed for it or dealt it in an auction, it is
//! a **hedge**: it offsets the open lots of the other sign in other lines, nearest maturity
//! first, then oldest first, DV01 for DV01. The two legs of a package offset each other. A lot
//! whose offset is later closed is open again. Prices of the player's that were hit or lifted,
//! and RFQs, hedge nothing on purpose: they only close their own line.
//!
//! What no lot offsets is the **open risk**: it sums to the total DV01. What a hedge offsets in
//! another line leaves a curve position, whose years apart are told.

use infl_core::SimTime;

use crate::line::find;
use crate::{Channel, Fill, Line};

/// Below this a lot is closed, EUR/bp.
const NONE: f64 = 1e-6;

/// The risk of one trade, EUR/bp, + = long inflation.
#[derive(Clone, Debug, PartialEq)]
pub struct Lot {
    /// Of the trade.
    pub fill: usize,
    pub t: SimTime,
    pub years: f64,
    /// As it opened, after what it closed.
    pub opened: f64,
    /// Not closed in its own line.
    pub held: f64,
    /// Neither closed nor offset in another line.
    pub free: f64,
}

/// What a trade took from another one.
#[derive(Clone, Debug, PartialEq)]
pub struct Offset {
    /// The trade whose risk it offsets.
    pub of: usize,
    /// EUR/bp, positive.
    pub dv01: f64,
    /// 0: closed in its own line.
    pub years_apart: f64,
}

/// A trade that offsets others.
#[derive(Clone, Debug, PartialEq)]
pub struct Hedge {
    pub fill: usize,
    /// Of the trade, EUR/bp, signed.
    pub dv01: f64,
    pub offsets: Vec<Offset>,
    /// New risk: what it did beyond what there was to offset, EUR/bp, signed.
    pub left: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hedges {
    pub hedges: Vec<Hedge>,
    /// Still held in their line, in the order of the trades.
    pub lots: Vec<Lot>,
}

impl Hedges {
    /// Lots that nothing offsets, oldest first.
    pub fn open(&self) -> impl Iterator<Item = &Lot> {
        self.lots.iter().filter(|l| l.free.abs() > NONE)
    }

    /// Since when the oldest open risk is there.
    pub fn oldest(&self) -> Option<SimTime> {
        self.open().map(|l| l.t).min()
    }
}

/// Lots `a` and `b` offset each other for `dv01`.
struct Link {
    a: usize,
    b: usize,
    dv01: f64,
}

#[derive(Default)]
struct Engine {
    lots: Vec<Lot>,
    lines: Vec<String>,
    links: Vec<Link>,
}

impl Engine {
    /// Takes `x` of lot `k` off its line; what it offset elsewhere is open again.
    fn close(&mut self, k: usize, x: f64) {
        let sign = self.lots[k].held.signum();
        self.lots[k].held -= sign * x;
        let from_free = x.min(self.lots[k].free.abs());
        self.lots[k].free -= sign * from_free;
        let mut rest = x - from_free;
        for i in 0..self.links.len() {
            if rest <= NONE {
                break;
            }
            let l = &mut self.links[i];
            let other = match (l.a == k, l.b == k) {
                (true, _) => l.b,
                (_, true) => l.a,
                _ => continue,
            };
            let cut = rest.min(l.dv01);
            l.dv01 -= cut;
            rest -= cut;
            let back = self.lots[other].held.signum() * cut;
            self.lots[other].free += back;
        }
        self.links.retain(|l| l.dv01 > NONE);
    }

    /// Offsets lots `a` and `b`, of opposite signs, as far as both are free.
    fn link(&mut self, a: usize, b: usize) -> f64 {
        let x = self.lots[a].free.abs().min(self.lots[b].free.abs());
        if x <= NONE {
            return 0.0;
        }
        for k in [a, b] {
            self.lots[k].free -= self.lots[k].free.signum() * x;
        }
        self.links.push(Link { a, b, dv01: x });
        x
    }
}

/// `fills`: in the order they were done. A fill of a line that is not there is left out.
pub fn hedges(fills: &[Fill], lines: &[Box<dyn Line>]) -> Hedges {
    let mut e = Engine::default();
    let mut out = Vec::new();
    for (i, f) in fills.iter().enumerate() {
        let Some(line) = find(lines, &f.line) else {
            continue;
        };
        let dv01 = f.signed_mm() as f64 * line.dv01();
        let mut left = dv01;
        let mut offsets = Vec::new();
        for k in 0..e.lots.len() {
            let l = &e.lots[k];
            if left.abs() <= NONE {
                break;
            }
            if e.lines[k] != f.line.as_str() || l.held.abs() <= NONE || l.held * left > 0.0 {
                continue;
            }
            let x = left.abs().min(l.held.abs());
            offsets.push(Offset {
                of: l.fill,
                dv01: x,
                years_apart: 0.0,
            });
            e.close(k, x);
            left -= left.signum() * x;
        }
        let me = e.lots.len();
        e.lots.push(Lot {
            fill: f.n,
            t: f.t,
            years: line.years(),
            opened: left,
            held: left,
            free: left,
        });
        e.lines.push(f.line.to_string());
        let apart = |e: &Engine, k: usize| (e.lots[k].years - line.years()).abs();
        let mut others: Vec<usize> = Vec::new();
        if f.package.is_some() {
            // The other leg, just before.
            let leg = i.checked_sub(1).filter(|p| fills[*p].package == f.package);
            others.extend(leg.and_then(|_| me.checked_sub(1)));
        } else if f.taken || f.channel == Channel::Auction {
            others.extend(0..me);
            others.sort_by(|a, b| apart(&e, *a).total_cmp(&apart(&e, *b)).then(a.cmp(b)));
        }
        for k in others {
            let opposite = e.lots[k].free * e.lots[me].free < 0.0;
            let x = if opposite { e.link(k, me) } else { 0.0 };
            if x > 0.0 {
                offsets.push(Offset {
                    of: e.lots[k].fill,
                    dv01: x,
                    years_apart: apart(&e, k),
                });
            }
        }
        if !offsets.is_empty() {
            out.push(Hedge {
                fill: f.n,
                dv01,
                offsets,
                left: e.lots[me].free,
            });
        }
    }
    e.lots.retain(|l| l.held.abs() > NONE);
    Hedges {
        hedges: out,
        lots: e.lots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZcLine;
    use crate::fill::testkit::fill;
    use infl_core::{Side, Tenor};

    /// 5y 500, 10y 900, 12y 1,000 EUR/bp per mm.
    fn lines() -> Vec<Box<dyn Line>> {
        let zc = |n, pv01| -> Box<dyn Line> {
            Box::new(ZcLine::new(Tenor::years(n).unwrap(), pv01, None))
        };
        vec![zc(5, 500.0), zc(10, 900.0), zc(12, 1_000.0)]
    }

    /// One fill per minute, numbered.
    fn book(fills: Vec<Fill>) -> Vec<Fill> {
        let number = |(n, f): (usize, Fill)| Fill {
            n,
            t: SimTime(n as i64 * SimTime::MINUTE),
            ..f
        };
        fills.into_iter().enumerate().map(number).collect()
    }

    fn client(line: &str, side: Side, mm: i64) -> Fill {
        Fill {
            channel: Channel::Rfq,
            taken: false,
            ..fill(line, side, mm, 200.0)
        }
    }

    fn took(line: &str, side: Side, mm: i64) -> Fill {
        fill(line, side, mm, 200.0)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} vs {b}");
    }

    fn offsets(h: &Hedge) -> Vec<(usize, i64, i64)> {
        let of = |o: &Offset| (o.of, o.dv01.round() as i64, o.years_apart as i64);
        h.offsets.iter().map(of).collect()
    }

    #[test]
    fn golden_a_hedge_takes_its_own_line_then_the_nearest() {
        // 0: short 10k of 12y to a client. 1: short 5k of 5y to a client. 2: short 9k of 10y to a
        // client. 3: buys 25mm of 10y, 22.5k: 9k close the 10y, 10k offset the 12y two years
        // away, 3.5k of the 5y five years away. 4: buys 10mm of 5y, 5k: closes the 5y; the 3.5k
        // that hedged it are open again, long.
        let fills = book(vec![
            client("12y", Side::Sell, 10),
            client("5y", Side::Sell, 10),
            client("10y", Side::Sell, 10),
            took("10y", Side::Buy, 25),
            took("5y", Side::Buy, 10),
        ]);
        let h = hedges(&fills[..4], &lines());
        assert_eq!(h.hedges.len(), 1);
        assert_eq!(
            offsets(&h.hedges[0]),
            [(2, 9_000, 0), (0, 10_000, 2), (1, 3_500, 5)]
        );
        near(h.hedges[0].left, 0.0);
        near(h.hedges[0].dv01, 22_500.0);
        let open: Vec<(usize, f64)> = h.open().map(|l| (l.fill, l.free)).collect();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].0, 1);
        near(open[0].1, -1_500.0);
        assert_eq!(h.oldest(), Some(SimTime(SimTime::MINUTE)));

        let h = hedges(&fills, &lines());
        assert_eq!(offsets(&h.hedges[1]), [(1, 5_000, 0)]);
        let open: Vec<(usize, f64)> = h.open().map(|l| (l.fill, l.free)).collect();
        assert_eq!(open[0].0, 3);
        near(open[0].1, 3_500.0);
        assert_eq!(h.oldest(), Some(SimTime(3 * SimTime::MINUTE)));
    }

    #[test]
    fn golden_what_a_hedge_does_beyond_the_risk_is_left_over() {
        // Short 9k of 10y; buys 12mm of 12y, 12k: 9k offset, 3k of new risk, long.
        let fills = book(vec![
            client("10y", Side::Sell, 10),
            took("12y", Side::Buy, 12),
        ]);
        let h = hedges(&fills, &lines());
        assert_eq!(offsets(&h.hedges[0]), [(0, 9_000, 2)]);
        near(h.hedges[0].left, 3_000.0);
    }

    #[test]
    fn the_legs_of_a_package_offset_each_other_and_a_made_price_hedges_nothing() {
        // 0: long 9k of 10y from a client. A package: 18mm of 5y sold (9k), 9mm of 12y bought.
        let leg = |line: &str, side, mm| Fill {
            package: Some(7),
            channel: Channel::Package,
            ..took(line, side, mm)
        };
        let made = Fill {
            taken: false,
            ..took("12y", Side::Sell, 5)
        };
        let fills = book(vec![
            client("10y", Side::Buy, 10),
            leg("5y", Side::Sell, 18),
            leg("12y", Side::Buy, 9),
            made,
        ]);
        let h = hedges(&fills[..3], &lines());
        assert_eq!(h.hedges.len(), 1);
        assert_eq!(offsets(&h.hedges[0]), [(1, 9_000, 7)]);
        let open: Vec<usize> = h.open().map(|l| l.fill).collect();
        assert_eq!(open, [0]);
        // The price of the player's that was hit closes 5k of the 12y leg, so 5k of the 5y one
        // are open; it does not touch the 10y.
        let h = hedges(&fills, &lines());
        let open: Vec<(usize, i64)> = h.open().map(|l| (l.fill, l.free.round() as i64)).collect();
        assert_eq!(open, [(0, 9_000), (1, -5_000)]);
    }

    #[test]
    fn the_open_risk_is_the_total_dv01() {
        // A walk through every path: 200 trades over three lines, both sides, all channels.
        let names = ["5y", "10y", "12y"];
        let mut fills = Vec::new();
        let mut x: u64 = 12_345;
        for _ in 0..200 {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let r = (x >> 33) as usize;
            let side = if r & 1 == 0 { Side::Buy } else { Side::Sell };
            let f = took(names[r / 2 % 3], side, (r / 6 % 40 + 1) as i64);
            fills.push(Fill {
                taken: r & 128 == 0,
                ..f
            });
        }
        let fills = book(fills);
        let lines = lines();
        for n in 0..=fills.len() {
            let h = hedges(&fills[..n], &lines);
            let total: f64 = fills[..n]
                .iter()
                .map(|f| f.signed_mm() as f64 * find(&lines, &f.line).unwrap().dv01())
                .sum();
            let free: f64 = h.lots.iter().map(|l| l.free).sum();
            let held: f64 = h.lots.iter().map(|l| l.held).sum();
            assert!((free - total).abs() < 1e-3, "{n}: {free} vs {total}");
            assert!((held - total).abs() < 1e-3, "{n}: {held} vs {total}");
            for l in &h.lots {
                assert!(
                    l.free.abs() <= l.held.abs() + 1e-3 && l.free * l.held >= 0.0,
                    "{l:?}"
                );
            }
        }
    }
}
