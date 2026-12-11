//! Rate lines, quoted in bp on books of their own, no swap leg, each quoted on the quarter by the three
//! quoting dealers around the fair value of the curve of the live ZC marks on the scenario's
//! seasonality and the fixings known at its date. `Buy` pays the rate.
//!
//! - Fixings (`fixings`): the next twelve HICPxT months not yet published, in year-on-year
//!   rate; 100 EUR per bp per mm.
//! - Rolls (`rolls`): of each pillar, its ZC rate on the next reference month less today's;
//!   the pillar's PV01 per bp per mm.
//!
//! Nothing here moves the swaps.

use std::collections::BTreeMap;

use infl_agents::OtherLine;
use infl_core::{
    Bp8, Event, Instrument, Party, PlatformKind, PlatformLine, Side, SimTime, Tenor, YearMonth,
    spread_px_text,
};
use infl_curves::{FixingSeries, InflationCurve, Seasonality};
use infl_market::MarketDataSource;
use infl_pricing::zcis::{Direction, Zcis};
use infl_scenario::Scenario;
use infl_venue::{Cross, Fill, Order, OrderBook, VenueError};

use crate::bonds::{QUOTING_DEALERS, quarter_quotes, requotes};
use crate::{FAT_FINGER_EIGHTHS, Sim, fat_finger, through_the_mid};

/// The months of fixings listed: the next twelve prints.
const MONTHS: i32 = 12;
/// How often the fair values are computed again, sim ms (and at each print).
const FAIR_EVERY_MS: i64 = 30 * SimTime::SECOND;
/// A dealer's quote, EUR mm of notional (D).
const SIZE_MM: i64 = 25;
/// The most the player may hold in one line, EUR mm (D).
pub const MAX_RATE_MM: i64 = 500;
/// Years of fixings of the seasonality, as for the instrument sheets.
const SEASONAL_YEARS: u32 = 10;
/// What a bp of a fixing is worth on 1mm of notional, EUR (D): 1mm × 1 bp, a one-year rate
/// paid once, undiscounted.
const FIXING_EUR_PER_BP_MM: f64 = 100.0;
const NO_FIXINGS: &str = "no fixings in this session (play with --fixing-swaps)";
const NO_ROLLS: &str = "no rolls in this session (play with --rolls)";

/// Width of the quotes of the `n`-th fixing listed (0: the next print), bp (D): 1 bp rising to
/// 3 bp at the twelfth.
fn fixing_width_bp(n: usize) -> f64 {
    1.0 + 2.0 * n as f64 / f64::from(MONTHS - 1)
}

/// Width of a roll's quotes, bp (D): half a bp to 10 years, a bp beyond.
fn roll_width_bp(t: Tenor) -> f64 {
    if t.n_years() <= 10 { 0.5 } else { 1.0 }
}

/// The year-on-year rate the curve prices for `m`, bp: its expected index over the published
/// one twelve months before, Eurostat's annual rate of change of the HICP (prc_hicp_manr: the
/// index over the same month a year before, less one).
fn fair_yoy_bp(curve: &InflationCurve, m: YearMonth) -> Option<f64> {
    let year_ago = curve.fixings().get(m.add_months(-12))?;
    Some((curve.expected_index(m).ok()? / year_ago - 1.0) * 1e4)
}

/// The ZC rate of `t` on reference month `from` the curve prices, annual: the expected index
/// `t` years on over the one of `from`.
fn zc_from(curve: &InflationCurve, from: YearMonth, t: Tenor) -> Option<f64> {
    let end = curve
        .expected_index(from.add_months(t.n_months() as i32))
        .ok()?;
    let start = curve.expected_index(from).ok()?;
    Some((end / start).powf(1.0 / f64::from(t.n_years())) - 1.0)
}

/// The roll of `t`, bp (D, Ben 2026-12-09): its ZC rate on the month after the curve's base less
/// on the base, the ZC rate as the swaps' (index ratio to the power one over the years).
fn fair_roll_bp(curve: &InflationCurve, t: Tenor) -> Option<f64> {
    let base = curve.base();
    Some((zc_from(curve, base.add_months(1), t)? - zc_from(curve, base, t)?) * 1e4)
}

/// The rate lines of a session.
#[derive(Clone, Debug)]
pub(crate) struct RateDesk {
    lines: Vec<PlatformLine>,
    /// Reference month of spot-starting swaps, the curve's base.
    base: YearMonth,
    seasonality: Seasonality,
    known: FixingSeries,
    width_bp: Vec<f64>,
    /// What a bp of each line is worth on 1mm of notional, EUR.
    eur_per_bp_mm: Vec<f64>,
    fair_bp: Vec<f64>,
    fair_t: SimTime,
    /// A print came out since the fair values were computed.
    stale: bool,
    books: Vec<OrderBook>,
    last_mid_bp8: Vec<f64>,
    /// Owner and line of each resting order.
    owner: BTreeMap<u64, (Party, usize)>,
    /// Notional held, by party and line, EUR mm: positive pays the rate.
    held: BTreeMap<(Party, usize), i64>,
    /// By party and line, the sum of side × mm × price (eighths) of its trades: the PnL of a
    /// line is what is held at the mark less this.
    paid: BTreeMap<(Party, usize), i64>,
    /// The player's fills and their notional, EUR mm.
    player_fills: (usize, i64),
}

impl RateDesk {
    fn held(&self, who: Party, n: usize) -> i64 {
        self.held.get(&(who, n)).copied().unwrap_or(0)
    }

    /// The mid of a line without the player's orders, else its last, eighths.
    fn mid_bp8(&self, n: usize) -> f64 {
        self.books[n]
            .mid_excluding_bp8(Party::Player)
            .unwrap_or(self.last_mid_bp8[n])
    }

    fn place(&self, line: PlatformLine) -> Option<usize> {
        self.lines.iter().position(|l| *l == line)
    }
}

/// A rate line's screen as the desk sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct RateScreen {
    pub line: PlatformLine,
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
    /// The curve's rate, bp.
    pub fair_bp: f64,
    pub width_bp: f64,
    /// The player's notional, EUR mm: positive pays the rate.
    pub held_mm: i64,
}

impl<S: MarketDataSource> Sim<S> {
    /// With `fixings`, the fixings of the twelve months after the last one known at the
    /// scenario's date; with `rolls`, a roll per pillar. To be called before the session starts.
    pub fn with_rate_books(
        mut self,
        scenario: &Scenario,
        fixings: &FixingSeries,
        (with_fixings, with_rolls): (bool, bool),
    ) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        if !with_fixings && !with_rolls {
            self.rate_books = None;
            return Ok(self);
        }
        let known = fixings.known_as_of(scenario.date);
        let (last, _) = known.last().ok_or("rate lines: no fixing known")?;
        let seasonality =
            Seasonality::estimate(&known, last, SEASONAL_YEARS).map_err(|e| e.to_string())?;
        let (first, _) = *scenario
            .inflation_open
            .first()
            .ok_or("rate lines: no pillar")?;
        let probe = Zcis::spot_start(scenario.date, first, Bp8(0), 1, Direction::PayFixed);
        let (mut lines, mut width_bp, mut eur_per_bp_mm) = (Vec::new(), Vec::new(), Vec::new());
        if with_fixings {
            for k in 1..=MONTHS {
                lines.push(PlatformLine::Fixing(last.add_months(k)));
                width_bp.push(fixing_width_bp(k as usize - 1));
                eur_per_bp_mm.push(FIXING_EUR_PER_BP_MM);
            }
        }
        if with_rolls {
            for (k, t) in self.market.pillars().iter().enumerate() {
                lines.push(PlatformLine::Roll(*t));
                width_bp.push(roll_width_bp(*t));
                eur_per_bp_mm.push(self.pv01[k]);
            }
        }
        let n = lines.len();
        self.rate_books = Some(Box::new(RateDesk {
            lines,
            base: probe.base_month(),
            seasonality,
            known,
            width_bp,
            eur_per_bp_mm,
            fair_bp: vec![0.0; n],
            fair_t: self.t,
            stale: true,
            books: vec![OrderBook::default(); n],
            last_mid_bp8: vec![0.0; n],
            owner: BTreeMap::new(),
            held: BTreeMap::new(),
            paid: BTreeMap::new(),
            player_fills: (0, 0),
        }));
        self.refresh_rate_fairs();
        let d = self.rate_books.as_mut().expect("just set");
        if d.stale {
            return Err("rate lines: the curve does not price them".into());
        }
        d.last_mid_bp8 = d.fair_bp.iter().map(|bp| bp * 8.0).collect();
        Ok(self)
    }

    fn has_rate(&self, roll: bool) -> bool {
        let mut lines = self.rate_books.iter().flat_map(|d| d.lines.iter());
        lines.any(|l| matches!(l, PlatformLine::Roll(_)) == roll)
    }

    pub fn fixings_on(&self) -> bool {
        self.has_rate(false)
    }

    pub fn rolls_on(&self) -> bool {
        self.has_rate(true)
    }

    /// The rate lines' screens, the fixings nearest month first, then the rolls by tenor; none
    /// with both off.
    pub fn rate_screens(&self) -> Vec<RateScreen> {
        let Some(d) = &self.rate_books else {
            return Vec::new();
        };
        let screen = |(n, line): (usize, &PlatformLine)| RateScreen {
            line: *line,
            bid: d.books[n].best(Side::Buy),
            offer: d.books[n].best(Side::Sell),
            fair_bp: d.fair_bp[n],
            width_bp: d.width_bp[n],
            held_mm: d.held(Party::Player, n),
        };
        d.lines.iter().enumerate().map(screen).collect()
    }

    /// The player's resting orders on rate lines, with their line.
    pub fn player_rate_orders(&self) -> Vec<(PlatformLine, Order)> {
        let Some(d) = &self.rate_books else {
            return Vec::new();
        };
        let mine = |(n, b): (usize, &OrderBook)| {
            let line = d.lines[n];
            b.orders_of(Party::Player)
                .into_iter()
                .map(move |o| (line, o))
        };
        d.books.iter().enumerate().flat_map(mine).collect()
    }

    /// The player's trades (fills) on rate lines and their notional, EUR mm.
    pub fn player_rate_trades(&self) -> (usize, i64) {
        self.rate_books.as_ref().map_or((0, 0), |d| d.player_fills)
    }

    /// PnL of the player's rate lines, EUR: what is held at the mids less what was paid, at
    /// each line's worth of a bp.
    pub fn player_rate_pnl(&self) -> f64 {
        let Some(d) = &self.rate_books else {
            return 0.0;
        };
        let me = Party::Player;
        let line = |n: usize| {
            let paid = d.paid.get(&(me, n)).copied().unwrap_or(0) as f64;
            (d.held(me, n) as f64 * d.mid_bp8(n) - paid) / 8.0 * d.eur_per_bp_mm[n]
        };
        (0..d.lines.len()).map(line).sum()
    }

    // ---------- clock ----------

    pub(crate) fn rates_after_a_print(&mut self) {
        if let Some(d) = &mut self.rate_books {
            d.stale = true;
        }
    }

    pub(crate) fn update_rate_mids(&mut self) {
        let Some(d) = &mut self.rate_books else {
            return;
        };
        for (n, b) in d.books.iter().enumerate() {
            if let Some(mid) = b.mid_excluding_bp8(Party::Player) {
                d.last_mid_bp8[n] = mid;
            }
        }
    }

    /// The fair values are computed again if due, then the dealers quote from them.
    pub(crate) fn rate_step(&mut self) {
        let Some(n) = self.rate_books.as_ref().map(|d| d.lines.len()) else {
            return;
        };
        self.refresh_rate_fairs();
        let wide = self.bonds_wide();
        let dealers = self.agents.dealers.iter().take(QUOTING_DEALERS);
        let dealers: Vec<Party> = dealers.map(|d| d.party()).collect();
        for k in 0..n {
            for (j, &who) in dealers.iter().enumerate() {
                self.requote_rate(k, j, who, wide);
            }
        }
    }

    /// The curve of the live ZC marks prices each line, when due; a line it cannot price keeps
    /// its value.
    fn refresh_rate_fairs(&mut self) {
        let t = self.t;
        let due = self
            .rate_books
            .as_ref()
            .is_some_and(|d| d.stale || t.0 - d.fair_t.0 >= FAIR_EVERY_MS);
        if !due {
            return;
        }
        let pillars: Vec<(Tenor, f64)> = self
            .market
            .pillars()
            .iter()
            .map(|t| (*t, self.mark_now_bp(Instrument::HicpZc(*t)) / 1e4))
            .collect();
        let d = self.rate_books.as_mut().expect("rate lines on");
        let curve = InflationCurve::new(d.base, pillars, d.seasonality, d.known.clone());
        let Ok(curve) = curve else { return };
        for (n, line) in d.lines.iter().enumerate() {
            let fair = match line {
                PlatformLine::Fixing(m) => fair_yoy_bp(&curve, *m),
                PlatformLine::Roll(t) => fair_roll_bp(&curve, *t),
                _ => None,
            };
            if let Some(bp) = fair {
                d.fair_bp[n] = bp;
            }
        }
        (d.fair_t, d.stale) = (t, false);
    }

    fn requote_rate(&mut self, n: usize, j: usize, who: Party, wide: bool) {
        let Some(d) = &self.rate_books else { return };
        let at = (d.fair_bp[n], d.width_bp[n], SIZE_MM);
        let wanted = quarter_quotes(at, d.held(who, n), j, wide);
        let (cancel, post) = requotes(&wanted, &d.books[n].orders_of(who));
        for id in cancel {
            let _ = self.cancel_rate(who, id);
        }
        for (side, px, mm) in post {
            // A dealer never crosses its own quote; a refusal leaves the side empty.
            let _ = self.post_rate(who, n, side, px, mm);
        }
    }

    // ---------- orders, anyone's ----------

    fn post_rate(
        &mut self,
        by: Party,
        n: usize,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let order_id = self.next_order_id + 1;
        let order = Order {
            id: order_id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let d = self.rate_books.as_mut().ok_or(NO_FIXINGS)?;
        let (fills, rest) = d.books[n].add(order).map_err(|e| e.to_string())?;
        if rest.is_some() {
            d.owner.insert(order_id, (by, n));
        }
        let line = d.lines[n];
        self.next_order_id = order_id;
        self.emit(Event::RateOrder {
            order_id,
            by,
            line,
            side,
            px,
            size_mm,
        });
        self.record_rate_fills(n, &fills);
        Ok(())
    }

    /// Whether a resting order is on a rate line's book.
    pub(crate) fn is_rate_order(&self, order_id: u64) -> bool {
        self.rate_books
            .as_ref()
            .is_some_and(|d| d.owner.contains_key(&order_id))
    }

    pub(crate) fn cancel_rate(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        let unknown = VenueError::UnknownOrder(order_id);
        let d = self.rate_books.as_mut().ok_or(unknown.clone())?;
        let (owner, n) = *d.owner.get(&order_id).ok_or(unknown)?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        d.books[n].cancel(order_id);
        d.owner.remove(&order_id);
        self.emit(Event::RateCancel { order_id });
        Ok(())
    }

    fn record_rate_fills(&mut self, n: usize, fills: &[Fill]) {
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let d = self.rate_books.as_mut().expect("rate lines on");
            let sign = f.aggressor_side.sign();
            for (who, s) in [(f.aggressor, sign), (f.passive, -sign)] {
                *d.held.entry((who, n)).or_default() += s * f.size_mm;
                *d.paid.entry((who, n)).or_default() += s * f.size_mm * f.px.0;
            }
            if f.aggressor == Party::Player || f.passive == Party::Player {
                d.player_fills = (d.player_fills.0 + 1, d.player_fills.1 + f.size_mm);
            }
            if d.books[n].get(f.passive_order).is_none() {
                d.owner.remove(&f.passive_order);
            }
            let line = d.lines[n];
            self.emit(Event::RateTrade {
                trade_id,
                line,
                aggressor: f.aggressor,
                aggressor_side: f.aggressor_side,
                passive: f.passive,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
            });
        }
    }

    // ---------- the player's ----------

    fn player_rate(&self, line: PlatformLine) -> Result<usize, String> {
        let roll = matches!(line, PlatformLine::Roll(_));
        if !self.has_rate(roll) {
            return Err(if roll { NO_ROLLS } else { NO_FIXINGS }.into());
        }
        let d = self.rate_books.as_ref().expect("rate lines on");
        d.place(line).ok_or_else(|| {
            let same = d
                .lines
                .iter()
                .filter(|l| matches!(l, PlatformLine::Roll(_)) == roll);
            let names: Vec<String> = same.map(|l| l.to_string()).collect();
            let what = if roll { "roll" } else { "fixing" };
            let (first, last) = (&names[0], &names[names.len() - 1]);
            format!("no {what} {line} ({first} to {last})")
        })
    }

    /// Refuses what would take a line beyond its limit, counting the player's resting orders
    /// and platform interests on that side (but the interest `except` replaces); once stopped
    /// out, what would not reduce.
    fn check_rate_order(
        &self,
        n: usize,
        side: Side,
        size_mm: i64,
        except: Option<(u64, PlatformLine)>,
    ) -> Result<(), String> {
        let d = self.rate_books.as_ref().expect("rate lines on");
        let me = Party::Player;
        let now = d.held(me, n);
        let orders = d.books[n].orders_of(me);
        let interests = self.player_interests(except).into_iter();
        let interests = interests.filter(|&(l, s, _)| l == d.lines[n] && s == side);
        let same: i64 = orders
            .iter()
            .filter(|o| o.side == side)
            .map(|o| o.size_mm)
            .chain(interests.map(|(.., mm)| mm))
            .sum();
        let after = now + side.sign() * (size_mm + same);
        if after.abs() > MAX_RATE_MM && after.abs() > now.abs() {
            let line = d.lines[n];
            return Err(format!(
                "{side} {line}: beyond {MAX_RATE_MM}mm (now {now:+}mm)"
            ));
        }
        let reduces = now.signum() == -side.sign() && size_mm + same <= now.abs();
        if self.limits.stopped_out() && !reduces {
            return Err("stopped out: reduce-only".into());
        }
        Ok(())
    }

    fn rate_fat_finger(&self, n: usize, side: Side, px: Bp8, off: (f64, f64)) -> String {
        let d = self.rate_books.as_ref().expect("rate lines on");
        let what = format!("{side} {} at {} bp", d.lines[n], spread_px_text(px));
        fat_finger(&what, off, &format!("{:.2} bp", d.last_mid_bp8[n] / 8.0))
    }

    pub(crate) fn player_rate_post(
        &mut self,
        line: PlatformLine,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let n = self.player_rate(line)?;
        self.check_rate_order(n, side, size_mm, None)?;
        let d = self.rate_books.as_ref().expect("rate lines on");
        let best = d.books[n].best_against(side.opposite(), Party::Player);
        if let Some(off) = through_the_mid(side, px, d.last_mid_bp8[n], best, false) {
            return Err(self.rate_fat_finger(n, side, px, off));
        }
        self.post_rate(Party::Player, n, side, px, size_mm)
    }

    /// Trades a rate line at its best price, unless it is too far from the last mid.
    pub(crate) fn player_rate_aggress(
        &mut self,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let n = self.player_rate(line)?;
        self.check_rate_order(n, side, size_mm, None)?;
        let d = self.rate_books.as_mut().expect("rate lines on");
        let best = d.books[n].best_against(side.opposite(), Party::Player);
        let best = best.ok_or_else(|| VenueError::NoLiquidity.to_string())?;
        let off = best.0 as f64 - d.last_mid_bp8[n];
        if off.abs() > FAT_FINGER_EIGHTHS {
            return Err(self.rate_fat_finger(n, side, best, (off, FAT_FINGER_EIGHTHS)));
        }
        let fills = d.books[n].aggress(Party::Player, side, size_mm, best);
        let fills = fills.map_err(|e| e.to_string())?;
        self.record_rate_fills(n, &fills);
        Ok(())
    }

    // ---------- on the platforms ----------

    /// The rate lines a platform of `kind` lists: the fixings on a fixings platform, the rolls
    /// on a rolls one.
    pub(crate) fn rate_lines(&self, kind: PlatformKind) -> Vec<PlatformLine> {
        let lines = self.rate_books.iter().flat_map(|d| d.lines.iter().copied());
        lines.filter(|l| kind.holds(*l)).collect()
    }

    /// Where a platform freezes a rate line: its mid without the player, else its last, eighths.
    pub fn rate_platform_mid_bp8(&self, line: PlatformLine) -> Option<f64> {
        let d = self.rate_books.as_ref()?;
        Some(d.mid_bp8(d.place(line)?))
    }

    /// Refuses the player's interest in a rate line that its book would refuse.
    pub(crate) fn check_rate_interest(
        &self,
        line: PlatformLine,
        side: Side,
        size_mm: i64,
        platform_id: u64,
    ) -> Result<(), String> {
        let n = self.player_rate(line)?;
        self.check_rate_order(n, side, size_mm, Some((platform_id, line)))
    }

    /// Two interests crossed on a platform in a rate line at its frozen level (the event is out):
    /// booked as a fill of its book.
    pub(crate) fn rate_platform_cross(&mut self, line: PlatformLine, c: &Cross) {
        let Some(n) = self.rate_books.as_ref().and_then(|d| d.place(line)) else {
            return;
        };
        let fill = Fill {
            passive_order: 0,
            passive: c.seller,
            aggressor: c.buyer,
            aggressor_side: Side::Buy,
            px: c.px,
            size_mm: c.size_mm,
        };
        self.record_rate_fills(n, &[fill]);
    }

    /// `who`'s rate lines as it sees them on a platform, if it quotes them.
    pub(crate) fn rate_platform_desk(&self, who: Party) -> Vec<OtherLine> {
        let Some(d) = &self.rate_books else {
            return Vec::new();
        };
        let mut quoting = self.agents.dealers.iter().take(QUOTING_DEALERS);
        if !quoting.any(|x| x.party() == who) {
            return Vec::new();
        }
        let line = |(n, l): (usize, &PlatformLine)| OtherLine {
            line: *l,
            inventory_mm: d.held(who, n),
            own_bp: d.fair_bp[n],
            mid_bp: d.books[n].mid_excluding_bp8(who).map(|m| m / 8.0),
            half_width_bp: d.width_bp[n] / 2.0,
            in_yield: false,
        };
        d.lines.iter().enumerate().map(line).collect()
    }

    /// Ids of the player's resting orders on rate lines.
    pub(crate) fn player_rate_order_ids(&self) -> Vec<u64> {
        let orders = self.player_rate_orders().into_iter();
        orders.map(|(_, o)| o.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ym(s: &str) -> YearMonth {
        s.parse().unwrap()
    }

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    #[test]
    fn golden_fair_yoy_of_a_month() {
        // Base 2025-12 at 100, no seasonality, the 1y ZC at 2%: the expected index of 2026-06
        // is 100 × 1.02^(6/12) = 100.995049; over 2025-06's 99.0, the YoY rate is
        // 100.995049 / 99 − 1 = 2.015201%, 201.5201 bp.
        let fixings = FixingSeries::from_pairs([(ym("2025-06"), 99.0), (ym("2025-12"), 100.0)]);
        let curve = InflationCurve::new(
            ym("2025-12"),
            vec![(ty(1), 0.02)],
            Seasonality::none(),
            fixings,
        )
        .unwrap();
        let bp = fair_yoy_bp(&curve, ym("2026-06")).unwrap();
        assert!((bp - 201.5201).abs() < 1e-3, "{bp}");
        // No year-ago print: no fair value.
        assert!(fair_yoy_bp(&curve, ym("2026-07")).is_none());
    }

    #[test]
    fn golden_rolls_of_two_tenors() {
        // Base 2025-12 at 100 (the only fixing), no seasonality, the 1y ZC at 2% and the 2y at
        // 3%: the log index is linear between pillars, (k/12)·ln 1.02 to 12 months, then
        // ln 1.02 + ((k − 12)/12)·(2 ln 1.03 − ln 1.02) to 24, then (k/12)·ln 1.03 beyond.
        // 1y on 2026-01: exp(L13 − L1) − 1 = exp((10/12) ln 1.02 + (2/12) ln 1.03) − 1
        // = 2.165990%, less 2.000000% on the base: 16.5990 bp.
        // 2y on 2026-01: exp((L25 − L1)/2) − 1 = 3.041879%, less 3%: 4.1879 bp.
        // (40-digit decimal arithmetic, outside this crate.)
        let fixings = FixingSeries::from_pairs([(ym("2025-12"), 100.0)]);
        let curve = InflationCurve::new(
            ym("2025-12"),
            vec![(ty(1), 0.02), (ty(2), 0.03)],
            Seasonality::none(),
            fixings,
        )
        .unwrap();
        let one = fair_roll_bp(&curve, ty(1)).unwrap();
        let two = fair_roll_bp(&curve, ty(2)).unwrap();
        assert!((one - 16.5990).abs() < 1e-3, "{one}");
        assert!((two - 4.1879).abs() < 1e-3, "{two}");
    }

    #[test]
    fn widths_follow_the_horizon_and_the_tenor() {
        assert!((fixing_width_bp(0) - 1.0).abs() < 1e-12);
        assert!((fixing_width_bp(11) - 3.0).abs() < 1e-12);
        assert!((roll_width_bp(ty(10)) - 0.5).abs() < 1e-12);
        assert!((roll_width_bp(ty(30)) - 1.0).abs() < 1e-12);
    }
}
