//! ZC spreads on the broker screen: one order book per listed spread, packages of two legs.
//! Conventions: `infl_core::spread`; design: reference/assumptions.md.
//!
//! A package lands in the books as two outright trades. Its legs never touch the outright
//! books, and move the fair like outright trades, leg by leg and once.

use infl_agents::{MarketView, SpreadSeen};
use infl_core::{
    Bp8, Event, Instrument, Party, Side, SpreadId, leg_prices, spread_legs, spread_px_text,
};
use infl_market::MarketDataSource;
use infl_risk::{TradeRole, TradeVenue};
use infl_venue::{Fill, Order, OrderBook, VenueError};

use crate::{FAT_FINGER_EIGHTHS, Leg, PreTrade, Sim, fat_finger, through_the_mid};

/// One listed spread.
#[derive(Clone, Debug)]
pub(crate) struct SpreadMarket {
    id: SpreadId,
    /// Pillars of the (short, long) legs.
    legs: [usize; 2],
    book: OrderBook,
    /// Last two-sided mid without the player's orders at the end of a step, eighths of a bp
    /// (the difference of the opening levels until there is one).
    last_mid_bp8: f64,
    /// A print came out and no such mid has been seen since.
    unseen_since_print: bool,
}

impl SpreadMarket {
    pub(crate) fn book(&self) -> &OrderBook {
        &self.book
    }

    pub(crate) fn id(&self) -> SpreadId {
        self.id
    }
}

/// The legs of a spread order's fills, EUR mm: (short, long).
type LegSizes = (i64, i64);

impl<S: MarketDataSource> Sim<S> {
    /// The broker quotes ZC spreads, or not (the default). To be called before the session
    /// starts.
    pub fn with_spreads(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.cfg.spreads = on;
        self.spreads = SpreadId::listed()
            .into_iter()
            .filter(|_| on)
            .filter_map(|id| {
                let legs = [
                    self.pillar_of(id.short_leg())?,
                    self.pillar_of(id.long_leg())?,
                ];
                Some(SpreadMarket {
                    id,
                    legs,
                    book: OrderBook::default(),
                    last_mid_bp8: self.last_mid_bp8[legs[1]] - self.last_mid_bp8[legs[0]],
                    unseen_since_print: false,
                })
            })
            .collect();
        self
    }

    // ---------- read access ----------

    /// The listed spreads, in order; none if they are off.
    pub fn spreads(&self) -> Vec<SpreadId> {
        self.spreads.iter().map(|s| s.id).collect()
    }

    /// The broker's book of a listed spread: tops and depth.
    pub fn spread_book(&self, spread: SpreadId) -> Option<&OrderBook> {
        self.spread(spread).map(|s| &s.book)
    }

    /// The player's resting spread orders, by spread, bids then offers.
    pub fn player_spread_orders(&self) -> Vec<(SpreadId, Order)> {
        self.spreads
            .iter()
            .flat_map(|s| {
                let orders = s.book.orders_of(Party::Player).into_iter();
                orders.map(|o| (s.id, o))
            })
            .collect()
    }

    /// Mid of a listed spread in bp, like [`Sim::mark_bp`]: of the others' orders when there
    /// are both sides, else the last one at the end of a step, else the difference of the
    /// opening levels. It is for display and the fat-finger bound: the book is marked at the
    /// mids of the legs.
    pub fn spread_mid_bp(&self, spread: SpreadId) -> Option<f64> {
        let s = self.spread(spread)?;
        let mid = s.book.mid_excluding_bp8(Party::Player);
        Some(mid.unwrap_or(s.last_mid_bp8) / 8.0)
    }

    /// Bid and offer of a spread implied by the outright orders of those `counted`: buy at the
    /// long leg's offer less the short leg's bid, sell at the long leg's bid less the short
    /// leg's offer.
    pub fn implied_spread(
        &self,
        spread: SpreadId,
        counted: impl Fn(Party) -> bool,
    ) -> (Option<Bp8>, Option<Bp8>) {
        let best = |instr, side| {
            let i = self.pillar_of(instr)?;
            self.books[i].best_where(side, &counted)
        };
        let implied = |side: Side| {
            let long = best(spread.long_leg(), side)?;
            let short = best(spread.short_leg(), side.opposite())?;
            Some(Bp8(long.0 - short.0))
        };
        (implied(Side::Buy), implied(Side::Sell))
    }

    fn spread(&self, spread: SpreadId) -> Option<&SpreadMarket> {
        self.spreads.iter().find(|s| s.id == spread)
    }

    fn spread_index(&self, spread: SpreadId) -> Result<usize, String> {
        if self.spreads.is_empty() {
            return Err("no spreads in this session".into());
        }
        let found = self.spreads.iter().position(|s| s.id == spread);
        found.ok_or_else(|| {
            let listed: Vec<String> = self.spreads.iter().map(|s| s.id.to_string()).collect();
            format!("{spread} is not a listed spread ({})", listed.join(", "))
        })
    }

    // ---------- clock ----------

    pub(crate) fn spreads_after_a_print(&mut self) {
        for s in &mut self.spreads {
            s.unseen_since_print = true;
        }
    }

    pub(crate) fn update_spread_mids(&mut self) {
        for s in &mut self.spreads {
            if let Some(mid) = s.book.mid_excluding_bp8(Party::Player) {
                s.last_mid_bp8 = mid;
                s.unseen_since_print = false;
            }
        }
    }

    /// The dealers act on the spreads, each on the screens as they are then.
    pub(crate) fn spread_step(&mut self) {
        if self.spreads.is_empty() {
            return;
        }
        let dealers: Vec<Party> = self.agents.dealers.iter().map(|d| d.party()).collect();
        for who in dealers {
            let seen = self.spreads_seen(who);
            let (fair, best) = self.view_parts();
            let (lines, spreads) = (self.seen_lines(), self.spreads());
            let view = MarketView {
                t: self.t,
                pillars: self.market.pillars(),
                fair_bp: &fair,
                open_bp: &self.open_bp,
                best: &best,
                pv01: &self.pv01,
                brent: self.market.brent(),
                auction: self.auction_seen(&lines),
                spreads: &spreads,
            };
            let actions = self.agents.on_spreads(who, &view, &seen);
            self.apply_agent_actions(actions);
        }
    }

    /// The listed spreads as `who` sees them.
    fn spreads_seen(&self, who: Party) -> Vec<SpreadSeen> {
        let seen = |s: &SpreadMarket| SpreadSeen {
            id: s.id,
            legs: s.legs,
            implied: self.implied_spread(s.id, |p| p != who),
            hedge: self.implied_spread(s.id, |p| p != who && p != Party::Player),
            best: (
                s.book.best_against(Side::Buy, who),
                s.book.best_against(Side::Sell, who),
            ),
        };
        self.spreads.iter().map(seen).collect()
    }

    // ---------- orders, anyone's ----------

    pub(crate) fn post_spread(
        &mut self,
        by: Party,
        spread: SpreadId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.spread_index(spread)?;
        let order_id = self.next_order_id + 1;
        let order = Order {
            id: order_id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let pre = self.pre_package(k);
        let added = self.spreads[k].book.add(order);
        let (fills, rest) = added.map_err(|e| e.to_string())?;
        self.next_order_id = order_id;
        self.emit(Event::SpreadOrder {
            order_id,
            by,
            spread,
            side,
            px,
            size_mm,
        });
        if rest.is_some() {
            self.spread_owner.insert(order_id, (by, k));
            self.agents.on_spread_ack(by, spread, side, order_id, px);
        }
        self.record_packages(k, pre, &fills);
        Ok(())
    }

    pub(crate) fn aggress_spread(
        &mut self,
        by: Party,
        spread: SpreadId,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    ) -> Result<(), String> {
        let k = self.spread_index(spread)?;
        let pre = self.pre_package(k);
        let fills = self.spreads[k].book.aggress(by, side, size_mm, limit);
        self.record_packages(k, pre, &fills.map_err(|e| e.to_string())?);
        Ok(())
    }

    pub(crate) fn cancel_spread(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        let found = self.spread_owner.get(&order_id);
        let (owner, k) = *found.ok_or(VenueError::UnknownOrder(order_id))?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        self.spreads[k].book.cancel(order_id);
        self.spread_owner.remove(&order_id);
        self.agents.on_order_closed(by, order_id);
        self.emit(Event::SpreadCancel { order_id });
        Ok(())
    }

    /// The market just before a package, by leg.
    fn pre_package(&self, k: usize) -> [PreTrade; 2] {
        let s = &self.spreads[k];
        let [short, long] = s.legs;
        [
            self.pre_trade(s.id.short_leg(), short),
            self.pre_trade(s.id.long_leg(), long),
        ]
    }

    fn short_mm(&self, k: usize, size_mm: i64) -> i64 {
        let [short, long] = self.spreads[k].legs;
        spread_legs(size_mm, self.pv01[short], self.pv01[long])
    }

    /// Records the fills of one spread order.
    fn record_packages(&mut self, k: usize, pre: [PreTrade; 2], fills: &[Fill]) {
        let (id, pillars) = (self.spreads[k].id, self.spreads[k].legs);
        let mut flow_mm = [0; 2];
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let short_mm = self.short_mm(k, f.size_mm);
            let (short_px, long_px) = leg_prices(pre[0].mid_bp * 8.0, f.px);
            self.emit(Event::SpreadTrade {
                trade_id,
                spread: id,
                aggressor: f.aggressor,
                aggressor_side: f.aggressor_side,
                passive: f.passive,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
                short_mm,
                short_px,
                long_px,
            });
            let sized = [(short_px, short_mm), (long_px, f.size_mm)];
            for (n, (instr, side)) in id.legs(f.aggressor_side).into_iter().enumerate() {
                let leg = Leg {
                    instr,
                    pillar: pillars[n],
                    side,
                    px: sized[n].0,
                    size_mm: sized[n].1,
                    venue: TradeVenue::Spread(trade_id),
                    roles: [TradeRole::SpreadAggressive, TradeRole::SpreadPassive],
                    pre: pre[n],
                };
                flow_mm[n] += self.book_fill(f.aggressor, f.passive, leg);
            }
            if self.spreads[k].book.get(f.passive_order).is_none()
                && let Some((owner, _)) = self.spread_owner.remove(&f.passive_order)
            {
                self.agents.on_order_closed(owner, f.passive_order);
            }
        }
        for (pillar, mm) in pillars.into_iter().zip(flow_mm) {
            self.add_flow(pillar, mm);
        }
        self.linked_orders(fills, |sim, side, mm| {
            let [(short, short_side), (long, long_side)] = id.legs(side);
            let short_mm = sim.short_mm(k, mm);
            [(short, short_side, short_mm), (long, long_side, mm)]
        });
        if !fills.is_empty() {
            self.hold_reduce_only();
        }
    }

    // ---------- the player's ----------

    /// Posts the player's spread orders, if none of them is refused by the limits.
    pub(crate) fn player_spread(
        &mut self,
        spread: SpreadId,
        quotes: &[(Side, Bp8)],
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.spread_index(spread)?;
        if quotes.len() > 1 && self.limits.stopped_out() {
            return Err("stopped out: reduce-only".into());
        }
        for (side, px) in quotes {
            self.reduce_only_order(k, *side, Some(*px), size_mm)?;
            self.check_spread_limit(k, *side, *px)?;
            // All of them or none: the second one must not be refused once the first is live.
            if self.spreads[k].book.crosses_own(Party::Player, *side, *px) {
                return Err(VenueError::SelfCross.to_string());
            }
        }
        for (side, px) in quotes {
            self.post_spread(Party::Player, spread, *side, *px, size_mm)?;
        }
        Ok(())
    }

    /// The player lifts or hits the best price, unless it is too far from the last mid.
    pub(crate) fn player_spread_aggress(
        &mut self,
        spread: SpreadId,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.spread_index(spread)?;
        self.reduce_only_order(k, side, None, size_mm)?;
        let s = &self.spreads[k];
        let best = s.book.best_against(side.opposite(), Party::Player);
        let best = best.ok_or_else(|| VenueError::NoLiquidity.to_string())?;
        let off = best.0 as f64 - s.last_mid_bp8;
        if off.abs() > FAT_FINGER_EIGHTHS {
            return Err(self.spread_fat_finger(k, side, best, (off, FAT_FINGER_EIGHTHS)));
        }
        self.aggress_spread(Party::Player, spread, side, size_mm, best)
    }

    /// The fat-finger bounds of outrights, against the last mid of the spread.
    fn check_spread_limit(&self, k: usize, side: Side, px: Bp8) -> Result<(), String> {
        let s = &self.spreads[k];
        let best = s.book.best_against(side.opposite(), Party::Player);
        match through_the_mid(side, px, s.last_mid_bp8, best, s.unseen_since_print) {
            Some(off) => Err(self.spread_fat_finger(k, side, px, off)),
            None => Ok(()),
        }
    }

    fn spread_fat_finger(&self, k: usize, side: Side, px: Bp8, off: (f64, f64)) -> String {
        let s = &self.spreads[k];
        let what = format!("{side} {} at {} bp", s.id, spread_px_text(px));
        let mid = format!("{:.2} bp", s.last_mid_bp8 / 8.0);
        fat_finger(&what, off, &mid)
    }

    /// Refuses, once stopped out, a spread order one of whose legs could, with what is pending,
    /// trade past flat. What would trade at once is known fill by fill, so leg by leg. `px`:
    /// its limit, or none to trade at the best price.
    fn reduce_only_order(
        &self,
        k: usize,
        side: Side,
        px: Option<Bp8>,
        size_mm: i64,
    ) -> Result<(), String> {
        if !self.limits.stopped_out() || size_mm <= 0 {
            return Ok(()); // a bad size is refused by the venue
        }
        let s = &self.spreads[k];
        let me = Party::Player;
        let mut book = s.book.clone();
        let done = match px {
            Some(px) => book.add(Order {
                id: u64::MAX,
                owner: me,
                side,
                px,
                size_mm,
                t: self.t,
            }),
            None => match book.best_against(side.opposite(), me) {
                Some(best) => book.aggress(me, side, size_mm, best).map(|f| (f, None)),
                None => Err(VenueError::NoLiquidity),
            },
        };
        let Ok((fills, rest)) = done else {
            return Ok(()); // refused by the venue
        };
        let sizes = fills
            .iter()
            .map(|f| f.size_mm)
            .chain(rest.map(|o| o.size_mm));
        let (short_mm, long_mm) = self.leg_sizes(k, sizes);
        for ((instr, side), mm) in s.id.legs(side).into_iter().zip([short_mm, long_mm]) {
            let pending = self.pending_mm(instr, side, None, false);
            self.reduce_only(instr, side, mm, pending)?;
        }
        Ok(())
    }

    fn leg_sizes(&self, k: usize, sizes: impl Iterator<Item = i64>) -> LegSizes {
        sizes.fold((0, 0), |(short, long), mm| {
            (short + self.short_mm(k, mm), long + mm)
        })
    }

    /// What the player's resting spread orders could still trade in `instr` on `side`, EUR mm.
    pub(crate) fn pending_legs_mm(&self, instr: Instrument, side: Side) -> i64 {
        let mut mm = 0;
        for (k, s) in self.spreads.iter().enumerate() {
            for o in s.book.orders_of(Party::Player) {
                let sizes = [self.short_mm(k, o.size_mm), o.size_mm];
                let legs = s.id.legs(o.side).into_iter().zip(sizes);
                mm += legs
                    .filter(|(leg, _)| *leg == (instr, side))
                    .map(|(_, size)| size)
                    .sum::<i64>();
            }
        }
        mm
    }

    /// Once stopped out, cancels the player's spread orders that could take a leg past flat.
    /// They could not when they were accepted, but a partial fill of the long leg takes a
    /// rounded part of the short one, which may be more than its share.
    fn hold_reduce_only(&mut self) {
        if !self.limits.stopped_out() {
            return;
        }
        for (spread, o) in self.player_spread_orders() {
            let over = spread.legs(o.side).into_iter().any(|(instr, side)| {
                let pending = self.pending_mm(instr, side, None, false);
                pending > self.book.reducible_mm(instr, side)
            });
            if over {
                let _ = self.cancel_spread(Party::Player, o.id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
