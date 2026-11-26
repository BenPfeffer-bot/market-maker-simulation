//! Chains: what several live quotes, traded together, give as a price of something else.
//!
//! To sell a product one trades quotes until the only thing left is short that product: each
//! link, traded in the DV01 that takes a tenor away, may bring others, to be taken away in
//! turn. At most [`MAX_LINKS`], each quote once, and a tenor taken away never comes back: so
//! no chain goes round in a circle, even in a crossed market.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Side, Tenor};

use crate::mids::solve_spd;
use crate::{Leg, Price, Product, Pv01, Quote};

/// Quotes in a chain: more is more than anyone executes.
pub const MAX_LINKS: usize = 4;
/// Prices closer than this are the same, bp.
pub(crate) const SAME: f64 = 1e-9;
/// Weights below this are nothing.
const NOTHING: f64 = 1e-9;
/// An arbitrage of less is none, bp.
const EDGE: f64 = 1e-6;

/// A quote traded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub product: Product,
    /// What one does.
    pub side: Side,
    pub bp: f64,
    /// Size of the quote.
    pub mm: i64,
    /// DV01 traded, for one of the target: in units of the product, whose legs carry its
    /// weights.
    pub weight: f64,
}

/// A price of `target` and the trades that give it. On the side `Buy` it is a bid: whoever
/// wants to sell the target there trades the links.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub target: Product,
    pub side: Side,
    pub bp: f64,
    pub links: Vec<Link>,
}

/// One trade of a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub product: Product,
    pub side: Side,
    pub mm: i64,
    pub bp: f64,
    pub legs: Vec<Leg>,
}

/// A chain in whole millions.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Of the target.
    pub mm: i64,
    pub orders: Vec<Order>,
    /// What is left beside the target weighted exactly, EUR/bp by tenor.
    pub remains: BTreeMap<Tenor, f64>,
}

/// Trades that lock a gain.
#[derive(Clone, Debug, PartialEq)]
pub struct Arbitrage {
    /// All of them; the first is the quote against the chain of the others.
    pub links: Vec<Link>,
    /// Of the first one, bp.
    pub edge_bp: f64,
    /// For the plan, EUR.
    pub edge_eur: f64,
    pub plan: Plan,
}

impl Chain {
    /// What one does with the target: sells to a bid.
    fn does(&self) -> Side {
        self.side.opposite()
    }

    /// Orders for `mm` of the target; `z` is needed for forwards only.
    pub fn plan(
        &self,
        mm: i64,
        pv01: &Pv01,
        z: impl Fn(Tenor) -> Option<f64> + Copy,
    ) -> Option<Plan> {
        let weights = self.target.weights(z)?;
        let unit = self.target.unit_dv01(mm, &weights, pv01)?;
        let does = self.does().sign() as f64;
        let wanted = weights.iter().map(|(t, w)| (*t, does * unit * w));
        plan(mm, &self.links, unit, wanted.collect(), pv01, z)
    }

    /// The largest whole size the quotes allow, possibly none; `None` without a DV01. Forwards
    /// count in DV01 at a flat curve at their own level.
    pub fn max_mm(&self, pv01: &Pv01) -> Option<i64> {
        largest(self.target, &self.links, pv01, self.flat())
    }

    /// A flat curve, for the weights of forwards when no other is given.
    fn flat(&self) -> impl Fn(Tenor) -> Option<f64> + Copy + use<> {
        let of = |p: Product, bp: f64| matches!(p, Product::Forward { .. }).then_some(bp);
        let links = self.links.iter().find_map(|l| of(l.product, l.bp));
        let level = of(self.target, self.bp).or(links).unwrap_or(0.0);
        move |_| Some(level)
    }
}

/// The size of a link for a target of `unit` EUR/bp, to the nearest mm, possibly none.
fn link_mm(
    link: &Link,
    unit: f64,
    pv01: &Pv01,
    z: impl Fn(Tenor) -> Option<f64> + Copy,
) -> Option<i64> {
    let weights = link.product.weights(z)?;
    let one = link.product.unit_dv01(1, &weights, pv01)?;
    Some((link.weight * unit / one).round() as i64)
}

fn plan(
    mm: i64,
    links: &[Link],
    unit: f64,
    wanted: BTreeMap<Tenor, f64>,
    pv01: &Pv01,
    z: impl Fn(Tenor) -> Option<f64> + Copy,
) -> Option<Plan> {
    let mut remains: BTreeMap<Tenor, f64> = wanted.into_iter().map(|(t, x)| (t, -x)).collect();
    let mut orders = Vec::new();
    for link in links {
        let size = link_mm(link, unit, pv01, z)?;
        if size == 0 {
            continue;
        }
        let legs = link.product.legs(link.side, size, pv01, z)?;
        for leg in &legs {
            let dv01 = leg.side.sign() as f64 * leg.mm as f64 * pv01.get(&leg.tenor)?;
            *remains.entry(leg.tenor).or_default() += dv01;
        }
        orders.push(Order {
            product: link.product,
            side: link.side,
            mm: size,
            bp: link.bp,
            legs,
        });
    }
    Some(Plan {
        mm,
        orders,
        remains,
    })
}

/// The largest whole size of `target` whose links, rounded, fit their quotes, each at least
/// 1mm; 0 if there is none.
fn largest(
    target: Product,
    links: &[Link],
    pv01: &Pv01,
    z: impl Fn(Tenor) -> Option<f64> + Copy,
) -> Option<i64> {
    let weights = target.weights(z)?;
    let one = target.unit_dv01(1, &weights, pv01)?;
    let fits = |mm: i64| -> Option<bool> {
        let mut all = true;
        for link in links {
            all &= link_mm(link, mm as f64 * one, pv01, z)? <= link.mm;
        }
        Some(all)
    };
    // Sizes grow with the target's: the first that does not fit is past the largest.
    let (mut low, mut high) = (0, 1);
    while fits(high)? {
        low = high;
        high = high.checked_mul(2)?;
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if fits(mid)? {
            low = mid;
        } else {
            high = mid;
        }
    }
    let mut least = i64::MAX;
    for link in links {
        least = least.min(link_mm(link, low as f64 * one, pv01, z)?);
    }
    Some(if least > 0 { low } else { 0 })
}

/// The gain of `price` against a better chain, in the largest size of both.
pub(crate) fn arbitrage(
    price: Price,
    chain: &Chain,
    pv01: &Pv01,
    z: impl Fn(Tenor) -> Option<f64> + Copy,
) -> Option<Arbitrage> {
    // Bought here and sold to the chain's bid, or the other way round.
    let edge_bp = (chain.bp - price.bp) * chain.side.sign() as f64;
    if edge_bp < EDGE {
        return None;
    }
    let first = Link {
        product: chain.target,
        side: chain.side,
        bp: price.bp,
        mm: price.mm,
        weight: 1.0,
    };
    let links: Vec<Link> = std::iter::once(first).chain(chain.links.clone()).collect();
    let mm = largest(chain.target, &links, pv01, z).filter(|mm| *mm > 0)?;
    let unit = chain
        .target
        .unit_dv01(mm, &chain.target.weights(z)?, pv01)?;
    Some(Arbitrage {
        edge_bp,
        edge_eur: edge_bp * unit,
        plan: plan(mm, &links, unit, BTreeMap::new(), pv01, z)?,
        links,
    })
}

/// A quote that can be traded, linear around a curve: level = constant + weights · outrights.
struct Live {
    product: Product,
    quote: Quote,
    weights: Vec<(Tenor, f64)>,
    constant: f64,
}

fn linear(product: Product, z: &BTreeMap<Tenor, f64>) -> Option<(Vec<(Tenor, f64)>, f64)> {
    let at = |t: Tenor| z.get(&t).copied();
    let weights = product.weights(at)?;
    if !matches!(product, Product::Forward { .. }) {
        return Some((weights, 0.0));
    }
    let of: f64 = weights.iter().map(|(t, w)| w * z[t]).sum();
    let level = product.level(at)?;
    Some((weights, level - of))
}

/// The best chain for `target`, excluding its own quote.
pub(crate) fn best(
    quotes: &BTreeMap<Product, Quote>,
    z: &BTreeMap<Tenor, f64>,
    target: Product,
    side: Side,
) -> Option<Chain> {
    let live: Vec<Live> = quotes
        .iter()
        .filter(|(p, _)| **p != target)
        .filter_map(|(product, quote)| {
            let (weights, constant) = linear(*product, z)?;
            Some(Live {
                product: *product,
                quote: *quote,
                weights,
                constant,
            })
        })
        .collect();
    let (weights, _) = linear(target, z)?;
    // What the trades must add up to: short the target for a bid.
    let sign = -side.sign() as f64;
    let need = weights.iter().map(|(t, w)| (*t, sign * w)).collect();
    let mut search = Search {
        live: &live,
        best: None,
    };
    search.run(need, &mut Vec::new(), &mut BTreeSet::new(), 0.0);
    let (_, links) = search.best?;
    Some(Chain {
        target,
        side,
        bp: level(target, &links, z)?,
        links,
    })
}

struct Search<'a> {
    live: &'a [Live],
    /// What the trades bring in, bp of the target, and the trades.
    best: Option<(f64, Vec<Link>)>,
}

impl Search<'_> {
    fn run(
        &mut self,
        need: BTreeMap<Tenor, f64>,
        links: &mut Vec<Link>,
        closed: &mut BTreeSet<Tenor>,
        value: f64,
    ) {
        if need.is_empty() {
            let better = match &self.best {
                None => true,
                Some((best, of)) => {
                    let same = (value - best).abs() <= SAME;
                    (same && links.len() < of.len()) || (!same && value > *best)
                }
            };
            if better {
                self.best = Some((value, links.clone()));
            }
            return;
        }
        if links.len() == MAX_LINKS {
            return;
        }
        let all = self.live;
        for (pivot, wanted) in &need {
            for live in all {
                let Some((_, w)) = live.weights.iter().find(|(t, _)| t == pivot) else {
                    continue;
                };
                if live.weights.iter().any(|(t, _)| closed.contains(t)) {
                    continue;
                }
                let signed = wanted / w;
                let side = if signed > 0.0 { Side::Buy } else { Side::Sell };
                let Some(price) = live.quote.against(side) else {
                    continue;
                };
                let mut next = need.clone();
                for (t, w) in &live.weights {
                    *next.entry(*t).or_default() -= signed * w;
                }
                next.retain(|t, x| t != pivot && x.abs() > NOTHING);
                links.push(Link {
                    product: live.product,
                    side,
                    bp: price.bp,
                    mm: price.mm,
                    weight: signed.abs(),
                });
                closed.insert(*pivot);
                let brought = value - signed * (price.bp - live.constant);
                self.run(next, links, closed, brought);
                closed.remove(pivot);
                links.pop();
            }
        }
    }
}

/// The level of `target` where every link is at its price, exactly: forwards are not linear.
/// Newton's method on the outrights, the smallest step each time.
fn level(target: Product, links: &[Link], z: &BTreeMap<Tenor, f64>) -> Option<f64> {
    let forward = |p: Product| matches!(p, Product::Forward { .. });
    if !forward(target) && !links.iter().any(|l| forward(l.product)) {
        // What the trades bring in, for one of the target: linear.
        return linear_level(target, links);
    }
    let mut z = z.clone();
    for _ in 0..30 {
        let at = |t: Tenor| z.get(&t).copied();
        let mut rows = Vec::new();
        let mut miss = Vec::new();
        for l in links {
            rows.push(BTreeMap::from_iter(l.product.weights(at)?));
            miss.push(l.bp - l.product.level(at)?);
        }
        if miss.iter().all(|m| m.abs() < 1e-11) {
            break;
        }
        let dot = |a: &BTreeMap<Tenor, f64>, b: &BTreeMap<Tenor, f64>| -> f64 {
            a.iter().filter_map(|(t, x)| b.get(t).map(|y| x * y)).sum()
        };
        let gram = rows
            .iter()
            .map(|a| rows.iter().map(|b| dot(a, b)).collect())
            .collect();
        let by = solve_spd(gram, miss)?;
        for (row, k) in rows.iter().zip(by) {
            for (t, w) in row {
                *z.get_mut(t)? += k * w;
            }
        }
    }
    target.level(|t| z.get(&t).copied())
}

/// The sum of the links that make up `target`, all linear: each is weighted by how much of the
/// target's first tenors it has, which the search found.
fn linear_level(target: Product, links: &[Link]) -> Option<f64> {
    // One of the target is short for a bid: its sign is that of the trades in it.
    let (tenor, w) = *target.weights(|_| None)?.first()?;
    let mut net = 0.0;
    let mut value = 0.0;
    for l in links {
        let signed = l.side.sign() as f64 * l.weight;
        value += signed * l.bp;
        let weights = l.product.weights(|_| None)?;
        let of = weights.iter().find(|(t, _)| *t == tenor);
        net += signed * of.map_or(0.0, |(_, x)| *x);
    }
    Some(value * (w / net).signum())
}
