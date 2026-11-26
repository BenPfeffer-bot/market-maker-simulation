//! The trader of a named bank: what it sees, what it believes and what it makes of it.
//!
//! Nothing of the simulation reaches it but what its [`Eye`] lets through and the [`Screen`] of
//! others: no `MarketView`, where the latent fair is, nor a dealer's own view, which is the fair
//! but for a tenth of a bp. It values a price by the rest of the screen, and acts on what it sees
//! its reaction later.
//!
//! What it makes of it, by rules:
//! - it **leans** both its prices the way the market will have to trade (up if the others are
//!   short);
//! - it **shades** the price a hedge it expects of someone would hit (its offer if they are
//!   short);
//! - it **takes** a price that is stale against the rest of the screen, inside its limits. With
//!   no two-sided rest (around a print, or with nobody else there) nothing is stale.
//!
//! The dealer quotes as before around its own view, which bounds the tilts.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use infl_core::{Bp8, Event, Party, Side, SimTime};

use crate::bank::{SCREEN_SHARE, Seat};
use crate::belief::{BUCKETS, Beliefs, Grid, Params, Target};
use crate::params::{idb_clip_mm, idb_width_bp};
use crate::seen::{Eye, Price, Screen, Seen};
use crate::{Action, ceil_tick, floor_tick};

/// A trader reads a price once it has stayed that long.
pub const PERSISTS_MS: i64 = 30 * SimTime::SECOND;

/// It acts on a belief this likely, and forgets it said so once it is less likely than that.
const CONVICTION: f64 = 0.8;
const DOUBT: f64 = 0.7;
/// Smallest position of the market it leans on, EUR/bp, and the one at which the lean is full.
const LEAN_MIN_DV01: f64 = 40_000.0;
const LEAN_FULL_DV01: f64 = 150_000.0;
/// Smallest position of someone whose hedge it expects, EUR/bp.
const FADE_MIN_DV01: f64 = 25_000.0;
/// The most it shades a price for that, in half-widths.
const FADE: f64 = 0.5;
/// Time between two such trades in one tenor.
const PICK_EVERY_MS: i64 = 30 * SimTime::SECOND;
/// It may fill that share of its bucket limit with them.
const PICK_SHARE: f64 = 0.5;

/// The best (bid, offer) on the screen of others, and since when.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Standing {
    px: (Bp8, Bp8),
    since: SimTime,
    /// What one side improved by, alone, when it came, bp: + a bid, − an offer. None once read.
    improved_bp: Option<f64>,
}

/// The trader of a named bank.
#[derive(Clone, Debug)]
pub struct Trader {
    me: Party,
    seat: Seat,
    grid: Grid,
    eye: Eye,
    beliefs: Beliefs,
    /// What it has seen and not yet taken in, and when it will.
    fresh: VecDeque<(SimTime, Seen)>,
    /// By pillar.
    standing: Vec<Option<Standing>>,
    /// By pillar, what it adds to its (bid, offer), bp.
    tilts: Vec<[f64; 2]>,
    /// The beliefs it has already told the debrief: target, bucket, short.
    told: BTreeSet<(Target, usize, bool)>,
    /// When it takes the stale price it sees, by pillar and its own side.
    take_at: BTreeMap<(usize, Side), SimTime>,
    last_pick: Vec<SimTime>,
    /// By pillar, its own opinion in bp, when quotes make the market (empty otherwise).
    own_bp: Vec<f64>,
}

impl Trader {
    /// `others`: the traders that have a name.
    pub fn new(
        me: Party,
        others: &[Party],
        seat: Seat,
        grid: Grid,
        params: Params,
        open: SimTime,
    ) -> Self {
        let n = grid.lines.len();
        Self {
            me,
            seat,
            eye: Eye::new(me),
            beliefs: Beliefs::new(others, grid.clone(), params, open),
            grid,
            fresh: VecDeque::new(),
            standing: vec![None; n],
            tilts: vec![[0.0; 2]; n],
            told: BTreeSet::new(),
            take_at: BTreeMap::new(),
            last_pick: vec![SimTime(i64::MIN / 2); n],
            own_bp: Vec::new(),
        }
    }

    /// Its own opinion now: a price that is stale against the rest of the screen must be so
    /// against that too.
    pub(crate) fn thinks(&mut self, own_bp: &[f64]) {
        self.own_bp.clear();
        self.own_bp.extend_from_slice(own_bp);
    }

    pub fn seat(&self) -> &Seat {
        &self.seat
    }

    pub fn beliefs(&self) -> &Beliefs {
        &self.beliefs
    }

    /// Something happened: it may not see it.
    pub fn on_event(&mut self, t: SimTime, event: &Event) {
        if let Some(seen) = self.eye.see(event) {
            let due = t.plus(self.seat.temperament.reaction_ms);
            self.fresh.push_back((due, seen));
        }
    }

    /// The screen of others at each step, and what it holds, EUR mm by pillar. `requotes`: it
    /// decides how far it tilts. `away`: it trades nothing.
    pub fn on_screen(
        &mut self,
        screen: &Screen,
        inventory_mm: &[i64],
        requotes: bool,
        away: bool,
        out: &mut Vec<Action>,
    ) {
        while let Some((due, seen)) = self.fresh.pop_front_if(|x| x.0 <= screen.t) {
            self.beliefs.see(due, &seen);
        }
        for i in 0..screen.lines.len() {
            self.read(screen, i);
        }
        if requotes {
            self.decide(screen.t, out);
        }
        if !away {
            self.pick(screen, inventory_mm, out);
        }
    }

    /// Learns once from a price of others that improved alone, and stays.
    fn read(&mut self, screen: &Screen, i: usize) {
        let line = &screen.lines[i];
        let Some((bid, offer)) = line.bid.zip(line.offer) else {
            self.standing[i] = None;
            return;
        };
        let px = (bid.px, offer.px);
        match &mut self.standing[i] {
            Some(s) if s.px == px => {
                if screen.t.0 - s.since.0 >= PERSISTS_MS
                    && let Some(by) = s.improved_bp.take()
                {
                    self.beliefs.see_quote(screen.t, line.instr, by);
                }
            }
            standing => {
                let improved_bp = standing.and_then(|s| {
                    let (bid_up, offer_up) = (px.0.0 - s.px.0.0, px.1.0 - s.px.1.0);
                    match (bid_up, offer_up) {
                        (1.., 0) => Some(Bp8(bid_up).as_bp()),
                        (0, ..0) => Some(Bp8(offer_up).as_bp()),
                        _ => None,
                    }
                });
                *standing = Some(Standing {
                    px,
                    since: screen.t,
                    improved_bp,
                });
            }
        }
    }

    /// What it adds to its (bid, offer) in a pillar, bp, since it last decided.
    pub fn tilt_bp(&self, pillar: usize) -> [f64; 2] {
        self.tilts.get(pillar).copied().unwrap_or_default()
    }

    fn says(&self, text: String) -> Action {
        Action::Intent {
            agent: self.me,
            archetype: "dealer".into(),
            informed: false,
            text: format!("{} {text}", self.seat.code),
        }
    }

    /// Reads its beliefs at a requote: how far it tilts its prices. What it believes of the
    /// player and of the market is told to the debrief when it starts to act on it.
    fn decide(&mut self, t: SimTime, out: &mut Vec<Action>) {
        let mood = self.seat.temperament;
        // By bucket, in half-widths: the lean, what it adds to its bid, to its offer.
        let mut lean = [0.0f64; BUCKETS];
        let mut fade = [[0.0f64; 2]; BUCKETS];
        let targets: Vec<Target> = self.beliefs.targets().collect();
        for bucket in 0..BUCKETS {
            let market = Target::Market;
            if let Some(mean) = self.convinced(market, bucket, t, LEAN_MIN_DV01, mood.lean, out) {
                let full = (mean.abs() / LEAN_FULL_DV01).min(1.0);
                // Short: they will have to buy.
                lean[bucket] = -mean.signum() * mood.lean * full;
            }
            for target in targets.iter().copied().filter(|t| *t != market) {
                let mood = mood.aggressiveness;
                if let Some(mean) = self.convinced(target, bucket, t, FADE_MIN_DV01, mood, out) {
                    // Short: they will lift its offer.
                    let hit = usize::from(mean < 0.0);
                    fade[bucket][hit] = -mean.signum() * FADE * mood;
                }
            }
        }
        for (line, tilt) in self.grid.lines.iter().zip(&mut self.tilts) {
            let half = idb_width_bp(line.instr.tenor().n_years()) / 2.0;
            for (side, tilt) in tilt.iter_mut().enumerate() {
                let of = |(k, w): &(usize, f64)| w * (lean[*k] + fade[*k][side]);
                *tilt = half * line.weights.iter().map(of).sum::<f64>();
            }
        }
    }

    /// The mean of a position it is convinced of, beyond `min` EUR/bp, unless its
    /// `mood` ignores it.
    fn convinced(
        &mut self,
        target: Target,
        bucket: usize,
        t: SimTime,
        min: f64,
        mood: f64,
        out: &mut Vec<Action>,
    ) -> Option<f64> {
        if mood <= 0.0 {
            return None;
        }
        let g = self.beliefs.at(target, bucket, t)?;
        let short = g.mean < 0.0;
        let likely = if short {
            g.chance_below(-min)
        } else {
            1.0 - g.chance_below(min)
        };
        let key = (target, bucket, short);
        self.told.remove(&(target, bucket, !short));
        if likely < CONVICTION {
            if likely < DOUBT {
                self.told.remove(&key);
            }
            return None;
        }
        let whom = match target {
            Target::Market => Some("the market"),
            Target::Named(Party::Player) => Some("you"),
            Target::Named(_) => None,
        };
        if let Some(whom) = whom
            && self.told.insert(key)
        {
            let what = if short { "short" } else { "long" };
            let does = match (target, short) {
                (Target::Market, true) => "leans its prices up",
                (Target::Market, false) => "leans its prices down",
                (_, true) => "raises its offer before you cover",
                (_, false) => "lowers its bid before you sell",
            };
            out.push(self.says(format!(
                "believed {whom} {what} {} {:.0}k, {:.0} %: {does}",
                BUCKET_NAMES[bucket],
                g.mean.abs() / 1000.0,
                100.0 * likely
            )));
        }
        Some(g.mean)
    }

    /// A stale (price, worst one, how much better) that its own opinion, if it has one, finds good
    /// by a half-width: what getting out will cost.
    fn agrees(
        &self,
        i: usize,
        side: Side,
        (px, limit, better_bp): (Bp8, Bp8, f64),
    ) -> Option<(Bp8, Bp8, f64)> {
        let Some(own) = self.own_bp.get(i) else {
            return Some((px, limit, better_bp));
        };
        let margin = idb_width_bp(self.grid.lines[i].instr.tenor().n_years()) / 2.0;
        let own = match side {
            Side::Buy => floor_tick(own - margin),
            Side::Sell => ceil_tick(own + margin),
        };
        let limit = if side.prefers(own, limit) { own } else { limit };
        (!side.prefers(limit, px)).then_some((px, limit, better_bp))
    }

    /// Takes what is stale on the screen against the rest of it, its reaction after it first sees
    /// it.
    fn pick(&mut self, screen: &Screen, inventory_mm: &[i64], out: &mut Vec<Action>) {
        let mood = self.seat.temperament;
        if mood.aggressiveness <= 0.0 {
            return;
        }
        let held: Vec<f64> = inventory_mm
            .iter()
            .zip(&self.grid.lines)
            .map(|(mm, l)| *mm as f64 * l.pv01)
            .collect();
        for (i, line) in screen.lines.iter().enumerate() {
            let years = line.instr.tenor().n_years();
            let margin = idb_width_bp(years) / 2.0 * (1.0 - 0.5 * mood.aggressiveness);
            for side in [Side::Buy, Side::Sell] {
                let price = match side {
                    Side::Buy => line.offer,
                    Side::Sell => line.bid,
                };
                let found = price.and_then(|p| stale(&p, side, margin));
                let found = found.and_then(|f| self.agrees(i, side, f));
                let Some((px, limit, better_bp)) = found else {
                    self.take_at.remove(&(i, side));
                    continue;
                };
                if screen.t.0 - self.last_pick[i].0 < PICK_EVERY_MS {
                    continue;
                }
                let at = *self
                    .take_at
                    .entry((i, side))
                    .or_insert_with(|| screen.t.plus(mood.reaction_ms));
                if screen.t < at {
                    continue;
                }
                self.take_at.remove(&(i, side));
                let sign = side.sign() as f64;
                let total = sign * held.iter().sum::<f64>();
                let bucket_room = PICK_SHARE * self.seat.bucket_dv01 - sign * held[i];
                let room = bucket_room.min(self.seat.total_dv01 - total);
                let room_mm = (room / self.grid.lines[i].pv01).floor() as i64;
                let clip = (SCREEN_SHARE * idb_clip_mm(years) as f64).round() as i64;
                let size_mm = clip.min(room_mm);
                if size_mm <= 0 {
                    continue;
                }
                self.last_pick[i] = screen.t;
                let instr = line.instr;
                out.push(self.says(format!(
                    "takes a stale price: {side} {instr} at {px}, {better_bp:.2} bp better than \
                     the rest of the screen"
                )));
                out.push(Action::Aggress {
                    by: self.me,
                    instr,
                    side,
                    size_mm,
                    limit,
                });
            }
        }
    }
}

/// The price, the worst one still worth taking on `side`, and how much better than the mid of the
/// rest it is, bp, if it is stale by `margin`.
fn stale(price: &Price, side: Side, margin: f64) -> Option<(Bp8, Bp8, f64)> {
    let (bid, offer) = price.rest?;
    let mid = (bid.as_bp() + offer.as_bp()) / 2.0;
    let limit = match side {
        Side::Buy => floor_tick(mid - margin),
        Side::Sell => ceil_tick(mid + margin),
    };
    let better_bp = side.sign() as f64 * (mid - price.px.as_bp());
    (!side.prefers(limit, price.px)).then_some((price.px, limit, better_bp))
}

const BUCKET_NAMES: [&str; BUCKETS] = ["2y", "5y", "10y", "15y", "20y", "30y"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Temperament;
    use crate::belief::{BUCKETS, Line, Target};
    use crate::seen::ScreenLine;
    use infl_core::{Instrument, Tenor};

    fn ten() -> Instrument {
        Instrument::HicpZc(Tenor::years(10).unwrap())
    }

    fn params() -> Params {
        Params {
            named_sd: [100_000.0; BUCKETS],
            market_sd: [100_000.0; BUCKETS],
            half_life_ms: 1.0,
            client_aggressor: 0.5,
            quote_sd: 100_000.0,
        }
    }

    fn mind(aggressiveness: f64, lean: f64) -> Seat {
        Seat {
            code: "KDM".into(),
            bucket_dv01: 100_000.0,
            total_dv01: 150_000.0,
            temperament: Temperament {
                width: 1.0,
                requote_ms: 10_000,
                reaction_ms: 2_000,
                aggressiveness,
                lean,
            },
        }
    }

    fn trader() -> Trader {
        let line = Line {
            instr: ten(),
            pv01: 920.0,
            weights: vec![(2, 1.0)],
        };
        let grid = Grid { lines: vec![line] };
        trader_of(mind(1.0, 1.0), grid, params())
    }

    fn trader_of(seat: Seat, grid: Grid, params: Params) -> Trader {
        let others = [Party::Player, Party::Dealer(2)];
        Trader::new(Party::Dealer(1), &others, seat, grid, params, SimTime(0))
    }

    fn price(px: i64, rest: Option<(i64, i64)>) -> Option<Price> {
        let rest = rest.map(|(bid, offer)| (Bp8(bid), Bp8(offer)));
        Some(Price { px: Bp8(px), rest })
    }

    /// Reads, at second `t`, a two-way price of others.
    fn look(tr: &mut Trader, t: i64, bid: i64, offer: i64) {
        let lines = [ScreenLine {
            instr: ten(),
            bid: price(bid, None),
            offer: price(offer, None),
        }];
        let screen = Screen {
            t: SimTime(t * 1000),
            lines: &lines,
        };
        tr.on_screen(&screen, &[0], false, true, &mut Vec::new());
    }

    fn market(tr: &Trader, t: i64) -> f64 {
        let g = tr.beliefs().at(Target::Market, 2, SimTime(t * 1000));
        g.unwrap().mean
    }

    /// An offer that improves by 1 bp, the bid unmoved: someone is long, 50k at 2 bp per 100k.
    /// From 0 with a variance of 100k², seen with an error of 100k: half of the way.
    #[test]
    fn a_price_that_improves_alone_is_read_once_after_it_stayed() {
        let mut tr = trader();
        look(&mut tr, 1, 1596, 1608);
        for t in 2..42 {
            look(&mut tr, t, 1596, 1608);
            assert!(market(&tr, t).abs() < 1e-9, "the first price says nothing");
        }
        for t in 50..80 {
            look(&mut tr, t, 1596, 1600);
            assert!(market(&tr, t).abs() < 1e-9, "{t}: not yet");
        }
        look(&mut tr, 80, 1596, 1600);
        assert!((market(&tr, 80) - 25_000.0).abs() < 1.0);
        // Read: it fades (the half-life here is a millisecond) and is not read again.
        look(&mut tr, 150, 1596, 1600);
        assert!(market(&tr, 150).abs() < 1e-6);
    }

    #[test]
    fn a_bid_that_improves_alone_is_short_and_a_market_that_moves_is_nothing() {
        let mut tr = trader();
        look(&mut tr, 1, 1592, 1608);
        look(&mut tr, 2, 1600, 1608);
        look(&mut tr, 32, 1600, 1608);
        assert!((market(&tr, 32) + 25_000.0).abs() < 1.0);
        // Both sides move: the market. One backs off: nothing.
        look(&mut tr, 60, 1608, 1616);
        look(&mut tr, 100, 1608, 1616);
        assert!(market(&tr, 100).abs() < 1e-6);
        look(&mut tr, 110, 1608, 1624);
        look(&mut tr, 150, 1608, 1624);
        assert!(market(&tr, 150).abs() < 1e-6);
    }

    #[test]
    fn what_it_sees_reaches_its_beliefs_after_its_reaction() {
        let mut tr = sure(1.0, 1.0); // 2 s
        traded(&mut tr, 1, Party::Player, Side::Buy, 65);
        let mean = |tr: &Trader| {
            let g = tr
                .beliefs()
                .at(Target::Named(Party::Player), 2, SimTime(9_000));
            g.unwrap().mean
        };
        look(&mut tr, 1, 1596, 1604);
        assert!(mean(&tr).abs() < 1e-9);
        look(&mut tr, 2, 1596, 1604);
        assert!((mean(&tr) + 59_800.0).abs() < 1e-6);
    }

    // ---------- leaning and fading ----------

    /// Certain of everything it saw: 10y only, 920 EUR/bp per mm, half-width 0.5 bp.
    fn sure(aggressiveness: f64, lean: f64) -> Trader {
        let line = Line {
            instr: ten(),
            pv01: 920.0,
            weights: vec![(2, 1.0)],
        };
        let grid = Grid { lines: vec![line] };
        let p = Params {
            named_sd: [0.0; BUCKETS],
            market_sd: [0.0; BUCKETS],
            half_life_ms: 1e15,
            ..params()
        };
        trader_of(mind(aggressiveness, lean), grid, p)
    }

    /// The dealer bought (`Buy`) or sold `mm` of 10y from `with`.
    fn traded(tr: &mut Trader, id: u64, with: Party, side: Side, mm: i64) {
        let event = Event::IdbTrade {
            trade_id: id,
            instr: ten(),
            aggressor: Party::Dealer(1),
            aggressor_side: side,
            passive: with,
            passive_order: 1,
            px: Bp8(1600),
            size_mm: mm,
        };
        tr.on_event(SimTime(0), &event);
    }

    /// At a requote, well after what it saw.
    fn decide(tr: &mut Trader, t: i64) -> Vec<String> {
        let mut out = Vec::new();
        let screen = Screen {
            t: SimTime(t * 1000),
            lines: &[],
        };
        tr.on_screen(&screen, &[], true, true, &mut out);
        out.iter()
            .map(|a| match a {
                Action::Intent {
                    agent,
                    informed: false,
                    text,
                    ..
                } => {
                    assert_eq!(*agent, Party::Dealer(1));
                    text.clone()
                }
                a => panic!("{a:?}"),
            })
            .collect()
    }

    fn tilt(tr: &Trader) -> [f64; 2] {
        tr.tilt_bp(0)
    }

    #[track_caller]
    fn tilts(tr: &Trader, bid: f64, offer: f64) {
        let t = tilt(tr);
        assert!(
            (t[0] - bid).abs() < 1e-9 && (t[1] - offer).abs() < 1e-9,
            "{t:?}"
        );
    }

    /// The others are short 60k of 150k at which the lean is full: lean 0.8 × 0.5 bp × 0.4 =
    /// 0.16 bp up on both sides. The player alone is short: whatever it lifts costs it a fade of
    /// 0.6 × 0.25 bp = 0.15 bp more.
    #[test]
    fn golden_it_leans_with_the_market_and_shades_the_hedge_it_expects() {
        let mut tr = sure(0.6, 0.8);
        assert!(decide(&mut tr, 0).is_empty());
        tilts(&tr, 0.0, 0.0);
        // It bought 60k from the player: 65.217… mm is not whole, 65mm are 59.8k.
        traded(&mut tr, 1, Party::Player, Side::Buy, 65);
        let said = decide(&mut tr, 10);
        let lean = 0.8 * 0.5 * (59_800.0 / 150_000.0);
        tilts(&tr, lean, lean + 0.15);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(
            said[0].contains("KDM believed the market short 10y 60k, 100 %"),
            "{said:?}"
        );
        assert!(
            said[1].contains("KDM believed you short 10y 60k, 100 %"),
            "{said:?}"
        );
        // Said once, while it lasts.
        assert!(decide(&mut tr, 20).is_empty());
        tilts(&tr, lean, lean + 0.15);
        // The player covers with it: over.
        traded(&mut tr, 2, Party::Player, Side::Sell, 65);
        assert!(decide(&mut tr, 30).is_empty());
        tilts(&tr, 0.0, 0.0);
    }

    #[test]
    fn a_long_is_the_mirror_image() {
        let mut tr = sure(0.6, 0.8);
        traded(&mut tr, 1, Party::Player, Side::Sell, 65);
        let said = decide(&mut tr, 10);
        let lean = 0.8 * 0.5 * (59_800.0 / 150_000.0);
        tilts(&tr, -lean - 0.15, -lean);
        assert!(said[1].contains("believed you long 10y 60k"), "{said:?}");
    }

    #[test]
    fn another_bank_is_faded_too_but_only_the_player_and_the_market_are_told_of() {
        let mut tr = sure(0.6, 0.5);
        traded(&mut tr, 1, Party::Dealer(2), Side::Buy, 65);
        let said = decide(&mut tr, 10);
        let lean = 0.5 * 0.5 * (59_800.0 / 150_000.0);
        tilts(&tr, lean, lean + 0.15);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("the market short"), "{said:?}");
    }

    #[test]
    fn a_meek_trader_does_neither() {
        let mut tr = sure(0.0, 0.0);
        traded(&mut tr, 1, Party::Player, Side::Buy, 65);
        assert!(decide(&mut tr, 10).is_empty());
        tilts(&tr, 0.0, 0.0);
    }

    #[test]
    fn a_small_or_doubtful_position_is_left_alone() {
        let mut tr = sure(1.0, 1.0);
        traded(&mut tr, 1, Party::Player, Side::Buy, 20); // 18k
        decide(&mut tr, 10);
        tilts(&tr, 0.0, 0.0);
        // Certain it is short, not that it is by enough: 46k ± 100k.
        let line = Line {
            instr: ten(),
            pv01: 920.0,
            weights: vec![(2, 1.0)],
        };
        let grid = Grid { lines: vec![line] };
        let mut tr = trader_of(
            mind(1.0, 1.0),
            grid,
            Params {
                half_life_ms: 1e7,
                ..params()
            },
        );
        traded(&mut tr, 1, Party::Player, Side::Buy, 50);
        decide(&mut tr, 10_000);
        tilts(&tr, 0.0, 0.0);
    }

    // ---------- stale prices ----------

    /// Looks every second from `from` for `n` seconds at an offer (10y) while the rest of the
    /// screen is 199.5 / 200.5, holding `held` mm; what it takes, and when.
    fn picks(tr: &mut Trader, from: i64, n: i64, offer: i64, held: i64) -> Vec<(i64, Action)> {
        picks_against(tr, from, n, offer, held, Some((1596, 1604)))
    }

    fn picks_against(
        tr: &mut Trader,
        from: i64,
        n: i64,
        offer: i64,
        held: i64,
        rest: Option<(i64, i64)>,
    ) -> Vec<(i64, Action)> {
        let mut all = Vec::new();
        for t in from..from + n {
            let mut out = Vec::new();
            let lines = [ScreenLine {
                instr: ten(),
                bid: price(1500, rest),
                offer: price(offer, rest),
            }];
            let screen = Screen {
                t: SimTime(t * 1000),
                lines: &lines,
            };
            tr.on_screen(&screen, &[held], false, false, &mut out);
            all.extend(out.into_iter().map(|a| (t, a)));
        }
        all
    }

    fn trades(x: &[(i64, Action)]) -> Vec<(i64, Side, i64, Bp8)> {
        x.iter()
            .filter_map(|(t, a)| match a {
                Action::Aggress {
                    side,
                    size_mm,
                    limit,
                    ..
                } => Some((*t, *side, *size_mm, *limit)),
                _ => None,
            })
            .collect()
    }

    /// The rest is 200 mid, half-width 0.5 bp: the most aggressive takes what is half a half-width
    /// (0.25 bp, 2 eighths) better than that, the least one a whole half-width. After its
    /// reaction, 2 s, its share of a clip, 15mm, every 30 s at most.
    #[test]
    fn it_takes_a_price_stale_against_the_rest_of_the_screen_after_its_reaction() {
        let mut tr = sure(1.0, 0.0);
        assert!(
            picks(&mut tr, 0, 60, 1599, 0).is_empty(),
            "not stale enough"
        );
        let got = picks(&mut tr, 100, 70, 1598, 0);
        let buy = |t| (t, Side::Buy, 15, Bp8(1598));
        assert_eq!(trades(&got), [buy(102), buy(134), buy(166)]);
        assert!(matches!(&got[0].1, Action::Intent { text, .. } if text.contains("stale")));
        let mut half = sure(0.1, 0.0);
        assert!(picks(&mut half, 100, 600, 1598, 0).is_empty());
        assert!(!picks(&mut half, 1_000, 600, 1596, 0).is_empty());
        assert!(
            picks(&mut sure(0.0, 1.0), 0, 600, 1500, 0).is_empty(),
            "never"
        );
    }

    /// With nothing else to judge it by (around a print, or the only price there is), a price is
    /// not stale, however far it is from where the market was.
    #[test]
    fn without_a_two_sided_screen_of_others_nothing_is_stale() {
        let mut tr = sure(1.0, 0.0);
        assert!(picks_against(&mut tr, 0, 60, 1200, 0, None).is_empty());
    }

    #[test]
    fn a_price_that_leaves_in_time_is_not_taken() {
        let mut tr = sure(1.0, 0.0);
        let mut n = 0;
        for k in 0..50 {
            n += picks(&mut tr, 100 * k, 2, 1590, 0).len();
            n += picks(&mut tr, 100 * k + 2, 20, 1604, 0).len();
        }
        assert_eq!(n, 0);
    }

    #[test]
    fn it_takes_no_more_than_its_limits_allow() {
        let first = |held| {
            let t = trades(&picks(&mut sure(1.0, 0.0), 0, 20, 1590, held));
            t.first().map(|x| x.2)
        };
        // Half of its bucket limit (100k) at most, 920 EUR/bp per mm: 54mm.
        assert_eq!(first(49), Some(5));
        assert_eq!(first(54), None);
        // What reduces is fine.
        assert_eq!(first(-100), Some(15));
    }
}
