//! What a trader believes of the others' positions: a normal law per target and bucket, EUR/bp.
//!
//! The targets are each trader by name, and the market: the sum of all of them. Trading only
//! passes risk on, so the market's sum moves when a client trades with one of them or when one
//! of them trades with the believer; a trade between two of them moves names, not the sum.
//!
//! Everything is fed by [`Seen`] and by the screen ([`Beliefs::see_quote`]); an uncertain move is
//! replaced by the normal law with its mean and variance. Between two sights a position goes
//! back to flat (a trader hedges) while what was not seen makes it less certain.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Instrument, Party, Side, SimTime};

use crate::params::SKEW_BP_PER_DV01;
use crate::seen::{Leg, Seen};

/// Risk buckets (2y, 5y, 10y, 15y, 20y, 30y).
pub const BUCKETS: usize = 6;

/// How the instruments map to buckets.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// By pillar.
    pub lines: Vec<Line>,
}

/// One instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub instr: Instrument,
    /// EUR/bp per mm.
    pub pv01: f64,
    /// Share of its risk by bucket.
    pub weights: Vec<(usize, f64)>,
}

impl Grid {
    fn line(&self, instr: Instrument) -> Option<&Line> {
        self.lines.iter().find(|l| l.instr == instr)
    }
}

/// How sure one can be of anything (reference/assumptions.md).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Long-run standard deviation of a trader's position, by bucket.
    pub named_sd: [f64; BUCKETS],
    /// The same for the sum of the others.
    pub market_sd: [f64; BUCKETS],
    /// A position is halved in that time.
    pub half_life_ms: f64,
    /// Probability that a client is behind an aggression on the tape.
    pub client_aggressor: f64,
    /// Error of a position read off a quote, EUR/bp.
    pub quote_sd: f64,
}

/// Whose position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    /// The sum of all the other traders.
    Market,
    Named(Party),
}

/// A normal law, EUR/bp.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gauss {
    pub mean: f64,
    pub var: f64,
}

impl Gauss {
    pub fn sd(&self) -> f64 {
        self.var.sqrt()
    }

    /// Probability of being below `x`.
    pub fn chance_below(&self, x: f64) -> f64 {
        normal_cdf((x - self.mean) / self.sd().max(1e-9))
    }

    /// Adds an independent move of that mean and variance.
    fn shift(&mut self, mean: f64, var: f64) {
        self.mean += mean;
        self.var += var;
    }
}

/// Φ(z), by Abramowitz and Stegun 26.2.17 (error below 7.5e-8).
fn normal_cdf(z: f64) -> f64 {
    const B: [f64; 5] = [
        0.319_381_530,
        -0.356_563_782,
        1.781_477_937,
        -1.821_255_978,
        1.330_274_429,
    ];
    let x = z.abs();
    let k = 1.0 / (1.0 + 0.231_641_9 * x);
    let poly = B.iter().rev().fold(0.0, |acc, b| (acc + b) * k);
    let tail = (-x * x / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt() * poly;
    if z < 0.0 { tail } else { 1.0 - tail }
}

/// An RFQ it was asked for.
#[derive(Clone, Copy, Debug)]
struct Asked {
    instr: Instrument,
    client_side: Side,
    size_mm: i64,
}

/// The beliefs of one trader.
#[derive(Clone, Debug)]
pub struct Beliefs {
    grid: Grid,
    params: Params,
    /// As of `t`.
    targets: BTreeMap<Target, [Gauss; BUCKETS]>,
    t: SimTime,
    names: usize,
    asked: BTreeMap<u64, Asked>,
    /// The trades already counted.
    counted: BTreeSet<u64>,
}

impl Beliefs {
    /// Everyone is flat at `t`, the open. `others`: the traders that have a name.
    pub fn new(others: &[Party], grid: Grid, params: Params, t: SimTime) -> Self {
        let named = others.iter().map(|p| Target::Named(*p));
        Self {
            grid,
            params,
            targets: named
                .chain([Target::Market])
                .map(|target| (target, Default::default()))
                .collect(),
            t,
            names: others.len(),
            asked: BTreeMap::new(),
            counted: BTreeSet::new(),
        }
    }

    /// The belief as of `t`; none on someone it has never heard of.
    pub fn at(&self, target: Target, bucket: usize, t: SimTime) -> Option<Gauss> {
        let g = self.targets.get(&target)?.get(bucket)?;
        Some(self.drift(target, bucket, *g, t))
    }

    pub fn targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.targets.keys().copied()
    }

    /// `g` at `t`, without anything seen since `self.t`.
    fn drift(&self, target: Target, bucket: usize, g: Gauss, t: SimTime) -> Gauss {
        let dt = (t.0 - self.t.0).max(0) as f64;
        let keep = (-std::f64::consts::LN_2 * dt / self.params.half_life_ms).exp();
        let sd = match target {
            Target::Market => self.params.market_sd[bucket],
            Target::Named(_) => self.params.named_sd[bucket],
        };
        Gauss {
            mean: g.mean * keep,
            var: g.var * keep * keep + sd * sd * (1.0 - keep * keep),
        }
    }

    fn advance(&mut self, t: SimTime) {
        let drifted = self.targets.iter().map(|(target, buckets)| {
            let mut k = 0..;
            let now = buckets.map(|g| self.drift(*target, k.next().unwrap_or(0), g, t));
            (*target, now)
        });
        self.targets = drifted.collect();
        self.t = t;
    }

    /// Something happened at `t`.
    pub fn see(&mut self, t: SimTime, seen: &Seen) {
        match seen {
            Seen::Own {
                trade_id,
                with,
                legs,
            } => {
                if self.counted.insert(*trade_id) {
                    self.advance(t);
                    for leg in legs {
                        self.own(*with, leg);
                    }
                }
            }
            Seen::Tape {
                trade_id,
                traders_only,
                legs,
            } => {
                if self.counted.insert(*trade_id) {
                    self.advance(t);
                    for leg in legs {
                        self.tape(*traders_only, leg);
                    }
                }
            }
            Seen::Asked {
                rfq_id,
                instr,
                client_side,
                size_mm,
                ..
            } => {
                let asked = Asked {
                    instr: *instr,
                    client_side: *client_side,
                    size_mm: *size_mm,
                };
                self.asked.insert(*rfq_id, asked);
            }
            Seen::Won { rfq_id } | Seen::Gone { rfq_id } => {
                self.asked.remove(rfq_id);
            }
            Seen::Lost { rfq_id } => {
                if let Some(asked) = self.asked.remove(rfq_id) {
                    self.advance(t);
                    // As if it were the client: one of the others took the other side.
                    let leg = Leg {
                        instr: asked.instr,
                        side: asked.client_side,
                        mm: asked.size_mm,
                    };
                    self.someone(&leg);
                }
            }
        }
    }

    /// What one leg is worth to the side it names, by bucket.
    fn risk(&self, leg: &Leg) -> Vec<(usize, f64)> {
        let Some(line) = self.grid.line(leg.instr) else {
            return Vec::new();
        };
        let dv01 = leg.side.sign() as f64 * leg.mm as f64 * line.pv01;
        line.weights.iter().map(|(k, w)| (*k, w * dv01)).collect()
    }

    fn named(&mut self, bucket: usize, mean: f64, var: f64) {
        for (target, buckets) in &mut self.targets {
            if *target != Target::Market {
                buckets[bucket].shift(mean, var);
            }
        }
    }

    fn one(&mut self, target: Target, bucket: usize, mean: f64, var: f64) {
        if let Some(buckets) = self.targets.get_mut(&target) {
            buckets[bucket].shift(mean, var);
        }
    }

    /// Its own trade.
    fn own(&mut self, with: Option<Party>, leg: &Leg) {
        match with {
            Some(Party::Client(_)) => {}
            Some(other) => {
                for (k, q) in self.risk(leg) {
                    self.one(Target::Named(other), k, -q, 0.0);
                    self.one(Target::Market, k, -q, 0.0);
                }
            }
            None => self.someone(leg),
        }
    }

    /// One of the others, nobody knows which, traded against that leg with someone who is not
    /// one of them.
    fn someone(&mut self, leg: &Leg) {
        let p = 1.0 / self.names.max(1) as f64;
        for (k, q) in self.risk(leg) {
            self.one(Target::Market, k, -q, 0.0);
            self.named(k, -p * q, p * (1.0 - p) * q * q);
        }
    }

    /// A trade of others: one of them was passive, the aggressor is a client or another one.
    fn tape(&mut self, traders_only: bool, leg: &Leg) {
        let p = 1.0 / self.names.max(1) as f64;
        let alone = self.names < 2;
        for (k, q) in self.risk(leg) {
            if traders_only {
                if !alone {
                    self.named(k, 0.0, 2.0 * p * q * q);
                }
                continue;
            }
            let client = if alone {
                1.0
            } else {
                self.params.client_aggressor
            };
            let var = client * (1.0 - client) * q * q;
            self.one(Target::Market, k, -client * q, var);
            let mean = -client * p * q;
            let square = (2.0 - client) * p * q * q;
            self.named(k, mean, square - mean * mean);
        }
    }

    /// A price that stayed on the screen of others, whose mid is `off_bp` above its own view: they
    /// skew as it would, at least. Of an instrument that is in one bucket only.
    pub fn see_quote(&mut self, t: SimTime, instr: Instrument, off_bp: f64) {
        let Some(bucket) = self.grid.line(instr).and_then(|l| match l.weights[..] {
            [(bucket, _)] => Some(bucket),
            _ => None,
        }) else {
            return;
        };
        self.advance(t);
        let noise = self.params.quote_sd * self.params.quote_sd;
        let read = -off_bp / SKEW_BP_PER_DV01;
        if let Some(buckets) = self.targets.get_mut(&Target::Market) {
            let g = &mut buckets[bucket];
            // A skew saturates: less than what is believed is no news.
            let known = read * g.mean >= 0.0 && read.abs() <= g.mean.abs();
            let in_the_middle = off_bp.abs() < Bp8(1).as_bp();
            if g.var > 0.0 && !known && !in_the_middle {
                let gain = g.var / (g.var + noise);
                g.mean += gain * (read - g.mean);
                g.var *= 1.0 - gain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seen::{Leg, Seen};
    use infl_core::{Instrument, Party, Side, SimTime, Tenor};

    /// 5y 480, 7y 700, 10y 920 EUR/bp per mm; buckets 5y and 10y are 1 and 2.
    fn grid() -> Grid {
        Grid {
            lines: vec![
                Line {
                    instr: zc(5),
                    pv01: 480.0,
                    weights: vec![(1, 1.0)],
                },
                Line {
                    instr: zc(7),
                    pv01: 700.0,
                    weights: vec![(1, 0.6), (2, 0.4)],
                },
                Line {
                    instr: zc(10),
                    pv01: 920.0,
                    weights: vec![(2, 1.0)],
                },
            ],
        }
    }

    /// Nothing drifts, half of the tape's aggressors are clients, quotes are as noisy as 100k.
    fn params() -> Params {
        Params {
            named_sd: [0.0; BUCKETS],
            market_sd: [0.0; BUCKETS],
            half_life_ms: 1e15,
            client_aggressor: 0.5,
            quote_sd: 100_000.0,
        }
    }

    const T0: SimTime = SimTime(0);
    const MARKET: Target = Target::Market;

    fn who(p: Party) -> Target {
        Target::Named(p)
    }

    /// Dealer 1's: the player and four other dealers.
    fn others() -> Vec<Party> {
        std::iter::once(Party::Player)
            .chain((2..=5).map(Party::Dealer))
            .collect()
    }

    fn beliefs() -> Beliefs {
        Beliefs::new(&others(), grid(), params(), T0)
    }

    fn zc(y: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(y).unwrap())
    }

    fn leg(y: u32, side: Side, mm: i64) -> Leg {
        Leg {
            instr: zc(y),
            side,
            mm,
        }
    }

    fn own(trade_id: u64, with: Option<Party>, legs: &[Leg]) -> Seen {
        Seen::Own {
            trade_id,
            with,
            legs: legs.to_vec(),
        }
    }

    fn tape(trade_id: u64, traders_only: bool, legs: &[Leg]) -> Seen {
        Seen::Tape {
            trade_id,
            traders_only,
            legs: legs.to_vec(),
        }
    }

    #[track_caller]
    fn is(b: &Beliefs, target: Target, bucket: usize, mean: f64, var: f64) {
        let g = b.at(target, bucket, T0).unwrap();
        let ok = (g.mean - mean).abs() < 1e-6 && (g.var - var).abs() < 1.0;
        assert!(ok, "{target:?} bucket {bucket}: {g:?}, want {mean} {var}");
    }

    /// I buy 25mm 10y (23,000 EUR/bp) from the player: it is that much shorter, and so is the
    /// sum of the others; nobody else moved. A name that deals is known exactly: no variance.
    #[test]
    fn golden_own_trade_with_the_player() {
        let mut b = beliefs();
        b.see(T0, &own(1, Some(Party::Player), &[leg(10, Side::Buy, 25)]));
        is(&b, who(Party::Player), 2, -23_000.0, 0.0);
        is(&b, MARKET, 2, -23_000.0, 0.0);
        is(&b, who(Party::Dealer(3)), 2, 0.0, 0.0);
        is(&b, who(Party::Player), 1, 0.0, 0.0);
    }

    /// 10mm of 7y (7,000 EUR/bp) are 4,200 of 5y and 2,800 of 10y.
    #[test]
    fn golden_a_tenor_between_two_buckets() {
        let mut b = beliefs();
        b.see(T0, &own(1, Some(Party::Player), &[leg(7, Side::Sell, 10)]));
        is(&b, who(Party::Player), 1, 4_200.0, 0.0);
        is(&b, who(Party::Player), 2, 2_800.0, 0.0);
    }

    /// A client is nobody's inventory.
    #[test]
    fn golden_own_trade_with_a_client() {
        let mut b = beliefs();
        b.see(
            T0,
            &own(1, Some(Party::Client(5)), &[leg(10, Side::Buy, 25)]),
        );
        is(&b, MARKET, 2, 0.0, 0.0);
        is(&b, who(Party::Player), 2, 0.0, 0.0);
    }

    /// 10mm 10y taken on the tape, q = 9,200. One of the five others sold. The buyer is a client
    /// half of the time, else another of the five.
    /// Market: −q or 0, half each: mean −4,600, variance 0.25 q² = 21,160,000.
    /// Each name: −q with 1/5, +q with 0.5/5: mean −920, E[x²] = 0.3 q² = 25,392,000, variance
    /// 25,392,000 − 846,400 = 24,545,600.
    #[test]
    fn golden_a_trade_on_the_tape() {
        let mut b = beliefs();
        b.see(T0, &tape(1, false, &[leg(10, Side::Buy, 10)]));
        is(&b, MARKET, 2, -4_600.0, 21_160_000.0);
        is(&b, who(Party::Player), 2, -920.0, 24_545_600.0);
        is(&b, who(Party::Dealer(5)), 2, -920.0, 24_545_600.0);
    }

    /// An auction has traders only: the sum of the others does not move; each name is a buyer or
    /// a seller with 1/5 each: variance 0.4 q² = 33,856,000.
    #[test]
    fn golden_an_auction_trade_on_the_tape() {
        let mut b = beliefs();
        b.see(T0, &tape(1, true, &[leg(10, Side::Buy, 10)]));
        is(&b, MARKET, 2, 0.0, 0.0);
        is(&b, who(Party::Player), 2, 0.0, 33_856_000.0);
    }

    /// I buy 10mm 10y in an auction: one of the five sold, the sum is known. Each name: −q with
    /// 1/5: mean −1,840, variance 0.16 q² = 13,542,400.
    #[test]
    fn golden_own_auction_fill() {
        let mut b = beliefs();
        b.see(T0, &own(1, None, &[leg(10, Side::Buy, 10)]));
        is(&b, MARKET, 2, -9_200.0, 0.0);
        is(&b, who(Party::Player), 2, -1_840.0, 13_542_400.0);
    }

    fn asked(rivals: usize) -> Seen {
        Seen::Asked {
            rfq_id: 4,
            instr: zc(10),
            client_side: Side::Buy,
            size_mm: 50,
            rivals,
        }
    }

    /// Lost: one of the five sold 50mm 10y (q = 46,000) to the client. The sum is known: −46,000.
    /// Each name, −q with 1/5: mean −9,200, variance 0.16 q² = 338,560,000.
    #[test]
    fn golden_an_rfq_done_away() {
        let mut b = beliefs();
        b.see(T0, &asked(2));
        is(&b, MARKET, 2, 0.0, 0.0);
        b.see(T0, &Seen::Lost { rfq_id: 4 });
        is(&b, MARKET, 2, -46_000.0, 0.0);
        is(&b, who(Party::Player), 2, -9_200.0, 338_560_000.0);
    }

    #[test]
    fn an_rfq_won_or_gone_says_nothing_of_the_others() {
        for end in [Seen::Won { rfq_id: 4 }, Seen::Gone { rfq_id: 4 }] {
            let mut b = beliefs();
            b.see(T0, &asked(2));
            b.see(T0, &end);
            is(&b, MARKET, 2, 0.0, 0.0);
            // And it is over.
            b.see(T0, &Seen::Lost { rfq_id: 4 });
            is(&b, MARKET, 2, 0.0, 0.0);
        }
    }

    /// Lost, with the player alone against it: it knows who.
    #[test]
    fn golden_the_player_is_the_only_counterparty() {
        let mut b = Beliefs::new(&[Party::Player], grid(), params(), T0);
        b.see(T0, &asked(1));
        b.see(T0, &Seen::Lost { rfq_id: 4 });
        is(&b, who(Party::Player), 2, -46_000.0, 0.0);
        is(&b, MARKET, 2, -46_000.0, 0.0);
        // A buyer on the tape is a client or nobody: the seller is the player.
        b.see(T0, &tape(1, false, &[leg(10, Side::Buy, 10)]));
        is(&b, who(Party::Player), 2, -46_000.0 - 9_200.0, 0.0);
        is(&b, MARKET, 2, -46_000.0 - 9_200.0, 0.0);
        // An auction needs two traders: it was with me, or it is not possible.
        b.see(T0, &tape(2, true, &[leg(10, Side::Buy, 10)]));
        is(&b, MARKET, 2, -55_200.0, 0.0);
    }

    /// One half-life: the mean halves, the variance goes a quarter of the way it was and
    /// three quarters of the long-run one: 0.25 × 0 + 0.75 × 100k² = 7.5e9.
    #[test]
    fn golden_decay() {
        let mut p = params();
        p.half_life_ms = 3_600_000.0;
        p.named_sd = [100_000.0; BUCKETS];
        p.market_sd = [200_000.0; BUCKETS];
        let mut b = Beliefs::new(&others(), grid(), p, T0);
        b.see(T0, &own(1, Some(Party::Player), &[leg(10, Side::Buy, 25)]));
        let g = b.at(who(Party::Player), 2, SimTime(3_600_000)).unwrap();
        assert!((g.mean + 11_500.0).abs() < 1e-6, "{g:?}");
        assert!((g.var - 7.5e9).abs() < 1.0, "{g:?}");
        // The sum of the others forgets its mean no faster than positions are closed, and its
        // variance grows as fast.
        let g = b.at(MARKET, 2, SimTime(3_600_000)).unwrap();
        assert!((g.mean + 11_500.0).abs() < 1e-6, "{g:?}");
        assert!((g.var - 3.0e10).abs() < 1.0, "{g:?}");
        // Reading does not change it, and what is seen later starts from there.
        b.see(
            SimTime(3_600_000),
            &own(2, Some(Party::Player), &[leg(10, Side::Sell, 25)]),
        );
        let g = b.at(who(Party::Player), 2, SimTime(3_600_000)).unwrap();
        assert!((g.mean - 11_500.0).abs() < 1e-6, "{g:?}");
    }

    #[test]
    fn a_trader_never_met_is_as_likely_long_as_short() {
        let mut p = params();
        p.named_sd = [100_000.0; BUCKETS];
        p.half_life_ms = 3_600_000.0;
        let b = Beliefs::new(&others(), grid(), p, T0);
        let g = b.at(who(Party::Dealer(5)), 2, SimTime(36_000_000)).unwrap();
        assert!(
            g.mean.abs() < 1e-9 && (g.sd() - 100_000.0).abs() < 100.0,
            "{g:?}"
        );
        assert!((g.chance_below(0.0) - 0.5).abs() < 1e-9);
        // A party it has never heard of is no one.
        assert!(b.at(who(Party::Dealer(9)), 2, T0).is_none());
        assert!(b.at(who(Party::Client(1)), 2, T0).is_none());
    }

    #[test]
    fn a_trade_counts_once_however_often_it_is_seen() {
        let mut b = beliefs();
        let mine = own(1, Some(Party::Player), &[leg(10, Side::Buy, 25)]);
        b.see(T0, &mine);
        b.see(T0, &mine);
        b.see(T0, &tape(1, false, &[leg(10, Side::Buy, 25)]));
        is(&b, who(Party::Player), 2, -23_000.0, 0.0);
        is(&b, MARKET, 2, -23_000.0, 0.0);
        // Nor the RFQ it lost twice.
        b.see(T0, &asked(1));
        b.see(T0, &Seen::Lost { rfq_id: 4 });
        b.see(T0, &Seen::Lost { rfq_id: 4 });
        is(&b, MARKET, 2, -69_000.0, 0.0);
    }

    /// The screen's mid is 1 bp above its own view: the others are short. At 2 bp per 100k that
    /// is −50,000, seen with an error of 100k. From 0 with a variance of 100k²: half of the way,
    /// and half of the variance. It is anonymous: it says nothing of a name.
    #[test]
    fn golden_a_quote_that_stays() {
        let mut p = params();
        p.half_life_ms = 1.0; // at its long-run variance at once
        p.market_sd = [100_000.0; BUCKETS];
        let mut b = Beliefs::new(&others(), grid(), p, T0);
        let t = SimTime(1_000);
        b.see_quote(t, zc(10), 1.0);
        let g = b.at(MARKET, 2, t).unwrap();
        assert!(
            (g.mean + 25_000.0).abs() < 1.0 && (g.var - 5e9).abs() < 1e3,
            "{g:?}"
        );
        // A tenor between two buckets says nothing of either alone.
        let before = b.at(MARKET, 1, t).unwrap();
        b.see_quote(t, zc(7), 1.0);
        assert_eq!(b.at(MARKET, 1, t).unwrap(), before);
    }

    /// A skew saturates (half a width, whatever the inventory): a reading says "at least that
    /// much", so a smaller one on the same side teaches nothing, and the middle neither.
    #[test]
    fn a_quote_is_a_lower_bound() {
        let mut p = params();
        p.market_sd = [100_000.0; BUCKETS];
        p.half_life_ms = 1.0;
        let mut b = Beliefs::new(&others(), grid(), p, T0);
        let t = SimTime(1_000);
        b.see(t, &own(1, Some(Party::Player), &[leg(10, Side::Buy, 250)])); // −230k
        let before = b.at(MARKET, 2, t).unwrap();
        b.see_quote(t, zc(10), 1.0);
        assert_eq!(
            b.at(MARKET, 2, t).unwrap(),
            before,
            "short at least 50k: known"
        );
        b.see_quote(t, zc(10), 0.1);
        assert_eq!(b.at(MARKET, 2, t).unwrap(), before, "a tick: nothing");
        b.see_quote(t, zc(10), -1.0);
        assert!(
            b.at(MARKET, 2, t).unwrap().mean > before.mean,
            "long: a surprise"
        );
    }

    #[test]
    fn golden_normal_cdf() {
        // Φ(0), Φ(1), Φ(−1.959964), Φ(1.644854): tables.
        for (z, p) in [
            (0.0, 0.5),
            (1.0, 0.841_344_75),
            (-1.959_964, 0.025),
            (1.644_854, 0.95),
        ] {
            let g = Gauss {
                mean: 0.0,
                var: 1.0,
            };
            assert!(
                (g.chance_below(z) - p).abs() < 1e-6,
                "{z}: {}",
                g.chance_below(z)
            );
        }
        // Known exactly: below or not.
        let g = Gauss {
            mean: -1.0,
            var: 0.0,
        };
        assert!(g.chance_below(0.0) > 0.999 && g.chance_below(-2.0) < 0.001);
    }
}
