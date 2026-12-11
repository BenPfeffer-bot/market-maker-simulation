//! A dealer in the broker's auctions: posts interest that reduces its inventory, and
//! sometimes tests a flash to learn which side is behind it.
//!
//! It keeps its interest while the screen is within half the IDB width of the frozen mid
//! (crossing there is still cheaper than hedging on the screen); once the market has moved
//! further against it, it usually pulls, but may be hit before it reacts.
//!
//! What it knows: the frozen mids, the screen, which instruments flash, its own interests
//! and its own fills. An unfilled
//! test means the flash is on the test's side, a filled one that it was on the other side.

use infl_core::{Instrument, Party, Side, SimTime};
use rand::RngExt;
use rand_chacha::ChaCha8Rng;

use crate::params::{
    AUCTION_LESSON_BP, AUCTION_LESSON_MS, AUCTION_MAX_MM, AUCTION_POST_DELAY_S, AUCTION_REPOST_MS,
    AUCTION_SLOW_VIEW_MS, AUCTION_TEST_MM, AUCTION_TEST_PROB_PER_S, AUCTION_TEST_S,
    AUCTION_THRESHOLD_MM, AUCTION_THROUGH, AUCTION_WITHDRAW_PROB_PER_S, idb_width_bp,
};
use crate::{Action, MarketView, SeenLine, Top};

/// One's resting interest.
#[derive(Clone, Copy, Debug)]
struct Own {
    side: Side,
    size_mm: i64,
    /// When a test is pulled; `None` for an interest posted to cut the inventory.
    pull_at: Option<SimTime>,
    /// Traded at least once.
    filled: bool,
}

/// One instrument, in the current session.
#[derive(Clone, Copy, Debug, Default)]
struct Line {
    own: Option<Own>,
    /// No inventory interest before this time.
    post_at: SimTime,
    tested: bool,
    /// `pull_at` of the interest just sent.
    sent: Option<SimTime>,
}

/// Which side the market has left behind: the frozen mid is too far from the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Against(Option<Side>);

impl Against {
    fn of(line: SeenLine, best: (Top, Top), instr: Instrument) -> Self {
        let (Some((bid, _)), Some((offer, _))) = best else {
            return Self(None);
        };
        let away_bp = (bid.as_bp() + offer.as_bp()) / 2.0 - line.frozen_mid.as_bp();
        let half = idb_width_bp(instr.tenor().n_years()) / 2.0;
        // The market fell: a buyer at the frozen mid overpays.
        Self(if away_bp < -half {
            Some(Side::Buy)
        } else if away_bp > half {
            Some(Side::Sell)
        } else {
            None
        })
    }

    fn hurts(self, side: Side) -> bool {
        self.0 == Some(side)
    }
}

/// What a test taught: a buyer (`Buy`) or a seller is around.
#[derive(Clone, Copy, Debug)]
struct Lesson {
    side: Side,
    until: SimTime,
}

/// A dealer's auction behaviour. Its RNG is its own stream, drawn only during auctions.
#[derive(Clone, Debug)]
pub struct Auctioneer {
    by: Party,
    rng: ChaCha8Rng,
    session: Option<u64>,
    lines: Vec<Line>,
    lessons: Vec<Option<Lesson>>,
    /// Its view smoothed over `AUCTION_SLOW_VIEW_MS`, bp: where the level was before the
    /// last minute moved it.
    slow_view_bp: Vec<Option<f64>>,
    /// The most it posts for its inventory, EUR mm.
    pub(crate) max_mm: i64,
}

impl Auctioneer {
    pub fn new(by: Party, n_pillars: usize, rng: ChaCha8Rng) -> Self {
        Self {
            by,
            rng,
            session: None,
            lines: vec![Line::default(); n_pillars],
            lessons: vec![None; n_pillars],
            slow_view_bp: vec![None; n_pillars],
            max_mm: AUCTION_MAX_MM,
        }
    }

    /// Skew of the IDB mid by what tests taught, bp.
    pub fn skew_bp(&self, pillar: usize, t: SimTime) -> f64 {
        match self.lessons[pillar] {
            Some(l) if t < l.until => AUCTION_LESSON_BP * l.side.sign() as f64,
            _ => 0.0,
        }
    }

    pub fn on_step(
        &mut self,
        view: &MarketView,
        dt_ms: i64,
        inventory_mm: &[i64],
        own_view_bp: impl Fn(usize) -> f64,
        out: &mut Vec<Action>,
    ) {
        let keep = (dt_ms as f64 / AUCTION_SLOW_VIEW_MS as f64).min(1.0);
        for (i, slow) in self.slow_view_bp.iter_mut().enumerate() {
            let now = own_view_bp(i);
            *slow = Some(slow.map_or(now, |s| s + (now - s) * keep));
        }
        let Some(auction) = view.auction else {
            self.session = None;
            return;
        };
        if self.session != Some(auction.session_id) {
            self.session = Some(auction.session_id);
            for line in &mut self.lines {
                let delay_s = self.rng.random_range(AUCTION_POST_DELAY_S);
                *line = Line {
                    post_at: view.t.plus(delay_s * SimTime::SECOND),
                    ..Line::default()
                };
            }
        }
        for (i, tenor) in view.pillars.iter().enumerate() {
            if let Some(line) = auction.lines[i] {
                let instr = Instrument::HicpZc(*tenor);
                let against = Against::of(line, view.best[i], instr);
                let frozen = line.frozen_mid.as_bp();
                let slow = self.slow_view_bp[i].unwrap_or_else(|| own_view_bp(i));
                let dear_bp = [frozen - own_view_bp(i), frozen - slow];
                self.act(
                    i,
                    instr,
                    line.flashing,
                    against,
                    dear_bp,
                    inventory_mm[i],
                    view.t,
                    dt_ms,
                    out,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn act(
        &mut self,
        i: usize,
        instr: Instrument,
        flashing: bool,
        against: Against,
        dear_bp: [f64; 2],
        inventory_mm: i64,
        t: SimTime,
        dt_ms: i64,
        out: &mut Vec<Action>,
    ) {
        let reducing = if inventory_mm > 0 {
            Side::Sell
        } else {
            Side::Buy
        };
        if let Some(own) = self.lines[i].own {
            let pull = match own.pull_at {
                Some(at) => t >= at,
                // It would no longer reduce the inventory.
                None => own.side != reducing || own.size_mm > inventory_mm.abs(),
            };
            let noticed = !pull
                && against.hurts(own.side)
                && self.rng.random::<f64>()
                    < AUCTION_WITHDRAW_PROB_PER_S * dt_ms as f64 / SimTime::SECOND as f64;
            if pull || noticed {
                out.push(Action::PullInterest { by: self.by, instr });
            }
            return;
        }
        // Through its own view, now or as it was before the last minute, the frozen mid would
        // cost more than it is willing to pay to cut its inventory: likely someone has just
        // pushed the screen to unload here.
        let half = idb_width_bp(instr.tenor().n_years()) / 2.0;
        let dear = |side: Side| {
            let through = dear_bp.map(|bp| side.sign() as f64 * bp);
            through.into_iter().any(|bp| bp > AUCTION_THROUGH * half)
        };
        let (side, size_mm, pull_at, text) = if inventory_mm.abs() > AUCTION_THRESHOLD_MM {
            if t < self.lines[i].post_at || against.hurts(reducing) || dear(reducing) {
                return;
            }
            self.lines[i].post_at = t.plus(AUCTION_REPOST_MS);
            let size_mm = inventory_mm.abs().min(self.max_mm);
            let text = format!(
                "auction: {reducing} {size_mm}mm {instr} interest to cut {inventory_mm:+}mm inventory"
            );
            (reducing, size_mm, None, text)
        } else {
            let prob = AUCTION_TEST_PROB_PER_S * dt_ms as f64 / SimTime::SECOND as f64;
            if !flashing || self.lines[i].tested || self.rng.random::<f64>() >= prob {
                return;
            }
            self.lines[i].tested = true;
            // A test may trade: better that it cuts the inventory.
            let side = if inventory_mm != 0 {
                reducing
            } else if self.rng.random::<bool>() {
                Side::Buy
            } else {
                Side::Sell
            };
            if against.hurts(side) || dear(side) {
                return;
            }
            let pull_s = self.rng.random_range(AUCTION_TEST_S);
            let text = format!("auction: testing the {instr} flash with a {side} interest");
            let pull_at = t.plus(pull_s * SimTime::SECOND);
            (side, AUCTION_TEST_MM, Some(pull_at), text)
        };
        self.lines[i].sent = pull_at;
        out.push(Action::Intent {
            agent: self.by,
            archetype: "dealer".into(),
            informed: false,
            text,
        });
        out.push(Action::Interest {
            by: self.by,
            instr,
            side,
            size_mm,
        });
    }

    /// Its interest was accepted (before any fill it has).
    pub fn on_ack(&mut self, pillar: usize, side: Side, size_mm: i64) {
        let line = &mut self.lines[pillar];
        line.own = Some(Own {
            side,
            size_mm,
            pull_at: line.sent.take(),
            filled: false,
        });
    }

    /// Its interest traded.
    pub fn on_fill(&mut self, pillar: usize, size_mm: i64, t: SimTime) {
        let Some(own) = &mut self.lines[pillar].own else {
            return;
        };
        own.size_mm -= size_mm;
        own.filled = true;
        let (own, done) = (*own, own.size_mm <= 0);
        if done {
            self.lines[pillar].own = None;
        }
        if own.pull_at.is_some() {
            self.learn(pillar, own.side.opposite(), t);
        }
    }

    /// Its interest was pulled.
    pub fn on_pulled(&mut self, pillar: usize, t: SimTime) {
        if let Some(own) = self.lines[pillar].own.take()
            && own.pull_at.is_some()
            && !own.filled
        {
            self.learn(pillar, own.side, t);
        }
    }

    fn learn(&mut self, pillar: usize, side: Side, t: SimTime) {
        self.lessons[pillar] = Some(Lesson {
            side,
            until: t.plus(AUCTION_LESSON_MS),
        });
    }
}
