//! ZC flies on the broker screen: one order book per listed fly, packages of three legs.
//! Conventions: `infl_core::fly`.
//!
//! A package lands in the books as three outright trades. Its legs never touch the outright or
//! spread books, and move the fair like outright trades, leg by leg and once. Everything works
//! as for the spreads (`spreads.rs`), with a belly and two wings.

use infl_agents::{FlySeen, MarketView};
use infl_core::{
    Bp8, Event, FLY_LOT_MM, FlyId, Instrument, Party, Side, SpreadId, fly_leg_prices, fly_legs,
    spread_px_text,
};
use infl_market::MarketDataSource;
use infl_risk::{TradeRole, TradeVenue};
use infl_venue::{Fill, Order, OrderBook, VenueError};

use crate::{FAT_FINGER_EIGHTHS, Leg, PreTrade, Sim, fat_finger, through_the_mid};

/// One listed fly.
#[derive(Clone, Debug)]
pub(crate) struct FlyMarket {
    id: FlyId,
    /// Pillars of the (short, belly, long) legs.
    legs: [usize; 3],
    book: OrderBook,
    /// Last two-sided mid without the player's orders at the end of a step, eighths of a bp
    /// (the fly of the opening levels until there is one).
    last_mid_bp8: f64,
    /// A print came out and no such mid has been seen since.
    unseen_since_print: bool,
}

impl FlyMarket {
    pub(crate) fn book(&self) -> &OrderBook {
        &self.book
    }
}

/// Every fly order, anyone's, is whole lots of [`FLY_LOT_MM`]: so is every fill, whose wings
/// are rounded on their own.
fn whole_lots(size_mm: i64) -> Result<(), String> {
    match size_mm > 0 && size_mm % FLY_LOT_MM == 0 {
        true => Ok(()),
        false => Err(format!(
            "a fly trades in lots of {FLY_LOT_MM}mm of the belly"
        )),
    }
}

/// (bid, offer).
type TwoWay = (Option<Bp8>, Option<Bp8>);

/// The better of two prices on one side: the higher bid, the lower offer.
fn better(side: Side, a: Option<Bp8>, b: Option<Bp8>) -> Option<Bp8> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if side.prefers(b, a) { a } else { b }),
        (a, b) => a.or(b),
    }
}

impl<S: MarketDataSource> Sim<S> {
    /// The broker quotes ZC flies, or not (the default). To be called before the session
    /// starts.
    pub fn with_flies(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.cfg.flies = on;
        self.flies = FlyId::listed()
            .into_iter()
            .filter(|_| on)
            .filter_map(|id| {
                let [a, b, c] = id.instruments();
                let legs = [self.pillar_of(a)?, self.pillar_of(b)?, self.pillar_of(c)?];
                let mid = |n: usize| self.last_mid_bp8[legs[n]];
                Some(FlyMarket {
                    id,
                    legs,
                    book: OrderBook::default(),
                    last_mid_bp8: 2.0 * mid(1) - mid(0) - mid(2),
                    unseen_since_print: false,
                })
            })
            .collect();
        if on {
            let ids = self.flies();
            self.agents.set_flies(&ids);
        }
        self
    }

    // ---------- read access ----------

    /// The listed flies, in order; none if they are off.
    pub fn flies(&self) -> Vec<FlyId> {
        self.flies.iter().map(|f| f.id).collect()
    }

    /// The broker's book of a listed fly: tops and depth.
    pub fn fly_book(&self, fly: FlyId) -> Option<&OrderBook> {
        self.flies.iter().find(|f| f.id == fly).map(|f| &f.book)
    }

    /// The player's resting fly orders, by fly, bids then offers.
    pub fn player_fly_orders(&self) -> Vec<(FlyId, Order)> {
        self.flies
            .iter()
            .flat_map(|f| {
                let orders = f.book.orders_of(Party::Player).into_iter();
                orders.map(|o| (f.id, o))
            })
            .collect()
    }

    /// Mid of a listed fly in bp, like [`Sim::spread_mid_bp`]: of the others' orders when there
    /// are both sides, else the last one at the end of a step, else the fly of the opening
    /// levels. It is for display and the fat-finger bound: the book is marked at the mids of
    /// the legs.
    pub fn fly_mid_bp(&self, fly: FlyId) -> Option<f64> {
        let f = self.flies.iter().find(|f| f.id == fly)?;
        let mid = f.book.mid_excluding_bp8(Party::Player);
        Some(mid.unwrap_or(f.last_mid_bp8) / 8.0)
    }

    /// Bid and offer of a fly implied by the orders of those `counted`, outright and spread. A
    /// fly is `AsBs − BsCs`: buying it buys `AsBs` and sells `BsCs`, each on its own book or
    /// through its outright legs, whichever is better.
    pub fn implied_fly(&self, fly: FlyId, counted: impl Fn(Party) -> bool) -> TwoWay {
        let [a, b, c] = fly.instruments();
        let (front_bid, front_offer) = self.implied_pair(a, b, &counted);
        let (back_bid, back_offer) = self.implied_pair(b, c, &counted);
        let diff = |x: Option<Bp8>, y: Option<Bp8>| Some(Bp8(x?.0 - y?.0));
        (diff(front_bid, back_offer), diff(front_offer, back_bid))
    }

    /// Bid and offer of `long − short` from the spread book, if listed, and the outright books
    /// of those `counted`, whichever is better on each side.
    fn implied_pair(
        &self,
        short: Instrument,
        long: Instrument,
        counted: &impl Fn(Party) -> bool,
    ) -> TwoWay {
        let best = |instr, side| {
            let i = self.pillar_of(instr)?;
            self.books[i].best_where(side, counted)
        };
        let legs = |side: Side| Some(Bp8(best(long, side)?.0 - best(short, side.opposite())?.0));
        let book = SpreadId::new(short.tenor(), long.tenor()).and_then(|s| self.spread_book(s));
        let on_book = |side| book.and_then(|b| b.best_where(side, counted));
        let side = |side| better(side, legs(side), on_book(side));
        (side(Side::Buy), side(Side::Sell))
    }

    fn fly_index(&self, fly: FlyId) -> Result<usize, String> {
        if self.flies.is_empty() {
            return Err("no flies in this session".into());
        }
        let found = self.flies.iter().position(|f| f.id == fly);
        found.ok_or_else(|| {
            let listed: Vec<String> = self.flies.iter().map(|f| f.id.to_string()).collect();
            format!("{fly} is not a listed fly ({})", listed.join(", "))
        })
    }

    // ---------- clock ----------

    pub(crate) fn flies_after_a_print(&mut self) {
        for f in &mut self.flies {
            f.unseen_since_print = true;
        }
    }

    pub(crate) fn update_fly_mids(&mut self) {
        for f in &mut self.flies {
            if let Some(mid) = f.book.mid_excluding_bp8(Party::Player) {
                f.last_mid_bp8 = mid;
                f.unseen_since_print = false;
            }
        }
    }

    /// The dealers act on the flies, each on the screens as they are then.
    pub(crate) fn fly_step(&mut self) {
        if self.flies.is_empty() {
            return;
        }
        let dealers: Vec<Party> = self.agents.dealers.iter().map(|d| d.party()).collect();
        for who in dealers {
            let seen = self.flies_seen(who);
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
            let actions = self.agents.on_flies(who, &view, &seen);
            self.apply_agent_actions(actions);
        }
    }

    /// The listed flies as `who` sees them.
    fn flies_seen(&self, who: Party) -> Vec<FlySeen> {
        let seen = |f: &FlyMarket| FlySeen {
            id: f.id,
            legs: f.legs,
            implied: self.implied_fly(f.id, |p| p != who),
            hedge: self.implied_fly(f.id, |p| p != who && p != Party::Player),
            best: (
                f.book.best_against(Side::Buy, who),
                f.book.best_against(Side::Sell, who),
            ),
        };
        self.flies.iter().map(seen).collect()
    }

    // ---------- orders, anyone's ----------

    pub(crate) fn post_fly(
        &mut self,
        by: Party,
        fly: FlyId,
        side: Side,
        px: Bp8,
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.fly_index(fly)?;
        whole_lots(size_mm)?;
        let order_id = self.next_order_id + 1;
        let order = Order {
            id: order_id,
            owner: by,
            side,
            px,
            size_mm,
            t: self.t,
        };
        let pre = self.pre_fly(k);
        let added = self.flies[k].book.add(order);
        let (fills, rest) = added.map_err(|e| e.to_string())?;
        self.next_order_id = order_id;
        self.emit(Event::FlyOrder {
            order_id,
            by,
            fly,
            side,
            px,
            size_mm,
        });
        if rest.is_some() {
            self.fly_owner.insert(order_id, (by, k));
            self.agents.on_fly_ack(by, fly, side, order_id, px);
        }
        self.record_flies(k, pre, &fills);
        Ok(())
    }

    pub(crate) fn aggress_fly(
        &mut self,
        by: Party,
        fly: FlyId,
        side: Side,
        size_mm: i64,
        limit: Bp8,
    ) -> Result<(), String> {
        let k = self.fly_index(fly)?;
        whole_lots(size_mm)?;
        let pre = self.pre_fly(k);
        let fills = self.flies[k].book.aggress(by, side, size_mm, limit);
        self.record_flies(k, pre, &fills.map_err(|e| e.to_string())?);
        Ok(())
    }

    pub(crate) fn cancel_fly(&mut self, by: Party, order_id: u64) -> Result<(), VenueError> {
        let found = self.fly_owner.get(&order_id);
        let (owner, k) = *found.ok_or(VenueError::UnknownOrder(order_id))?;
        if owner != by {
            return Err(VenueError::NotYourOrder(order_id));
        }
        self.flies[k].book.cancel(order_id);
        self.fly_owner.remove(&order_id);
        self.agents.on_order_closed(by, order_id);
        self.emit(Event::FlyCancel { order_id });
        Ok(())
    }

    /// The market just before a package, by leg.
    fn pre_fly(&self, k: usize) -> [PreTrade; 3] {
        let f = &self.flies[k];
        let instruments = f.id.instruments();
        [0, 1, 2].map(|n| self.pre_trade(instruments[n], f.legs[n]))
    }

    /// The (short, belly, long) notionals of `size_mm` of the belly, EUR mm.
    fn fly_sizes(&self, k: usize, size_mm: i64) -> [i64; 3] {
        let [short, belly, long] = self.flies[k].legs;
        let wing = |i: usize| fly_legs(size_mm, self.pv01[belly], self.pv01[i]);
        [wing(short), size_mm, wing(long)]
    }

    /// The (instrument, side, EUR mm) legs of `size_mm` of a fly on `side`.
    fn fly_leg_sizes(&self, k: usize, side: Side, size_mm: i64) -> [(Instrument, Side, i64); 3] {
        let sizes = self.fly_sizes(k, size_mm);
        let legs = self.flies[k].id.legs(side);
        [0, 1, 2].map(|n| (legs[n].0, legs[n].1, sizes[n]))
    }

    /// Records the fills of one fly order.
    fn record_flies(&mut self, k: usize, pre: [PreTrade; 3], fills: &[Fill]) {
        let (id, pillars) = (self.flies[k].id, self.flies[k].legs);
        let mut flow_mm = [0; 3];
        for f in fills {
            self.next_trade_id += 1;
            let trade_id = self.next_trade_id;
            let sizes = self.fly_sizes(k, f.size_mm);
            let (short_px, belly_px, long_px) =
                fly_leg_prices(pre[0].mid_bp * 8.0, pre[2].mid_bp * 8.0, f.px);
            self.emit(Event::FlyTrade {
                trade_id,
                fly: id,
                aggressor: f.aggressor,
                aggressor_side: f.aggressor_side,
                passive: f.passive,
                passive_order: f.passive_order,
                px: f.px,
                size_mm: f.size_mm,
                short_mm: sizes[0],
                long_mm: sizes[2],
                short_px,
                belly_px,
                long_px,
            });
            let prices = [short_px, belly_px, long_px];
            for (n, (instr, side)) in id.legs(f.aggressor_side).into_iter().enumerate() {
                let leg = Leg {
                    instr,
                    pillar: pillars[n],
                    side,
                    px: prices[n],
                    size_mm: sizes[n],
                    venue: TradeVenue::Fly(trade_id),
                    roles: [TradeRole::SpreadAggressive, TradeRole::SpreadPassive],
                    pre: pre[n],
                };
                flow_mm[n] += self.book_fill(f.aggressor, f.passive, leg);
            }
            if self.flies[k].book.get(f.passive_order).is_none()
                && let Some((owner, _)) = self.fly_owner.remove(&f.passive_order)
            {
                self.agents.on_order_closed(owner, f.passive_order);
            }
        }
        for (pillar, mm) in pillars.into_iter().zip(flow_mm) {
            self.add_flow(pillar, mm);
        }
        self.linked_orders(fills, |sim, side, mm| sim.fly_leg_sizes(k, side, mm));
        if !fills.is_empty() {
            self.hold_reduce_only_flies();
        }
    }

    // ---------- the player's ----------

    /// Posts the player's fly orders, if none of them is refused by the limits.
    pub(crate) fn player_fly(
        &mut self,
        fly: FlyId,
        quotes: &[(Side, Bp8)],
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.fly_index(fly)?;
        whole_lots(size_mm)?;
        if quotes.len() > 1 && self.limits.stopped_out() {
            return Err("stopped out: reduce-only".into());
        }
        for (side, px) in quotes {
            self.reduce_only_fly_order(k, *side, Some(*px), size_mm)?;
            self.check_fly_limit(k, *side, *px)?;
            // All of them or none: the second one must not be refused once the first is live.
            if self.flies[k].book.crosses_own(Party::Player, *side, *px) {
                return Err(VenueError::SelfCross.to_string());
            }
        }
        for (side, px) in quotes {
            self.post_fly(Party::Player, fly, *side, *px, size_mm)?;
        }
        Ok(())
    }

    /// The player lifts or hits the best price, unless it is too far from the last mid.
    pub(crate) fn player_fly_aggress(
        &mut self,
        fly: FlyId,
        side: Side,
        size_mm: i64,
    ) -> Result<(), String> {
        let k = self.fly_index(fly)?;
        whole_lots(size_mm)?;
        self.reduce_only_fly_order(k, side, None, size_mm)?;
        let f = &self.flies[k];
        let best = f.book.best_against(side.opposite(), Party::Player);
        let best = best.ok_or_else(|| VenueError::NoLiquidity.to_string())?;
        let off = best.0 as f64 - f.last_mid_bp8;
        if off.abs() > FAT_FINGER_EIGHTHS {
            return Err(self.fly_fat_finger(k, side, best, (off, FAT_FINGER_EIGHTHS)));
        }
        self.aggress_fly(Party::Player, fly, side, size_mm, best)
    }

    /// The fat-finger bounds of outrights, against the last mid of the fly.
    fn check_fly_limit(&self, k: usize, side: Side, px: Bp8) -> Result<(), String> {
        let f = &self.flies[k];
        let best = f.book.best_against(side.opposite(), Party::Player);
        match through_the_mid(side, px, f.last_mid_bp8, best, f.unseen_since_print) {
            Some(off) => Err(self.fly_fat_finger(k, side, px, off)),
            None => Ok(()),
        }
    }

    fn fly_fat_finger(&self, k: usize, side: Side, px: Bp8, off: (f64, f64)) -> String {
        let f = &self.flies[k];
        let what = format!("{side} {} at {} bp", f.id, spread_px_text(px));
        let mid = format!("{:.2} bp", f.last_mid_bp8 / 8.0);
        fat_finger(&what, off, &mid)
    }

    /// Refuses, once stopped out, a fly order one of whose legs could, with what is pending,
    /// trade past flat. `px`: its limit, or none to trade at the best price.
    fn reduce_only_fly_order(
        &self,
        k: usize,
        side: Side,
        px: Option<Bp8>,
        size_mm: i64,
    ) -> Result<(), String> {
        if !self.limits.stopped_out() || size_mm <= 0 {
            return Ok(()); // a bad size is refused by the venue
        }
        let me = Party::Player;
        let mut book = self.flies[k].book.clone();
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
        // What would trade at once is known fill by fill, so leg by leg.
        let mut legs = [0; 3];
        for mm in sizes {
            for (n, leg) in self.fly_sizes(k, mm).into_iter().enumerate() {
                legs[n] += leg;
            }
        }
        for ((instr, side), mm) in self.flies[k].id.legs(side).into_iter().zip(legs) {
            let pending = self.pending_mm(instr, side, None, false);
            self.reduce_only(instr, side, mm, pending)?;
        }
        Ok(())
    }

    /// What the player's resting fly orders could still trade in `instr` on `side`, EUR mm.
    pub(crate) fn pending_fly_legs_mm(&self, instr: Instrument, side: Side) -> i64 {
        let mut mm = 0;
        for (k, f) in self.flies.iter().enumerate() {
            for o in f.book.orders_of(Party::Player) {
                let legs = self.fly_leg_sizes(k, o.side, o.size_mm);
                mm += legs
                    .iter()
                    .filter(|(i, s, _)| (*i, *s) == (instr, side))
                    .map(|(_, _, size)| size)
                    .sum::<i64>();
            }
        }
        mm
    }

    /// Once stopped out, cancels the player's fly orders that could take a leg past flat.
    fn hold_reduce_only_flies(&mut self) {
        if !self.limits.stopped_out() {
            return;
        }
        for (fly, o) in self.player_fly_orders() {
            let over = fly.legs(o.side).into_iter().any(|(instr, side)| {
                let pending = self.pending_mm(instr, side, None, false);
                pending > self.book.reducible_mm(instr, side)
            });
            if over {
                let _ = self.cancel_fly(Party::Player, o.id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
