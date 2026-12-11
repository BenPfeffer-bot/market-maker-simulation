//! IDB central limit order book, one per instrument.
//!
//! Price-time priority. Aggressive orders trade at the passive price. Self-trade
//! prevention: an owner never trades against its own orders, and a new order that would
//! cross the owner's own resting order is refused. `aggress` is IOC at the best price
//! level only (no sweep), like hitting/lifting a broker screen price, and has a limit.

use std::collections::{BTreeMap, VecDeque};

use infl_core::{Bp8, Party, Side, SimTime};

use crate::VenueError;

/// A resting order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub id: u64,
    pub owner: Party,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
    pub t: SimTime,
}

/// A match between an aggressor and a resting order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fill {
    pub passive_order: u64,
    pub passive: Party,
    pub aggressor: Party,
    pub aggressor_side: Side,
    pub px: Bp8,
    pub size_mm: i64,
}

/// One instrument's book.
#[derive(Clone, Debug, Default)]
pub struct OrderBook {
    bids: BTreeMap<Bp8, VecDeque<Order>>,
    asks: BTreeMap<Bp8, VecDeque<Order>>,
}

impl OrderBook {
    fn side_mut(&mut self, side: Side) -> &mut BTreeMap<Bp8, VecDeque<Order>> {
        match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        }
    }

    /// Price levels of `side`, best first, as (price, total size).
    pub fn levels(&self, side: Side) -> Vec<(Bp8, i64)> {
        let sum = |(p, q): (&Bp8, &VecDeque<Order>)| (*p, q.iter().map(|o| o.size_mm).sum());
        match side {
            Side::Buy => self.bids.iter().rev().map(sum).collect(),
            Side::Sell => self.asks.iter().map(sum).collect(),
        }
    }

    /// The resting orders of `side`, best price first, oldest first.
    pub fn orders(&self, side: Side) -> impl Iterator<Item = &Order> {
        let levels: Vec<&VecDeque<Order>> = match side {
            Side::Buy => self.bids.values().rev().collect(),
            Side::Sell => self.asks.values().collect(),
        };
        levels.into_iter().flatten()
    }

    /// Best price of `side` and the total size there.
    pub fn best(&self, side: Side) -> Option<(Bp8, i64)> {
        let top = match side {
            Side::Buy => self.bids.iter().next_back(),
            Side::Sell => self.asks.iter().next(),
        };
        top.map(|(p, q)| (*p, q.iter().map(|o| o.size_mm).sum()))
    }

    /// Mid of best bid and best offer, in bp8 units (may be a half tick).
    pub fn mid_bp8(&self) -> Option<f64> {
        let (b, _) = self.best(Side::Buy)?;
        let (a, _) = self.best(Side::Sell)?;
        Some((b.0 + a.0) as f64 / 2.0)
    }

    /// Mid of the best bid and offer from parties other than `who` (bp8 units).
    /// Used to mark a book without its own resting quotes.
    pub fn mid_excluding_bp8(&self, who: Party) -> Option<f64> {
        let (bid, offer) = self.touch_excluding(who)?;
        Some((bid.0 + offer.0) as f64 / 2.0)
    }

    /// Best bid and offer, everybody's, if there are both.
    pub fn touch(&self) -> Option<(Bp8, Bp8)> {
        Some((self.best(Side::Buy)?.0, self.best(Side::Sell)?.0))
    }

    /// Best bid and offer from parties other than `who`, if there are both.
    pub fn touch_excluding(&self, who: Party) -> Option<(Bp8, Bp8)> {
        let bid = self.best_against(Side::Buy, who)?;
        let offer = self.best_against(Side::Sell, who)?;
        Some((bid, offer))
    }

    /// Best price on `side` among orders not owned by `who`.
    pub fn best_against(&self, side: Side, who: Party) -> Option<Bp8> {
        self.best_where(side, |owner| owner != who)
    }

    /// The order on `side` that `who` would trade against first.
    pub fn first_against(&self, side: Side, who: Party) -> Option<&Order> {
        let px = self.best_against(side, who)?;
        let book = match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        };
        book.get(&px)?.iter().find(|o| o.owner != who)
    }

    /// Best price on `side` among the orders whose owner is `counted`.
    pub fn best_where(&self, side: Side, counted: impl Fn(Party) -> bool) -> Option<Bp8> {
        let has = |q: &VecDeque<Order>| q.iter().any(|o| counted(o.owner));
        match side {
            Side::Buy => self
                .bids
                .iter()
                .rev()
                .find(|(_, q)| has(q))
                .map(|(p, _)| *p),
            Side::Sell => self.asks.iter().find(|(_, q)| has(q)).map(|(p, _)| *p),
        }
    }

    /// Fills up to `size` against non-`who` orders at exactly price `px` on `passive_side`.
    fn take_level(&mut self, passive_side: Side, px: Bp8, who: Party, size: i64) -> Vec<Fill> {
        let mut fills = Vec::new();
        let mut left = size;
        let book = self.side_mut(passive_side);
        if let Some(queue) = book.get_mut(&px) {
            for o in queue.iter_mut() {
                if left == 0 {
                    break;
                }
                if o.owner == who {
                    continue;
                }
                let q = left.min(o.size_mm);
                o.size_mm -= q;
                left -= q;
                fills.push(Fill {
                    passive_order: o.id,
                    passive: o.owner,
                    aggressor: who,
                    aggressor_side: passive_side.opposite(),
                    px,
                    size_mm: q,
                });
            }
            queue.retain(|o| o.size_mm > 0);
            if queue.is_empty() {
                book.remove(&px);
            }
        }
        fills
    }

    /// A limit of `who` on `side` at `px` would cross a resting order of theirs.
    pub fn crosses_own(&self, who: Party, side: Side, px: Bp8) -> bool {
        self.best_where(side.opposite(), |owner| owner == who)
            .is_some_and(|own| own == px || side.prefers(own, px))
    }

    /// Adds a limit order; the crossing part trades immediately, the rest rests.
    /// Returns the fills and the resting remainder (if any).
    pub fn add(&mut self, mut order: Order) -> Result<(Vec<Fill>, Option<Order>), VenueError> {
        if order.size_mm <= 0 {
            return Err(VenueError::BadSize);
        }
        let opp = order.side.opposite();
        if self.crosses_own(order.owner, order.side, order.px) {
            return Err(VenueError::SelfCross);
        }
        let mut fills = Vec::new();
        while order.size_mm > 0 {
            let Some(best) = self.best_against(opp, order.owner) else {
                break;
            };
            let crosses = match order.side {
                Side::Buy => best <= order.px,
                Side::Sell => best >= order.px,
            };
            if !crosses {
                break;
            }
            let f = self.take_level(opp, best, order.owner, order.size_mm);
            order.size_mm -= f.iter().map(|x| x.size_mm).sum::<i64>();
            fills.extend(f);
        }
        if order.size_mm > 0 {
            self.side_mut(order.side)
                .entry(order.px)
                .or_default()
                .push_back(order.clone());
            Ok((fills, Some(order)))
        } else {
            Ok((fills, None))
        }
    }

    /// IOC at the best opposite level (ignoring `who`'s own orders), unless it is worse than
    /// `limit`.
    pub fn aggress(
        &mut self,
        who: Party,
        side: Side,
        size: i64,
        limit: Bp8,
    ) -> Result<Vec<Fill>, VenueError> {
        if size <= 0 {
            return Err(VenueError::BadSize);
        }
        let opp = side.opposite();
        let best = self.best_against(opp, who).ok_or(VenueError::NoLiquidity)?;
        if side.prefers(limit, best) {
            return Err(VenueError::BeyondLimit);
        }
        Ok(self.take_level(opp, best, who, size))
    }

    /// Takes `mm` off an order, which leaves the book at zero; its size before.
    pub fn reduce(&mut self, id: u64, mm: i64) -> Option<i64> {
        let before = self.get(id)?.size_mm;
        if mm >= before {
            self.cancel(id);
            return Some(before);
        }
        let mut orders = self
            .bids
            .values_mut()
            .chain(self.asks.values_mut())
            .flatten();
        if let Some(o) = orders.find(|o| o.id == id) {
            o.size_mm -= mm;
        }
        Some(before)
    }

    /// Removes an order by id.
    pub fn cancel(&mut self, id: u64) -> Option<Order> {
        for book in [&mut self.bids, &mut self.asks] {
            let mut found = None;
            for (p, q) in book.iter_mut() {
                if let Some(i) = q.iter().position(|o| o.id == id) {
                    found = Some((*p, q.remove(i).expect("index valid")));
                    break;
                }
            }
            if let Some((p, o)) = found {
                if book.get(&p).is_some_and(|q| q.is_empty()) {
                    book.remove(&p);
                }
                return Some(o);
            }
        }
        None
    }

    /// Resting orders of `who`, bids then offers.
    pub fn orders_of(&self, who: Party) -> Vec<Order> {
        self.bids
            .values()
            .chain(self.asks.values())
            .flatten()
            .filter(|o| o.owner == who)
            .cloned()
            .collect()
    }

    pub fn get(&self, id: u64) -> Option<&Order> {
        self.bids
            .values()
            .chain(self.asks.values())
            .flatten()
            .find(|o| o.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(id: u64, owner: Party, side: Side, px: i64, size: i64) -> Order {
        Order {
            id,
            owner,
            side,
            px: Bp8(px),
            size_mm: size,
            t: SimTime(id as i64),
        }
    }
    const A: Party = Party::Dealer(1);
    const B: Party = Party::Dealer(2);
    const P: Party = Party::Player;
    /// A limit that no offer reaches.
    const ANY: Bp8 = Bp8(i64::MAX);

    #[test]
    fn an_aggressive_order_does_not_trade_beyond_its_limit() {
        let mut b = OrderBook::default();
        b.add(o(1, A, Side::Sell, 1961, 25)).unwrap();
        b.add(o(2, A, Side::Buy, 1958, 25)).unwrap();
        for (side, limit) in [(Side::Buy, 1960), (Side::Sell, 1959)] {
            assert_eq!(
                b.aggress(P, side, 10, Bp8(limit)),
                Err(VenueError::BeyondLimit)
            );
        }
        // At the limit it trades, at the resting price.
        let f = b.aggress(P, Side::Buy, 10, Bp8(1961)).unwrap();
        assert_eq!((f[0].px, f[0].size_mm), (Bp8(1961), 10));
        let f = b.aggress(P, Side::Sell, 10, Bp8(1950)).unwrap();
        assert_eq!((f[0].px, f[0].size_mm), (Bp8(1958), 10));
    }

    #[test]
    fn reducing_an_order_keeps_its_place_and_removes_it_at_zero() {
        let mut b = OrderBook::default();
        b.add(o(1, A, Side::Sell, 1961, 25)).unwrap();
        b.add(o(2, B, Side::Sell, 1961, 10)).unwrap();
        assert_eq!(b.reduce(1, 20), Some(25));
        assert_eq!(b.best(Side::Sell), Some((Bp8(1961), 15)));
        let f = b.aggress(P, Side::Buy, 5, ANY).unwrap();
        assert_eq!((f.len(), f[0].passive_order), (1, 1), "still the first");
        assert_eq!(b.reduce(2, 11), Some(10));
        assert_eq!(b.best(Side::Sell), None);
        assert_eq!(b.reduce(2, 1), None);
    }

    #[test]
    fn best_against_is_the_best_price_one_can_trade_against() {
        let mut b = OrderBook::default();
        b.add(o(1, P, Side::Sell, 1960, 25)).unwrap();
        b.add(o(2, A, Side::Sell, 1961, 25)).unwrap();
        assert_eq!(b.best_against(Side::Sell, P), Some(Bp8(1961)));
        assert_eq!(b.best_against(Side::Sell, B), Some(Bp8(1960)));
        assert_eq!(b.best_against(Side::Buy, P), None);
    }

    #[test]
    fn price_time_priority_and_partial_fill() {
        let mut b = OrderBook::default();
        b.add(o(1, A, Side::Sell, 1961, 25)).unwrap();
        b.add(o(2, B, Side::Sell, 1961, 25)).unwrap();
        b.add(o(3, B, Side::Sell, 1960, 10)).unwrap();
        assert_eq!(b.best(Side::Sell), Some((Bp8(1960), 10)));
        // Lift 30: IOC at best level only → 10 filled at 1960, no sweep.
        let f = b.aggress(P, Side::Buy, 30, ANY).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].px, f[0].size_mm, f[0].passive), (Bp8(1960), 10, B));
        // Next lift 30 at 1961: order 1 first (time priority), then order 2.
        let f = b.aggress(P, Side::Buy, 30, ANY).unwrap();
        assert_eq!(
            f.iter()
                .map(|x| (x.passive_order, x.size_mm))
                .collect::<Vec<_>>(),
            vec![(1, 25), (2, 5)]
        );
        assert_eq!(b.best(Side::Sell), Some((Bp8(1961), 20)));
    }

    #[test]
    fn crossing_limit_trades_at_passive_price_then_rests() {
        let mut b = OrderBook::default();
        b.add(o(1, A, Side::Sell, 1961, 25)).unwrap();
        let (fills, rest) = b.add(o(2, P, Side::Buy, 1963, 40)).unwrap();
        assert_eq!(fills[0].px, Bp8(1961));
        assert_eq!(fills[0].size_mm, 25);
        assert_eq!(rest.unwrap().size_mm, 15);
        assert_eq!(b.best(Side::Buy), Some((Bp8(1963), 15)));
        assert_eq!(b.best(Side::Sell), None);
    }

    #[test]
    fn self_trade_prevention() {
        let mut b = OrderBook::default();
        b.add(o(1, P, Side::Sell, 1961, 25)).unwrap();
        assert_eq!(
            b.add(o(2, P, Side::Buy, 1962, 25)),
            Err(VenueError::SelfCross)
        );
        assert_eq!(
            b.aggress(P, Side::Buy, 25, ANY),
            Err(VenueError::NoLiquidity)
        );
        b.add(o(3, A, Side::Sell, 1961, 25)).unwrap();
        let f = b.aggress(P, Side::Buy, 25, ANY).unwrap();
        assert_eq!(f[0].passive, A);
        assert_eq!(b.orders_of(P).len(), 1);
    }

    #[test]
    fn cancel_and_mid() {
        let mut b = OrderBook::default();
        b.add(o(1, A, Side::Buy, 1958, 25)).unwrap();
        b.add(o(2, A, Side::Sell, 1961, 25)).unwrap();
        assert_eq!(b.mid_bp8(), Some(1959.5));
        assert_eq!(b.cancel(1).unwrap().id, 1);
        assert!(b.cancel(1).is_none());
        assert_eq!(b.best(Side::Buy), None);
    }
}
