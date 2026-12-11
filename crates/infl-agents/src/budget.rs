//! What a dealer may still show: its size in a tenor and direction is one budget over every
//! book it quotes, outright and spreads, like linked orders at an interdealer broker.
//!
//! The budget is one clip of risk: the largest of what one of its quotes would make it trade in
//! the tenor. What its resting orders trade uses it up; a requote starts a new one.

use std::collections::BTreeMap;

use infl_core::{FLY_LOT_MM, FlyId, Instrument, Side, SpreadId, fly_legs};

use crate::MarketView;
use crate::params::{fly_clip_mm, idb_clip_mm, spread_clip_mm};

/// Guards a whole number of mm against the rounding of the division.
const EPS_MM: f64 = 1e-6;

#[derive(Clone, Debug, Default)]
pub(crate) struct Budget {
    /// By tenor: EUR/bp per mm, and one clip of risk, EUR/bp.
    lines: BTreeMap<Instrument, (f64, f64)>,
    /// What its resting orders traded since it was renewed, EUR/bp.
    used: BTreeMap<(Instrument, Side), f64>,
    /// What it shows of a typical clip; all of it if none.
    pub share: Option<f64>,
    /// The listed flies it quotes; none if the broker does not quote them.
    pub flies: Vec<FlyId>,
}

impl Budget {
    /// What it shows of a clip, EUR mm.
    pub fn clip(&self, mm: i64, divisor: i64) -> i64 {
        let mm = self.share.map_or(mm, |s| (s * mm as f64).round() as i64);
        (mm / divisor).max(1)
    }

    /// One clip of risk in every tenor and direction, its clips being divided by `divisor`.
    pub fn renew(&mut self, view: &MarketView, divisor: i64) {
        let pv01 = view.pv01.iter();
        let outright = |(tenor, pv01): (&infl_core::Tenor, &f64)| {
            let clip = self.clip(idb_clip_mm(tenor.n_years()), divisor) as f64;
            (Instrument::HicpZc(*tenor), (*pv01, clip * pv01))
        };
        self.lines = view.pillars.iter().zip(pv01).map(outright).collect();
        self.used.clear();
        for s in view.spreads {
            let clip = self.clip(spread_clip_mm(s.long().n_years()), divisor) as f64;
            let Some((pv01, _)) = self.lines.get(&s.long_leg()) else {
                continue;
            };
            // Both legs carry the risk of the long one.
            let risk = clip * pv01;
            for leg in [s.short_leg(), s.long_leg()] {
                if let Some((_, budget)) = self.lines.get_mut(&leg) {
                    *budget = budget.max(risk);
                }
            }
        }
        // The belly carries the risk of a clip of the fly, each wing half of it.
        let mut fly_risks = Vec::new();
        for f in &self.flies {
            let clip = self.clip(fly_clip_mm(f.belly().n_years()), divisor) as f64;
            let Some((pv01, _)) = self.lines.get(&Instrument::HicpZc(f.belly())) else {
                continue;
            };
            let risk = clip * pv01;
            fly_risks.extend(
                f.instruments()
                    .into_iter()
                    .zip([risk / 2.0, risk, risk / 2.0]),
            );
        }
        for (leg, risk) in fly_risks {
            if let Some((_, budget)) = self.lines.get_mut(&leg) {
                *budget = budget.max(risk);
            }
        }
    }

    /// One of its resting orders traded `mm` of `instr`.
    pub fn fill(&mut self, instr: Instrument, side: Side, mm: i64) {
        let pv01 = self.lines.get(&instr).map_or(0.0, |(pv01, _)| *pv01);
        *self.used.entry((instr, side)).or_default() += mm as f64 * pv01;
    }

    /// What is left in a tenor and direction, EUR/bp; none if nothing was used.
    fn left(&self, instr: Instrument, side: Side) -> Option<f64> {
        let used = self.used.get(&(instr, side))?;
        let (_, budget) = self.lines.get(&instr)?;
        Some((budget - used).max(0.0))
    }

    /// The most it shows of an outright, EUR mm.
    pub fn outright_mm(&self, instr: Instrument, side: Side) -> i64 {
        self.mm(self.left(instr, side), instr)
    }

    /// The most it shows of a spread, EUR mm of the long leg.
    pub fn spread_mm(&self, spread: SpreadId, side: Side) -> i64 {
        let legs = spread.legs(side).into_iter();
        legs.map(|(leg, side)| self.mm(self.left(leg, side), spread.long_leg()))
            .min()
            .unwrap_or(0)
    }

    /// The most it shows of a fly, EUR mm of the belly, in whole lots: a wing carries half the
    /// belly's risk, booked as [`fly_legs`] rounds it.
    pub fn fly_mm(&self, fly: FlyId, side: Side) -> i64 {
        let belly = Instrument::HicpZc(fly.belly());
        let legs = fly.legs(side);
        let per = legs.iter().zip([2.0, 1.0, 2.0]);
        let most = per
            .map(|((leg, side), per)| self.mm(self.left(*leg, *side).map(|r| r * per), belly))
            .min()
            .unwrap_or(0);
        // A rounded wing may carry more than half: the largest size whose wings fit as booked.
        let fits = |size: i64| {
            [legs[0], legs[2]].iter().all(|(wing, side)| {
                let pv01 = |i| self.lines.get(i).map(|(pv01, _)| *pv01);
                match (self.left(*wing, *side), pv01(wing), pv01(&belly)) {
                    (Some(left), Some(w), Some(b)) => {
                        fly_legs(size, b, w) as f64 <= left / w + EPS_MM
                    }
                    _ => true,
                }
            })
        };
        if most == i64::MAX {
            return most; // nothing used: no bound
        }
        let mut lots = (1..=most / FLY_LOT_MM).rev().map(|n| n * FLY_LOT_MM);
        lots.find(|s| fits(*s)).unwrap_or(0)
    }

    /// EUR mm of `instr`, rounded down, that carry `risk`.
    fn mm(&self, risk: Option<f64>, instr: Instrument) -> i64 {
        match (risk, self.lines.get(&instr)) {
            (Some(risk), Some((pv01, _))) => (risk / pv01 + EPS_MM).floor() as i64,
            _ => i64::MAX,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{SimTime, Tenor};

    /// 5y 480, 10y 920, 30y 2,434 EUR/bp per mm; 5s10s and 10s30s listed.
    fn budget(divisor: i64, spreads: &[&str]) -> Budget {
        budget_at(&[480.0, 920.0, 2_434.0], divisor, spreads)
    }

    /// The same at the PV01s `pv01` of the 5y, 10y and 30y, EUR/bp per mm.
    fn budget_at(pv01: &[f64; 3], divisor: i64, spreads: &[&str]) -> Budget {
        let pillars = [5, 10, 30].map(|y| Tenor::years(y).unwrap());
        let spreads: Vec<SpreadId> = spreads.iter().map(|s| s.parse().unwrap()).collect();
        let view = MarketView {
            t: SimTime(0),
            pillars: &pillars,
            fair_bp: &[0.0; 3],
            open_bp: &[0.0; 3],
            best: &[(None, None); 3],
            pv01,
            brent: None,
            auction: None,
            spreads: &spreads,
        };
        let mut b = Budget::default();
        b.renew(&view, divisor);
        b
    }

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    fn id(s: &str) -> SpreadId {
        s.parse().unwrap()
    }

    const BOTH: [&str; 2] = ["5s10s", "10s30s"];
    use Side::{Buy, Sell};

    #[test]
    fn golden_one_clip_of_risk_per_tenor() {
        // 5y: 25mm outright 12,000, 20mm of 5s10s 18,400. 10y: 25mm 23,000, 5s10s 18,400, 10mm
        // of 10s30s 24,340. 30y: 10mm 24,340.
        let risks = |b: &Budget| [5, 10, 30].map(|y| b.lines[&zc(y)].1.round() as i64);
        assert_eq!(risks(&budget(1, &BOTH)), [18_400, 24_340, 24_340]);
        assert_eq!(risks(&budget(1, &[])), [12_000, 23_000, 24_340]);
        // Halves after a print, 12mm, 10mm, 5mm: 5y 10 × 920, 10y 5 × 2,434.
        assert_eq!(risks(&budget(2, &BOTH)), [9_200, 12_170, 12_170]);
    }

    #[test]
    fn golden_what_is_left_after_a_fill() {
        let mut b = budget(1, &BOTH);
        assert!(b.outright_mm(zc(10), Sell) > 25 && b.spread_mm(id("5s10s"), Sell) > 25);
        // 1mm of 10y sold: 24,340 − 920 = 23,420: 25.4mm of 10y, 9.6mm of 10s30s.
        b.fill(zc(10), Sell, 1);
        assert_eq!(b.outright_mm(zc(10), Sell), 25);
        assert_eq!(b.spread_mm(id("5s10s"), Sell), 25);
        assert_eq!(b.spread_mm(id("10s30s"), Buy), 9);
        // The other direction and the other tenors are untouched.
        assert!(b.outright_mm(zc(10), Buy) > 25 && b.spread_mm(id("10s30s"), Sell) > 25);
        assert!(b.outright_mm(zc(5), Buy) > 25 && b.outright_mm(zc(30), Buy) > 25);
        // 10mm of 5s10s sold in all (9 more): 10y 24,340 − 10 × 920 = 15,140: 16.5mm, 6.2mm of
        // 10s30s. 5y bought, 19mm: 18,400 − 9,120 = 9,280: 19.3mm.
        b.fill(zc(10), Sell, 9);
        b.fill(zc(5), Buy, 19);
        assert_eq!(b.outright_mm(zc(10), Sell), 16);
        assert_eq!(b.spread_mm(id("10s30s"), Buy), 6);
        assert_eq!(b.outright_mm(zc(5), Buy), 19);
        // Of a spread, the tighter leg: 10y 16.5, 5y 9,280 / 920 = 10.1.
        assert_eq!(b.spread_mm(id("5s10s"), Sell), 10);
        // Over the budget, nothing.
        b.fill(zc(10), Sell, 40);
        assert_eq!(b.outright_mm(zc(10), Sell), 0);
        assert_eq!(b.spread_mm(id("5s10s"), Sell), 0);
    }

    #[test]
    fn clips_of_1mm_use_as_much_as_one_clip() {
        let left = |clips: i64, mm: i64| {
            let mut b = budget(1, &BOTH);
            for _ in 0..clips {
                b.fill(zc(10), Sell, mm);
            }
            (
                b.outright_mm(zc(10), Sell),
                b.spread_mm(id("5s10s"), Sell),
                b.spread_mm(id("10s30s"), Buy),
            )
        };
        // 24,340 − 23,000 = 1,340: 1mm of 10y or of 5s10s, none of 10s30s.
        assert_eq!(left(1, 25), (1, 1, 0));
        assert_eq!(left(25, 1), left(1, 25));
    }

    #[test]
    fn golden_a_whole_number_of_mm_left_is_shown_whole() {
        // 10y at 900.1 EUR/bp per mm, no spread: one clip of 25mm is 22,502.5 EUR/bp. 4mm sold
        // use 3,600.4: 18,902.1 left, 21mm exactly. In doubles 18,902.1 / 900.1 is
        // 20.999999999999996, which floors to 20 without `EPS_MM` (1e-6 mm).
        let mut b = budget_at(&[480.0, 900.1, 2_434.0], 1, &[]);
        b.fill(zc(10), Sell, 4);
        let left = b.left(zc(10), Sell).unwrap();
        assert!((left / 900.1 - 21.0).abs() < 1e-9 && (left / 900.1).floor() < 21.0);
        assert_eq!(b.outright_mm(zc(10), Sell), 21);
        // One more: 18,002.0 left, 20mm. A part of a mm is not rounded up: 25.4mm show 25
        // (`golden_what_is_left_after_a_fill`).
        b.fill(zc(10), Sell, 1);
        assert_eq!(b.outright_mm(zc(10), Sell), 20);
    }
    #[test]
    fn golden_fly_budget_by_leg() {
        // 5s10s30s, 20mm of 10y: 18,400 EUR/bp on the 10y, 9,200 on each wing; the outright
        // clips are larger (5y 12,000, 10y 23,000, 30y 24,340), so the lines stay.
        let pillars = [5, 10, 30].map(|y| Tenor::years(y).unwrap());
        let view = MarketView {
            t: SimTime(0),
            pillars: &pillars,
            fair_bp: &[0.0; 3],
            open_bp: &[0.0; 3],
            best: &[(None, None); 3],
            pv01: &[480.0, 920.0, 2_434.0],
            brent: None,
            auction: None,
            spreads: &[],
        };
        let fly: FlyId = "5s10s30s".parse().unwrap();
        let mut b = Budget {
            flies: vec![fly],
            ..Budget::default()
        };
        b.renew(&view, 1);
        let risks = |b: &Budget| [5, 10, 30].map(|y| b.lines[&zc(y)].1.round() as i64);
        assert_eq!(risks(&b), risks(&budget(1, &[])));
        assert_eq!(b.fly_mm(fly, Sell), i64::MAX, "nothing used");
        // Selling the fly sells the 10y: 10mm sold leave 23,000 − 9,200 = 13,800: 15mm of 10y,
        // one lot of 10mm.
        b.fill(zc(10), Sell, 10);
        assert_eq!(b.fly_mm(fly, Sell), 10);
        assert_eq!(b.fly_mm(fly, Buy), i64::MAX, "the other direction");
        // 4mm of 30y bought: 24,340 − 9,736 = 14,604 left on that wing, for 2 × 14,604 / 920 =
        // 31.7mm of belly: the belly is the tighter leg.
        b.fill(zc(30), Buy, 4);
        assert_eq!(b.fly_mm(fly, Sell), 10);
        // 8mm more (12mm, 29,208): nothing is left on the wing.
        b.fill(zc(30), Buy, 8);
        assert_eq!(b.fly_mm(fly, Sell), 0);
    }

    #[test]
    fn a_fly_fits_its_budget_with_its_wings_rounded() {
        // 2s5s10s, belly 5y 480, wing 10y 920 EUR/bp per mm, on the 10y bought.
        // 2,500 EUR/bp left: half the belly's DV01 allows 2 × 2,500 / 480 = 10.4 → one lot of
        // 10mm, but its 10y wing is booked at round(10 × 480 / 1,840 = 2.61) = 3mm, 2,760 EUR/bp:
        // no lot fits.
        let fly: FlyId = "2s5s10s".parse().unwrap();
        let ten = zc(10);
        let mut b = Budget {
            flies: vec![fly],
            ..Budget::default()
        };
        for (y, pv01) in [(2, 195.0), (5, 480.0), (10, 920.0)] {
            b.lines.insert(zc(y), (pv01, 23_000.0));
        }
        b.used.insert((ten, Buy), 23_000.0 - 2_500.0);
        assert_eq!(b.fly_mm(fly, Sell), 0);
        // 3,000 left: 12.5 → 10mm, wing 3mm = 2,760 fits.
        b.used.insert((ten, Buy), 23_000.0 - 3_000.0);
        assert_eq!(b.fly_mm(fly, Sell), 10);
    }
}
