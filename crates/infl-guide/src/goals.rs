//! Goals of the day.
//!
//! Four goals, 100 points, from what the player may see only (never the latent fair). One
//! lucky bet earns nothing, and neither does doing nothing: PnL points are for work. With A,
//! the activity, = min(1, RFQs won / max(1, 10% of the RFQs asked)):
//!
//! - **prices, 35**: 35 · (½ + ½·A) · min(1, Σ grades / (75% of the RFQs asked)). A quarter of
//!   the RFQs may be left. A quote is graded by its distance from the mid of the others, in
//!   half-widths of their screen at that time (the last one seen), on the side of the dealer:
//!   1 from 0 to 1.5, then down to 0 at 3 (too wide), and down to 0 at −1 (gives money away).
//!   The last quote on an RFQ counts. Out of the count: an RFQ still open, one the client
//!   cancelled at a print before an answer, one quoted when no screen had been seen.
//! - **risk, 35**: 35 · A · max(0, 1 − penalties), nothing once stopped out. Penalties: 0.25 per
//!   DV01 breach and as much per full quarter of an hour spent in breach; 0.05 per warning (not
//!   coming back from a breach), at most 0.2; 0.3 per print with more 2y + 5y DV01 than the head
//!   of desk accepts, as held the step before; 0.2 for a close with a bucket or the total above
//!   half of its limit.
//! - **result, 15**: 15 · E / 30k EUR between 0 and 1. E sums, per order, the edge against the
//!   IDB mid when it traded: a positive edge counts for 5k EUR at most (so it takes six trades),
//!   what is paid counts in full.
//! - **PnL, 15**: the official PnL at the close, marked at the IDB mid as the player sees it. A
//!   gain earns 15 · A · min(1, PnL / G) with G = 50k EUR, a loss costs 15 · min(1, −PnL / L)
//!   with L = half of the stop-loss limit, whatever A.
//!
//! The total is kept between 0 and 100. It exists after the close only; before it the same
//! figures are a progress report. The weights, bounds and targets are design choices, see
//! `reference/assumptions.md`.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, EventRecord, Instrument, LimitState, Side, SimTime};

use crate::content::{Vars, amount};
use crate::step::front_threshold;
use crate::view::{Day, DeskView, Fact, Observer};

/// When the goals are checked during the day (hour, minute).
pub const CHECKS: [(i64, i64); 5] = [(9, 30), (10, 45), (12, 0), (15, 0), (17, 0)];

pub const PRICES: &str = "prix";
pub const RISK: &str = "risque";
pub const RESULT: &str = "resultat";
pub const PNL: &str = "pnl";

/// Points per goal.
const PRICES_MAX: f64 = 35.0;
const RISK_MAX: f64 = 35.0;
const RESULT_MAX: f64 = 15.0;
const PNL_MAX: f64 = 15.0;
/// Share of the RFQs to quote for full marks.
const TO_ANSWER: f64 = 0.75;
/// Share of the RFQs to win to be active.
const TO_WIN: f64 = 0.1;
/// In half-widths: full marks up to the first, none from the second.
const WIDE: f64 = 1.5;
const TOO_WIDE: f64 = 3.0;
/// EUR of edge for a full result, and the most one order counts for.
const EDGE_TARGET: f64 = 30_000.0;
const EDGE_CAP: f64 = 5_000.0;
/// EUR of PnL for all of its points (G).
const GAIN_TARGET: f64 = 50_000.0;
/// Share of the stop-loss limit whose loss costs all of them (L).
const LOSS_OF_STOP: f64 = 0.5;
const BREACH_COST: f64 = 0.25;
const BREACH_EVERY: i64 = 15 * SimTime::MINUTE;
const WARNING_COST: f64 = 0.05;
const WARNINGS_MAX: f64 = 0.2;
const HELD_COST: f64 = 0.3;
const HEAVY_COST: f64 = 0.2;
const HEAVY: f64 = 0.5;
/// A loss worth a remark, as a share of the goal.
const WORTH_SAYING: f64 = 0.025;

/// Every line a review may hold besides the names and figures of the goals.
pub const KEYS: &[&str] = &[
    "prix.bien.juste",
    "prix.bien.repond",
    "prix.essai.repondre",
    "prix.essai.serrer",
    "prix.essai.ecarter",
    "prix.essai.gagner",
    "risque.bien.propre",
    "risque.bien.flash",
    "risque.essai.stop",
    "risque.essai.depassement",
    "risque.essai.alerte",
    "risque.essai.flash",
    "risque.essai.cloture",
    "risque.essai.traiter",
    "resultat.bien.marge",
    "resultat.essai.croiser",
    "resultat.essai.peu",
    "pnl.bien.gagne",
    "pnl.essai.perte",
    "pnl.essai.travail",
];

/// How good the price `px` is on the dealer's `side` against the touch of the others, 0 to 1;
/// none if the touch has no width.
pub fn grade(side: Side, px: Bp8, (bid, offer): (Bp8, Bp8)) -> Option<f64> {
    if offer <= bid {
        return None;
    }
    let x = edge(side, px, (bid, offer)) / ((offer.as_bp() - bid.as_bp()) / 2.0);
    let g = if x < 0.0 {
        1.0 + x
    } else if x <= WIDE {
        1.0
    } else {
        (TOO_WIDE - x) / (TOO_WIDE - WIDE)
    };
    Some(g.max(0.0))
}

/// What the dealer would make against the mid, bp.
fn edge(side: Side, px: Bp8, (bid, offer): (Bp8, Bp8)) -> f64 {
    let mid = (bid.as_bp() + offer.as_bp()) / 2.0;
    side.sign() as f64 * (mid - px.as_bp())
}

/// Points of an official PnL, EUR: a gain needs activity, a loss counts anyway.
fn pnl_points(pnl: f64, activity: f64, stop_loss: f64) -> f64 {
    let share = if pnl > 0.0 {
        activity * (pnl / GAIN_TARGET).min(1.0)
    } else {
        -(-pnl / (LOSS_OF_STOP * stop_loss)).min(1.0)
    };
    PNL_MAX * share + 0.0 // not -0
}

/// One goal in a review.
#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub id: &'static str,
    /// Negative for a loss (of the PnL only).
    pub points: f64,
    pub max: f64,
    /// Figures for the text of the goal.
    pub vars: Vars,
    /// What went well, if anything (a key of the content).
    pub well: Option<&'static str>,
    /// One thing to try (a key of the content).
    pub try_next: Option<&'static str>,
}

/// Where the goals stand.
#[derive(Clone, Debug, PartialEq)]
pub struct Review {
    pub t: SimTime,
    pub pnl: f64,
    /// RFQs that count, and those quoted among them.
    pub asked: usize,
    pub answered: usize,
    pub goals: [Goal; 4],
    /// Out of 100, after the close only.
    pub score: Option<f64>,
}

impl Review {
    pub fn goal(&self, id: &str) -> &Goal {
        let found = self.goals.iter().find(|g| g.id == id);
        found.expect("one of the goals")
    }
}

/// An RFQ to the player.
#[derive(Clone, Debug)]
struct Asked {
    instr: Instrument,
    side: Side,
    quoted: bool,
    /// Of the last quote, and whether it gave money away.
    grade: Option<(f64, bool)>,
    ended: bool,
    won: bool,
    /// Ended without a trade at this time.
    none_at: Option<SimTime>,
}

/// Follows the day.
#[derive(Clone, Debug)]
pub struct Tracker {
    day: Day,
    observer: Observer,
    rfqs: BTreeMap<u64, Asked>,
    touch: BTreeMap<Instrument, (Bp8, Bp8)>,
    states: BTreeMap<String, LimitState>,
    warnings: usize,
    breaches: usize,
    in_breach: BTreeSet<String>,
    breach_since: Option<SimTime>,
    breach_ms: i64,
    /// |2y + 5y DV01| at the end of the last update.
    front: f64,
    last_print: Option<SimTime>,
    prints: usize,
    held: usize,
    last: Option<SimTime>,
}

impl Tracker {
    pub fn new(day: Day) -> Self {
        Self {
            day,
            observer: Observer::default(),
            rfqs: BTreeMap::new(),
            touch: BTreeMap::new(),
            states: BTreeMap::new(),
            warnings: 0,
            breaches: 0,
            in_breach: BTreeSet::new(),
            breach_since: None,
            breach_ms: 0,
            front: 0.0,
            last_print: None,
            prints: 0,
            held: 0,
            last: None,
        }
    }

    /// Takes in the events since the last call and the desk after them, as
    /// [`Guide::update`](crate::Guide::update); returns the checks that are due.
    pub fn update(&mut self, events: &[EventRecord], v: &DeskView) -> Vec<Review> {
        self.touch
            .extend(v.touch.iter().map(|(instr, touch)| (*instr, *touch)));
        for r in events {
            if let Some(fact) = self.observer.see(&r.event) {
                self.fact(fact, r.t);
            }
        }
        let buckets = v.book.dv01_buckets();
        self.front = (buckets[0] + buckets[1]).abs();
        let due = |from: SimTime, to: SimTime| {
            let due = CHECKS.iter().filter(|(h, m)| {
                let t = SimTime::from_hms(*h, *m, 0);
                self.day.start < t && t < self.day.end && from < t && t <= to
            });
            due.count()
        };
        // Several passed at once are one report.
        let due = self.last.is_some_and(|last| due(last, v.t) > 0);
        let due = due || (self.last.is_none() && self.is_check(v.t));
        self.last = Some(v.t);
        if due {
            vec![self.review(v)]
        } else {
            Vec::new()
        }
    }

    fn is_check(&self, t: SimTime) -> bool {
        CHECKS
            .iter()
            .any(|(h, m)| SimTime::from_hms(*h, *m, 0) == t)
    }

    fn fact(&mut self, fact: Fact, t: SimTime) {
        match fact {
            Fact::Asked {
                rfq_id,
                instr,
                side,
            } => {
                self.rfqs.insert(
                    rfq_id,
                    Asked {
                        instr,
                        side,
                        quoted: false,
                        grade: None,
                        ended: false,
                        won: false,
                        none_at: None,
                    },
                );
            }
            Fact::Quoted { rfq_id, px } => {
                if let Some(r) = self.rfqs.get_mut(&rfq_id) {
                    r.quoted = true;
                    r.grade = self.touch.get(&r.instr).and_then(|touch| {
                        let gives = edge(r.side, px, *touch) < 0.0;
                        Some((grade(r.side, px, *touch)?, gives))
                    });
                }
            }
            Fact::Settled {
                rfq_id, won, none, ..
            } => {
                if let Some(r) = self.rfqs.get_mut(&rfq_id) {
                    r.ended = true;
                    r.won = won;
                    r.none_at = none.then_some(t);
                }
            }
            Fact::Limit { name, state } => self.limit(name, state, t),
            Fact::Print { .. } if self.last_print.replace(t) != Some(t) => {
                self.prints += 1;
                if self.front > front_threshold() {
                    self.held += 1;
                }
            }
            _ => {}
        }
    }

    fn limit(&mut self, name: String, state: LimitState, t: SimTime) {
        let before = self.states.insert(name.clone(), state);
        let was = before.unwrap_or(LimitState::Ok);
        if state == LimitState::Warn && was == LimitState::Ok {
            self.warnings += 1;
        }
        if !name.starts_with("dv01") {
            return;
        }
        if state == LimitState::Breach {
            self.breaches += 1;
            self.in_breach.insert(name);
            self.breach_since.get_or_insert(t);
        } else if self.in_breach.remove(&name)
            && self.in_breach.is_empty()
            && let Some(since) = self.breach_since.take()
        {
            self.breach_ms += t.0 - since.0;
        }
    }

    /// Where the goals stand on this desk.
    pub fn review(&self, v: &DeskView) -> Review {
        let counted: Vec<&Asked> = self.rfqs.values().filter(|r| self.counts(r)).collect();
        let (asked, won) = (counted.len(), counted.iter().filter(|r| r.won).count());
        let answered = counted.iter().filter(|r| r.quoted).count();
        let activity = (won as f64 / (TO_WIN * asked as f64).max(1.0)).min(1.0);
        let goals = [
            prices(&counted, won, activity),
            self.risk(v, activity),
            result(v),
            pnl(v, activity),
        ];
        let points: f64 = goals.iter().map(|g| g.points).sum();
        Review {
            t: v.t,
            pnl: v.pnl,
            asked,
            answered,
            goals,
            score: v.over.then_some(points.clamp(0.0, 100.0) + 0.0),
        }
    }

    fn counts(&self, r: &Asked) -> bool {
        let at_print = r.none_at.is_some_and(|t| self.day.prints.contains(&t));
        match r.quoted {
            true => r.grade.is_some(),
            false => r.ended && !at_print,
        }
    }

    fn risk(&self, v: &DeskView, activity: f64) -> Goal {
        let since = self.breach_since.map_or(0, |t| v.t.0 - t.0);
        let quarters = (self.breach_ms + since) / BREACH_EVERY;
        let cfg = &v.limits.cfg;
        let buckets = v.book.dv01_buckets().map(|d| d.abs() / cfg.bucket_dv01);
        let total = v.book.total_dv01().abs() / cfg.total_dv01;
        let usage = buckets.into_iter().fold(total, f64::max);
        let breach = BREACH_COST * (self.breaches as f64 + quarters as f64);
        let warning = (WARNING_COST * self.warnings as f64).min(WARNINGS_MAX);
        let held = HELD_COST * self.held as f64;
        let heavy = if v.over && usage > HEAVY {
            HEAVY_COST
        } else {
            0.0
        };
        let stopped = v.limits.stopped_out();
        let kept = if stopped {
            0.0
        } else {
            (1.0 - breach - warning - held - heavy).max(0.0)
        };
        let idle = kept * (1.0 - activity);
        let well = if activity <= 0.0 || stopped {
            None
        } else if kept >= 1.0 - WORTH_SAYING {
            Some("risque.bien.propre")
        } else if self.prints > 0 && self.held == 0 {
            Some("risque.bien.flash")
        } else {
            None
        };
        let mut vars = Vars::default();
        vars.set("breaches", self.breaches.to_string());
        let minutes = (self.breach_ms + since) / SimTime::MINUTE;
        vars.set("breach_min", minutes.to_string());
        vars.set("warnings", self.warnings.to_string());
        vars.set("held", self.held.to_string());
        vars.set("usage", amount(usage * 100.0));
        vars.set("stopped", if stopped { "oui" } else { "non" });
        Goal {
            id: RISK,
            points: RISK_MAX * kept * activity,
            max: RISK_MAX,
            vars,
            well,
            try_next: worst(&[
                ("risque.essai.stop", if stopped { 1.0 } else { 0.0 }),
                ("risque.essai.depassement", breach),
                ("risque.essai.alerte", warning),
                ("risque.essai.flash", held),
                ("risque.essai.cloture", heavy),
                ("risque.essai.traiter", idle),
            ]),
        }
    }
}

fn prices(counted: &[&Asked], won: usize, activity: f64) -> Goal {
    let asked = counted.len();
    let graded: Vec<(f64, bool)> = counted.iter().filter_map(|r| r.grade).collect();
    let answered = graded.len();
    let sum: f64 = graded.iter().map(|(g, _)| g).sum();
    let lost = |gives: bool| -> f64 {
        let lost = graded.iter().filter(|(_, away)| *away == gives);
        lost.map(|(g, _)| 1.0 - g).sum::<f64>() / asked.max(1) as f64
    };
    let ratio = if asked == 0 {
        0.0
    } else {
        (sum / (TO_ANSWER * asked as f64)).min(1.0)
    };
    let enough = answered as f64 >= TO_ANSWER * asked as f64;
    let left = match enough {
        true => 0.0,
        false => (asked - answered) as f64 / asked.max(1) as f64,
    };
    let mean = if answered == 0 {
        0.0
    } else {
        sum / answered as f64
    };
    let well = if answered == 0 {
        None
    } else if enough && mean >= TO_ANSWER {
        Some("prix.bien.juste")
    } else if enough {
        Some("prix.bien.repond")
    } else {
        None
    };
    let mut vars = Vars::default();
    vars.set("asked", asked.to_string());
    vars.set("answered", answered.to_string());
    vars.set("won", won.to_string());
    vars.set("mean", amount(mean * 100.0));
    vars.set(
        "gave",
        graded.iter().filter(|(_, away)| *away).count().to_string(),
    );
    Goal {
        id: PRICES,
        points: PRICES_MAX * (0.5 + 0.5 * activity) * ratio + 0.0, // an empty sum is -0
        max: PRICES_MAX,
        vars,
        well,
        try_next: worst(&[
            ("prix.essai.repondre", left),
            ("prix.essai.serrer", lost(false)),
            ("prix.essai.ecarter", lost(true)),
            (
                "prix.essai.gagner",
                if asked == 0 {
                    0.0
                } else {
                    0.5 * (1.0 - activity)
                },
            ),
        ]),
    }
}

fn result(v: &DeskView) -> Goal {
    let mut by_order: BTreeMap<u64, f64> = BTreeMap::new();
    for t in v.book.trades() {
        let dv01 = t.size_mm as f64 * v.book.pv01_table().get(t.instr.tenor());
        let edge = t.side.sign() as f64 * (t.mid_bp - t.px.as_bp()) * dv01;
        *by_order.entry(t.order_seq).or_default() += edge;
    }
    let earned: f64 = by_order.values().map(|e| e.clamp(0.0, EDGE_CAP)).sum();
    let paid: f64 = by_order.values().map(|e| (-e).max(0.0)).sum();
    let total = earned - paid;
    let mut vars = Vars::default();
    vars.set("orders", by_order.len().to_string());
    vars.set("earned", amount(earned));
    vars.set("paid", amount(paid));
    vars.set("edge", amount(total));
    vars.set("target", amount(EDGE_TARGET));
    vars.set("cap", amount(EDGE_CAP));
    let missing = 1.0 - (total / EDGE_TARGET).clamp(0.0, 1.0);
    let crossed = paid > 0.5 * earned && paid > 0.0;
    Goal {
        id: RESULT,
        points: RESULT_MAX * (1.0 - missing),
        max: RESULT_MAX,
        vars,
        well: (total > 0.0).then_some("resultat.bien.marge"),
        try_next: worst(&[
            (
                "resultat.essai.croiser",
                if crossed { missing } else { 0.0 },
            ),
            ("resultat.essai.peu", if crossed { 0.0 } else { missing }),
        ]),
    }
}

fn pnl(v: &DeskView, activity: f64) -> Goal {
    let stop_loss = v.limits.cfg.stop_loss;
    let points = pnl_points(v.pnl, activity, stop_loss);
    let mut vars = Vars::default();
    vars.set("pnl", amount(v.pnl));
    vars.set("gain", amount(GAIN_TARGET));
    vars.set("loss", amount(LOSS_OF_STOP * stop_loss));
    vars.set("activity", amount(activity * 100.0));
    let unpaid = if v.pnl > 0.0 { 1.0 - activity } else { 0.0 };
    Goal {
        id: PNL,
        points,
        max: PNL_MAX,
        vars,
        well: (points > 0.0).then_some("pnl.bien.gagne"),
        try_next: worst(&[
            ("pnl.essai.perte", -points / PNL_MAX),
            ("pnl.essai.travail", unpaid),
        ]),
    }
}

/// The key of the largest loss (the first of equals), if it is worth saying.
fn worst(losses: &[(&'static str, f64)]) -> Option<&'static str> {
    let mut worst: Option<(&'static str, f64)> = None;
    for (key, loss) in losses {
        if *loss >= WORTH_SAYING && worst.is_none_or(|(_, w)| *loss > w) {
            worst = Some((key, *loss));
        }
    }
    worst.map(|(key, _)| key)
}

#[cfg(test)]
mod tests {
    use infl_core::{
        Bp8, Event, EventRecord, LimitState, MacroPrint, Party, PrintKind, Side, SimTime,
    };
    use infl_risk::TradeRole;

    use super::*;
    use crate::content::Content;
    use crate::testkit::{Desk, at, day, rec, y};

    /// Client `i` asks to buy 25mm of 10y: the player sells.
    fn ask(i: u64, t: SimTime) -> EventRecord {
        rec(
            t,
            Event::RfqIn {
                rfq_id: i,
                client: Party::Client(1),
                instr: y(10),
                client_side: Side::Buy,
                size_mm: 25,
                deadline: t.plus(60_000),
                panel: vec![Party::Player, Party::Dealer(1)],
            },
        )
    }

    fn quote(i: u64, t: SimTime, bp: f64) -> EventRecord {
        let px = Bp8((bp * 8.0) as i64);
        rec(
            t,
            Event::RfqQuote {
                rfq_id: i,
                by: Party::Player,
                px,
            },
        )
    }

    fn done(i: u64, t: SimTime, won: bool) -> EventRecord {
        let winner = if won { Party::Player } else { Party::Dealer(1) };
        rec(
            t,
            Event::RfqDone {
                rfq_id: i,
                winner,
                px: Bp8(1680),
                cover: None,
            },
        )
    }

    fn print(t: SimTime) -> EventRecord {
        rec(
            t,
            Event::MacroRelease(MacroPrint {
                id: "flash".into(),
                kind: PrintKind::HicpFlashHeadline,
                actual: 1.9,
                consensus: 1.7,
                prior: 1.7,
            }),
        )
    }

    fn limit(name: &str, state: LimitState, t: SimTime) -> EventRecord {
        rec(
            t,
            Event::LimitStatus {
                limit: name.into(),
                usage: 0.9,
                state,
            },
        )
    }

    /// A day of twenty RFQs, with what the player does on each.
    struct Run {
        desk: Desk,
        tracker: Tracker,
    }

    impl Run {
        fn new() -> Self {
            Self {
                desk: Desk::new(),
                tracker: Tracker::new(day()),
            }
        }

        fn at(&mut self, t: SimTime, events: &[EventRecord]) -> Vec<Review> {
            self.desk.t = t;
            self.tracker.update(events, &self.desk.view())
        }

        /// RFQ `i`, quoted at `bp` if any; won trades are hedged in the 10y at the mid.
        fn rfq(&mut self, i: u64, bp: Option<f64>, won: bool) {
            let t = at(12, 0).plus(i as i64 * 300_000);
            self.at(t, &[ask(i, t)]);
            if let Some(bp) = bp {
                self.at(t, &[quote(i, t, bp)]);
            }
            if won {
                let bp = bp.expect("quoted");
                self.desk.t = t.plus(60_000);
                self.desk.trade(y(10), Side::Sell, 25, bp, TradeRole::Rfq);
                self.desk
                    .trade(y(10), Side::Buy, 25, 209.5, TradeRole::Auction);
            }
            let t = t.plus(60_000);
            self.at(t, &[done(i, t, won)]);
        }

        fn close(&mut self) -> Review {
            self.desk.over = true;
            self.at(at(18, 30), &[]);
            self.tracker.review(&self.desk.view())
        }
    }

    /// Quotes at the touch, wins one in four, hedges.
    fn steady() -> Review {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(210.0), i % 4 == 0);
        }
        r.desk.pnl = 30_000.0;
        r.close()
    }

    #[test]
    fn a_quote_is_graded_against_the_screen() {
        let touch = (Bp8(1672), Bp8(1680)); // mid 209.5, half 0.5
        let g = |side, bp: f64| grade(side, Bp8((bp * 8.0) as i64), touch).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(close(g(Side::Sell, 209.5), 1.0), "at the mid");
        assert!(close(g(Side::Sell, 210.0), 1.0), "at the touch");
        assert!(close(g(Side::Sell, 210.25), 1.0), "one and a half widths");
        assert!(close(g(Side::Sell, 210.625), 0.5));
        assert!(close(g(Side::Sell, 211.0), 0.0), "three half widths");
        assert!(close(g(Side::Sell, 209.25), 0.5), "gives away");
        assert!(close(g(Side::Sell, 208.0), 0.0));
        assert!(close(g(Side::Buy, 209.0), 1.0), "the other side");
        assert!(close(g(Side::Buy, 209.75), 0.5));
        assert_eq!(
            grade(Side::Buy, Bp8(1672), (Bp8(1672), Bp8(1672))),
            None,
            "no width"
        );
    }

    #[test]
    fn a_steady_day_scores_high() {
        let r = steady();
        assert!(r.score.unwrap() > 85.0, "{r:?}");
    }

    #[test]
    fn doing_nothing_scores_nothing() {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, None, false);
        }
        let review = r.close();
        assert!(review.score.unwrap() < 1.0, "{review:?}");
        assert!(review.goals.iter().all(|g| g.well.is_none()));
        // Shown as 0, not as -0.
        assert!(review.goals.iter().all(|g| g.points.is_sign_positive()));
        // Nor when no RFQ ever came.
        assert!(Run::new().close().score.unwrap() < 1.0);
    }

    #[test]
    fn answering_so_wide_that_nothing_trades_scores_low() {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(210.25), false);
        }
        assert!(r.close().score.unwrap() < 30.0);
    }

    /// 140mm of 10y (140k EUR/bp) and 20 bp of luck.
    #[test]
    fn one_lucky_bet_scores_nothing() {
        let mut r = Run::new();
        r.desk.take(y(10), Side::Buy, 140);
        r.desk.pnl = 2_700_000.0;
        for i in 0..20 {
            r.rfq(i, None, false);
        }
        assert!(r.close().score.unwrap() < 5.0);
    }

    #[test]
    fn one_lucky_bet_does_not_improve_a_steady_day() {
        let mut r = Run::new();
        r.desk.take(y(10), Side::Buy, 140);
        for i in 0..20 {
            r.rfq(i, Some(210.0), i % 4 == 0);
        }
        r.desk.pnl = 2_700_000.0;
        let with = r.close().score.unwrap();
        assert!(with < steady().score.unwrap() - 10.0, "{with}");
    }

    fn near(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-9, "{got}, not {want}");
    }

    /// Hand-computed, G = 50k and a stop of 500k, so L = 250k: 15·A·min(1, PnL/50k) on a gain,
    /// −15·min(1, −PnL/250k) on a loss, whatever the activity.
    #[test]
    fn golden_pnl_points() {
        for (pnl, activity, want) in [
            (0.0, 1.0, 0.0),
            (25_000.0, 1.0, 7.5),     // 15 · 25/50
            (25_000.0, 0.5, 3.75),    // half of it
            (49_000.0, 1.0, 14.7),    // 15 · 49/50
            (50_000.0, 1.0, 15.0),    // the cap
            (747_000.0, 1.0, 15.0),   // beyond it
            (747_000.0, 0.2, 3.0),    // 15 · 0.2
            (747_000.0, 0.0, 0.0),    // luck without work
            (-1_000.0, 1.0, -0.06),   // 15 · 1/250
            (-50_000.0, 1.0, -3.0),   // 15 · 50/250
            (-245_000.0, 1.0, -14.7), // 15 · 245/250
            (-245_000.0, 0.0, -14.7), // a loss counts without work too
            (-250_000.0, 1.0, -15.0), // half of the stop
            (-250_001.0, 1.0, -15.0), // beyond it
            (-510_000.0, 1.0, -15.0), // stopped out
        ] {
            near(pnl_points(pnl, activity, 500_000.0), want);
        }
        // Another stop, 200k: L = 100k, and G does not move.
        near(pnl_points(-50_000.0, 1.0, 200_000.0), -7.5);
        near(pnl_points(-100_000.0, 1.0, 200_000.0), -15.0);
        near(pnl_points(25_000.0, 1.0, 200_000.0), 7.5);
        // Nothing is shown as −0.
        assert!(pnl_points(0.0, 1.0, 500_000.0).is_sign_positive());
        assert!(pnl_points(-0.0, 0.0, 500_000.0).is_sign_positive());
    }

    /// The work of `steady`, closed on `pnl`.
    fn steady_with(pnl: f64) -> Review {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(210.0), i % 4 == 0);
        }
        r.desk.pnl = pnl;
        r.close()
    }

    /// Hand-computed: twenty RFQs quoted at the touch (grade 1 each, 20 of 15: 35), five won of
    /// the two needed (A = 1) with a clean book (35), five orders of 0.5 bp · 25k EUR/bp =
    /// 12.5k capped at 5k and hedged at the mid (15 · 25/30 = 12.5): 82.5 before the PnL.
    #[test]
    fn golden_score_of_a_steady_day() {
        for (pnl, want) in [
            (0.0, 82.5),
            (30_000.0, 91.5),   // + 15 · 30/50
            (50_000.0, 97.5),   // + 15
            (900_000.0, 97.5),  // the cap
            (-30_000.0, 80.7),  // − 15 · 30/250
            (-245_000.0, 67.8), // − 14.7
            (-250_000.0, 67.5), // − 15
            (-400_000.0, 67.5), // the cap
        ] {
            let r = steady_with(pnl);
            near(r.score.unwrap(), want);
            near(r.pnl, pnl);
        }
    }

    /// Stopped out the risk points are gone too: 35 + 0 + 12.5 − 15.
    #[test]
    fn golden_score_of_a_stopped_out_day() {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(210.0), i % 4 == 0);
        }
        r.desk.pnl = -510_000.0;
        r.desk.stop_out();
        near(r.close().score.unwrap(), 32.5);
    }

    #[test]
    fn a_losing_day_scores_strictly_below_a_winning_one_of_the_same_work() {
        let score = |pnl| steady_with(pnl).score.unwrap();
        for (lost, won) in [(-1.0, 1.0), (-245_000.0, 35_000.0), (-400_000.0, 900_000.0)] {
            assert!(score(lost) < score(0.0), "{lost}");
            assert!(score(lost) < score(won), "{lost} against {won}");
        }
        assert!(score(-100_000.0) < score(-50_000.0));
    }

    #[test]
    fn the_score_is_never_below_zero_nor_above_a_hundred() {
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, None, false);
        }
        r.desk.pnl = -400_000.0;
        let review = r.close();
        near(review.goal(PNL).points, -15.0);
        near(review.score.unwrap(), 0.0);
        assert!(review.score.unwrap().is_sign_positive());
        // Everything right: 35 + 35 + 15 + 15.
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(210.0), i % 2 == 0);
        }
        r.desk.pnl = 80_000.0;
        near(r.close().score.unwrap(), 100.0);
    }

    #[test]
    fn the_pnl_line_says_what_the_points_come_from() {
        let c = Content::french();
        let g = steady_with(-245_000.0).goal(PNL).clone();
        let shown = c.say("pnl.chiffres", &g.vars);
        for part in ["-245 000", "50 000", "250 000", "100 %"] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert_eq!(g.try_next, Some("pnl.essai.perte"));
        let g = steady_with(30_000.0).goal(PNL).clone();
        assert_eq!((g.well, g.try_next), (Some("pnl.bien.gagne"), None));
        // Luck without work.
        let mut r = Run::new();
        r.desk.pnl = 747_000.0;
        let g = r.close().goal(PNL).clone();
        assert_eq!((g.well, g.try_next), (None, Some("pnl.essai.travail")));
        near(g.points, 0.0);
    }

    #[test]
    fn one_fat_trade_earns_no_more_than_the_cap() {
        let mut r = Run::new();
        r.desk.trade(y(10), Side::Sell, 100, 260.0, TradeRole::Rfq);
        let g = r.close().goal(RESULT).clone();
        assert!(
            (g.points - g.max * EDGE_CAP / EDGE_TARGET).abs() < 1e-9,
            "{g:?}"
        );
    }

    #[test]
    fn the_fills_of_one_order_are_one_trade() {
        let mut r = Run::new();
        for _ in 0..3 {
            let t = r.desk.book.trades().last().cloned();
            match t {
                None => r.desk.trade(y(10), Side::Sell, 100, 260.0, TradeRole::Rfq),
                Some(t) => r.desk.book.add_trade(t),
            }
        }
        let g = r.close().goal(RESULT).clone();
        assert!(
            (g.points - g.max * EDGE_CAP / EDGE_TARGET).abs() < 1e-9,
            "{g:?}"
        );
    }

    #[test]
    fn a_loss_at_the_touch_is_not_capped() {
        let mut r = Run::new();
        r.desk.trade(y(10), Side::Sell, 25, 260.0, TradeRole::Rfq);
        r.desk.take(y(10), Side::Buy, 140);
        assert!(r.close().goal(RESULT).points < 1e-9);
    }

    #[test]
    fn an_rfq_the_print_cancelled_before_an_answer_does_not_count() {
        let t = at(11, 0);
        let mut r = Run::new();
        r.at(
            t.plus(-30_000),
            &[ask(1, t.plus(-30_000)), ask(2, t.plus(-30_000))],
        );
        let none = |i| rec(t, Event::RfqNoTrade { rfq_id: i });
        r.at(t, &[print(t), none(1), none(2)]);
        assert_eq!(r.tracker.review(&r.desk.view()).asked, 0);
        // Not traded by anyone, at any other time: it was to answer.
        let t = at(12, 0);
        r.at(t, &[ask(3, t)]);
        assert_eq!(r.tracker.review(&r.desk.view()).asked, 0, "still open");
        let t = t.plus(60_000);
        r.at(t, &[rec(t, Event::RfqNoTrade { rfq_id: 3 })]);
        assert_eq!(r.tracker.review(&r.desk.view()).asked, 1);
    }

    #[test]
    fn a_quote_without_a_screen_is_not_graded() {
        let mut r = Run::new();
        r.desk.touch.clear();
        r.rfq(1, Some(500.0), false);
        let review = r.tracker.review(&r.desk.view());
        assert_eq!((review.asked, review.answered), (0, 0));
        // The last screen seen serves.
        let mut r = Run::new();
        r.at(at(9, 0), &[]);
        r.desk.touch.clear();
        r.rfq(1, Some(210.0), false);
        assert_eq!(r.tracker.review(&r.desk.view()).answered, 1);
    }

    #[test]
    fn the_last_quote_on_an_rfq_is_the_one_graded() {
        let mut r = Run::new();
        let t = at(12, 0);
        r.at(t, &[ask(1, t)]);
        r.at(t, &[quote(1, t, 500.0)]);
        r.at(t, &[quote(1, t, 210.0)]);
        r.at(t, &[done(1, t, true)]);
        let g = r.tracker.review(&r.desk.view()).goal(PRICES).clone();
        assert!((g.points - g.max).abs() < 1e-9, "{g:?}");
    }

    /// Wins one RFQ, so that discipline counts in full.
    fn active() -> Run {
        let mut r = Run::new();
        r.rfq(1, Some(210.0), true);
        r
    }

    fn risk(mut r: Run) -> f64 {
        let g = r.close().goal(RISK).clone();
        g.points / g.max
    }

    #[test]
    fn a_clean_day_keeps_all_of_the_risk_points() {
        assert!((risk(active()) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn breaches_cost_and_staying_there_costs_more() {
        let t = at(15, 0);
        let mut r = active();
        r.at(t, &[limit("dv01_10y", LimitState::Breach, t)]);
        r.at(
            t.plus(60_000),
            &[limit("dv01_10y", LimitState::Ok, t.plus(60_000))],
        );
        assert!((risk(r) - 0.75).abs() < 1e-9);
        let mut r = active();
        r.at(t, &[limit("dv01_10y", LimitState::Breach, t)]);
        let out = t.plus(40 * SimTime::MINUTE);
        r.at(out, &[limit("dv01_10y", LimitState::Ok, out)]);
        assert!(
            (risk(r) - 0.25).abs() < 1e-9,
            "two quarters of an hour more"
        );
        let mut r = active();
        r.at(t, &[limit("dv01_10y", LimitState::Breach, t)]);
        assert!(risk(r) < 1e-9, "never came back");
    }

    #[test]
    fn warnings_cost_a_little_and_coming_back_from_a_breach_is_not_one() {
        let t = at(15, 0);
        let mut r = active();
        r.at(t, &[limit("dv01_10y", LimitState::Warn, t)]);
        assert!((risk(r) - 0.95).abs() < 1e-9);
        let mut r = active();
        r.at(t, &[limit("dv01_10y", LimitState::Breach, t)]);
        let back = t.plus(1_000);
        r.at(back, &[limit("dv01_10y", LimitState::Warn, back)]);
        assert!((risk(r) - 0.75).abs() < 1e-9);
    }

    #[test]
    fn the_stop_takes_everything() {
        let mut r = active();
        r.desk.stop_out();
        assert!(risk(r) < 1e-9);
    }

    #[test]
    fn risk_held_at_the_print_is_that_of_the_second_before() {
        // 20k in the 5y, held.
        let mut r = active();
        r.desk.take(y(5), Side::Buy, 40);
        r.at(at(11, 0).plus(-1_000), &[]);
        r.at(at(11, 0), &[print(at(11, 0)), print(at(11, 0))]);
        r.desk.take(y(5), Side::Sell, 40);
        assert!((risk(r) - 0.7).abs() < 1e-9);
        // Cut the second before: not held, whatever trades with the print.
        let mut r = active();
        r.desk.take(y(5), Side::Buy, 40);
        r.at(at(10, 59), &[]);
        r.desk.take(y(5), Side::Sell, 40);
        r.at(at(11, 0).plus(-1_000), &[]);
        r.desk.take(y(5), Side::Buy, 40);
        r.at(at(11, 0), &[print(at(11, 0))]);
        r.desk.take(y(5), Side::Sell, 40);
        assert!((risk(r) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn closing_heavy_costs() {
        let mut r = active();
        r.desk.take(y(10), Side::Buy, 80); // 80k of 150k
        assert!((risk(r) - 0.8).abs() < 1e-9);
    }

    #[test]
    fn no_score_before_the_close() {
        let mut r = active();
        assert_eq!(r.tracker.review(&r.desk.view()).score, None);
        assert!(r.close().score.is_some());
    }

    #[test]
    fn checks_come_once_at_fixed_times() {
        let mut r = Run::new();
        let times: Vec<SimTime> = CHECKS.iter().map(|(h, m)| at(*h, *m)).collect();
        assert!(r.at(at(7, 0), &[]).is_empty());
        let mut seen = Vec::new();
        let mut t = at(7, 0);
        while t < at(18, 30) {
            t = t.plus(1_000);
            seen.extend(r.at(t, &[]).iter().map(|c| c.t));
        }
        assert_eq!(seen, times);
        // Begun in the middle of the day: those before are gone.
        let mut r = Run::new();
        assert!(r.at(at(16, 0), &[]).is_empty());
        assert_eq!(r.at(at(17, 0), &[]).len(), 1);
    }

    #[test]
    fn the_review_names_one_thing_to_try_where_it_costs_most() {
        let try_of = |r: &Review, goal| r.goal(goal).try_next;
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, None, false);
        }
        let review = r.close();
        assert_eq!(try_of(&review, PRICES), Some("prix.essai.repondre"));
        assert_eq!(try_of(&review, RISK), Some("risque.essai.traiter"));
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(212.0), i == 0);
        }
        assert_eq!(try_of(&r.close(), PRICES), Some("prix.essai.serrer"));
        let mut r = Run::new();
        for i in 0..20 {
            r.rfq(i, Some(208.5), i == 0);
        }
        assert_eq!(try_of(&r.close(), PRICES), Some("prix.essai.ecarter"));
        let mut r = active();
        r.desk.stop_out();
        assert_eq!(try_of(&r.close(), RISK), Some("risque.essai.stop"));
        assert_eq!(try_of(&steady(), PRICES), None);
        assert_eq!(try_of(&steady(), RISK), None);
        assert_eq!(steady().goal(RISK).well, Some("risque.bien.propre"));
    }

    #[test]
    fn every_line_of_the_review_has_its_text() {
        let c = Content::french();
        for key in KEYS {
            assert!(c.say.contains_key(*key), "{key}");
        }
        let v = steady()
            .goals
            .iter()
            .map(|g| (g.id, g.vars.clone()))
            .collect::<Vec<_>>();
        for (id, vars) in v {
            for part in ["nom", "but", "chiffres"] {
                let shown = c.say(&format!("{id}.{part}"), &vars);
                if part == "chiffres" {
                    assert!(!shown.contains('{'), "{shown}");
                }
            }
        }
    }

    #[test]
    fn the_same_day_gives_the_same_review() {
        assert_eq!(steady(), steady());
    }
}
