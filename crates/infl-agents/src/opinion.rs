//! What one agent thinks the curve is worth, in the quote-driven market.
//! Design: reference/assumptions.md.
//!
//! opinion(τ) = anchor(τ) + screen(τ), in bp:
//!
//! - the **anchor** is its own: the public opening level, the view it comes in with, its own
//!   reading of public information (its own betas to Brent, the risk-off score and the prints,
//!   each after its own delay and with its own noise), and the flow it has seen: trades on the
//!   tape and its own, and the RFQs it was asked for. Flow is linear in DV01, part of it for good,
//!   like `infl_market::impact`: any other shape could be pumped. Nothing here moves by itself: an
//!   opinion changes because something happened, so the screen does. Brent and the risk-off score
//!   count once they have moved beyond their noise;
//! - the **screen** part follows the composite, but only what is beyond a half-width of the
//!   opinion (within it a difference is others' skews, or anyone's price), and never by more than
//!   a width of it at once, and is forgotten: d screen = (κ·beyond(composite − opinion) −
//!   φ·screen) dt. A price held on the screen, or the skew of dealers pushed short, is inside the
//!   half-width: following it would move the market after a trade, again, in its direction, which
//!   can be farmed (as can any impact that grows with time or is not linear in size: an earlier
//!   version that went to the price of each trade was).
//!
//! Nothing else reaches it. [`Opinion::on_event`] reads of an event what its owner may know of
//! it, and the composite is public: no agent reads another's opinion, and there is no common
//! level that they are noisy readings of.

use std::collections::{BTreeMap, VecDeque};

use crate::params::idb_width_bp;
use infl_core::{BROKERS, BrokerId, DriverId, Event, Party, Side, SimTime, Tenor};
use infl_market::impact::{Impact, ImpactParams};
use infl_market::{MarketParams, ReadAcross, Shock, print_jump_bp};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

/// The view it comes in with: standard deviations of its level, slope and curvature, and of each
/// tenor, bp (placeholders, reference/assumptions.md, like all below).
const VIEW_BP: f64 = 0.25;
const TENOR_BP: f64 = 0.1;
/// A move of Brent counts from this, in ln: two standard deviations of five minutes of its noise
/// (`ReplayParams`: 0.025 per √day).
pub const BRENT_NOISE: f64 = 0.003;
/// The same of the risk-off score.
const RISK_NOISE: f64 = 0.1;
/// What a headline's tags say of breakevens, as a sign (D, reference/assumptions.md): a supply shock to
/// energy lifts them; a calendar item or a preview of a print says nothing a number will not.
const HEADLINE_TAGS: [(&str, f64); 4] = [
    ("oil", 1.0),
    ("energy", 1.0),
    ("geopolitics", 1.0),
    ("calendar", 0.0),
];
/// How far a headline moves it, bp, times the Brent beta of the tenor over that of the 1y, times
/// its own reading; forgotten like the screen.
const HEADLINE_BP: f64 = 0.25;
const HEADLINE_READING: std::ops::RangeInclusive<f64> = 0.5..=1.5;
/// Noise of its reading of a driver's move and of a flow, as a share of it.
const READING: f64 = 0.2;
/// Spread of the betas to Brent and to the risk-off score, around those of `MarketParams`.
const BETA: std::ops::RangeInclusive<f64> = 0.85..=1.15;
/// Of those to a print: the arithmetic of a published index is common knowledge; what differs is
/// how fast one is back, how wide and how willing.
const PRINT_BETA: std::ops::RangeInclusive<f64> = 0.95..=1.05;
/// Seconds before it takes public information in, and what it sees on the tape.
/// A desk sees the tape and a print within seconds; up to 12 left the slow ones' prices to be
/// picked by the quick ones.
const DELAY_S: std::ops::RangeInclusive<f64> = 1.0..=3.0;
/// How much of `ImpactParams` it makes of a flow.
const FLOW: std::ops::RangeInclusive<f64> = 0.7..=1.3;
/// What it makes of a trade it was asked for and that is done, as a share of a trade on the tape:
/// the hedge, if there is one, will be seen there.
const RFQ_SHARE: f64 = 0.5;
/// Minutes to follow the screen.
const FOLLOW_MIN: std::ops::RangeInclusive<f64> = 4.0..=12.0;
/// What it forgets of it meanwhile: κ / φ.
const FOLLOW_OVER_FORGET: f64 = 1.0;
/// Trust in what a broker says.
const TRUST: std::ops::RangeInclusive<f64> = 0.2..=0.8;
/// The most one piece of colour moves it, half-widths of the screen, and the most all of it does.
const COLOUR: f64 = 0.25;
const COLOUR_MOST: f64 = 0.5;

/// Information of a broker, as the one it tells receives it: vague, possibly wrong or late.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub broker: BrokerId,
    pub pillar: usize,
    /// The side that is being lifted (`Buy`) or hit.
    pub side: Side,
    /// Roughly how much, EUR mm.
    pub size_mm: i64,
}

/// What it has seen and not taken in yet.
#[derive(Clone, Copy, Debug, PartialEq)]
enum News {
    Brent(f64),
    Risk(f64),
    /// A macro print, as read against what the day's prints had told.
    Print(Shock),
    /// A headline, its sign.
    Headline(f64),
    /// A flow at a pillar, signed EUR/bp.
    Flow(usize, f64),
}

/// Who it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Character {
    brent: f64,
    risk: f64,
    print: f64,
    flow: f64,
    delay_ms: i64,
    /// κ and φ, per ms.
    follow: f64,
    forget: f64,
    trust: [f64; BROKERS as usize],
}

/// A tenor: its loadings do not change.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    tenor: Tenor,
    /// EUR/bp per mm.
    pv01: f64,
    open_bp: f64,
    brent_beta: f64,
    half_bp: f64,
}

/// The opinion of one agent.
#[derive(Clone, Debug)]
pub struct Opinion {
    me: Party,
    rng: ChaCha8Rng,
    character: Character,
    params: MarketParams,
    impact_params: ImpactParams,
    lines: Vec<Line>,
    /// The view it came in with.
    view: Vec<f64>,
    /// Brent when it last counted, and what it has made of its moves: % times its beta.
    brent: Option<f64>,
    brent_moved: f64,
    risk_off: f64,
    risk_moved: f64,
    jumps: Vec<f64>,
    /// What the day's prints have told, for the read-across of the EA flash.
    read_across: ReadAcross,
    flows: Vec<Impact>,
    screen: Vec<f64>,
    colour: Vec<f64>,
    /// What headlines moved it by, forgotten like the screen.
    headlines: Vec<f64>,
    news: VecDeque<(SimTime, News)>,
    /// RFQs it was asked for: pillar, client's side, size.
    asked: BTreeMap<u64, (usize, Side, i64)>,
    t: SimTime,
    level: Vec<f64>,
    /// It reads exactly (tests).
    exact: bool,
}

impl Opinion {
    /// `lines`: tenor, EUR/bp per mm and opening level in bp, by pillar. `rng`: its own stream.
    pub fn new(
        me: Party,
        lines: &[(Tenor, f64, f64)],
        params: MarketParams,
        t: SimTime,
        mut rng: ChaCha8Rng,
    ) -> Self {
        let follow = 1.0 / (rng.random_range(FOLLOW_MIN) * 60_000.0);
        let character = Character {
            brent: rng.random_range(BETA),
            risk: rng.random_range(BETA),
            print: rng.random_range(PRINT_BETA),
            flow: rng.random_range(FLOW),
            delay_ms: (rng.random_range(DELAY_S) * 1_000.0) as i64,
            follow,
            forget: follow / FOLLOW_OVER_FORGET,
            trust: std::array::from_fn(|_| rng.random_range(TRUST)),
        };
        let n = lines.len();
        let mut normal = |sd: f64| -> f64 {
            let z: f64 = StandardNormal.sample(&mut rng);
            sd * z
        };
        let factors: [f64; 3] = std::array::from_fn(|_| normal(VIEW_BP));
        let view = |(tenor, ..): &(Tenor, f64, f64)| {
            let loadings = params.loadings(f64::from(tenor.n_years()));
            let curve: f64 = loadings.iter().zip(factors).map(|(l, f)| l * f).sum();
            curve + normal(TENOR_BP)
        };
        let view: Vec<f64> = lines.iter().map(view).collect();
        let line = |(tenor, pv01, open_bp): &(Tenor, f64, f64)| {
            let years = f64::from(tenor.n_years());
            Line {
                tenor: *tenor,
                pv01: *pv01,
                open_bp: *open_bp,
                brent_beta: params.brent_beta(years),
                half_bp: idb_width_bp(tenor.n_years()) / 2.0,
            }
        };
        let mut opinion = Self {
            me,
            rng,
            character,
            lines: lines.iter().map(line).collect(),
            params,
            impact_params: ImpactParams::default(),
            view,
            brent: None,
            brent_moved: 0.0,
            risk_off: 0.0,
            risk_moved: 0.0,
            jumps: vec![0.0; n],
            read_across: ReadAcross::default(),
            flows: vec![Impact::default(); n],
            screen: vec![0.0; n],
            colour: vec![0.0; n],
            headlines: vec![0.0; n],
            news: VecDeque::new(),
            asked: BTreeMap::new(),
            t,
            level: vec![0.0; n],
            exact: false,
        };
        opinion.assess();
        opinion
    }

    /// What it thinks pillar `i` is worth, bp.
    pub fn bp(&self, i: usize) -> f64 {
        self.level[i]
    }

    /// A change of its private view, for tests.
    #[doc(hidden)]
    pub fn nudge(&mut self, bp: f64) {
        for x in &mut self.view {
            *x += bp;
        }
        self.assess();
    }

    pub fn curve_bp(&self) -> &[f64] {
        &self.level
    }

    fn pillar(&self, tenor: Tenor) -> Option<usize> {
        self.lines.iter().position(|l| l.tenor == tenor)
    }

    /// Something happened: what it may know of it, it takes in after its delay.
    pub fn on_event(&mut self, t: SimTime, event: &Event) {
        let due = t.plus(self.character.delay_ms);
        let flow = |me: &mut Self, tenor: Tenor, side: Side, mm: i64, share: f64| {
            if let Some(i) = me.pillar(tenor) {
                let dv01 = share * side.sign() as f64 * mm as f64 * me.lines[i].pv01;
                me.news.push_back((due, News::Flow(i, dv01)));
            }
        };
        match event {
            Event::DriverTick { driver, value } => {
                let news = match driver {
                    DriverId::Brent => News::Brent(*value),
                    DriverId::RiskOff => News::Risk(*value),
                };
                self.news.push_back((due, news));
            }
            Event::Headline(h) => {
                let tagged = h.tags.iter().filter_map(|tag| {
                    let known = HEADLINE_TAGS
                        .iter()
                        .find(|(name, _)| tag.eq_ignore_ascii_case(name));
                    known.map(|(_, sign)| *sign)
                });
                // The strongest of its tags; one that is not known says nothing.
                let sign = tagged.fold(0.0, |a: f64, b| if b.abs() > a.abs() { b } else { a });
                if sign != 0.0 {
                    self.news.push_back((due, News::Headline(sign)));
                }
            }
            Event::MacroRelease(p) => {
                let shock = self.read_across.take(&self.params, p);
                self.news.push_back((due, News::Print(shock)));
            }
            // The tape, without names; of its own trades it knows that the others see them.
            Event::IdbTrade {
                instr,
                aggressor_side,
                size_mm,
                ..
            } => {
                flow(self, instr.tenor(), *aggressor_side, *size_mm, 1.0);
            }
            Event::SpreadTrade {
                spread,
                aggressor_side,
                size_mm,
                short_mm,
                ..
            } => {
                let legs = spread.legs(*aggressor_side).into_iter();
                for ((instr, side), mm) in legs.zip([*short_mm, *size_mm]) {
                    flow(self, instr.tenor(), side, mm, 1.0);
                }
            }
            Event::RfqIn {
                rfq_id,
                instr,
                client_side,
                size_mm,
                panel,
                ..
            } if panel.contains(&self.me) => {
                if let Some(i) = self.pillar(instr.tenor()) {
                    self.asked.insert(*rfq_id, (i, *client_side, *size_mm));
                }
            }
            // Those that were asked know how it ended.
            Event::RfqDone { rfq_id, .. } => {
                if let Some((i, side, mm)) = self.asked.remove(rfq_id) {
                    flow(self, self.lines[i].tenor, side, mm, RFQ_SHARE);
                }
            }
            Event::RfqNoTrade { rfq_id } => {
                self.asked.remove(rfq_id);
            }
            _ => {}
        }
    }

    /// A broker tells it something. It moves what it takes from the screen, which it forgets.
    pub fn on_colour(&mut self, info: &Colour) {
        let Some(line) = self.lines.get(info.pillar).copied() else {
            return;
        };
        let broker = usize::from(info.broker.0.saturating_sub(1));
        let trust = self.character.trust.get(broker).copied().unwrap_or(0.0);
        let dv01 = info.side.sign() as f64 * info.size_mm as f64 * line.pv01;
        let most = COLOUR * line.half_bp;
        let bp = trust * self.impact_params.amplitude_bp(dv01).clamp(-most, most);
        let most = COLOUR_MOST * line.half_bp;
        let told = &mut self.colour[info.pillar];
        *told = (*told + bp).clamp(-most, most);
        self.assess();
    }

    /// Time passes, and it looks at the composite (bp by pillar). Returns whether it took in news.
    pub fn step(&mut self, t: SimTime, composite_bp: &[f64]) -> bool {
        let dt_ms = (t.0 - self.t.0) as f64;
        if dt_ms > 0.0 {
            let c = self.character;
            let keeps = (-c.forget * dt_ms).exp();
            let follows = 1.0 - (-c.follow * dt_ms).exp();
            for (i, composite) in composite_bp.iter().enumerate() {
                let half = self.lines[i].half_bp;
                let gap = composite - self.level[i];
                let beyond = (gap.abs() - half).clamp(0.0, 2.0 * half);
                let gap = beyond.copysign(gap);
                self.screen[i] = self.screen[i] * keeps + follows * gap;
            }
            for told in self.colour.iter_mut().chain(&mut self.headlines) {
                *told *= keeps;
            }
            self.t = t;
        }
        let mut news = false;
        while let Some((_, one)) = self.news.pop_front_if(|(due, _)| *due <= t) {
            self.take_in(one);
            news = true;
        }
        self.assess();
        news
    }

    /// Its noisy reading of a move.
    fn reading(&mut self) -> f64 {
        let z: f64 = StandardNormal.sample(&mut self.rng);
        if self.exact { 1.0 } else { 1.0 + READING * z }
    }

    fn take_in(&mut self, news: News) {
        match news {
            News::Brent(x) => {
                let moved = (x / *self.brent.get_or_insert(x)).ln();
                if moved.abs() >= BRENT_NOISE {
                    self.brent = Some(x);
                    self.brent_moved += self.character.brent * self.reading() * 100.0 * moved;
                }
            }
            News::Risk(z) => {
                let moved = z - self.risk_off;
                if moved.abs() >= RISK_NOISE {
                    self.risk_off = z;
                    self.risk_moved += self.character.risk * self.reading() * moved;
                }
            }
            News::Headline(sign) => {
                let reading = self.rng.random_range(HEADLINE_READING);
                let front = self.params.brent_beta(1.0);
                for (moved, line) in self.headlines.iter_mut().zip(&self.lines) {
                    *moved += sign * reading * HEADLINE_BP * line.brent_beta / front;
                }
            }
            News::Print(shock) => {
                for (jump, line) in self.jumps.iter_mut().zip(&self.lines) {
                    let years = f64::from(line.tenor.n_years());
                    *jump += self.character.print * print_jump_bp(&self.params, &shock, years);
                }
            }
            News::Flow(from, dv01) => {
                let p = self.impact_params;
                let amp = self.character.flow * self.reading() * p.amplitude_bp(dv01);
                let from = self.lines[from].tenor;
                for (flow, line) in self.flows.iter_mut().zip(&self.lines) {
                    flow.add(&p, self.t, p.tenor_weight(from, line.tenor) * amp);
                }
            }
        }
    }

    fn assess(&mut self) {
        for (i, line) in self.lines.iter().enumerate() {
            self.level[i] = line.open_bp
                + self.view[i]
                + line.brent_beta * self.brent_moved
                + self.params.risk_off_beta * self.risk_moved
                + self.jumps[i]
                + self.flows[i].total(&self.impact_params, self.t)
                + self.screen[i]
                + self.colour[i]
                + self.headlines[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::{Bp8, Instrument, MacroPrint, PrintKind};
    use rand::SeedableRng;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    const ME: Party = Party::Dealer(1);
    const T0: SimTime = SimTime(0);

    /// 10y at 210 (920 EUR/bp per mm) and 30y at 223 (2,434).
    fn lines() -> [(Tenor, f64, f64); 2] {
        [(ty(10), 920.0, 210.0), (ty(30), 2_434.0, 223.0)]
    }

    /// No view of its own, betas of 1, readings exact, no delay; it follows the screen in ten
    /// minutes and forgets as fast.
    fn plain() -> Opinion {
        let rng = ChaCha8Rng::seed_from_u64(1);
        let mut o = Opinion::new(ME, &lines(), MarketParams::default(), T0, rng);
        o.character = Character {
            brent: 1.0,
            risk: 1.0,
            print: 1.0,
            flow: 1.0,
            delay_ms: 0,
            follow: 1.0 / 600_000.0,
            forget: 1.0 / 600_000.0,
            trust: [0.5; BROKERS as usize],
        };
        o.view = vec![0.0; 2];
        o.exact = true;
        o.assess();
        o
    }

    fn still(o: &mut Opinion, t_s: i64) {
        let now = o.curve_bp().to_vec();
        o.step(SimTime(t_s * 1000), &now);
    }

    fn trade(side: Side, px: f64, mm: i64) -> Event {
        Event::IdbTrade {
            trade_id: 1,
            instr: Instrument::HicpZc(ty(10)),
            aggressor: Party::Dealer(2),
            aggressor_side: side,
            passive: Party::Dealer(3),
            passive_order: 1,
            px: Bp8((px * 8.0) as i64),
            size_mm: mm,
        }
    }

    #[test]
    fn nothing_moves_while_nothing_happens() {
        let rng = ChaCha8Rng::seed_from_u64(7);
        let mut o = Opinion::new(ME, &lines(), MarketParams::default(), T0, rng);
        let before = o.curve_bp().to_vec();
        for s in 1..=3_600 {
            still(&mut o, s);
        }
        for (a, b) in before.iter().zip(o.curve_bp()) {
            assert!((a - b).abs() < 1e-9, "{a} {b}");
        }
    }

    #[test]
    fn golden_brent_counts_beyond_its_noise() {
        let mut o = plain();
        let tick = |value| Event::DriverTick {
            driver: DriverId::Brent,
            value,
        };
        o.on_event(T0, &tick(80.0));
        still(&mut o, 1);
        // +0.25%: noise. +1% from 80: 100·ln(1.01) = 0.995033, times 1.4·e^{−2.5} + 0.3 =
        // 0.414919 at 10y: +0.412858 bp.
        o.on_event(T0, &tick(80.2));
        still(&mut o, 2);
        assert!((o.bp(0) - 210.0).abs() < 1e-12);
        o.on_event(T0, &tick(80.8));
        still(&mut o, 3);
        assert!((o.bp(0) - 210.412_858).abs() < 1e-5, "{}", o.bp(0));
    }

    #[test]
    fn golden_a_headline_moves_it_by_its_tags_a_little_and_for_a_while() {
        let headline = |tags: &[&str]| {
            Event::Headline(infl_core::Headline {
                text: "x".into(),
                tags: tags.iter().map(|t| t.to_string()).collect(),
            })
        };
        for tags in [&["calendar", "hicp"][..], &["weather"]] {
            let mut o = plain();
            o.on_event(T0, &headline(tags));
            still(&mut o, 1);
            assert!((o.bp(0) - 210.0).abs() < 1e-12, "{tags:?}");
        }
        let mut o = plain();
        o.on_event(T0, &headline(&["oil", "geopolitics"]));
        still(&mut o, 0);
        // 0.25 × its reading (0.5 to 1.5) × 0.414919 / 1.390311 at 10y: 0.0373 to 0.1119 bp.
        let moved = o.bp(0) - 210.0;
        assert!((0.0373..=0.1120).contains(&moved), "{moved}");
        let ratio = (o.bp(1) - 223.0) / moved;
        let want = (1.4 * (-7.5_f64).exp() + 0.3) / (1.4 * (-2.5_f64).exp() + 0.3);
        assert!((ratio - want).abs() < 1e-9, "{ratio}");
        // Without a screen to hold it, it is gone in an hour.
        o.step(SimTime(3_600_000), &[]);
        assert!((o.bp(0) - 210.0).abs() < 1e-3, "{}", o.bp(0));
    }

    #[test]
    fn golden_print() {
        // Headline 0.2 pp above: 100 × 0.7 × 0.2 / 10 = 1.4 bp of 10y, 0.4667 of 30y.
        let mut o = plain();
        o.on_event(
            T0,
            &Event::MacroRelease(MacroPrint {
                id: "x".into(),
                kind: PrintKind::HicpFlashHeadline,
                actual: 1.9,
                consensus: 1.7,
                prior: 1.7,
            }),
        );
        still(&mut o, 1);
        assert!((o.bp(0) - 211.4).abs() < 1e-6);
        assert!((o.bp(1) - 223.0 - 14.0 / 30.0).abs() < 1e-6);
    }

    #[test]
    fn opinions_take_a_macro_print_after_their_delay() {
        // An IT flash 0.6 pp above (β 0.229: 0.1374 pp EA-equivalent, 0.9618 bp of 10y), then the EA
        // flash 0.2 above: 1.4 bp of 10y in all, the read-across counted once. Print beta 1.1,
        // delay 2 s: nothing before, 1.1 × the engine's jump after.
        let mut o = plain();
        o.character.print = 1.1;
        o.character.delay_ms = 2_000;
        let print = |kind, actual, consensus| {
            Event::MacroRelease(MacroPrint {
                id: "x".into(),
                kind,
                actual,
                consensus,
                prior: consensus,
            })
        };
        o.on_event(T0, &print(PrintKind::ItHicpFlash, 1.6, 1.0));
        o.on_event(T0, &print(PrintKind::HicpFlashHeadline, 1.9, 1.7));
        still(&mut o, 1);
        assert!((o.bp(0) - 210.0).abs() < 1e-9, "{}", o.bp(0));
        still(&mut o, 2);
        assert!((o.bp(0) - 210.0 - 1.1 * 1.4).abs() < 1e-6, "{}", o.bp(0));
        // A loading kind: EA PPI 1 sd above, 10y 0.4·e^(−10/3) = 0.014270 bp, times 1.1.
        o.on_event(SimTime(2_000), &print(PrintKind::EaPpi, 0.8, 0.3));
        still(&mut o, 4);
        let ppi = 1.1 * 0.4 * (-10.0_f64 / 3.0).exp();
        assert!(
            (o.bp(0) - 210.0 - 1.1 * 1.4 - ppi).abs() < 1e-6,
            "{}",
            o.bp(0)
        );
    }

    #[test]
    fn golden_a_trade_is_a_flow_whatever_its_price_and_however_it_is_split() {
        // 25mm of 10y lifted: 23,000 EUR/bp at 0.5 bp per 92,000: +0.125, and on the 30y
        // 0.125 × exp(−ln(3)²/0.245) = 0.125 × 0.007253.
        for (px, sizes) in [(210.5, vec![25]), (211.5, vec![25]), (210.5, vec![1; 25])] {
            let mut o = plain();
            for mm in sizes {
                o.on_event(T0, &trade(Side::Buy, px, mm));
            }
            o.step(T0, &[210.0, 223.0]);
            assert!((o.bp(0) - 210.125).abs() < 1e-9, "{}", o.bp(0));
            assert!((o.bp(1) - 223.000_907).abs() < 1e-5, "{}", o.bp(1));
            // An hour later a fifth of it is left: what is inside the half-width of the screen is
            // not followed.
            o.step(SimTime(3_600_000), &[210.0, 223.0]);
            assert!((o.bp(0) - 210.025).abs() < 1e-5, "{}", o.bp(0));
        }
    }

    #[test]
    fn golden_it_follows_the_composite_only_beyond_a_half_width() {
        let held = |off: f64| {
            let mut o = plain();
            // The composite stays that far above the opinion, whatever the opinion does, for a day.
            for s in 1..=36_000 {
                let up: Vec<f64> = o.curve_bp().iter().map(|x| x + off).collect();
                o.step(SimTime(s * 1000), &up);
            }
            o.bp(0) - 210.0
        };
        // 10y: half-width 0.5. At 0.1 and 0.5 above, nothing; at 0.8, κ/φ × 0.3; at 100, as at
        // 1.5: a width.
        for (off, moved) in [(0.1, 0.0), (0.5, 0.0), (0.8, 0.3), (1.5, 1.0), (100.0, 1.0)] {
            let got = held(off);
            let want = moved * FOLLOW_OVER_FORGET;
            assert!((got - want).abs() < 2e-3, "{off}: {got}, want {want}");
        }
    }

    #[test]
    fn golden_colour_moves_it_by_its_trust_a_little_and_for_a_while() {
        let mut o = plain();
        let info = |mm| Colour {
            broker: BrokerId(2),
            pillar: 0,
            side: Side::Buy,
            size_mm: mm,
        };
        // 10mm: 9,200 EUR/bp, 0.05 bp, trust 0.5: 0.025. 500mm: capped at a quarter of the
        // half-width, 0.125, times 0.5.
        o.on_colour(&info(10));
        assert!((o.bp(0) - 210.025).abs() < 1e-9);
        o.on_colour(&info(500));
        assert!((o.bp(0) - 210.0875).abs() < 1e-9);
        // However often: half of the half-width.
        for _ in 0..100 {
            o.on_colour(&info(500));
        }
        assert!((o.bp(0) - 210.25).abs() < 1e-9);
        // Without a screen to hold it, it is gone in an hour.
        o.step(SimTime(3_600_000), &[]);
        assert!((o.bp(0) - 210.0).abs() < 1e-3, "{}", o.bp(0));
    }

    #[test]
    fn it_sees_only_the_rfqs_it_is_asked_for() {
        let rfq = |panel| Event::RfqIn {
            rfq_id: 1,
            client: Party::Client(1),
            instr: Instrument::HicpZc(ty(10)),
            client_side: Side::Buy,
            size_mm: 100,
            deadline: T0,
            panel,
        };
        let done = Event::RfqDone {
            rfq_id: 1,
            winner: Party::Dealer(2),
            px: Bp8(1680),
            cover: None,
        };
        for (panel, moved) in [(vec![ME], 0.25), (vec![Party::Dealer(2)], 0.0)] {
            let mut o = plain();
            o.on_event(T0, &rfq(panel));
            o.on_event(T0, &done);
            o.step(T0, &[210.0, 223.0]);
            // 92,000 EUR/bp, 0.5 bp, half of it.
            assert!((o.bp(0) - 210.0 - moved).abs() < 1e-9, "{}", o.bp(0));
        }
    }
}
