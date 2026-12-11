//! Mids of the outrights from all the quotes at once.
//!
//! Least squares on the two-way quotes, each weighing one over its width squared: a tight price
//! says more. Every bid and every offer is a bound, held by a stiff penalty: a one-sided quote
//! says nothing else. A tenor the quotes do not determine moves with its neighbours, by years,
//! away from its reference. One linear system by step of the active bounds, no iteration from
//! one quote to the next: the result depends neither on their order nor on what came before.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::Tenor;

use crate::{Product, Quote};

/// What the mid of a tenor rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Its own two-way quote.
    TwoWay,
    /// Other two-way quotes, through spreads, flies or forwards.
    Linked,
    /// Quotes that only bound it, or do not determine it.
    Bounded,
    /// Nothing but its reference and its neighbours.
    Reference,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mid {
    pub bp: f64,
    pub basis: Basis,
}

/// The mids by tenor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mids(BTreeMap<Tenor, Mid>);

impl Mids {
    pub fn get(&self, tenor: Tenor) -> Option<Mid> {
        self.0.get(&tenor).copied()
    }

    pub fn bp(&self, tenor: Tenor) -> Option<f64> {
        self.get(tenor).map(|m| m.bp)
    }

    /// The level of a product between the mids, bp.
    pub fn level(&self, product: Product) -> Option<f64> {
        product.level(|t| self.bp(t))
    }

    pub fn iter(&self) -> impl Iterator<Item = (Tenor, Mid)> + '_ {
        self.0.iter().map(|(t, m)| (*t, *m))
    }
}

/// Widths beyond which a quote weighs no less and no more, bp.
const WIDTHS: (f64, f64) = (0.25, 10.0);
/// Weight of a bound that does not hold: a hundredth of a bp of violation at most against the
/// tightest quote pulling by a bp.
const STIFF: f64 = 1e4;
/// The same for an outright's own quote, so that it has the last word over a spread that crosses
/// it.
const OWN: f64 = 1e7;
/// Weight of the difference between the moves of neighbours a year apart.
const SMOOTH: f64 = 1e-5;
/// Weight of the average move of the quoted tenors away from their reference, when no two-way
/// quote says anything of the level (spreads, flies and bounds alone).
const LEVEL: f64 = 1e-4;
/// Weight of knowing nothing of a tenor.
const UNKNOWN: f64 = 1e-7;
/// Of the steps of the active bounds, and of the forwards. Over 20,000 cases of the properties
/// (1,414,881 solves, seed 7) a solve took 5.0 steps on average and 216 at most: 1,000 leaves a
/// margin.
const STEPS: usize = 1_000;
const DONE: f64 = 1e-10;
/// Weights of staying where a step starts, in the damped steps.
const DAMPS: [f64; 4] = [1e-2, 1.0, 1e2, 1e4];
/// Share of the linear step below which it is of no use and the damped steps are tried.
const STUCK: f64 = 1e-2;
/// Least share of the fit a damped step must gain to be taken.
const GAIN: f64 = 1e-9;
/// Of the golden section of a step: 0.618^60 of it, a few 1e-13.
const SECTIONS: usize = 60;

/// One equation: weights by position of the tenor, value of the weighted moves, weight.
type Row = (Vec<(usize, f64)>, f64, f64);

pub(crate) fn solve(
    reference: &BTreeMap<Tenor, f64>,
    quotes: &BTreeMap<Product, Quote>,
    trust: &BTreeMap<Product, f64>,
) -> Mids {
    let live = Live { quotes, trust };
    let quoted = quotes.keys().flat_map(|p| p.tenors());
    let tenors: BTreeSet<Tenor> = reference.keys().copied().chain(quoted).collect();
    let tenors: Vec<Tenor> = tenors.into_iter().collect();
    let from: Vec<f64> = tenors.iter().map(|t| level_at(reference, *t)).collect();
    let mut moves = vec![0.0; tenors.len()];
    let touched = live.touched(&tenors);
    for _ in 0..STEPS {
        let solve = |rows: &[Row]| least_squares(&tenors, rows, &touched);
        let rows = live.rows(&tenors, &from, &moves);
        let best = solve(&rows);
        // The bounds may change on the way there: the step goes as far as the fit is best on the
        // way, found by golden section (the fit is convex along it, to the curvature of the
        // forwards). Halving until the fit is better stops far short of the first bound crossed or
        // let go, as the step of the bounds that hold may be hundreds of bp: it then crawls and
        // never reaches the bounds (a property found a fly bid crossed by half a bp).
        let fits = |moves: &[f64]| live.misfit(&tenors, &from, moves);
        let now = fits(&moves);
        let share = best_share(|share| fits(&blend(&moves, &best, share)));
        let mut next = blend(&moves, &best, share);
        // The fit made linear again at the end of the step, where the forwards have curved away
        // from the line: a bound on a forward that holds lets the linear step run along it by
        // tens of bp and cross it by its convexity, so the section keeps a millionth of the step
        // and the solve crawls (a property found a fly and a 5y5y, both bounding 2·z10 − z5, stop
        // after 1,000 steps with a 20s30s 0.03 bp over its offer).
        let corrected = solve(&live.rows(&tenors, &from, &best));
        if fits(&corrected) < fits(&next) {
            next = corrected;
        } else if share < STUCK {
            // A step held near where it stands: where a forward and a fly bound nearly the same
            // combination, the linear fit closes the gap between them by running thousands of bp
            // along their linearised weights, neither step above helps, and a bound it holds as an
            // equality is never let go (a property found a fly bid and a 5y5y offer 0.77 bp off
            // each, the 30y held at its offer though lower it met both).
            // Held by each weight in turn, as how far the linear fit can be trusted is not known;
            // a gain under GAIN is rounding, and taking it would crawl to STEPS.
            for damp in DAMPS {
                let mut held = rows.clone();
                let stay = moves.iter().enumerate();
                held.extend(stay.map(|(i, m)| (vec![(i, 1.0)], *m, damp)));
                let damped = solve(&held);
                if fits(&damped) < fits(&next) * (1.0 - GAIN) {
                    next = damped;
                }
            }
        }
        let change = moves.iter().zip(&next).map(|(a, b)| (a - b).abs());
        let change = change.fold(0.0, f64::max);
        if fits(&next) >= now {
            break;
        }
        moves = next;
        if change < DONE {
            break;
        }
    }
    let known = live.known(&tenors, &from, &moves);
    let mids = tenors.iter().enumerate().map(|(i, t)| {
        let own = quotes.get(&Product::Outright(*t));
        let basis = if own.is_some_and(|q| q.bid.is_some() && q.offer.is_some()) {
            Basis::TwoWay
        } else if known[i] {
            Basis::Linked
        } else if touched[i] {
            Basis::Bounded
        } else {
            Basis::Reference
        };
        let mut bp = from[i] + moves[i];
        // Where the quotes cross, its own has the last word.
        let sides = own.and_then(|q| q.bid.zip(q.offer));
        if let Some((bid, offer)) = sides.filter(|(b, o)| b.bp <= o.bp) {
            bp = bp.clamp(bid.bp, offer.bp);
        }
        (*t, Mid { bp, basis })
    });
    Mids(mids.collect())
}

/// The reference at a tenor: between its neighbours by years, flat beyond.
fn level_at(reference: &BTreeMap<Tenor, f64>, tenor: Tenor) -> f64 {
    let before = reference.range(..=tenor).next_back();
    let after = reference.range(tenor..).next();
    match (before, after) {
        (Some((a, x)), Some((b, y))) if a < b => {
            let years = |t: Tenor| f64::from(t.n_years());
            x + (y - x) * (years(tenor) - years(*a)) / (years(*b) - years(*a))
        }
        (Some((_, x)), _) | (None, Some((_, x))) => *x,
        (None, None) => 0.0,
    }
}

/// The quotes and how much each is trusted.
struct Live<'a> {
    quotes: &'a BTreeMap<Product, Quote>,
    trust: &'a BTreeMap<Product, f64>,
}

impl Live<'_> {
    /// The weight of a two-way: its width and its trust.
    fn weight(&self, product: Product, width: f64) -> f64 {
        let trust = self.trust.get(&product).copied().unwrap_or(1.0);
        trust * width.clamp(WIDTHS.0, WIDTHS.1).powi(-2)
    }

    /// A quote is a bound all its own; that of an outright is stiffer than a spread's.
    fn stiff(product: Product) -> f64 {
        if matches!(product, Product::Outright(_)) {
            OWN
        } else {
            STIFF
        }
    }

    /// Which tenors are quoted.
    fn touched(&self, tenors: &[Tenor]) -> Vec<bool> {
        let of: BTreeSet<Tenor> = self.quotes.keys().flat_map(|p| p.tenors()).collect();
        tenors.iter().map(|t| of.contains(t)).collect()
    }

    /// Every quote as equations on the moves, linear at `moves`.
    fn rows(&self, tenors: &[Tenor], from: &[f64], moves: &[f64]) -> Vec<Row> {
        let at = |t: Tenor| tenors.binary_search(&t).ok();
        let z = |t: Tenor| at(t).map(|i| from[i] + moves[i]);
        let mut out = Vec::new();
        for (product, quote) in self.quotes {
            let Some((weights, level)) = product.weights(z).zip(product.level(z)) else {
                continue;
            };
            let weights: Vec<(usize, f64)> = weights
                .into_iter()
                .filter_map(|(t, w)| at(t).map(|i| (i, w)))
                .collect();
            let moved: f64 = weights.iter().map(|(i, w)| w * moves[*i]).sum();
            // The weighted moves that put the level there.
            let mut to =
                |bp: f64, weight: f64| out.push((weights.clone(), moved + bp - level, weight));
            let (bid, offer) = (quote.bid.map(|p| p.bp), quote.offer.map(|p| p.bp));
            if let (Some(bid), Some(offer)) = (bid, offer) {
                let weight = self.weight(*product, offer - bid);
                to((bid + offer) / 2.0, weight);
            }
            if let Some(bid) = bid.filter(|bid| level < *bid) {
                to(bid, Self::stiff(*product));
            }
            if let Some(offer) = offer.filter(|offer| level > *offer) {
                to(offer, Self::stiff(*product));
            }
        }
        out
    }

    /// The sum that the moves are to make least: what each quote misses, and the roughness.
    fn misfit(&self, tenors: &[Tenor], from: &[f64], moves: &[f64]) -> f64 {
        let z = |t: Tenor| tenors.binary_search(&t).ok().map(|i| from[i] + moves[i]);
        let mut sum = roughness(tenors, moves);
        let mut level_known = false;
        for (product, quote) in self.quotes {
            let Some(level) = product.level(z) else {
                return f64::INFINITY;
            };
            let (bid, offer) = (quote.bid.map(|p| p.bp), quote.offer.map(|p| p.bp));
            if let (Some(bid), Some(offer)) = (bid, offer) {
                let weight = self.weight(*product, offer - bid);
                sum += weight * (level - (bid + offer) / 2.0).powi(2);
                level_known |= matches!(product, Product::Outright(_) | Product::Forward { .. });
            }
            let stiff = Self::stiff(*product);
            sum += stiff * bid.map_or(0.0, |bid| (bid - level).max(0.0).powi(2));
            sum += stiff * offer.map_or(0.0, |offer| (level - offer).max(0.0).powi(2));
        }
        if !level_known {
            sum += LEVEL * mean_touched(&self.touched(tenors), moves).powi(2);
        }
        sum
    }

    /// Which tenors the two-way quotes determine: those whose variance is not that of a move
    /// about which nothing is known.
    fn known(&self, tenors: &[Tenor], from: &[f64], moves: &[f64]) -> Vec<bool> {
        let n = tenors.len();
        let mut a = vec![vec![0.0; n]; n];
        for (i, row) in a.iter_mut().enumerate() {
            row[i] = UNKNOWN;
        }
        let at = |t: Tenor| tenors.binary_search(&t).ok();
        let z = |t: Tenor| at(t).map(|i| from[i] + moves[i]);
        for (product, quote) in self.quotes {
            let Some((bid, offer)) = quote.bid.zip(quote.offer) else {
                continue;
            };
            let weights = product.weights(z).unwrap_or_default();
            let w = self.weight(*product, offer.bp - bid.bp);
            for (t, x) in &weights {
                for (u, y) in &weights {
                    if let Some((i, j)) = at(*t).zip(at(*u)) {
                        a[i][j] += w * x * y;
                    }
                }
            }
        }
        let Some(l) = cholesky(a) else {
            return vec![false; n];
        };
        let variance = |i: usize| {
            let mut e = vec![0.0; n];
            e[i] = 1.0;
            substitute(&l, e)[i]
        };
        (0..n).map(|i| variance(i) * UNKNOWN < 1e-3).collect()
    }
}

/// The average move of the quoted tenors, or of all of them if none is.
fn mean_touched(touched: &[bool], moves: &[f64]) -> f64 {
    let all = !touched.contains(&true);
    let on: Vec<f64> = moves
        .iter()
        .zip(touched)
        .filter(|(_, t)| **t || all)
        .map(|(m, _)| *m)
        .collect();
    on.iter().sum::<f64>() / on.len().max(1) as f64
}

/// Weights of the average of the quoted tenors, or of all of them if none is.
fn mean_weights(touched: &[bool]) -> Vec<(usize, f64)> {
    let all = !touched.contains(&true);
    let on: Vec<usize> = (0..touched.len()).filter(|i| touched[*i] || all).collect();
    let share = 1.0 / on.len().max(1) as f64;
    on.into_iter().map(|i| (i, share)).collect()
}

/// The share of the way, from 0 to 1, where `fit` is least: golden section, on a function convex
/// along the way; the whole way if it is no worse.
fn best_share(fit: impl Fn(f64) -> f64) -> f64 {
    let ratio = (5f64.sqrt() - 1.0) / 2.0;
    let (mut lo, mut hi) = (0.0, 1.0);
    let (mut a, mut b) = (hi - ratio * (hi - lo), lo + ratio * (hi - lo));
    let (mut fa, mut fb) = (fit(a), fit(b));
    for _ in 0..SECTIONS {
        if fa <= fb {
            (hi, b, fb) = (b, a, fa);
            a = hi - ratio * (hi - lo);
            fa = fit(a);
        } else {
            (lo, a, fa) = (a, b, fb);
            b = lo + ratio * (hi - lo);
            fb = fit(b);
        }
    }
    let inside = (lo + hi) / 2.0;
    if fit(1.0) <= fit(inside) { 1.0 } else { inside }
}

fn blend(a: &[f64], b: &[f64], share: f64) -> Vec<f64> {
    let between = |(a, b): (&f64, &f64)| a + share * (b - a);
    a.iter().zip(b).map(between).collect()
}

fn roughness(tenors: &[Tenor], moves: &[f64]) -> f64 {
    let pairs = tenors.windows(2).zip(moves.windows(2));
    let of = |(t, m): (&[Tenor], &[f64])| SMOOTH / gap(t) * (m[1] - m[0]).powi(2);
    pairs.map(of).sum()
}

/// Years between two tenors.
fn gap(pair: &[Tenor]) -> f64 {
    f64::from(pair[1].n_years() - pair[0].n_years())
}

/// The moves that fit the rows best.
fn least_squares(tenors: &[Tenor], rows: &[Row], touched: &[bool]) -> Vec<f64> {
    let n = tenors.len();
    let mut a = vec![vec![0.0; n]; n];
    let mut b = vec![0.0; n];
    let mut add = |weights: &[(usize, f64)], value: f64, weight: f64| {
        for (i, x) in weights {
            b[*i] += weight * x * value;
            for (j, y) in weights {
                a[*i][*j] += weight * x * y;
            }
        }
    };
    for (weights, value, weight) in rows {
        add(weights, *value, *weight);
    }
    for (i, pair) in tenors.windows(2).enumerate() {
        add(&[(i, -1.0), (i + 1, 1.0)], 0.0, SMOOTH / gap(pair));
    }
    let says_level = |(weights, _, weight): &Row| {
        let bound = *weight >= STIFF;
        !bound && weights.iter().map(|(_, w)| w).sum::<f64>().abs() > 0.1
    };
    if !rows.iter().any(says_level) {
        add(&mean_weights(touched), 0.0, LEVEL);
    }
    cholesky(a).map_or_else(|| vec![0.0; n], |l| substitute(&l, b))
}

/// Lower triangle L with L·Lᵀ = `a`; `None` unless `a` is positive definite.
fn cholesky(mut a: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    for j in 0..a.len() {
        for i in j..a.len() {
            let dot: f64 = (0..j).map(|k| a[i][k] * a[j][k]).sum();
            let x = a[i][j] - dot;
            if i == j {
                if x <= 0.0 {
                    return None;
                }
                a[j][j] = x.sqrt();
            } else {
                a[i][j] = x / a[j][j];
            }
        }
    }
    Some(a)
}

/// x with L·Lᵀ·x = `b`.
fn substitute(l: &[Vec<f64>], mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for i in 0..n {
        let dot: f64 = (0..i).map(|k| l[i][k] * b[k]).sum();
        b[i] = (b[i] - dot) / l[i][i];
    }
    for i in (0..n).rev() {
        let dot: f64 = (i + 1..n).map(|k| l[k][i] * b[k]).sum();
        b[i] = (b[i] - dot) / l[i][i];
    }
    b
}

/// Solves `a`·x = `b` for a symmetric positive definite `a`.
pub(crate) fn solve_spd(a: Vec<Vec<f64>>, b: Vec<f64>) -> Option<Vec<f64>> {
    Some(substitute(&cholesky(a)?, b))
}
