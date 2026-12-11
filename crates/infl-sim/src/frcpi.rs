//! The FRCPI market (M8, journal header flag `frcpi`): one book per listed FR ZC swap and per
//! listed FR–EA spread on the broker screen, quoted by the dealers with the rule of
//! `infl_agents::fr`.
//!
//! The fair of an FR ZC is the EA screen mark of its tenor plus the latent FR–EA spread (the
//! scenario's opening curve plus one OU factor); the fair of an FR–EA spread is that spread. An
//! FR–EA package lands in the books as two swaps of equal notional: the EA leg at the EA mark
//! rounded to the tick, the FR leg at that plus the spread. A French CPI print (header flag
//! `macro`) adds to the spread what the FR curve takes beyond the EA one
//! (`infl_market::Shock::fr_ea_jump_bp`). No client trades the FR lines and nothing on them moves
//! the latent fair (out of scope). Off, nothing here exists and nothing is
//! drawn: every stream is the one of before.

use std::collections::BTreeMap;

use infl_agents::OtherLine;
use infl_agents::fr::{
    FR_EA_WIDTH, FR_REFILL_MS, FR_ZC_WIDTH, fr_phase, fr_quote, fr_view_offsets,
};
use infl_agents::params::{REQUOTE_TOLERANCE_EIGHTHS, idb_width_bp};
use infl_core::MacroPrint;
use infl_core::{Bp8, Command, Event, Instrument, Party, PlatformLine, Side, SimTime, Tenor};
use infl_curves::{FixingSeries, SpreadCurve};
use infl_market::{FrSpreadFactor, MarketDataSource, ReadAcross};
use infl_risk::{Book, TradeRecord, TradeRole, TradeVenue};
use infl_scenario::Scenario;
use infl_scenario::frcpi::FrcpiSpec;
use infl_venue::{Cross, Fill, Order, OrderBook, VenueError};

use crate::{FAT_FINGER_EIGHTHS, Sim, fat_finger, through_the_mid};

/// A dealer keeps this far from the other dealers' best price on the other side, eighths: a
/// quarter of a bp (placeholder awaiting the desk).
const FR_GAP_EIGHTHS: i64 = 2;

/// The FR lines of a session.
#[derive(Clone, Debug)]
pub(crate) struct FrMarket {
    lines: Vec<FrLine>,
    factor: FrSpreadFactor,
    /// The day's prints read in order, for the French CPI jumps.
    read_across: ReadAcross,
    dealers: Vec<FrDealer>,
    /// Resting orders: owner and line.
    owner: BTreeMap<u64, (Party, usize)>,
}

#[derive(Clone, Debug)]
struct FrLine {
    instr: Instrument,
    /// Pillar of the EA swap of the same tenor.
    ea_pillar: usize,
    /// Opening FR–EA spread of the tenor, bp.
    open_spread_bp: f64,
    /// What the French CPI prints out added to the spread of the tenor, bp.
    print_bp: f64,
    /// EUR/bp per mm of the FR swap of the tenor.
    pv01: f64,
    book: OrderBook,
    /// Last two-sided mid of the others at the end of a step, eighths (the opening level until
    /// there is one).
    last_mid_bp8: f64,
    last_touch: Option<(Bp8, Bp8)>,
    /// A print came out and no such mid has been seen since.
    unseen_since_print: bool,
}

/// A dealer on the FR lines: its own view, its inventory and its orders, line by line.
#[derive(Clone, Debug)]
struct FrDealer {
    who: Party,
    view_bp: Vec<f64>,
    /// Per line, EUR mm (+ = long FR: a package bought is long its FR leg).
    inventory_mm: Vec<i64>,
    /// Id and price of its order per line and side; the size left is the book's.
    resting: BTreeMap<(usize, Side), (u64, Bp8)>,
    refill_at: BTreeMap<(usize, Side), SimTime>,
}

/// Marks just before an order matches: of the line, and of the EA leg for a package.
#[derive(Clone, Copy, Debug)]
struct FrPre {
    fr_mid_bp: f64,
    fr_fair_bp: f64,
    ea_mid_bp: f64,
    ea_fair_bp: f64,
    order_seq: u64,
}

/// The (FR, EA) leg prices of a package done at `px`: the EA leg at the EA mark to the tick, the
/// FR one at that plus the spread; none for an FR swap.
fn fr_legs(instr: Instrument, pre: FrPre, px: Bp8) -> Option<(Bp8, Bp8)> {
    instr.is_package().then(|| {
        let ea = Bp8((pre.ea_mid_bp * 8.0).round() as i64);
        (Bp8(ea.0 + px.0), ea)
    })
}

impl<S: MarketDataSource> Sim<S> {
    /// The FRCPI market of `spec`, FR swaps priced on the FRCPIxT `fr_fixings`, or none (the
    /// default). To be called before the session starts.
    pub fn with_frcpi(
        mut self,
        spec: &FrcpiSpec,
        scenario: &Scenario,
        fr_fixings: &FixingSeries,
    ) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        let years = |t: Tenor| f64::from(t.n_years());
        let points = spec.spread_bp.iter().map(|(t, bp)| (years(*t), *bp));
        let spread = SpreadCurve::new(points.collect()).map_err(|e| e.to_string())?;
        let fr_open: Vec<(Tenor, f64)> = scenario
            .inflation_open
            .iter()
            .map(|(t, r)| (*t, r + spread.at(years(*t)) / 1e4))
            .collect();
        let table = self
            .book
            .pv01_table()
            .clone()
            .with_fr_curves(
                scenario.date,
                &fr_open,
                &scenario.discount_open,
                fr_fixings,
                10,
            )
            .map_err(|e| format!("FR PV01 table: {e}"))?;
        let mut lines = Vec::new();
        for t in &spec.listed {
            let ea_pillar = self
                .pillar_of(Instrument::HicpZc(*t))
                .ok_or_else(|| format!("FR line {t}: no EA pillar of that tenor"))?;
            let s = spread.at(years(*t));
            let pv01 = table.of(Instrument::FrZc(*t));
            let ea_mid = self.last_mid_bp8[ea_pillar];
            for (instr, mid) in [
                (Instrument::FrZc(*t), ea_mid + 8.0 * s),
                (Instrument::FrEa(*t), 8.0 * s),
            ] {
                lines.push(FrLine {
                    instr,
                    ea_pillar,
                    open_spread_bp: s,
                    print_bp: 0.0,
                    pv01,
                    book: OrderBook::default(),
                    last_mid_bp8: mid,
                    last_touch: None,
                    unseen_since_print: false,
                });
            }
        }
        let seed = self.cfg.seed;
        let dealers = self
            .agents
            .dealers
            .iter()
            .map(|d| FrDealer {
                who: d.party(),
                view_bp: fr_view_offsets(seed, d.party(), lines.len()),
                inventory_mm: vec![0; lines.len()],
                resting: BTreeMap::new(),
                refill_at: BTreeMap::new(),
            })
            .collect();
        // The banks' books were made before (`with_banks`): they price the FR legs too.
        for book in self.bank_books.values_mut() {
            *book = Book::new(table.clone());
        }
        self.book = Book::new(table);
        self.fr = Some(FrMarket {
            lines,
            factor: FrSpreadFactor::new(
                seed,
                spec.half_life_days,
                spec.vol_bp_per_sqrt_day,
                self.cfg.start,
            ),
            read_across: ReadAcross::default(),
            dealers,
            owner: BTreeMap::new(),
        });
        Ok(self)
    }

    // ---------- read access ----------

    /// The session has the FRCPI market.
    pub fn frcpi(&self) -> bool {
        self.fr.is_some()
    }

    /// The listed FR lines, each tenor's FR ZC then its FR–EA spread; none if they are off.
    pub fn fr_lines(&self) -> Vec<Instrument> {
        let lines = self.fr.iter().flat_map(|fr| fr.lines.iter());
        lines.map(|l| l.instr).collect()
    }

    /// The broker's book of an FR line.
    pub fn fr_book(&self, instr: Instrument) -> Option<&OrderBook> {
        let k = self.fr_line(instr)?;
        self.fr.as_ref().map(|fr| &fr.lines[k].book)
    }

    /// Mid of an FR line in bp, of the others' orders when there are both sides, else the last
    /// one at the end of a step, else the opening level. It marks the FR swaps.
    pub fn fr_mid_bp(&self, instr: Instrument) -> Option<f64> {
        self.fr_line(instr).map(|k| self.fr_mark(k))
    }

    /// The latent FR–EA spread factor, bp (debrief and tests: the desk never sees it).
    pub fn fr_spread_factor_bp(&self) -> Option<f64> {
        self.fr.as_ref().map(|fr| fr.factor.bp())
    }

    /// The player's resting FR orders, line by line.
    pub fn player_fr_orders(&self) -> Vec<(Instrument, Order)> {
        let lines = self.fr.iter().flat_map(|fr| fr.lines.iter());
        lines
            .flat_map(|l| {
                let orders = l.book.orders_of(Party::Player).into_iter();
                orders.map(|o| (l.instr, o))
            })
            .collect()
    }

    fn fr_line(&self, instr: Instrument) -> Option<usize> {
        let fr = self.fr.as_ref()?;
        fr.lines.iter().position(|l| l.instr == instr)
    }

    fn fr(&self) -> &FrMarket {
        self.fr.as_ref().expect("the FRCPI market is on")
    }

    fn fr_mut(&mut self) -> &mut FrMarket {
        self.fr.as_mut().expect("the FRCPI market is on")
    }

    pub(crate) fn fr_mark(&self, k: usize) -> f64 {
        self.fr_mark_without(k, Party::Player)
    }

    /// [`Sim::fr_mark`] without `who`'s orders.
    fn fr_mark_without(&self, k: usize, who: Party) -> f64 {
        let l = &self.fr().lines[k];
        l.book.mid_excluding_bp8(who).unwrap_or(l.last_mid_bp8) / 8.0
    }

    /// `who`'s view of the others' best price on `side` of an FR line, as [`Sim::touch_bp`] is
    /// the player's on the outrights.
    fn fr_touch(&self, k: usize, side: Side, who: Party) -> f64 {
        let l = &self.fr().lines[k];
        // The last touch is the player's view (it leaves out only the player's orders): anyone
        // else takes the side asked of the others, if there is one.
        let last = match who {
            Party::Player => l.last_touch,
            _ => l.book.best_against(side, who).map(|px| (px, px)),
        };
        match l.book.touch_excluding(who).or(last) {
            Some((bid, _)) if side == Side::Buy => bid.as_bp(),
            Some((_, offer)) => offer.as_bp(),
            None => {
                let half = FR_ZC_WIDTH * idb_width_bp(l.instr.tenor().n_years()) / 2.0;
                self.fr_mark_without(k, who) - side.sign() as f64 * half
            }
        }
    }

    /// The mark of an FR swap without `who`'s orders; none for the other instruments.
    pub(crate) fn fr_mark_of(&self, instr: Instrument, who: Party) -> Option<f64> {
        let k = self.fr_line(instr)?;
        Some(self.fr_mark_without(k, who))
    }

    /// `who`'s touch of the FR swap of a tenor.
    pub(crate) fn fr_touch_of(&self, t: Tenor, side: Side, who: Party) -> f64 {
        self.fr_touch(self.fr_zc_line(t), side, who)
    }

    /// The fair of a line now, bp: the latent FR–EA spread, plus the EA mark for an FR ZC.
    fn fr_fair(&self, k: usize) -> f64 {
        let fr = self.fr();
        let l = &fr.lines[k];
        let spread = l.open_spread_bp + fr.factor.bp() + l.print_bp;
        match l.instr {
            Instrument::FrZc(t) => self.ea_mark(t) + spread,
            _ => spread,
        }
    }

    fn ea_mark(&self, t: Tenor) -> f64 {
        self.mark_now_bp(Instrument::HicpZc(t))
    }

    /// The line of the FR swap of a tenor.
    fn fr_zc_line(&self, t: Tenor) -> usize {
        self.fr_line(Instrument::FrZc(t))
            .expect("every listed tenor has its FR ZC line")
    }

    // ---------- clock ----------

    pub(crate) fn fr_clock(&mut self) {
        let t = self.t;
        if let Some(fr) = &mut self.fr {
            fr.factor.step(t);
        }
    }

    pub(crate) fn fr_after_a_print(&mut self, p: &MacroPrint) {
        if let Some(fr) = &mut self.fr {
            let shock = fr.read_across.take(self.market.params(), p);
            for l in &mut fr.lines {
                l.unseen_since_print = true;
                let tau = f64::from(l.instr.tenor().n_years());
                l.print_bp += shock.fr_ea_jump_bp(self.market.params(), tau);
            }
        }
    }

    pub(crate) fn update_fr_mids(&mut self) {
        if let Some(fr) = &mut self.fr {
            for l in &mut fr.lines {
                if let Some(mid) = l.book.mid_excluding_bp8(Party::Player) {
                    l.last_mid_bp8 = mid;
                    l.last_touch = l.book.touch_excluding(Party::Player);
                    l.unseen_since_print = false;
                }
            }
        }
    }

    /// The dealers requote the FR lines, each in turn, line by line.
    pub(crate) fn fr_step(&mut self) {
        let Some(fr) = &self.fr else {
            return;
        };
        let phase = fr_phase(self.t, &self.prints);
        let n = fr.lines.len();
        for d in 0..fr.dealers.len() {
            for k in 0..n {
                let fair = self.fr_fair(k);
                let (who, target, resting, refill) = {
                    let fr = self.fr();
                    let (dealer, line) = (&fr.dealers[d], &fr.lines[k]);
                    let view = fair + dealer.view_bp[k];
                    // Its FR inventory of the tenor: the outright and the FR legs of packages.
                    let tenor = line.instr.tenor();
                    let lines = fr.lines.iter().zip(&dealer.inventory_mm);
                    let same = lines.filter(|(l, _)| l.instr.tenor() == tenor);
                    let inv = same.map(|(_, mm)| mm).sum();
                    // What it has open on the tenor's other lines, served before its next turn.
                    let open = |s: Side| -> i64 {
                        let others = fr.lines.iter().enumerate();
                        let others = others.filter(|(j, l)| *j != k && l.instr.tenor() == tenor);
                        others
                            .filter_map(|(j, l)| {
                                let (id, _) = dealer.resting.get(&(j, s))?;
                                l.book.get(*id)
                            })
                            .map(|o| o.size_mm)
                            .sum()
                    };
                    let open = (open(Side::Buy), open(Side::Sell));
                    let q = fr_quote(line.instr, view, inv, line.pv01, open, phase);
                    // Never through, nor within a quarter of a bp of, the other dealers' best:
                    // a dealer sees their prices. The player's it may trade against.
                    let dealers = |p: Party| p != dealer.who && p != Party::Player;
                    let (their_bid, their_offer) = (
                        line.book.best_where(Side::Buy, dealers),
                        line.book.best_where(Side::Sell, dealers),
                    );
                    let bid = q.bid.map(|(px, mm)| match their_offer {
                        Some(o) => (Bp8(px.0.min(o.0 - FR_GAP_EIGHTHS)), mm),
                        None => (px, mm),
                    });
                    let offer = q.offer.map(|(px, mm)| match their_bid {
                        Some(b) => (Bp8(px.0.max(b.0 + FR_GAP_EIGHTHS)), mm),
                        None => (px, mm),
                    });
                    let sides = [(Side::Buy, bid), (Side::Sell, offer)];
                    let resting = sides.map(|(s, _)| {
                        let left = |id| line.book.get(id).map_or(0, |o| o.size_mm);
                        let order = dealer.resting.get(&(k, s));
                        order.map(|&(id, px)| (id, px, left(id)))
                    });
                    let refill = sides
                        .map(|(s, _)| dealer.refill_at.get(&(k, s)).is_some_and(|at| *at > self.t));
                    (dealer.who, sides, resting, refill)
                };
                for (j, (side, want)) in target.into_iter().enumerate() {
                    self.fr_requote(d, k, who, side, want, resting[j], refill[j]);
                }
            }
        }
    }

    /// One side of one line of one dealer.
    #[allow(clippy::too_many_arguments)]
    fn fr_requote(
        &mut self,
        d: usize,
        k: usize,
        who: Party,
        side: Side,
        want: Option<(Bp8, i64)>,
        // Id, price and size left of its order on that side.
        resting: Option<(u64, Bp8, i64)>,
        refilling: bool,
    ) {
        match (want, resting) {
            (None, Some((id, _, _))) => {
                let _ = self.fr_cancel(who, id);
            }
            (None, None) => {}
            // A side that traded waits, as it is.
            (Some(_), _) if refilling => {}
            (Some((px, size)), Some((id, old, old_size))) => {
                let near = (px.0 - old.0).abs() <= REQUOTE_TOLERANCE_EIGHTHS;
                if near && size == old_size {
                    return;
                }
                let _ = self.fr_cancel(who, id);
                self.fr_dealer_post(d, k, who, side, px, size);
            }
            (Some((px, size)), None) => self.fr_dealer_post(d, k, who, side, px, size),
        }
    }

    fn fr_dealer_post(&mut self, d: usize, k: usize, who: Party, side: Side, px: Bp8, size: i64) {
        if let Ok((id, true)) = self.fr_post(who, k, side, px, size) {
            let dealer = &mut self.fr_mut().dealers[d];
            dealer.resting.insert((k, side), (id, px));
        }
    }

    // ---------- orders, anyone's ----------

    /// Whether an order id is on an FR line.
    pub(crate) fn fr_owns(&self, order_id: u64) -> bool {
        self.fr
            .as_ref()
            .is_some_and(|fr| fr.owner.contains_key(&order_id))
    }

    fn fr_pre(&self, k: usize) -> FrPre {
        let l = &self.fr().lines[k];
        let t = l.instr.tenor();
        let zc = self.fr_zc_line(t);
        FrPre {
            fr_mid_bp: self.fr_mark(zc),
            fr_fair_bp: self.fr_fair(zc),
            ea_mid_bp: self.ea_mark(t),
            ea_fair_bp: self.fair_bp(l.ea_pillar),
            order_seq: self.seq,
        }
    }

    /// Posts an order; returns its id and whether some of it rests.
    fn fr_post(
        &mut self,
        by: Party,
        k: usize,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(u64, bool), VenueError> {
        let id = self.next_order_id + 1;
        let order = Order {
            id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let pre = self.fr_pre(k);
        let (fills, rest) = self.fr_mut().lines[k].book.add(order)?;
        self.next_order_id = id;
        let instr = self.fr().lines[k].instr;
        self.emit(Event::FrOrder {
            order_id: id,
            by,
            instr,
            side,
            px,
            size_mm,
        });
        self.fr_record_fills(k, pre, &fills);
        let rests = rest.is_some();
        if rests {
            self.fr_mut().owner.insert(id, (by, k));
        }
        Ok((id, rests))
    }

    pub(crate) fn fr_cancel(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        let fr = self.fr_mut();
        let (owner, k) = *fr
            .owner
            .get(&order_id)
            .ok_or(VenueError::UnknownOrder(order_id))?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        fr.lines[k].book.cancel(order_id);
        fr.owner.remove(&order_id);
        for dealer in fr.dealers.iter_mut().filter(|d| d.who == by) {
            dealer.resting.retain(|_, (id, _)| *id != order_id);
        }
        self.emit(Event::FrCancel { order_id });
        Ok(())
    }

    fn fr_aggress(
        &mut self,
        by: Party,
        k: usize,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    ) -> Result<(), VenueError> {
        let pre = self.fr_pre(k);
        let fills = self.fr_mut().lines[k]
            .book
            .aggress(by, side, size_mm, limit)?;
        self.fr_record_fills(k, pre, &fills);
        Ok(())
    }

    /// `who`'s FR lines as it sees them on a platform: its inventory and view, the screen's mid
    /// without its orders, half the usual width; none if it is not on them.
    pub(crate) fn fr_platform_desk(&self, who: Party) -> Vec<OtherLine> {
        let Some(fr) = &self.fr else {
            return Vec::new();
        };
        let Some(d) = fr.dealers.iter().find(|d| d.who == who) else {
            return Vec::new();
        };
        let line = |(k, l): (usize, &FrLine)| {
            let mult = match l.instr {
                Instrument::FrEa(_) => FR_EA_WIDTH,
                _ => FR_ZC_WIDTH,
            };
            OtherLine {
                line: PlatformLine::Outright(l.instr),
                inventory_mm: d.inventory_mm[k],
                own_bp: self.fr_fair(k) + d.view_bp[k],
                mid_bp: l.book.mid_excluding_bp8(who).map(|m| m / 8.0),
                half_width_bp: mult * idb_width_bp(l.instr.tenor().n_years()) / 2.0,
                in_yield: false,
            }
        };
        fr.lines.iter().enumerate().map(line).collect()
    }

    /// Two interests crossed on a platform in an FR line, at its frozen mid (the event is out):
    /// the dealers' inventories, and the trades booked as on the screen, as an auction's.
    pub(crate) fn fr_platform_cross(&mut self, instr: Instrument, trade_id: u64, c: &Cross) {
        let Some(k) = self.fr_line(instr) else {
            return;
        };
        let pre = self.fr_pre(k);
        let legs = fr_legs(instr, pre, c.px);
        for (who, side) in [(c.buyer, Side::Buy), (c.seller, Side::Sell)] {
            for dealer in self.fr_mut().dealers.iter_mut().filter(|d| d.who == who) {
                dealer.inventory_mm[k] += side.sign() * c.size_mm;
            }
        }
        let fill = Fill {
            passive_order: 0,
            passive: c.seller,
            aggressor: c.buyer,
            aggressor_side: Side::Buy,
            px: c.px,
            size_mm: c.size_mm,
        };
        let venue = TradeVenue::Auction(trade_id);
        for (who, other, side) in [
            (c.buyer, c.seller, Side::Buy),
            (c.seller, c.buyer, Side::Sell),
        ] {
            let role = TradeRole::Auction;
            self.fr_book_trades(
                who, instr, trade_id, other, side, role, venue, &fill, legs, pre,
            );
        }
    }

    /// Records the fills of one order on line `k`: the event, the dealers' inventories, the
    /// player's trades.
    fn fr_record_fills(&mut self, k: usize, pre: FrPre, fills: &[Fill]) {
        let instr = self.fr().lines[k].instr;
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let legs = fr_legs(instr, pre, f.px);
            self.emit(Event::FrTrade {
                trade_id,
                instr,
                aggressor: f.aggressor,
                aggressor_side: f.aggressor_side,
                passive: f.passive,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
                legs,
            });
            let t = self.t;
            let gone = self.fr().lines[k].book.get(f.passive_order).is_none();
            let fr = self.fr_mut();
            if gone {
                fr.owner.remove(&f.passive_order);
            }
            let passive_side = f.aggressor_side.opposite();
            for (who, side) in [(f.aggressor, f.aggressor_side), (f.passive, passive_side)] {
                for dealer in fr.dealers.iter_mut().filter(|d| d.who == who) {
                    dealer.inventory_mm[k] += side.sign() * f.size_mm;
                    if who == f.passive {
                        dealer.refill_at.insert((k, side), t.plus(FR_REFILL_MS));
                        if gone {
                            dealer.resting.remove(&(k, side));
                        }
                    }
                }
            }
            let roles = match instr {
                Instrument::FrEa(_) => [TradeRole::SpreadAggressive, TradeRole::SpreadPassive],
                _ => [TradeRole::IdbAggressive, TradeRole::IdbPassive],
            };
            for (who, other, side, role) in [
                (f.aggressor, f.passive, f.aggressor_side, roles[0]),
                (f.passive, f.aggressor, passive_side, roles[1]),
            ] {
                let venue = TradeVenue::Idb(trade_id);
                self.fr_book_trades(who, instr, trade_id, other, side, role, venue, f, legs, pre);
            }
        }
    }

    /// The trades of one side of a fill, to the player's book or to the dealer's bank's: the FR
    /// swap at `venue`, or the two legs of a package.
    #[allow(clippy::too_many_arguments)]
    fn fr_book_trades(
        &mut self,
        who: Party,
        instr: Instrument,
        trade_id: u64,
        other: Party,
        side: Side,
        role: TradeRole,
        venue: TradeVenue,
        f: &Fill,
        legs: Option<(Bp8, Bp8)>,
        pre: FrPre,
    ) {
        let t = instr.tenor();
        let record = |instr, side, px, venue, mid_bp, fair_bp| TradeRecord {
            t: self.t,
            instr,
            side,
            px,
            size_mm: f.size_mm,
            counterparty: other,
            venue,
            role,
            mid_bp,
            fair_bp,
            mid_is_fair: false,
            order_seq: pre.order_seq,
            impact_dv01: 0.0,
        };
        let trades = match legs {
            None => vec![record(
                instr,
                side,
                f.px,
                venue,
                pre.fr_mid_bp,
                pre.fr_fair_bp,
            )],
            Some((fr_px, ea_px)) => {
                let venue = TradeVenue::Spread(trade_id);
                vec![
                    record(
                        Instrument::FrZc(t),
                        side,
                        fr_px,
                        venue,
                        pre.fr_mid_bp,
                        pre.fr_fair_bp,
                    ),
                    record(
                        Instrument::HicpZc(t),
                        side.opposite(),
                        ea_px,
                        venue,
                        pre.ea_mid_bp,
                        pre.ea_fair_bp,
                    ),
                ]
            }
        };
        for trade in trades {
            self.record_trade(who, trade);
        }
    }

    // ---------- the player ----------

    /// A player command on an FR line, or one that cannot carry it; none for the others.
    pub(crate) fn fr_command(&mut self, cmd: &Command) -> Option<Result<(), String>> {
        let not_here = |instr: Instrument| Err(format!("{instr}: only the screen has FR lines"));
        Some(match *cmd {
            Command::Post {
                instr,
                side,
                px,
                size_mm,
            } if !instr.is_hicp() => self.player_fr_post(instr, &[(side, px)], size_mm),
            Command::TwoWay {
                instr,
                bid,
                offer,
                size_mm,
            } if !instr.is_hicp() => {
                self.player_fr_post(instr, &[(Side::Buy, bid), (Side::Sell, offer)], size_mm)
            }
            Command::Aggress {
                instr,
                side,
                size_mm,
            } if !instr.is_hicp() => self.player_fr_aggress(instr, side, size_mm),
            Command::QuoteRfq { .. } => return None,
            // The platforms list the FR lines.
            Command::Interest { .. } | Command::PullInterest { .. } if self.platforms.on => {
                return None;
            }
            Command::Interest { instr, .. }
            | Command::Axe { instr, .. }
            | Command::Show { instr, .. }
            | Command::AskColour { instr, .. }
                if !instr.is_hicp() =>
            {
                not_here(instr)
            }
            Command::PullInterest { instr: Some(instr) } if !instr.is_hicp() => not_here(instr),
            _ => return None,
        })
    }

    fn player_fr_line(&self, instr: Instrument) -> Result<usize, String> {
        if self.fr.is_none() {
            return Err(format!("{instr}: no FRCPI market in this session"));
        }
        self.fr_line(instr).ok_or_else(|| {
            let listed: Vec<String> = self.fr_lines().iter().map(|i| i.to_string()).collect();
            format!("{instr} is not a listed FR line ({})", listed.join(", "))
        })
    }

    /// Refuses, once stopped out, what could trade past flat; a package, always.
    fn fr_reduce_only(&self, instr: Instrument, side: Side, size_mm: i64) -> Result<(), String> {
        if !self.limits.stopped_out() {
            return Ok(());
        }
        if instr.is_package() {
            return Err("stopped out: reduce-only".into());
        }
        let pending: i64 = self
            .player_fr_orders()
            .iter()
            .filter(|(i, o)| *i == instr && o.side == side)
            .map(|(_, o)| o.size_mm)
            .sum();
        self.reduce_only(instr, side, size_mm, pending)
    }

    fn player_fr_post(
        &mut self,
        instr: Instrument,
        quotes: &[(Side, Bp8)],
        size_mm: i64,
    ) -> Result<(), String> {
        let e = |x: VenueError| x.to_string();
        let k = self.player_fr_line(instr)?;
        if quotes.len() > 1 && self.limits.stopped_out() {
            return Err("stopped out: reduce-only".into());
        }
        for (side, px) in quotes {
            self.fr_reduce_only(instr, *side, size_mm)?;
            let l = &self.fr().lines[k];
            let best = l.book.best_against(side.opposite(), Party::Player);
            if let Some(off) =
                through_the_mid(*side, *px, l.last_mid_bp8, best, l.unseen_since_print)
            {
                let mid = format!("{:.4} bp", l.last_mid_bp8 / 8.0);
                return Err(fat_finger(&format!("{side} {instr} at {px} bp"), off, &mid));
            }
        }
        // Both sides or none.
        if let [_, (Side::Sell, offer)] = quotes
            && self.fr().lines[k]
                .book
                .crosses_own(Party::Player, Side::Sell, *offer)
        {
            return Err(e(VenueError::SelfCross));
        }
        for (side, px) in quotes {
            self.fr_post(Party::Player, k, *side, *px, size_mm)
                .map_err(e)?;
        }
        Ok(())
    }

    fn player_fr_aggress(
        &mut self,
        instr: Instrument,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let e = |x: VenueError| x.to_string();
        let k = self.player_fr_line(instr)?;
        self.fr_reduce_only(instr, side, size_mm)?;
        let l = &self.fr().lines[k];
        let best = l
            .book
            .best_against(side.opposite(), Party::Player)
            .ok_or_else(|| e(VenueError::NoLiquidity))?;
        let off = best.0 as f64 - l.last_mid_bp8;
        if off.abs() > FAT_FINGER_EIGHTHS {
            let mid = format!("{:.4} bp", l.last_mid_bp8 / 8.0);
            let off = (off, FAT_FINGER_EIGHTHS);
            return Err(fat_finger(
                &format!("{side} {instr} at {best} bp"),
                off,
                &mid,
            ));
        }
        self.fr_aggress(Party::Player, k, side, size_mm, best)
            .map_err(e)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use infl_data::ReplaySource;

    use super::*;
    use crate::Inputs;

    fn open(seed: u64) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (dir, fixings) = (
            root.join("scenarios"),
            root.join("data/fixings/hicpxt_ea_i15.csv"),
        );
        let fr = root.join("data/fixings/frcpixt_fr_i15.csv");
        let inputs = Inputs::load(&dir, "2026-03-03", &fixings).unwrap();
        let inputs = inputs.with_frcpi(&dir, &fr, true).unwrap();
        let mut sim = inputs.session(Some(seed), true).unwrap().2;
        sim.run_until(SimTime::from_hms(9, 30, 0), false);
        sim
    }

    /// A dealer alone at the best bid of a line whose offers are gone: what it would sell at
    /// on the way out is the others' best bid, never its own.
    #[test]
    fn a_dealers_touch_on_a_one_sided_line_is_the_others() {
        let mut sim = open(42);
        let n = sim.fr().lines.len();
        let (k, who, theirs) = (0..n)
            .find_map(|k| {
                let book = &sim.fr().lines[k].book;
                let best = book.orders(Side::Buy).next()?;
                let theirs = book.best_against(Side::Buy, best.owner)?;
                (theirs < best.px).then_some((k, best.owner, theirs))
            })
            .expect("a line with a dealer alone at the best bid");
        let l = &sim.fr().lines[k];
        assert_eq!(l.last_touch, l.book.touch_excluding(Party::Player));
        let offers: Vec<(Party, u64)> =
            l.book.orders(Side::Sell).map(|o| (o.owner, o.id)).collect();
        for (owner, id) in offers {
            sim.fr_cancel(owner, id).unwrap();
        }
        assert_eq!(sim.fr_touch(k, Side::Buy, who), theirs.as_bp());
    }
}
