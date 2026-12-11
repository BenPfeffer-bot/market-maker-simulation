//! Tips: short remarks on a situation, as a senior trader would whisper them. A tip is picked
//! from what the player may see only ([`Observer`] and [`DeskView`]), on sim time, and changes
//! nothing: no event, no command. Their text is in `content/fr.toml`.
//!
//! One tip at a time, at most one per [`GAP`]; while an RFQ to the player is within [`QUIET`]
//! of its deadline, only a tip about that very RFQ is picked or shown. Highest priority first,
//! then the order of [`TIPS`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use infl_core::{EventRecord, Instrument, Side, SimTime, Tenor};
use infl_risk::{TradeRole, bucket_weights};

use crate::step::Look;
use crate::view::{Day, DeskView, Fact, Observer, Resting, Target, Ticket};

/// Between two tips.
pub const GAP: i64 = 2 * SimTime::MINUTE;
/// Before the deadline of an RFQ to answer.
pub const QUIET: i64 = 30 * SimTime::SECOND;

/// Tips of this priority or more are serious: limits, stop, prints, stale orders, messages.
pub const SERIOUS: u8 = 8;

/// How long a fact is recent.
const RECENT: i64 = SimTime::MINUTE;
/// Over which a price moved.
const MOVE: i64 = 10 * SimTime::MINUTE;
/// Between two samples of the mids.
const SAMPLE: i64 = 10 * SimTime::SECOND;
/// A position that leans on the price of an RFQ, EUR/bp in its bucket.
const LEANS: f64 = 20_000.0;
/// A position worth a hedge, EUR/bp in its tenor.
const CARRIED: f64 = 10_000.0;
/// RFQs on one side in a row, and over which time.
const ROW: usize = 3;
const ROW_WITHIN: i64 = SimTime::HOUR;
/// Orders that crossed, and over which time.
const CROSSED: usize = 3;
const CROSSED_WITHIN: i64 = 15 * SimTime::MINUTE;
/// A long and a short tenor, years.
const LONG: u32 = 15;
const SHORT: u32 = 2;
/// Moves worth reading, bp: of a price, a slope, a fly, a forward.
const PRICE_MOVE: f64 = 1.0;
const SLOPE_MOVE: f64 = 1.0;
const FLY_MOVE: f64 = 1.5;
const FORWARD_MOVE: f64 = 2.0;
/// A cover far from the winning price, bp.
const FAR_COVER: f64 = 1.0;
/// A surprise, points.
const SURPRISE: f64 = 0.05;
const AFTER_PRINT: i64 = 3 * SimTime::MINUTE;
const RFQ_BEFORE_PRINT: i64 = 10 * SimTime::MINUTE;
const ORDERS_BEFORE_PRINT: i64 = 2 * SimTime::MINUTE;
const HELD: i64 = SimTime::HOUR;
/// No axe is shown just before a print.
const AXE_BEFORE_PRINT: i64 = 15 * SimTime::MINUTE;
/// Shares of the limits.
const NEAR_LIMIT: f64 = 0.6;
const NEAR_STOP: f64 = 0.5;
/// A winning position, EUR and share of the limit.
const WINNING: f64 = 50_000.0;
const TOO_LARGE: f64 = 0.5;
const LATE: i64 = 45 * SimTime::MINUTE;
const LAST_MINUTES: i64 = 10 * SimTime::MINUTE;

/// What a tip waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// An RFQ to answer: from a macro fund; that reduces a position of the player, or adds to
    /// it; the last of several on the same side; shortly before a print; on a long or on a
    /// short tenor.
    FromMacro,
    Reduces,
    Adds,
    InARow,
    BeforePrint,
    LongTenor,
    ShortTenor,
    /// Several quoted RFQs lost in a row.
    Lost,
    /// Won far from the cover.
    FarCover,
    /// Won, and the position is there.
    Won,
    /// A resting order just traded.
    Passive,
    /// The player crossed several times.
    Crossing,
    /// The mid went through a resting order.
    Stale,
    OrdersBeforePrint,
    Surprise,
    /// After a print, most screens are empty.
    EmptyScreen,
    /// A position kept.
    Held,
    Slope,
    Fly,
    Forward,
    /// An auction is open, the player has a position and no interest.
    AuctionOpen,
    /// The player's interest rests where the lines flash, or where nothing is shown.
    OwnInterest,
    DarkInterest,
    /// A platform has invited the player, who has a position.
    Invited,
    /// A position kept, no axe on the board.
    NoAxe,
    NearLimit,
    NearStop,
    BigWinner,
    EndOfDay,
    HodUnread,
    DebriefSoon,
    /// A broker checks an order of the player.
    BrokerCheck,
    /// "Repeat" on a price of the player.
    BrokerSpin,
}

/// A tip.
#[derive(Debug, PartialEq, Eq)]
pub struct Tip {
    /// Also the key of its text.
    pub id: &'static str,
    pub when: When,
    /// The higher, the sooner.
    pub priority: u8,
    /// After how long it may come again; once a day if none.
    pub again: Option<i64>,
    /// Where to look.
    pub look: Look,
}

/// A tip picked for a situation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub tip: &'static Tip,
    /// The RFQ it is about.
    pub rfq: Option<u64>,
    /// What it is about, for a pop-up to point at (with `tip.look`).
    pub target: Option<Target>,
}

const fn tip(id: &'static str, when: When, priority: u8, again: Option<i64>, look: Look) -> Tip {
    Tip {
        id,
        when,
        priority,
        again,
        look,
    }
}

const HALF_HOUR: Option<i64> = Some(30 * SimTime::MINUTE);
const HOURLY: Option<i64> = Some(SimTime::HOUR);
const TWO_HOURS: Option<i64> = Some(2 * SimTime::HOUR);
const ONCE: Option<i64> = None;

pub static TIPS: &[Tip] = &[
    tip("rfq.sait", When::FromMacro, 6, HOURLY, Look::Rfqs),
    tip("rfq.allege", When::Reduces, 6, HOURLY, Look::Rfqs),
    tip("rfq.alourdit", When::Adds, 6, HOURLY, Look::Rfqs),
    tip("rfq.serie", When::InARow, 7, HOURLY, Look::Rfqs),
    tip("rfq.chiffre", When::BeforePrint, 8, ONCE, Look::Rfqs),
    tip("rfq.longue", When::LongTenor, 4, TWO_HOURS, Look::Rfqs),
    tip("rfq.courte", When::ShortTenor, 4, ONCE, Look::Rfqs),
    tip("rfq.perdues", When::Lost, 3, TWO_HOURS, Look::Rfqs),
    tip("rfq.cover", When::FarCover, 5, TWO_HOURS, Look::Rfqs),
    tip("couverture.choix", When::Won, 5, HOURLY, Look::Risk),
    tip("ordre.pris", When::Passive, 4, HOURLY, Look::Orders),
    tip("ordre.croise", When::Crossing, 4, TWO_HOURS, Look::Screen),
    tip("ordre.perime", When::Stale, 8, HALF_HOUR, Look::Orders),
    tip(
        "chiffre.ordres",
        When::OrdersBeforePrint,
        9,
        ONCE,
        Look::Orders,
    ),
    tip("chiffre.surprise", When::Surprise, 8, ONCE, Look::Screen),
    tip("chiffre.vide", When::EmptyScreen, 7, ONCE, Look::Screen),
    tip("carry.garde", When::Held, 2, ONCE, Look::Risk),
    tip("run.spread", When::Slope, 2, TWO_HOURS, Look::Screen),
    tip("run.fly", When::Fly, 2, TWO_HOURS, Look::Screen),
    tip("run.forward", When::Forward, 1, TWO_HOURS, Look::Screen),
    tip("enchere.taille", When::AuctionOpen, 6, ONCE, Look::Auction),
    tip("enchere.revele", When::OwnInterest, 5, ONCE, Look::Auction),
    tip("enchere.sombre", When::DarkInterest, 5, ONCE, Look::Auction),
    tip(
        "enchere.invitation",
        When::Invited,
        5,
        TWO_HOURS,
        Look::Auction,
    ),
    tip("axe.montrer", When::NoAxe, 3, ONCE, Look::Auction),
    tip("limite.dv01", When::NearLimit, 8, HOURLY, Look::Risk),
    tip("limite.stop", When::NearStop, 9, TWO_HOURS, Look::Risk),
    tip("gain.gros", When::BigWinner, 8, TWO_HOURS, Look::Risk),
    tip("fin.position", When::EndOfDay, 7, ONCE, Look::Risk),
    tip("chef.lire", When::HodUnread, 9, HOURLY, Look::Messages),
    tip("fin.debrief", When::DebriefSoon, 3, ONCE, Look::Debrief),
    tip(
        "courtier.check",
        When::BrokerCheck,
        6,
        HOURLY,
        Look::Brokers,
    ),
    tip("courtier.spin", When::BrokerSpin, 6, HOURLY, Look::Brokers),
];

pub fn tip_named(id: &str) -> Option<&'static Tip> {
    TIPS.iter().find(|t| t.id == id)
}

/// Follows the desk and picks the tips.
#[derive(Clone, Debug)]
pub struct Tips {
    scene: Scene,
    on: bool,
    /// The least priority wanted.
    least: u8,
    silenced: BTreeSet<&'static str>,
    /// When each was last given.
    given: BTreeMap<&'static str, SimTime>,
    last: Option<SimTime>,
    current: Option<Cue>,
}

impl Tips {
    pub fn new(day: Day) -> Self {
        Self {
            scene: Scene::new(day),
            on: true,
            least: 0,
            silenced: BTreeSet::new(),
            given: BTreeMap::new(),
            last: None,
            current: None,
        }
    }

    /// Takes in the events since the last call and the desk after them, as
    /// [`Guide::update`](crate::Guide::update).
    pub fn update(&mut self, events: &[EventRecord], v: &DeskView) {
        self.scene.update(events, v);
        let gone = |c: &Cue| c.rfq.is_some_and(|id| v.rfqs.iter().all(|r| r.id != id));
        if v.over || self.current.as_ref().is_some_and(gone) {
            self.current = None;
        }
    }

    /// A view was opened.
    pub fn looked(&mut self, look: Look) {
        if matches!(look, Look::Risk | Look::Messages) {
            self.scene.hod = None;
        }
    }

    /// A new tip to show, if its time has come and none is up.
    pub fn next_tip(&mut self, v: &DeskView) -> Option<Cue> {
        let soon = |last: SimTime| v.t.0 - last.0 < GAP;
        if !self.on || v.over || self.current.is_some() || self.last.is_some_and(soon) {
            return None;
        }
        let mut best: Option<Cue> = None;
        for tip in TIPS {
            if best
                .as_ref()
                .is_some_and(|b| b.tip.priority >= tip.priority)
            {
                continue;
            }
            let wanted = tip.priority >= self.least && !self.silenced.contains(tip.id);
            if !wanted || !self.ready(tip, v.t) {
                continue;
            }
            let cue = self.scene.holds(tip, v).filter(|c| !hushed(c, v));
            best = cue.or(best);
        }
        if let Some(c) = &best {
            self.given.insert(c.tip.id, v.t);
            self.last = Some(v.t);
            self.current = best.clone();
        }
        best
    }

    fn ready(&self, tip: &Tip, t: SimTime) -> bool {
        match (self.given.get(tip.id), tip.again) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(last), Some(again)) => t.0 - last.0 >= again,
        }
    }

    /// The tip that is up, unless an RFQ is about to expire.
    pub fn shown(&self, v: &DeskView) -> Option<&Cue> {
        self.current.as_ref().filter(|c| !hushed(c, v))
    }

    /// The tip that is up, though it may be hidden: see [`Tips::shown`].
    pub fn up(&self) -> Option<&Cue> {
        self.current.as_ref()
    }

    pub fn dismiss(&mut self) -> Option<&'static Tip> {
        self.current.take().map(|c| c.tip)
    }

    /// Never again `id`, for the rest of the session; false if there is no such tip.
    pub fn never(&mut self, id: &str) -> bool {
        let Some(tip) = tip_named(id) else {
            return false;
        };
        self.silenced.insert(tip.id);
        if self.current.as_ref().is_some_and(|c| c.tip.id == id) {
            self.current = None;
        }
        true
    }

    /// Takes back a [`Tips::never`].
    pub fn allow(&mut self, id: &str) {
        self.silenced.remove(id);
    }

    /// Only tips of `priority` or more, e.g. [`SERIOUS`].
    pub fn set_least(&mut self, priority: u8) {
        self.least = priority;
        if self
            .current
            .as_ref()
            .is_some_and(|c| c.tip.priority < priority)
        {
            self.current = None;
        }
    }

    /// The tips silenced, for a host to keep from one session to the next.
    pub fn silenced(&self) -> &BTreeSet<&'static str> {
        &self.silenced
    }

    /// All off, or on again (without the silenced ones).
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.current = None;
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }
}

/// An RFQ to answer is about to expire, and the tip is not about it.
fn hushed(cue: &Cue, v: &DeskView) -> bool {
    let expiring = |r: &&Ticket| r.deadline.0 - v.t.0 <= QUIET;
    v.rfqs
        .iter()
        .filter(expiring)
        .any(|r| cue.rfq != Some(r.id))
}

/// What is remembered of the day.
#[derive(Clone, Debug)]
struct Scene {
    day: Day,
    observer: Observer,
    /// RFQs asked, in order: time, player's side.
    asked: Vec<(SimTime, u64, Side)>,
    instruments: BTreeMap<u64, Instrument>,
    quoted: BTreeSet<u64>,
    /// Quoted RFQs that traded, in order: won or not.
    traded: Vec<(SimTime, bool)>,
    /// The last one won, and how far its cover was, bp.
    won: Option<(SimTime, Instrument, f64)>,
    print: Option<(SimTime, f64)>,
    /// The message of the head of desk not acted upon.
    hod: Option<SimTime>,
    /// Own interest in the open auction.
    interest: Option<SimTime>,
    /// Mids of the last minutes.
    mids: VecDeque<(SimTime, BTreeMap<Instrument, f64>)>,
    /// Instruments ever two-sided.
    screens: BTreeSet<Instrument>,
    /// Trades of the book already seen, and the last passive one.
    trades: usize,
    passive: Option<(SimTime, Instrument)>,
    /// Since when a position has its sign.
    held: BTreeMap<Instrument, (bool, SimTime)>,
    /// Open checks of the player's orders, and its prices told "repeat".
    checks: BTreeMap<u64, Instrument>,
    told: BTreeMap<u64, Instrument>,
}

impl Scene {
    fn new(day: Day) -> Self {
        Self {
            day,
            observer: Observer::default(),
            asked: Vec::new(),
            instruments: BTreeMap::new(),
            quoted: BTreeSet::new(),
            traded: Vec::new(),
            won: None,
            print: None,
            hod: None,
            interest: None,
            mids: VecDeque::new(),
            screens: BTreeSet::new(),
            trades: 0,
            passive: None,
            held: BTreeMap::new(),
            checks: BTreeMap::new(),
            told: BTreeMap::new(),
        }
    }

    fn update(&mut self, events: &[EventRecord], v: &DeskView) {
        for r in events {
            if let Some(fact) = self.observer.see(&r.event) {
                self.fact(fact, r.t);
            }
        }
        for trade in &v.book.trades()[self.trades..] {
            if matches!(trade.role, TradeRole::IdbPassive | TradeRole::SpreadPassive) {
                self.passive = Some((trade.t, trade.instr));
            }
        }
        self.trades = v.book.trades().len();
        let mut held = BTreeMap::new();
        for (instr, mm) in v.book.positions().into_iter().filter(|(_, mm)| *mm != 0) {
            let long = mm > 0;
            let before = self.held.get(&instr).filter(|(sign, _)| *sign == long);
            held.insert(instr, before.copied().unwrap_or((long, v.t)));
        }
        self.held = held;
        if self.mids.back().is_none_or(|(t, _)| v.t.0 - t.0 >= SAMPLE) {
            let mids: BTreeMap<_, _> = v
                .touch
                .keys()
                .filter_map(|i| Some((*i, mid(v, *i)?)))
                .collect();
            self.screens.extend(mids.keys());
            self.mids.push_back((v.t, mids));
        }
        while self.mids.front().is_some_and(|(t, _)| v.t.0 - t.0 > MOVE) {
            self.mids.pop_front();
        }
    }

    fn fact(&mut self, fact: Fact, t: SimTime) {
        match fact {
            Fact::Asked {
                rfq_id,
                instr,
                side,
            } => {
                self.asked.push((t, rfq_id, side));
                self.instruments.insert(rfq_id, instr);
            }
            Fact::Quoted { rfq_id, .. } => {
                self.quoted.insert(rfq_id);
            }
            Fact::Settled {
                rfq_id,
                won,
                none,
                prices,
            } => {
                let instr = self.instruments.remove(&rfq_id);
                if self.quoted.remove(&rfq_id) && !none {
                    self.traded.push((t, won));
                }
                if let Some(instr) = instr.filter(|_| won) {
                    let far = prices.map_or(0.0, |(px, cover)| (px.as_bp() - cover.as_bp()).abs());
                    self.won = Some((t, instr, far));
                }
            }
            // Several figures of one release: the largest.
            Fact::Print { surprise } => {
                let same = self.print.filter(|(before, _)| *before == t);
                let before = same.map_or(0.0, |(_, s)| s);
                let s = if surprise.abs() > before.abs() {
                    surprise
                } else {
                    before
                };
                self.print = Some((t, s));
            }
            Fact::Checked { show_id, instr } => {
                self.checks.insert(show_id, instr);
            }
            Fact::CheckOver { show_id } => {
                self.checks.remove(&show_id);
            }
            Fact::Told { show_id, instr } => {
                self.told.insert(show_id, instr);
            }
            Fact::ShowOver { show_id } => {
                self.told.remove(&show_id);
            }
            Fact::Hod => self.hod = Some(t),
            Fact::Acted => self.hod = None,
            Fact::Interest => self.interest = Some(t),
            Fact::AuctionClosed => self.interest = None,
            Fact::Shown { .. }
            | Fact::Axed
            | Fact::Passed { .. }
            | Fact::Took(_)
            | Fact::SpreadTraded
            | Fact::FlyTraded { .. }
            | Fact::FrTraded { .. }
            | Fact::BondTraded { .. }
            | Fact::Limit { .. } => {}
        }
    }

    /// How far a mid moved over the last minutes, bp.
    fn moved(&self, v: &DeskView, instr: Instrument) -> Option<f64> {
        let before = self.mids.iter().find_map(|(_, mids)| mids.get(&instr))?;
        Some(mid(v, instr)? - before)
    }

    /// The same by tenor, weighted: `[(1, 10), (-1, 5)]` is a slope.
    fn shape(&self, v: &DeskView, legs: &[(f64, u32)]) -> Option<f64> {
        let moves = legs.iter().map(|(w, n)| {
            let instr = Instrument::HicpZc(Tenor::years(*n)?);
            Some(w * self.moved(v, instr)?)
        });
        moves.sum()
    }

    /// The cue of `tip`, if its situation is there.
    fn holds(&self, tip: &'static Tip, v: &DeskView) -> Option<Cue> {
        let cue = |rfq, target| Cue { tip, rfq, target };
        let ticket = |wanted: &dyn Fn(&Ticket) -> bool| {
            let r = v.rfqs.iter().find(|r| wanted(r))?;
            Some(cue(Some(r.id), Some(Target::Outright(r.instr))))
        };
        let on = |instr: Instrument| cue(None, Some(Target::Outright(instr)));
        let plain = |yes: bool| yes.then(|| cue(None, None));
        let recent = |t: SimTime| v.t.0 - t.0 <= RECENT;
        let to_print = self.day.next_print(v.t).map(|p| p.0 - v.t.0);
        let print_within = |ms: i64| to_print.is_some_and(|left| left <= ms);
        let left = self.day.end.0 - v.t.0;
        match tip.when {
            When::FromMacro => ticket(&|r| r.client.starts_with("macro HF")),
            When::Reduces => ticket(&|r| leaning(v, r) <= -LEANS),
            When::Adds => ticket(&|r| leaning(v, r) >= LEANS),
            When::InARow => {
                let last = self.asked.last_chunk::<ROW>()?;
                let row = last
                    .iter()
                    .all(|(t, _, side)| *side == last[0].2 && v.t.0 - t.0 <= ROW_WITHIN);
                let newest = last[ROW - 1].1;
                row.then(|| ticket(&|r| r.id == newest))?
            }
            When::BeforePrint => ticket(&|_| print_within(RFQ_BEFORE_PRINT)),
            When::LongTenor => ticket(&|r| r.instr.tenor().n_years() >= LONG),
            When::ShortTenor => ticket(&|r| r.instr.tenor().n_years() <= SHORT),
            When::Lost => {
                let last = self.traded.last_chunk::<ROW>()?;
                plain(recent(last[ROW - 1].0) && last.iter().all(|(_, won)| !won))
            }
            When::FarCover => {
                let (t, instr, far) = self.won?;
                (recent(t) && far >= FAR_COVER).then(|| on(instr))
            }
            When::Won => {
                let (t, instr, _) = self.won?;
                let carried = v.book.dv01(instr).abs() >= CARRIED;
                (recent(t) && carried).then(|| on(instr))
            }
            When::Passive => self.passive.filter(|(t, _)| recent(*t)).map(|(_, i)| on(i)),
            When::Crossing => {
                let crossed = v
                    .book
                    .trades()
                    .iter()
                    .filter(|t| t.role.is_aggressive() && v.t.0 - t.t.0 <= CROSSED_WITHIN);
                let orders: BTreeSet<u64> = crossed.map(|t| t.order_seq).collect();
                plain(orders.len() >= CROSSED)
            }
            When::Stale => {
                let order = v.orders.iter().find(|o| self.stale(v, o))?;
                Some(cue(None, Some(order.on)))
            }
            When::OrdersBeforePrint => {
                plain(!v.orders.is_empty() && print_within(ORDERS_BEFORE_PRINT))
            }
            When::Surprise => {
                let (t, surprise) = self.print?;
                plain(v.t.0 - t.0 <= AFTER_PRINT && surprise.abs() >= SURPRISE)
            }
            When::EmptyScreen => {
                let (t, _) = self.print?;
                plain(recent(t) && v.touch.len() * 2 < self.screens.len())
            }
            When::Held => {
                let mut kept = self.held.iter().filter(|(_, (_, t))| v.t.0 - t.0 >= HELD);
                let (instr, _) = kept.find(|(i, _)| v.book.dv01(**i).abs() >= CARRIED)?;
                Some(on(*instr))
            }
            When::Slope => {
                let moved = self.shape(v, &[(1.0, 10), (-1.0, 5)])?;
                let spread = "5s10s".parse().ok().map(Target::Spread);
                (self.day.spreads && moved.abs() >= SLOPE_MOVE).then(|| cue(None, spread))
            }
            When::Fly => {
                let moved = self.shape(v, &[(2.0, 5), (-1.0, 2), (-1.0, 10)])?;
                plain(moved.abs() >= FLY_MOVE)
            }
            // Between rates of zero-coupons, the five-year in five years is near 2·10y − 5y.
            When::Forward => {
                let moved = self.shape(v, &[(2.0, 10), (-1.0, 5)])?;
                let (five, ten) = (self.shape(v, &[(1.0, 5)])?, self.shape(v, &[(1.0, 10)])?);
                plain(moved.abs() >= FORWARD_MOVE && five.abs() < ten.abs())
            }
            When::AuctionOpen => {
                let mut big = v.book.positions().into_iter().map(|(i, _)| i);
                let there = |i: &Instrument| v.auction_lines.contains(i);
                let instr = big.find(|i| there(i) && v.book.dv01(*i).abs() >= CARRIED)?;
                (v.auction_open && self.interest.is_none()).then(|| on(instr))
            }
            When::OwnInterest | When::DarkInterest => {
                let dark = tip.when == When::DarkInterest;
                plain(v.auction_open && v.dark == dark && self.interest.is_some_and(recent))
            }
            When::Invited => {
                let mut big = v.book.positions().into_iter().map(|(i, _)| i);
                let instr = big.find(|i| v.book.dv01(*i).abs() >= CARRIED)?;
                v.invited.then(|| on(instr))
            }
            When::NoAxe => {
                let mut kept = self.held.iter().filter(|(_, (_, t))| v.t.0 - t.0 >= HELD);
                let (instr, _) = kept.find(|(i, _)| v.book.dv01(**i).abs() >= CARRIED)?;
                let free = v.axes == 0 && !v.invited && !v.auction_open;
                (!self.day.platforms.is_empty() && free && !print_within(AXE_BEFORE_PRINT))
                    .then(|| on(*instr))
            }
            When::NearLimit => plain((NEAR_LIMIT..1.0).contains(&usage(v))),
            When::NearStop => {
                let near = -v.pnl >= NEAR_STOP * v.limits.cfg.stop_loss;
                plain(near && !v.limits.stopped_out())
            }
            When::BigWinner => plain(v.pnl >= WINNING && usage(v) >= TOO_LARGE),
            When::EndOfDay => {
                let buckets = v.book.dv01_buckets();
                plain(left <= LATE && buckets.iter().any(|d| d.abs() >= LEANS))
            }
            When::HodUnread => plain(self.hod.is_some_and(|t| !recent(t))),
            When::DebriefSoon => plain(left <= LAST_MINUTES && self.trades > 0),
            When::BrokerCheck => self.checks.values().next().map(|i| on(*i)),
            When::BrokerSpin => self.told.values().next().map(|i| on(*i)),
        }
    }

    /// Whether the mid went through `o`.
    fn stale(&self, v: &DeskView, o: &Resting) -> bool {
        let Target::Outright(instr) = o.on else {
            return false;
        };
        let (Some(mid), Some(moved)) = (mid(v, instr), self.moved(v, instr)) else {
            return false;
        };
        let sign = o.side.sign() as f64;
        sign * (o.px.as_bp() - mid) >= 0.0 && sign * moved <= -PRICE_MOVE
    }
}

fn mid(v: &DeskView, instr: Instrument) -> Option<f64> {
    let (bid, offer) = v.touch.get(&instr)?;
    Some((bid.as_bp() + offer.as_bp()) / 2.0)
}

/// DV01 of the bucket of the RFQ, positive if the trade adds to it.
fn leaning(v: &DeskView, r: &Ticket) -> f64 {
    let weights = bucket_weights(r.instr.tenor().n_years());
    let main = weights.iter().max_by(|a, b| a.1.total_cmp(&b.1));
    let bucket = main.map_or(0, |(i, _)| *i);
    r.side.sign() as f64 * v.book.dv01_buckets()[bucket]
}

/// Of the nearest DV01 limit.
fn usage(v: &DeskView) -> f64 {
    let cfg = &v.limits.cfg;
    let total = v.book.total_dv01().abs() / cfg.total_dv01;
    let buckets = v.book.dv01_buckets().map(|d| d.abs() / cfg.bucket_dv01);
    buckets.into_iter().fold(total, f64::max)
}

#[cfg(test)]
mod tests {
    use infl_core::{Bp8, Command, Event, MacroPrint, Party, PrintKind};

    use super::*;
    use crate::content::{Content, Vars};
    use crate::testkit::{Desk, at, day, rec, ticket, y};

    /// The desk of a day with everything on, print at 11:00, close at 18:30.
    struct Play {
        desk: Desk,
        tips: Tips,
    }

    impl Play {
        fn new() -> Self {
            Self::on(Day {
                brokers: true,
                ..day()
            })
        }

        fn on(day: Day) -> Self {
            Self {
                desk: Desk::new(),
                tips: Tips::new(day),
            }
        }

        /// Where only `id` may come.
        fn only(id: &str) -> Self {
            let mut p = Self::new();
            p.keep(id);
            p
        }

        fn keep(&mut self, id: &str) {
            for t in TIPS {
                if t.id != id {
                    assert!(self.tips.never(t.id));
                }
            }
        }

        fn at(&mut self, t: SimTime, events: &[EventRecord]) {
            self.desk.t = t;
            self.tips.update(events, &self.desk.view());
        }

        fn next(&mut self) -> Option<Cue> {
            let v = self.desk.view();
            self.tips.next_tip(&v)
        }

        fn next_id(&mut self) -> Option<&'static str> {
            self.next().map(|c| c.tip.id)
        }

        fn shown(&self) -> Option<&'static str> {
            let v = self.desk.view();
            self.tips.shown(&v).map(|c| c.tip.id)
        }

        /// A two-sided screen around `bp`.
        fn mid(&mut self, years: u32, bp: f64) {
            let touch = (Bp8((bp * 8.0) as i64 - 4), Bp8((bp * 8.0) as i64 + 4));
            self.desk.touch.insert(y(years), touch);
        }

        /// RFQ `id` comes, on the player's `side`, with a minute to answer.
        fn ask(&mut self, id: u64, instr: Instrument, side: Side, t: SimTime) {
            let r = ticket(id, instr, side, t.plus(SimTime::MINUTE));
            let deadline = r.deadline;
            self.desk.rfqs = vec![r];
            let event = Event::RfqIn {
                rfq_id: id,
                client: Party::Client(1),
                instr,
                client_side: side.opposite(),
                size_mm: 25,
                deadline,
                panel: vec![Party::Player, Party::Dealer(1)],
            };
            self.at(t, &[rec(t, event)]);
        }

        /// The player quotes RFQ `id`, and it trades.
        fn done(&mut self, id: u64, won: bool, cover: Option<Bp8>, t: SimTime) {
            let quote = Event::RfqQuote {
                rfq_id: id,
                by: Party::Player,
                px: Bp8(1680),
            };
            let done = Event::RfqDone {
                rfq_id: id,
                winner: if won { Party::Player } else { Party::Dealer(1) },
                px: Bp8(1680),
                cover,
            };
            self.desk.rfqs.clear();
            self.at(t, &[rec(t, quote), rec(t, done)]);
        }

        fn print(&mut self, t: SimTime, surprise: f64) {
            let print = Event::MacroRelease(MacroPrint {
                id: "flash".into(),
                kind: PrintKind::HicpFlashHeadline,
                actual: 1.7 + surprise,
                consensus: 1.7,
                prior: 1.7,
            });
            self.at(t, &[rec(t, print)]);
        }

        fn rest(&mut self, years: u32, side: Side, eighths: i64) {
            let on = Target::Outright(y(years));
            let px = Bp8(eighths);
            self.desk.orders = vec![Resting { on, side, px }];
        }

        fn interest(&mut self, t: SimTime) {
            let interest = Event::AuctionInterest {
                session_id: 1,
                interest_id: 1,
                by: Party::Player,
                instr: y(10),
                side: Side::Sell,
                size_mm: 10,
            };
            self.at(t, &[rec(t, interest)]);
        }

        /// `who`'s order is checked, or a repeat comes on its price.
        fn broker(&mut self, check: bool, who: Party, t: SimTime) {
            let deadline = t.plus(10_000);
            let broker = infl_core::BrokerId(2);
            let (instr, side, px, size_mm) = (y(10), Side::Buy, Bp8(1672), 25);
            let events = if check {
                vec![Event::BrokerCheck {
                    show_id: 4,
                    broker,
                    owner: who,
                    order_id: 9,
                    instr,
                    side,
                    px,
                    size_mm,
                    deadline,
                }]
            } else {
                let (show_id, by) = (4, who);
                vec![
                    Event::BrokerShow {
                        show_id,
                        broker,
                        by,
                        instr,
                        side,
                        px,
                        size_mm,
                    },
                    Event::BrokerRepeat {
                        show_id,
                        by,
                        deadline,
                    },
                ]
            };
            let events: Vec<EventRecord> = events.into_iter().map(|e| rec(t, e)).collect();
            self.at(t, &events);
        }

        fn hod(&mut self, t: SimTime) {
            let event = Event::HodMessage { text: "x".into() };
            self.at(t, &[rec(t, event)]);
        }

        fn command(&mut self, t: SimTime) {
            let cmd = Command::CancelAll;
            self.at(t, &[rec(t, Event::PlayerCommand { cmd })]);
        }
    }

    /// The situation of `tip` on a desk where only it may come, or (`there` false) the same
    /// without what makes it. The last call is at the time to look.
    fn stage(tip: &str, there: bool) -> Play {
        let mut p = Play::only(tip);
        let nine = at(9, 0);
        // 25mm of 10y: 25k EUR/bp; the mid is 209.5.
        match tip {
            "rfq.sait" => {
                p.ask(1, y(10), Side::Sell, nine);
                if there {
                    p.desk.rfqs[0].client = "macro HF #2".into();
                }
            }
            "rfq.allege" | "rfq.alourdit" => {
                p.desk.take(y(10), Side::Buy, 25);
                let reduces = (tip == "rfq.allege") == there;
                let side = if reduces { Side::Sell } else { Side::Buy };
                p.ask(1, y(10), side, nine);
            }
            "rfq.serie" => {
                for (i, m) in [0, 10, 20].into_iter().enumerate() {
                    let other = i == 1 && !there;
                    let side = if other { Side::Buy } else { Side::Sell };
                    p.ask(i as u64, y(10), side, at(9, m));
                }
            }
            "rfq.chiffre" => {
                let t = if there { at(10, 55) } else { at(10, 40) };
                p.ask(1, y(10), Side::Sell, t);
            }
            "rfq.longue" => {
                let years = if there { 20 } else { 10 };
                p.ask(1, y(years), Side::Sell, nine);
            }
            "rfq.courte" => {
                let years = if there { 2 } else { 5 };
                p.ask(1, y(years), Side::Sell, nine);
            }
            "rfq.perdues" => {
                for i in 0..3 {
                    let t = at(9, i);
                    p.ask(i as u64, y(10), Side::Sell, t);
                    p.done(i as u64, i == 1 && !there, None, t.plus(20_000));
                }
            }
            "rfq.cover" => {
                p.ask(1, y(10), Side::Sell, nine);
                let cover = if there { 1690 } else { 1682 };
                p.done(1, true, Some(Bp8(cover)), nine.plus(20_000));
            }
            "couverture.choix" => {
                p.ask(1, y(10), Side::Sell, nine);
                if there {
                    p.desk.trade(y(10), Side::Sell, 25, 210.0, TradeRole::Rfq);
                }
                p.done(1, true, None, nine.plus(20_000));
            }
            "ordre.pris" => {
                p.at(nine, &[]);
                let role = if there {
                    TradeRole::IdbPassive
                } else {
                    TradeRole::IdbAggressive
                };
                p.desk.trade(y(10), Side::Buy, 10, 209.0, role);
                p.at(nine.plus(1_000), &[]);
            }
            "ordre.croise" => {
                for m in 0..3 {
                    let side = if m == 1 { Side::Sell } else { Side::Buy };
                    p.desk.t = at(9, m);
                    if there || m > 0 {
                        p.desk.take(y(10), side, 5);
                    }
                }
                p.at(at(9, 3), &[]);
            }
            "ordre.perime" => {
                p.rest(10, Side::Buy, 1672);
                p.mid(10, 210.5);
                p.at(nine, &[]);
                // Through the bid, or short of it.
                p.mid(10, if there { 208.75 } else { 209.25 });
                p.at(at(9, 5), &[]);
            }
            "chiffre.ordres" => {
                if there {
                    p.rest(10, Side::Buy, 1670);
                }
                p.at(at(10, 59), &[]);
            }
            "chiffre.surprise" => {
                p.print(at(11, 0), if there { -0.2 } else { 0.0 });
                p.at(at(11, 1), &[]);
            }
            "chiffre.vide" => {
                p.at(at(10, 59), &[]);
                if there {
                    p.desk.touch.clear();
                }
                p.print(at(11, 0), 0.0);
                p.at(at(11, 0).plus(20_000), &[]);
            }
            "carry.garde" => {
                p.desk.take(y(10), Side::Buy, 25);
                p.at(nine, &[]);
                if !there {
                    p.desk.take(y(10), Side::Sell, 50);
                    p.at(at(9, 30), &[]);
                }
                p.at(at(10, 5), &[]);
            }
            "run.spread" => {
                p.at(nine, &[]);
                p.mid(10, 210.75);
                p.mid(5, if there { 209.5 } else { 210.75 });
                p.at(at(9, 5), &[]);
            }
            "run.fly" => {
                p.at(nine, &[]);
                p.mid(5, 210.5);
                if !there {
                    p.mid(2, 210.5);
                    p.mid(10, 210.5);
                }
                p.at(at(9, 5), &[]);
            }
            "run.forward" => {
                // 2·2.5 − 0 = 5, or 2·2.5 − 2.5 = 2.5 with both: a level, not a forward.
                p.at(nine, &[]);
                p.mid(10, 212.0);
                p.mid(5, if there { 209.5 } else { 212.0 });
                p.at(at(9, 5), &[]);
            }
            "enchere.taille" => {
                p.desk.take(y(10), Side::Buy, 25);
                p.desk.auction_open = true;
                p.at(at(8, 45), &[]);
                if !there {
                    p.interest(at(8, 46));
                }
            }
            "enchere.sombre" => {
                p.desk.auction_open = true;
                p.desk.dark = there;
                p.at(at(8, 45), &[]);
                p.interest(at(8, 46));
            }
            "enchere.invitation" => {
                p.desk.take(y(10), Side::Buy, 25);
                p.desk.invited = there;
                p.at(at(8, 41), &[]);
            }
            "axe.montrer" => {
                p.desk.take(y(10), Side::Buy, 25);
                p.desk.axes = usize::from(!there);
                p.at(nine, &[]);
                p.at(at(10, 5), &[]);
            }
            "enchere.revele" => {
                p.desk.auction_open = true;
                p.at(at(8, 45), &[]);
                if there {
                    p.interest(at(8, 46));
                }
            }
            "limite.dv01" => {
                // 100k or 80k of 150k.
                p.desk.take(y(10), Side::Buy, if there { 100 } else { 80 });
                p.at(nine, &[]);
            }
            "limite.stop" => {
                p.desk.pnl = if there { -260_000.0 } else { -240_000.0 };
                p.at(nine, &[]);
            }
            "gain.gros" => {
                p.desk.take(y(10), Side::Buy, if there { 90 } else { 50 });
                p.desk.pnl = 60_000.0;
                p.at(nine, &[]);
            }
            "fin.position" => {
                p.desk.take(y(10), Side::Buy, 25);
                p.at(if there { at(18, 0) } else { at(17, 0) }, &[]);
            }
            "chef.lire" => {
                p.hod(nine);
                if !there {
                    p.command(nine.plus(1_000));
                }
                p.at(at(9, 2), &[]);
            }
            "fin.debrief" => {
                if there {
                    p.desk.take(y(10), Side::Buy, 10);
                }
                p.at(at(18, 25), &[]);
            }
            "courtier.check" | "courtier.spin" => {
                let who = if there {
                    Party::Player
                } else {
                    Party::Dealer(1)
                };
                p.broker(tip == "courtier.check", who, nine);
            }
            other => panic!("no situation for {other}"),
        }
        p
    }

    #[test]
    fn every_tip_fires_on_its_situation_and_not_without_it() {
        assert!(TIPS.len() >= 20);
        for t in TIPS {
            let mut p = stage(t.id, true);
            assert_eq!(p.next_id(), Some(t.id), "not on its situation");
            assert_eq!(p.shown(), Some(t.id));
            let mut p = stage(t.id, false);
            assert_eq!(p.next_id(), None, "{} without it", t.id);
        }
    }

    #[test]
    fn nothing_comes_on_a_quiet_desk() {
        let mut p = Play::new();
        for m in 0..120 {
            p.at(at(8, 0).plus(m * SimTime::MINUTE), &[]);
            assert_eq!(p.next_id(), None);
        }
    }

    #[test]
    fn ids_are_unique_and_repeatable_tips_wait_at_least_the_gap() {
        let ids: BTreeSet<&str> = TIPS.iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), TIPS.len());
        assert!(TIPS.iter().all(|t| t.again.is_none_or(|ms| ms >= GAP)));
    }

    #[test]
    fn a_tip_on_a_feature_that_is_off_is_inactive() {
        let mut p = stage("run.spread", true);
        p.tips.scene.day.spreads = false;
        assert_eq!(p.next_id(), None);
    }

    #[test]
    fn a_question_answered_gives_no_tip() {
        let over = |check: bool| {
            let (show_id, owner, by) = (4, Party::Player, Party::Player);
            if check {
                let end = infl_core::CheckEnd::Repeated;
                Event::BrokerCheckEnd {
                    show_id,
                    owner,
                    end,
                }
            } else {
                let end = infl_core::ShowEnd::Private;
                Event::BrokerShowEnd { show_id, by, end }
            }
        };
        for (id, check) in [("courtier.check", true), ("courtier.spin", false)] {
            let mut p = stage(id, true);
            let t = p.desk.t.plus(1_000);
            p.at(t, &[rec(t, over(check))]);
            assert_eq!(p.next_id(), None, "{id}");
        }
    }

    #[test]
    fn one_at_a_time_and_at_most_one_every_two_minutes() {
        let mut p = Play::new();
        p.desk.take(y(10), Side::Buy, 100);
        p.desk.pnl = -260_000.0;
        p.at(at(9, 0), &[]);
        assert_eq!(p.next_id(), Some("limite.stop"), "the first in priority");
        assert_eq!(p.next_id(), None, "one is up");
        p.at(at(9, 10), &[]);
        assert_eq!(p.next_id(), None, "still up");
        assert_eq!(p.tips.dismiss().map(|t| t.id), Some("limite.stop"));
        assert_eq!(p.shown(), None);
        assert_eq!(p.next_id(), Some("limite.dv01"), "ten minutes after");
        p.tips.dismiss();
        p.desk.pnl = 0.0;
        p.desk.take(y(10), Side::Sell, 40);
        p.hod(at(9, 10).plus(1_000));
        p.at(at(9, 12).plus(-1_000), &[]);
        assert_eq!(p.next_id(), None, "one second short of two minutes");
        p.at(at(9, 12), &[]);
        assert_eq!(p.next_id(), Some("chef.lire"));
    }

    #[test]
    fn a_once_a_day_tip_does_not_come_back_and_a_repeatable_one_after_its_cooldown() {
        let mut p = stage("limite.dv01", true);
        assert!(p.next().is_some());
        p.tips.dismiss();
        p.at(at(9, 59), &[]);
        assert_eq!(p.next_id(), None);
        p.at(at(10, 0), &[]);
        assert_eq!(p.next_id(), Some("limite.dv01"));
        let mut p = stage("fin.position", true);
        assert!(p.next().is_some());
        p.tips.dismiss();
        p.at(at(18, 29), &[]);
        assert_eq!(p.next_id(), None);
    }

    #[test]
    fn near_the_deadline_of_an_rfq_only_a_tip_about_it_comes() {
        // A limit tip with an RFQ open: silent from 30 s before its deadline.
        let heavy = |left: i64| {
            let mut p = Play::only("limite.dv01");
            p.desk.take(y(10), Side::Buy, 100);
            let t = at(9, 0);
            p.desk.rfqs = vec![ticket(1, y(5), Side::Buy, t.plus(left))];
            p.at(t, &[]);
            p
        };
        assert_eq!(heavy(30_001).next_id(), Some("limite.dv01"));
        assert_eq!(heavy(30_000).next_id(), None);
        assert_eq!(heavy(1_000).next_id(), None);
        // About that RFQ: allowed. With another one about to expire: not.
        let mut p = stage("rfq.longue", true);
        p.desk.rfqs[0].deadline = p.desk.t.plus(5_000);
        assert_eq!(p.next().and_then(|c| c.rfq), Some(1));
        let mut p = stage("rfq.longue", true);
        let other = ticket(2, y(5), Side::Buy, p.desk.t.plus(5_000));
        p.desk.rfqs.push(other);
        assert_eq!(p.next_id(), None);
        // A higher one about nothing does not hide the one about the RFQ.
        let mut p = Play::new();
        p.desk.pnl = -260_000.0;
        p.ask(1, y(20), Side::Sell, at(9, 0));
        p.desk.rfqs[0].deadline = p.desk.t.plus(5_000);
        assert_eq!(p.next_id(), Some("rfq.longue"));
    }

    #[test]
    fn a_tip_that_is_up_hides_while_an_rfq_expires() {
        let mut p = stage("limite.dv01", true);
        assert!(p.next().is_some());
        p.desk.rfqs = vec![ticket(1, y(5), Side::Buy, p.desk.t.plus(40_000))];
        assert_eq!(p.shown(), Some("limite.dv01"));
        p.at(p.desk.t.plus(10_000), &[]);
        assert_eq!(p.shown(), None);
        p.desk.rfqs.clear();
        assert_eq!(p.shown(), Some("limite.dv01"), "back when it is over");
    }

    #[test]
    fn a_tip_about_an_rfq_leaves_with_it_and_all_leave_at_the_close() {
        let mut p = stage("rfq.longue", true);
        assert!(p.next().is_some());
        p.desk.rfqs.clear();
        p.at(p.desk.t.plus(1_000), &[]);
        assert_eq!(p.shown(), None);
        let mut p = stage("limite.dv01", true);
        assert!(p.next().is_some());
        p.desk.over = true;
        p.at(at(18, 30), &[]);
        assert_eq!((p.shown(), p.next_id()), (None, None));
    }

    #[test]
    fn a_tip_can_be_silenced_and_all_can_be_switched_off() {
        let mut p = stage("limite.dv01", true);
        assert!(p.tips.never("limite.dv01"));
        assert!(!p.tips.never("xyz"));
        assert_eq!(p.next_id(), None);
        assert!(p.tips.silenced().contains("limite.dv01"));
        // The one that is up leaves.
        let mut p = stage("limite.dv01", true);
        assert!(p.next().is_some());
        assert!(p.tips.never("limite.dv01"));
        assert_eq!(p.shown(), None);
        let mut p = stage("limite.dv01", true);
        assert!(p.next().is_some());
        p.tips.set_on(false);
        assert!(!p.tips.is_on());
        assert_eq!(p.shown(), None);
        p.at(at(11, 0), &[]);
        assert_eq!(p.next_id(), None);
        p.tips.set_on(true);
        assert_eq!(p.next_id(), Some("limite.dv01"));
    }

    #[test]
    fn a_silenced_tip_can_be_taken_back() {
        let mut p = stage("limite.dv01", true);
        p.tips.never("limite.dv01");
        p.tips.allow("limite.dv01");
        assert!(!p.tips.silenced().contains("limite.dv01"));
        assert_eq!(p.next_id(), Some("limite.dv01"));
    }

    #[test]
    fn only_the_serious_ones_may_come() {
        let mut p = stage("carry.garde", true);
        p.tips.set_least(SERIOUS);
        assert_eq!(p.next_id(), None);
        p.tips.set_least(0);
        assert!(p.next().is_some());
        p.tips.set_least(SERIOUS);
        assert_eq!(p.shown(), None, "the one that is up leaves");
        let mut p = stage("limite.dv01", true);
        p.tips.set_least(SERIOUS);
        assert!(p.next().is_some());
        p.tips.set_least(SERIOUS);
        assert_eq!(p.shown(), Some("limite.dv01"));
        // What the settings say they are.
        let serious = TIPS.iter().filter(|t| t.priority >= SERIOUS).map(|t| t.id);
        let ids: Vec<&str> = serious.collect();
        for id in [
            "limite.dv01",
            "limite.stop",
            "chiffre.ordres",
            "ordre.perime",
            "chef.lire",
        ] {
            assert!(ids.contains(&id), "{id}: {ids:?}");
        }
        assert!(ids.len() < TIPS.len() / 2, "{ids:?}");
    }

    #[test]
    fn the_desk_is_followed_while_the_tips_are_off() {
        let mut p = Play::only("carry.garde");
        p.tips.set_on(false);
        p.desk.take(y(10), Side::Buy, 25);
        p.at(at(9, 0), &[]);
        p.at(at(10, 5), &[]);
        p.tips.set_on(true);
        assert_eq!(p.next_id(), Some("carry.garde"));
    }

    #[test]
    fn a_message_of_the_head_of_desk_is_read_by_looking() {
        for (look, read) in [
            (Look::Risk, true),
            (Look::Messages, true),
            (Look::Screen, false),
        ] {
            let mut p = Play::only("chef.lire");
            p.hod(at(9, 0));
            p.tips.looked(look);
            p.at(at(9, 2), &[]);
            assert_eq!(p.next_id().is_none(), read, "{look:?}");
        }
        // One that follows a command is not read by it.
        let mut p = Play::only("chef.lire");
        let t = at(9, 0);
        let cmd = Event::PlayerCommand {
            cmd: Command::CancelAll,
        };
        let msg = Event::HodMessage { text: "x".into() };
        p.at(t, &[rec(t, cmd), rec(t, msg)]);
        p.at(at(9, 2), &[]);
        assert_eq!(p.next_id(), Some("chef.lire"));
    }

    #[test]
    fn the_fills_of_one_order_are_one_crossing() {
        let mut p = Play::only("ordre.croise");
        p.desk.take(y(10), Side::Buy, 5);
        let fill = p.desk.book.trades()[0].clone();
        for _ in 0..3 {
            p.desk.book.add_trade(fill.clone());
        }
        p.at(at(9, 1), &[]);
        assert_eq!(p.next_id(), None);
    }

    #[test]
    fn a_tip_on_an_auction_is_about_a_line_it_has() {
        let mut p = Play::only("enchere.taille");
        p.desk.take(y(20), Side::Buy, 25);
        p.desk.auction_open = true;
        p.at(at(8, 45), &[]);
        assert_eq!(p.next_id(), None, "no 20y there");
        p.desk.take(y(10), Side::Buy, 25);
        p.at(at(8, 46), &[]);
        assert_eq!(p.next_id(), Some("enchere.taille"));
    }

    #[test]
    fn no_axe_is_suggested_when_a_platform_is_at_hand_or_without_a_board() {
        let axe = |day: Day, set: &dyn Fn(&mut Desk)| {
            let mut p = Play::on(day);
            p.keep("axe.montrer");
            p.desk.take(y(10), Side::Buy, 25);
            p.at(at(9, 0), &[]);
            set(&mut p.desk);
            p.at(at(10, 5), &[]);
            p.next_id()
        };
        assert_eq!(axe(day(), &|_| ()), Some("axe.montrer"));
        assert_eq!(axe(day(), &|d| d.invited = true), None);
        assert_eq!(axe(day(), &|d| d.auction_open = true), None);
        let old = Day {
            platforms: vec![],
            ..day()
        };
        assert_eq!(axe(old, &|_| ()), None);
        let print = Day {
            prints: vec![at(10, 15)],
            ..day()
        };
        assert_eq!(axe(print, &|_| ()), None);
    }

    #[test]
    fn what_a_tip_points_at() {
        let cue = |id| stage(id, true).next().unwrap();
        let ten = Some(Target::Outright(y(10)));
        assert_eq!(
            (cue("rfq.sait").rfq, cue("rfq.sait").target),
            (Some(1), ten)
        );
        assert_eq!(cue("rfq.sait").tip.look, Look::Rfqs);
        assert_eq!(cue("ordre.perime").target, ten);
        assert_eq!(cue("couverture.choix").target, ten);
        assert_eq!(cue("chef.lire").tip.look, Look::Messages);
        let spread = Target::Spread("5s10s".parse().unwrap());
        assert_eq!(cue("run.spread").target, Some(spread));
    }

    /// A client's hidden information: an uninformed fund and an informed one are one ticket.
    #[test]
    fn nothing_hidden_changes_what_is_picked() {
        let run = |hidden: &[Event]| {
            let mut p = Play::new();
            p.desk.take(y(10), Side::Buy, 100);
            let mut picked = Vec::new();
            for m in 0..90 {
                let t = at(9, 0).plus(m * SimTime::MINUTE);
                let events: Vec<EventRecord> = hidden.iter().map(|e| rec(t, e.clone())).collect();
                p.at(t, &events);
                if let Some(c) = p.next() {
                    picked.push((t, c));
                    p.tips.dismiss();
                }
            }
            picked
        };
        let other = |by| Event::RfqQuote {
            rfq_id: 9,
            by,
            px: Bp8(1672),
        };
        let seen = run(&[]);
        assert!(!seen.is_empty());
        let hidden = [
            Event::AgentIntent {
                agent: Party::Client(1),
                archetype: "macro HF".into(),
                informed: true,
                text: "x".into(),
            },
            Event::FairCurveSnapshot {
                pillars: vec![(Tenor::years(10).unwrap(), 9.0)],
            },
            Event::AuctionInterest {
                session_id: 1,
                interest_id: 1,
                by: Party::Dealer(1),
                instr: y(10),
                side: Side::Buy,
                size_mm: 50,
            },
            other(Party::Dealer(1)),
        ];
        assert_eq!(run(&hidden), seen);
    }

    #[test]
    fn every_tip_reads_well_in_its_situation() {
        let c = Content::french();
        for t in TIPS {
            let mut p = stage(t.id, true);
            let cue = p.next().unwrap();
            let v = p.desk.view();
            let vars = Vars::of(&v.limits.cfg, &day(), v.t);
            let w = c.tip(&cue, &vars);
            for part in [&w.situation, &w.reflex, &w.trap] {
                assert!(!part.is_empty(), "{}", t.id);
                assert!(!part.contains(['{', '}', '[', ']']), "{}: {part}", t.id);
            }
        }
    }
}
