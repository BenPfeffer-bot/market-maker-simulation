//! A dealer at the brokers: prices it gives by voice, and what it says when one of its orders is
//! checked.
//!
//! It gives a price inside the screen, up to its own view and never through it, more often when
//! the market has just moved and when it holds risk, then on the side that cuts it. Checked, it
//! may miss the call, the more likely the longer its order has been there; else it deals at a
//! price that is worth it, repeats if its order still is, or pulls it. It spins a price that
//! would cut its risk and mostly keeps the others private.
//!
//! With colour (see [`Talker`]) it also asks the brokers what is going on, by temperament, and
//! says how much more it wants in a work-up, as it would deal on a check.
//!
//! Its RNG is its own stream, drawn only when there are brokers; a talker has another.

use std::collections::BTreeMap;

use infl_core::{BROKERS, Bp8, BrokerId, Instrument, Party, Said, Side, SimTime};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;

use crate::budget::Budget;
use crate::params::{
    RFQ_CAP_DV01, VOICE_ANSWER_MAX, VOICE_ANSWER_MIN, VOICE_ANSWER_S, VOICE_CALLS_PER_HOUR,
    VOICE_EDGE_BOOST, VOICE_FLAT_DV01, VOICE_HOLD_MS, VOICE_INVENTORY_DV01, VOICE_MAX_INVENTORY,
    VOICE_MAX_MOVE, VOICE_MIN_EDGE, VOICE_MOVE_MS, VOICE_REPLY_S, VOICE_SPIN_PROB, VOICE_STALE_MS,
    idb_clip_mm, idb_width_bp,
};
use crate::{Action, MarketView, Top, ceil_tick, floor_tick};

/// Colour: questions per hour of the least eager dealer when nothing happens; the most eager asks
/// `1 + ASK_EAGER` times as often. Like its prices, more when the market has moved and when it
/// holds risk. The magnitudes below are placeholders (reference/assumptions.md).
const ASKS_PER_HOUR: f64 = 2.0;
const ASK_EAGER: f64 = 3.0;
/// Work-ups: it answers this long after its turn comes, seconds.
const WORKUP_ANSWER_S: std::ops::RangeInclusive<i64> = 1..=4;

/// A check of one of its orders: the price, never who gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckSeen {
    pub id: u64,
    pub pillar: usize,
    /// Of the price shown.
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    /// Its order.
    pub order_id: u64,
    pub order_px: Bp8,
    pub order_mm: i64,
    pub order_t: SimTime,
}

/// One of its prices not shown yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShowSeen {
    pub id: u64,
    pub pillar: usize,
    pub side: Side,
    pub px: Bp8,
    /// Told "repeat": private or spin?
    pub told: bool,
}

/// A work-up, as one of those called sees it: never who is in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkupSeen {
    pub id: u64,
    pub pillar: usize,
    pub px: Bp8,
    /// The most it may say at once, EUR mm.
    pub max_mm: i64,
    /// It is its turn: the side it may say, none for either.
    pub turn: Option<Option<Side>>,
    /// The side it still wants there, if it does.
    pub wants: Option<Side>,
}

/// What a broker said to a dealer that asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColourSeen {
    pub broker: BrokerId,
    pub instr: Instrument,
    pub said: Said,
}

/// How the dealer sees the market, per pillar.
pub(crate) struct VoiceView<'a> {
    pub market: &'a MarketView<'a>,
    /// Its own view, bp.
    pub own_bp: Vec<f64>,
    /// What an outright is worth to it on (buy, sell), bp: its own view, with the skew of its
    /// inventory on the side that adds to it, through it as far as it needs to hedge on the
    /// other.
    pub worth_bp: Vec<[f64; 2]>,
    /// EUR/bp it is long.
    pub dv01: Vec<f64>,
    /// Width and size of its quotes, as a multiple and a divisor; `None`: out of the market.
    pub terms: Option<(f64, i64)>,
    pub budget: &'a Budget,
}

/// A dealer's behaviour at the brokers.
#[derive(Clone, Debug)]
pub struct Voice {
    by: Party,
    rng: ChaCha8Rng,
    /// Slow average of its own view per pillar, bp: how far it is from it is the recent move.
    slow_bp: Vec<f64>,
    /// When it answers the checks it has heard; never, if it missed the call.
    answers: BTreeMap<u64, Option<SimTime>>,
    /// When it answers the repeats.
    replies: BTreeMap<u64, SimTime>,
    /// Its prices opened by a broker: left alone until then.
    held: BTreeMap<(Instrument, Side), (Bp8, SimTime)>,
    /// Asks for colour and takes part in work-ups.
    talker: Option<Talker>,
}

/// A dealer that asks the brokers for colour and answers in work-ups, with a stream of its own.
#[derive(Clone, Debug)]
struct Talker {
    rng: ChaCha8Rng,
    /// 0 to 1: how readily it asks.
    eagerness: f64,
    /// The work-ups it is called in.
    workups: Vec<WorkupSeen>,
    /// When it answers on its turn.
    answers: BTreeMap<u64, SimTime>,
}

impl Voice {
    pub fn new(by: Party, rng: ChaCha8Rng) -> Self {
        Self {
            by,
            rng,
            slow_bp: Vec::new(),
            answers: BTreeMap::new(),
            replies: BTreeMap::new(),
            held: BTreeMap::new(),
            talker: None,
        }
    }

    pub(crate) fn on_step(
        &mut self,
        v: &VoiceView,
        dt_ms: i64,
        checks: &[CheckSeen],
        shows: &[ShowSeen],
        out: &mut Vec<Action>,
    ) {
        self.answer(v, checks, out);
        self.reply(v, shows, out);
        for s in shows {
            if through(s.side, s.px, v.own_bp[s.pillar]) {
                out.push(Action::WithdrawShow {
                    by: self.by,
                    show_id: s.id,
                });
            }
        }
        let moves = self.moves(v, dt_ms);
        self.give(v, dt_ms, &moves, shows, out);
        if let Some(talker) = &mut self.talker {
            talker.ask(self.by, v, dt_ms, &moves, out);
            talker.work(self.by, v, out);
        }
    }

    /// Recent move per pillar, in half-widths of the screen.
    fn moves(&mut self, v: &VoiceView, dt_ms: i64) -> Vec<f64> {
        if self.slow_bp.is_empty() {
            self.slow_bp.clone_from(&v.own_bp);
        }
        let w = 1.0 - (-dt_ms as f64 / VOICE_MOVE_MS as f64).exp();
        let pillars = v.market.pillars.iter();
        let now = v.own_bp.iter().zip(&mut self.slow_bp);
        pillars
            .zip(now)
            .map(|(tenor, (own, slow))| {
                *slow += w * (own - *slow);
                let half = idb_width_bp(tenor.n_years()) / 2.0;
                ((own - *slow).abs() / half).min(VOICE_MAX_MOVE)
            })
            .collect()
    }

    /// Gives a price now and then.
    fn give(
        &mut self,
        v: &VoiceView,
        dt_ms: i64,
        moves: &[f64],
        shows: &[ShowSeen],
        out: &mut Vec<Action>,
    ) {
        let Some((width, divisor)) = v.terms else {
            return;
        };
        let adds = adds(v, moves);
        let most = adds.iter().copied().fold(0.0, f64::max);
        let per_step = VOICE_CALLS_PER_HOUR * (1.0 + most) * dt_ms as f64 / SimTime::HOUR as f64;
        if self.rng.random::<f64>() >= per_step {
            return;
        }
        let i = pick(&adds, &mut self.rng);
        let coin = self.rng.random::<bool>();
        let cuts = v.dv01[i].abs() > VOICE_FLAT_DV01;
        let side = match cuts {
            true if v.dv01[i] > 0.0 => Side::Sell,
            false if coin => Side::Sell,
            _ => Side::Buy,
        };
        // Inside its usual price, up to its view if that cuts its risk.
        let off = self.rng.random::<f64>() * 0.5 + if cuts { 0.0 } else { VOICE_MIN_EDGE };
        let tenor = v.market.pillars[i];
        let half = width * idb_width_bp(tenor.n_years()) / 2.0;
        let px = v.own_bp[i] - side.sign() as f64 * off * half;
        let px = match side {
            Side::Buy => floor_tick(px),
            Side::Sell => ceil_tick(px),
        };
        let instr = Instrument::HicpZc(tenor);
        let clip = (idb_clip_mm(tenor.n_years()) / divisor).max(1);
        let size_mm = clip.min(v.budget.outright_mm(instr, side));
        let auction = v.market.auction.is_some_and(|a| a.lines[i].is_some());
        let already = shows.iter().any(|s| (s.pillar, s.side) == (i, side));
        if size_mm <= 0 || auction || already || !inside(v.market.best[i], px) {
            return;
        }
        out.push(Action::Show {
            by: self.by,
            broker: BrokerId(self.rng.random_range(1..=BROKERS)),
            instr,
            side,
            px,
            size_mm,
        });
    }

    /// Answers the checks of its orders.
    fn answer(&mut self, v: &VoiceView, checks: &[CheckSeen], out: &mut Vec<Action>) {
        let t = v.market.t;
        self.answers
            .retain(|id, _| checks.iter().any(|c| c.id == *id));
        for c in checks {
            let me = c.side.opposite();
            let worth = v.worth_bp[c.pillar][usize::from(me == Side::Sell)];
            // What a price is worth to it, as its owner on `me`.
            let edge = |px: Bp8| -me.sign() as f64 * (px.as_bp() - worth);
            let before = v.dv01[c.pillar];
            let mm = c.size_mm.min(c.order_mm) as f64;
            let after = before + me.sign() as f64 * mm * v.market.pv01[c.pillar];
            // For nothing if that cuts its risk, for what it asks for its own prices otherwise.
            let half = idb_width_bp(v.market.pillars[c.pillar].n_years()) / 2.0;
            let asks = if after.abs() > before.abs() {
                VOICE_MIN_EDGE * half
            } else {
                0.0
            };
            let deal = edge(c.px) >= asks;
            let Some(at) = self.answers.get(&c.id).copied() else {
                let age = (t.0 - c.order_t.0).max(0) as f64 / VOICE_STALE_MS as f64;
                let hears = VOICE_ANSWER_MIN
                    + (VOICE_ANSWER_MAX - VOICE_ANSWER_MIN) * (-age).exp()
                    + if deal { VOICE_EDGE_BOOST } else { 0.0 };
                let delay_s = self.rng.random_range(VOICE_ANSWER_S);
                let heard = self.rng.random::<f64>() < hears.min(VOICE_ANSWER_MAX);
                let at = heard.then(|| t.plus(delay_s * SimTime::SECOND));
                self.answers.insert(c.id, at);
                continue;
            };
            if at.is_none_or(|at| t < at) {
                continue;
            }
            let room = me.sign() as f64 * after <= RFQ_CAP_DV01;
            let by = self.by;
            out.push(if deal && room || edge(c.order_px) >= 0.0 {
                Action::AnswerCheck {
                    by,
                    check_id: c.id,
                    deal: deal && room,
                }
            } else {
                Action::Cancel {
                    by,
                    order_id: c.order_id,
                }
            });
        }
    }

    /// Answers the repeats.
    fn reply(&mut self, v: &VoiceView, shows: &[ShowSeen], out: &mut Vec<Action>) {
        let t = v.market.t;
        self.replies
            .retain(|id, _| shows.iter().any(|s| s.id == *id));
        for s in shows.iter().filter(|s| s.told) {
            let Some(at) = self.replies.get(&s.id) else {
                let delay_s = self.rng.random_range(VOICE_REPLY_S);
                self.replies.insert(s.id, t.plus(delay_s * SimTime::SECOND));
                continue;
            };
            if t < *at {
                continue;
            }
            let dv01 = v.dv01[s.pillar];
            let cuts = -s.side.sign() as f64 * dv01 > VOICE_FLAT_DV01;
            let spin = self.rng.random::<f64>() < VOICE_SPIN_PROB || cuts;
            out.push(Action::ReplyShow {
                by: self.by,
                show_id: s.id,
                spin,
            });
        }
    }

    /// Its price was opened, as its price of that side on the screen.
    pub fn on_opened(&mut self, instr: Instrument, side: Side, px: Bp8, t: SimTime) {
        self.held.insert((instr, side), (px, t.plus(VOICE_HOLD_MS)));
    }

    /// Does it leave its resting price alone?
    pub fn holds(&self, instr: Instrument, side: Side, px: Bp8, own_bp: f64, t: SimTime) -> bool {
        let held = self.held.get(&(instr, side));
        held.is_some_and(|(at, until)| *at == px && t < *until) && !through(side, px, own_bp)
    }
}

/// Is a price strictly inside the screen?
fn inside((bid, offer): (Top, Top), px: Bp8) -> bool {
    bid.is_none_or(|(bid, _)| px > bid) && offer.is_none_or(|(offer, _)| px < offer)
}

/// Is a price on `side` better for the others than the dealer's view?
fn through(side: Side, px: Bp8, own_bp: f64) -> bool {
    side.sign() as f64 * (px.as_bp() - own_bp) > 0.0
}

impl Voice {
    /// It asks for colour and takes part in work-ups from now on.
    pub(crate) fn talk(&mut self, eagerness: f64, rng: ChaCha8Rng) {
        self.talker = Some(Talker {
            rng,
            eagerness,
            workups: Vec::new(),
            answers: BTreeMap::new(),
        });
    }

    /// The work-ups it is called in, as they are now.
    pub(crate) fn hear(&mut self, workups: Vec<WorkupSeen>) {
        if let Some(talker) = &mut self.talker {
            talker.workups = workups;
        }
    }
}

impl Talker {
    /// Asks a broker about a tenor now and then.
    fn ask(&mut self, by: Party, v: &VoiceView, dt_ms: i64, moves: &[f64], out: &mut Vec<Action>) {
        if v.terms.is_none() {
            return;
        }
        let adds = adds(v, moves);
        let most = adds.iter().copied().fold(0.0, f64::max);
        let per_hour = ASKS_PER_HOUR * (1.0 + ASK_EAGER * self.eagerness) * (1.0 + most);
        if self.rng.random::<f64>() >= per_hour * dt_ms as f64 / SimTime::HOUR as f64 {
            return;
        }
        let i = pick(&adds, &mut self.rng);
        out.push(Action::AskColour {
            by,
            broker: BrokerId(self.rng.random_range(1..=BROKERS)),
            instr: Instrument::HicpZc(v.market.pillars[i]),
        });
    }

    /// Answers on its turn, and takes back what is not worth it any more.
    fn work(&mut self, by: Party, v: &VoiceView, out: &mut Vec<Action>) {
        let t = v.market.t;
        let workups = std::mem::take(&mut self.workups);
        self.answers
            .retain(|id, _| workups.iter().any(|w| w.id == *id && w.turn.is_some()));
        for w in &workups {
            let no = Action::Workup {
                by,
                workup_id: w.id,
                want: None,
            };
            match (w.turn, w.wants) {
                (Some(side), _) => match self.answers.get(&w.id) {
                    None => {
                        let delay_s = self.rng.random_range(WORKUP_ANSWER_S);
                        let at = t.plus(delay_s * SimTime::SECOND);
                        self.answers.insert(w.id, at);
                    }
                    Some(at) if t >= *at => out.push(match wanted(v, w, side) {
                        None => no,
                        want => Action::Workup {
                            by,
                            workup_id: w.id,
                            want,
                        },
                    }),
                    Some(_) => {}
                },
                (None, Some(side)) if edge_bp(v, w, side) < 0.0 || v.terms.is_none() => {
                    out.push(no);
                }
                _ => {}
            }
        }
    }
}

/// What the price of a work-up is worth to it on `side`, bp.
fn edge_bp(v: &VoiceView, w: &WorkupSeen, side: Side) -> f64 {
    let worth = v.worth_bp[w.pillar][usize::from(side == Side::Sell)];
    -side.sign() as f64 * (w.px.as_bp() - worth)
}

/// How much more it wants, on the side it may say: a clip, or what it holds if that cuts it.
/// Like on a check: for nothing if that cuts its risk, for what it asks for its own prices
/// otherwise, within its cap.
fn wanted(v: &VoiceView, w: &WorkupSeen, may: Option<Side>) -> Option<(Side, i64)> {
    let (_, divisor) = v.terms?;
    let tenor = v.market.pillars[w.pillar];
    let (pv01, held) = (v.market.pv01[w.pillar], v.dv01[w.pillar]);
    let clip = v.budget.clip(idb_clip_mm(tenor.n_years()), divisor);
    let half = idb_width_bp(tenor.n_years()) / 2.0;
    let on = |side: Side| {
        let cuts = -side.sign() as f64 * held;
        let to_cut = (cuts / pv01 / 5.0 + 1e-9).floor() as i64 * 5;
        let mm = clip.max(to_cut).min(w.max_mm);
        let mm = mm.min(
            v.budget
                .outright_mm(Instrument::HicpZc(tenor), side)
                .max(to_cut),
        );
        let after = held + side.sign() as f64 * mm as f64 * pv01;
        let asks = if after.abs() > held.abs() {
            VOICE_MIN_EDGE * half
        } else {
            0.0
        };
        let edge = edge_bp(v, w, side) - asks;
        let room = side.sign() as f64 * after <= RFQ_CAP_DV01;
        (edge >= 0.0 && room && mm > 0).then_some((side, mm, edge))
    };
    let sides = [Side::Buy, Side::Sell].into_iter();
    let sides = sides.filter(|s| may.is_none_or(|may| may == *s));
    let best = sides
        .filter_map(on)
        .reduce(|a, b| if b.2 > a.2 { b } else { a });
    best.map(|(side, mm, _)| (side, mm))
}

/// What each tenor adds to the calls: how far it has moved, and what the dealer holds there.
fn adds(v: &VoiceView, moves: &[f64]) -> Vec<f64> {
    let held = |dv01: &f64| (dv01.abs() / VOICE_INVENTORY_DV01).min(VOICE_MAX_INVENTORY);
    let both = moves.iter().zip(&v.dv01);
    both.map(|(m, d)| m + held(d)).collect()
}

/// A tenor, those that add to the calls more often.
fn pick(adds: &[f64], rng: &mut ChaCha8Rng) -> usize {
    let weight = |a: &f64| 0.1 + a;
    let mut x = rng.random::<f64>() * adds.iter().map(weight).sum::<f64>();
    let below = adds.iter().position(|a| {
        x -= weight(a);
        x < 0.0
    });
    below.unwrap_or(adds.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;
    use rand::SeedableRng;

    const PV01: [f64; 2] = [480.0, 920.0];
    const BY: Party = Party::Dealer(2);
    const BOTH: [Side; 2] = [Side::Buy, Side::Sell];

    fn pillars() -> [Tenor; 2] {
        [5, 10].map(|y| Tenor::years(y).unwrap())
    }

    fn voice(seed: u64) -> Voice {
        Voice::new(BY, ChaCha8Rng::seed_from_u64(seed))
    }

    /// 5y 160 bp and 10y 200 bp (half-widths 0.5 bp), the screen half a width on each side.
    struct Room {
        fair: [f64; 2],
        best: [(Top, Top); 2],
        dv01: [f64; 2],
        terms: Option<(f64, i64)>,
        t: i64,
        auction: Option<[Option<crate::SeenLine>; 2]>,
    }

    impl Room {
        fn new() -> Self {
            let top = |bp: f64| {
                (
                    Some((floor_tick(bp - 0.5), 25)),
                    Some((ceil_tick(bp + 0.5), 25)),
                )
            };
            Self {
                fair: [160.0, 200.0],
                best: [top(160.0), top(200.0)],
                dv01: [0.0; 2],
                terms: Some((1.0, 1)),
                t: 36_000,
                auction: None,
            }
        }

        fn step(
            &mut self,
            voice: &mut Voice,
            checks: &[CheckSeen],
            shows: &[ShowSeen],
        ) -> Vec<Action> {
            self.t += 1;
            let pillars = pillars();
            let market = MarketView {
                t: SimTime(self.t * 1000),
                pillars: &pillars,
                fair_bp: &self.fair,
                open_bp: &self.fair,
                best: &self.best,
                pv01: &PV01,
                brent: None,
                auction: self.auction.as_ref().map(|lines| crate::AuctionSeen {
                    session_id: 1,
                    lines,
                }),
                spreads: &[],
            };
            let skew = |i: usize| -crate::params::SKEW_BP_PER_DV01 * self.dv01[i];
            let v = VoiceView {
                market: &market,
                own_bp: self.fair.to_vec(),
                worth_bp: (0..2).map(|i| [self.fair[i] + skew(i); 2]).collect(),
                dv01: self.dv01.to_vec(),
                terms: self.terms,
                budget: &Budget::default(),
            };
            let mut out = Vec::new();
            voice.on_step(&v, 1000, checks, shows, &mut out);
            out
        }

        /// Prices given over `hours`.
        fn shows(&mut self, voice: &mut Voice, hours: i64) -> Vec<(usize, Side, Bp8, i64)> {
            let mut out = Vec::new();
            for _ in 0..hours * 3600 {
                for a in self.step(voice, &[], &[]) {
                    let Action::Show {
                        by,
                        broker,
                        instr,
                        side,
                        px,
                        size_mm,
                    } = a
                    else {
                        panic!("{a:?}")
                    };
                    assert!(by == BY && broker.exists());
                    out.push((
                        usize::from(instr.tenor().n_years() == 10),
                        side,
                        px,
                        size_mm,
                    ));
                }
            }
            out
        }
    }

    // ---------- giving prices ----------

    #[test]
    fn the_prices_given_are_inside_the_screen_and_never_through_its_view() {
        for width in [1.0, 2.0] {
            let mut room = Room::new();
            room.terms = Some((width, 2));
            // Views off the tick grid.
            room.fair = [160.07, 199.96];
            let shows = room.shows(&mut voice(1), 40);
            assert!(shows.len() > 40, "{}", shows.len());
            for (i, side, px, mm) in &shows {
                let own = room.fair[*i];
                assert!(!through(*side, *px, own), "{side} {px} against {own}");
                let (bid, offer) = room.best[*i];
                let (bid, offer) = (bid.unwrap().0, offer.unwrap().0);
                assert!(*px > bid && *px < offer, "{side} {px} in {bid}/{offer}");
                assert_eq!(*mm, 12);
            }
            let buys = shows.iter().filter(|s| s.1 == Side::Buy).count();
            assert!(buys > shows.len() / 4 && buys < shows.len() * 3 / 4);
        }
    }

    #[test]
    fn with_risk_it_shows_the_side_that_cuts_it() {
        for (dv01, side) in [(40_000.0, Side::Sell), (-40_000.0, Side::Buy)] {
            let mut room = Room::new();
            room.dv01[1] = dv01;
            let shows = room.shows(&mut voice(2), 40);
            let ten: Vec<_> = shows.iter().filter(|s| s.0 == 1).collect();
            assert!(ten.len() > 20 && ten.iter().all(|s| s.1 == side));
            // And that tenor more than the other.
            assert!(
                ten.len() * 2 > shows.len(),
                "{} of {}",
                ten.len(),
                shows.len()
            );
        }
    }

    #[test]
    fn it_gives_more_prices_when_the_market_moves_and_when_it_holds_risk() {
        let hours = 60;
        let calm = Room::new().shows(&mut voice(3), hours).len();
        let mut held = Room::new();
        held.dv01[1] = 80_000.0;
        let held = held.shows(&mut voice(3), hours).len();
        // A market that trends by a half-width every five minutes or so; the screen follows.
        let mut moving = 0;
        let mut room = Room::new();
        let mut v = voice(3);
        for k in 0..hours * 3600 {
            if k % 60 == 0 {
                let up = 0.25 * (k / 60) as f64;
                let top = Room::new();
                room.fair = top.fair.map(|f| f + up);
                let shift = (up * 8.0) as i64;
                room.best = top.best.map(|(b, o)| {
                    let mv = |x: Top| x.map(|(px, mm)| (Bp8(px.0 + shift), mm));
                    (mv(b), mv(o))
                });
            }
            moving += room.step(&mut v, &[], &[]).len();
        }
        println!("{calm} calm, {held} with risk, {moving} moving");
        assert!(calm > 60, "{calm}");
        assert!(held * 2 > calm * 3, "{held} with risk, {calm} without");
        assert!(moving * 2 > calm * 3, "{moving} moving, {calm} calm");
    }

    #[test]
    fn out_of_the_market_or_in_an_auction_of_the_tenor_it_gives_nothing() {
        let mut room = Room::new();
        room.terms = None;
        assert!(room.shows(&mut voice(4), 40).is_empty());
        let mut room = Room::new();
        room.auction = Some([
            None,
            Some(crate::SeenLine {
                frozen_mid: Bp8(1600),
                flashing: false,
            }),
        ]);
        let shows = room.shows(&mut voice(4), 40);
        assert!(!shows.is_empty() && shows.iter().all(|s| s.0 == 0));
        // Nor what it already has at a broker.
        let mut room = Room::new();
        let mut v = voice(4);
        let pending: Vec<ShowSeen> = (0..2)
            .flat_map(|pillar| {
                BOTH.map(|side| ShowSeen {
                    id: 9,
                    pillar,
                    side,
                    px: Bp8(match side {
                        Side::Buy => 0,
                        Side::Sell => 16_000,
                    }),
                    told: false,
                })
            })
            .collect();
        for _ in 0..40 * 3600 {
            assert!(room.step(&mut v, &[], &pending).is_empty());
        }
    }

    #[test]
    fn a_price_left_behind_by_its_view_is_taken_back() {
        for side in BOTH {
            for (off, back) in [(0.0, false), (-0.3, true)] {
                let mut room = Room::new();
                let show = ShowSeen {
                    id: 7,
                    pillar: 1,
                    side,
                    px: Bp8(1600),
                    told: false,
                };
                room.fair[1] = 200.0 + side.sign() as f64 * off;
                let out = room.step(&mut voice(5), &[], &[show]);
                let taken = out.contains(&Action::WithdrawShow { by: BY, show_id: 7 });
                assert_eq!(taken, back, "{side} {off}");
            }
        }
    }

    // ---------- answering ----------

    /// Its order of 10y opposite to `side`, 25mm, `order_off` bp on its own side of 200, and a
    /// price on `side` `off` bp from 200 towards that order.
    fn check(id: u64, side: Side, off: f64, order_off: f64, age_s: i64, now_s: i64) -> CheckSeen {
        let bp8 = |x: f64| Bp8((x * 8.0).round() as i64);
        let toward = side.sign() as f64;
        CheckSeen {
            id,
            pillar: 1,
            side,
            px: bp8(200.0 + toward * off),
            size_mm: 25,
            order_id: 70 + id,
            order_px: bp8(200.0 + toward * order_off),
            order_mm: 25,
            order_t: SimTime((now_s - age_s) * 1000),
        }
    }

    /// What it says within 9 s, if anything, and when.
    fn said(voice: &mut Voice, room: &mut Room, c: CheckSeen) -> Option<(Action, i64)> {
        let from = room.t;
        for _ in 0..9 {
            let mut out = room.step(voice, &[c], &[]);
            out.retain(|a| !matches!(a, Action::Show { .. }));
            if let Some(a) = out.pop() {
                return Some((a, room.t - from));
            }
        }
        None
    }

    /// What it answers when it does, over many checks, and how often it does.
    fn answers(mut make: impl FnMut(u64, i64) -> CheckSeen, dv01: f64) -> (Vec<Action>, f64) {
        let mut v = voice(6);
        let mut room = Room::new();
        room.dv01[1] = dv01;
        let n = 2_000;
        let out: Vec<Action> = (0..n)
            .filter_map(|k| {
                let c = make(k, room.t);
                said(&mut v, &mut room, c).map(|(a, s)| {
                    assert!((2..=9).contains(&s), "{s}");
                    a
                })
            })
            .collect();
        let rate = out.len() as f64 / n as f64;
        (out, rate)
    }

    #[test]
    fn it_deals_at_its_view_repeats_below_and_pulls_an_order_that_is_off() {
        for side in BOTH {
            let all = |off, order_off, dv01: f64| {
                let dv01 = side.sign() as f64 * dv01;
                let (out, _) = answers(|k, now| check(k, side, off, order_off, 120, now), dv01);
                assert!(out.len() > 1_000);
                out
            };
            let deals = |a: &Action| {
                matches!(
                    a,
                    Action::AnswerCheck {
                        deal: true,
                        by: BY,
                        ..
                    }
                )
            };
            let repeats = |a: &Action| {
                matches!(
                    a,
                    Action::AnswerCheck {
                        deal: false,
                        by: BY,
                        ..
                    }
                )
            };
            let pulls = |a: &Action| matches!(a, Action::Cancel { by: BY, .. });
            // 200 is its view; its order is half a width off. It adds to its risk for a
            // quarter of a half-width (0.125 bp) at least.
            assert!(all(0.0, 0.5, 0.0).iter().all(repeats));
            assert!(all(0.125, 0.5, 0.0).iter().all(deals));
            assert!(all(-0.125, 0.5, 0.0).iter().all(repeats));
            // It asks for more when it would add to its risk, 2 bp per 100k: 0.5 bp for 25k;
            // and for less when it would cut it.
            assert!(all(0.5, 1.0, -25_000.0).iter().all(repeats));
            assert!(all(0.625, 1.0, -25_000.0).iter().all(deals));
            assert!(all(-0.5, 0.5, 25_000.0).iter().all(deals));
            assert!(all(-0.625, 0.5, 25_000.0).iter().all(repeats));
            // Its order is worse than its view.
            assert!(all(-0.5, -0.25, 0.0).iter().all(pulls));
        }
    }

    #[test]
    fn it_deals_no_further_than_its_inventory_cap() {
        for side in BOTH {
            // A bid is shown: dealing makes it shorter. 25mm are 23k EUR/bp.
            let edge = 100.0;
            for (dv01, ok) in [
                (RFQ_CAP_DV01 - 23_000.0, true),
                (RFQ_CAP_DV01 - 22_000.0, false),
            ] {
                let dv01 = -side.sign() as f64 * dv01;
                let (out, _) = answers(|k, now| check(k, side, edge, 120.0, 120, now), dv01);
                let dealt = out
                    .iter()
                    .all(|a| matches!(a, Action::AnswerCheck { deal, .. } if *deal == ok));
                assert!(dealt && !out.is_empty(), "{dv01}");
            }
        }
    }

    #[test]
    fn it_misses_more_calls_on_stale_orders_and_fewer_at_a_good_price() {
        let rate = |off, age| answers(|k, now| check(k, Side::Buy, off, 1.0, age, now), 0.0).1;
        let (fresh, hour, stale) = (rate(-0.25, 60), rate(-0.25, 1_200), rate(-0.25, 36_000));
        let good = rate(0.5, 36_000);
        println!("answers: {fresh:.2} fresh, {hour:.2} 20 min, {stale:.2} stale, {good:.2} good");
        assert!(fresh > hour + 0.05 && hour > stale + 0.05);
        assert!(good > stale + 0.05);
        assert!(fresh <= VOICE_ANSWER_MAX + 0.03 && stale >= VOICE_ANSWER_MIN - 0.03);
    }

    // ---------- after a repeat ----------

    #[test]
    fn it_spins_what_cuts_its_risk_and_mostly_keeps_the_rest_private() {
        let spins = |side: Side, dv01: f64| {
            let mut v = voice(8);
            let mut room = Room::new();
            room.dv01[1] = dv01;
            let mut n = 0;
            for id in 0..500 {
                let show = ShowSeen {
                    id,
                    pillar: 1,
                    side,
                    px: Bp8(1600),
                    told: true,
                };
                let reply = (0..9).find_map(|_| {
                    room.step(&mut v, &[], &[show])
                        .into_iter()
                        .find_map(|a| match a {
                            Action::ReplyShow {
                                by: BY,
                                show_id,
                                spin,
                            } if show_id == id => Some(spin),
                            _ => None,
                        })
                });
                n += usize::from(reply.expect("an answer within 9 s"));
            }
            n as f64 / 500.0
        };
        for side in BOTH {
            let cut = -side.sign() as f64 * 40_000.0;
            assert!(spins(side, cut) > 0.99);
            for dv01 in [0.0, -cut] {
                let x = spins(side, dv01);
                assert!((x - VOICE_SPIN_PROB).abs() < 0.07, "{x}");
            }
        }
    }

    // ---------- on the screen ----------

    #[test]
    fn an_opened_price_is_held_for_a_while_unless_its_view_leaves_it_behind() {
        let ten = Instrument::HicpZc(pillars()[1]);
        let mut v = voice(9);
        let t = SimTime::from_hms(9, 0, 0);
        v.on_opened(ten, Side::Buy, Bp8(1600), t);
        let holds = |px, own, s: i64| v.holds(ten, Side::Buy, Bp8(px), own, t.plus(s * 1000));
        assert!(holds(1600, 200.0, 0) && holds(1600, 200.5, 59));
        assert!(!holds(1600, 200.0, 60), "too long");
        assert!(!holds(1600, 199.9, 10), "through its view");
        assert!(!holds(1599, 200.0, 10), "another price");
        assert!(!v.holds(ten, Side::Sell, Bp8(1600), 200.0, t));
    }

    // ---------- colour and work-ups ----------

    fn talker(seed: u64, eagerness: f64) -> Voice {
        let mut v = voice(seed);
        v.talk(eagerness, ChaCha8Rng::seed_from_u64(1000 + seed));
        v
    }

    /// Tenors it asks about over `hours`.
    fn asks(room: &mut Room, v: &mut Voice, hours: i64) -> Vec<usize> {
        let mut out = Vec::new();
        for _ in 0..hours * 3600 {
            for a in room.step(v, &[], &[]) {
                if let Action::AskColour { by, broker, instr } = a {
                    assert!(by == BY && broker.exists());
                    out.push(usize::from(instr.tenor().n_years() == 10));
                }
            }
        }
        out
    }

    #[test]
    fn it_asks_by_temperament_and_about_what_it_holds() {
        let n = |eagerness| asks(&mut Room::new(), &mut talker(1, eagerness), 60).len();
        let (shy, eager) = (n(0.0), n(1.0));
        println!("asks in 60 h: {shy} shy, {eager} eager");
        assert!(shy > 60 && eager > 2 * shy, "{shy} {eager}");
        let mut room = Room::new();
        room.dv01[1] = 80_000.0;
        let held = asks(&mut room, &mut talker(1, 0.0), 60);
        assert!(held.len() > shy, "{} {shy}", held.len());
        let ten = held.iter().filter(|i| **i == 1).count();
        assert!(ten * 3 > held.len() * 2, "{ten} of {}", held.len());
        // Away around a print, it asks nothing; nor does one that does not talk.
        let mut room = Room::new();
        room.terms = None;
        assert!(asks(&mut room, &mut talker(1, 1.0), 60).is_empty());
        assert!(asks(&mut Room::new(), &mut voice(1), 60).is_empty());
    }

    #[test]
    fn asking_changes_nothing_of_the_prices_it_gives() {
        let shows = |mut v: Voice| {
            let mut room = Room::new();
            let mut out = Vec::new();
            for _ in 0..40 * 3600 {
                let all = room.step(&mut v, &[], &[]);
                out.extend(all.into_iter().filter(|a| matches!(a, Action::Show { .. })));
            }
            out
        };
        assert_eq!(shows(talker(1, 1.0)), shows(voice(1)));
    }

    fn workup(id: u64, px_off: f64, turn: Option<Option<Side>>) -> WorkupSeen {
        WorkupSeen {
            id,
            pillar: 1,
            px: Bp8(((200.0 + px_off) * 8.0) as i64),
            max_mm: 100,
            turn,
            wants: None,
        }
    }

    /// What it says on its turn within 4 s.
    fn says(dv01: f64, px_off: f64, side: Option<Side>) -> Option<(Side, i64)> {
        let mut room = Room::new();
        room.dv01[1] = dv01;
        let mut v = talker(3, 0.0);
        for s in 1..=5 {
            v.hear(vec![workup(9, px_off, Some(side))]);
            for a in room.step(&mut v, &[], &[]) {
                if let Action::Workup {
                    by,
                    workup_id,
                    want,
                } = a
                {
                    assert!(by == BY && workup_id == 9 && s >= 2, "{s}");
                    return want;
                }
            }
        }
        panic!("no answer");
    }

    #[test]
    fn it_wants_more_at_a_price_that_is_worth_it_on_the_side_it_may() {
        // Its view is 200, it asks a quarter of a half-width (0.125 bp) to add to its risk.
        assert_eq!(says(0.0, -0.125, None), Some((Side::Buy, 25)));
        assert_eq!(says(0.0, 0.125, None), Some((Side::Sell, 25)));
        assert_eq!(says(0.0, 0.0, None), None);
        assert_eq!(says(0.0, -0.125, Some(Side::Sell)), None);
        assert_eq!(says(0.0, -0.125, Some(Side::Buy)), Some((Side::Buy, 25)));
        // Nothing that cuts its risk needs an edge: 46,000 EUR/bp are 50mm of 10y.
        assert_eq!(says(46_000.0, -0.5, None), Some((Side::Sell, 50)));
        assert_eq!(says(-46_000.0, 0.5, None), Some((Side::Buy, 50)));
        assert_eq!(
            says(230_000.0, 0.0, None),
            Some((Side::Sell, 100)),
            "the most"
        );
        // Full.
        assert_eq!(says(RFQ_CAP_DV01, -10.0, Some(Side::Buy)), None);
    }

    #[test]
    fn it_takes_back_what_its_view_has_left_and_says_nothing_out_of_turn() {
        for (off, side, back) in [
            (0.0, Side::Buy, false),
            (0.5, Side::Buy, true),
            (-0.5, Side::Buy, false),
            (-0.5, Side::Sell, true),
        ] {
            let mut room = Room::new();
            let mut v = talker(3, 0.0);
            let mut said = Vec::new();
            for _ in 0..6 {
                v.hear(vec![WorkupSeen {
                    wants: Some(side),
                    ..workup(9, off, None)
                }]);
                said.extend(
                    room.step(&mut v, &[], &[])
                        .into_iter()
                        .filter(|a| matches!(a, Action::Workup { .. })),
                );
            }
            assert_eq!(!said.is_empty(), back, "{off} {side}");
            assert!(
                said.iter()
                    .all(|a| matches!(a, Action::Workup { want: None, .. }))
            );
        }
    }

    #[test]
    fn away_from_the_market_it_says_no() {
        let mut room = Room::new();
        room.terms = None;
        let mut v = talker(3, 0.0);
        let mut said = Vec::new();
        for _ in 0..6 {
            v.hear(vec![workup(9, -2.0, Some(None))]);
            said.extend(room.step(&mut v, &[], &[]));
        }
        let no = Action::Workup {
            by: BY,
            workup_id: 9,
            want: None,
        };
        assert!(said.contains(&no));
    }
}
