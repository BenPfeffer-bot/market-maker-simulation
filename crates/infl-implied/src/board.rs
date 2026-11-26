//! Live quotes of outrights, spreads, flies and forwards.

use std::collections::{BTreeMap, BTreeSet};

use infl_core::{Bp8, Side, Tenor};

use crate::mids::{Mids, solve};
use crate::{Chain, Link, Product, Pv01};
use crate::{chain, chain::Arbitrage};

/// A price and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Price {
    pub bp: f64,
    pub mm: i64,
}

impl Price {
    pub fn at(px: Bp8, mm: i64) -> Self {
        Self { bp: px.as_bp(), mm }
    }
}

/// The best bid and offer of a product, either of which may be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quote {
    pub bid: Option<Price>,
    pub offer: Option<Price>,
}

impl Quote {
    /// What one trades at on `side`: buys at the offer, sells at the bid.
    pub fn against(self, side: Side) -> Option<Price> {
        match side {
            Side::Buy => self.offer,
            Side::Sell => self.bid,
        }
    }

    fn is_empty(self) -> bool {
        self.bid.is_none() && self.offer.is_none()
    }
}

/// A quote that is live says something.
const LEAST_TRUST: f64 = 1e-3;

/// The live quotes. Nothing derived from them is ever put back, so no price feeds itself.
#[derive(Clone, Debug, Default)]
pub struct Board {
    reference: BTreeMap<Tenor, f64>,
    quotes: BTreeMap<Product, Quote>,
    /// Of the quotes that count less than a fresh one.
    trust: BTreeMap<Product, f64>,
}

impl Board {
    /// `reference`: last known outrights, bp, used only where the quotes say nothing.
    pub fn new(reference: BTreeMap<Tenor, f64>) -> Self {
        Self {
            reference,
            quotes: BTreeMap::new(),
            trust: BTreeMap::new(),
        }
    }

    /// Replaces the quote of a product, fresh; an empty one is forgotten.
    pub fn set(&mut self, product: Product, quote: Quote) {
        self.set_trusted(product, quote, 1.0);
    }

    /// The same for a quote that weighs less in the mids, as an old one: `trust` from 0 to 1, by
    /// which its weight is multiplied. It still bounds them, and trades, as any other.
    pub fn set_trusted(&mut self, product: Product, quote: Quote, trust: f64) {
        self.trust.remove(&product);
        if trust < 1.0 {
            self.trust.insert(product, trust.max(LEAST_TRUST));
        }
        if quote.is_empty() {
            self.quotes.remove(&product);
        } else {
            self.quotes.insert(product, quote);
        }
    }

    pub fn quote(&self, product: Product) -> Quote {
        self.quotes.get(&product).copied().unwrap_or_default()
    }

    /// Mids of the outrights that fit the quotes best, see [`crate::mids`].
    pub fn mids(&self) -> Mids {
        solve(&self.reference, &self.quotes, &self.trust)
    }

    /// The best bid (`Side::Buy`) or offer of `product` that its other quotes give, see
    /// [`crate::chain`]; never its own.
    pub fn implied(&self, product: Product, side: Side) -> Option<Chain> {
        chain::best(&self.quotes, &self.around(product), product, side)
    }

    /// The best of its own price and of the implied one, its own at the same level.
    pub fn best(&self, product: Product, side: Side) -> Option<Chain> {
        // To sell it there, as to anyone's bid.
        let own = self.quote(product).against(side.opposite());
        let own = own.map(|price| Chain {
            target: product,
            side,
            bp: price.bp,
            links: vec![Link {
                product,
                side: side.opposite(),
                bp: price.bp,
                mm: price.mm,
                weight: 1.0,
            }],
        });
        let implied = self.implied(product, side);
        match (own, implied) {
            (Some(own), Some(implied)) => {
                let better = (implied.bp - own.bp) * side.sign() as f64 > chain::SAME;
                Some(if better { implied } else { own })
            }
            (own, implied) => own.or(implied),
        }
    }

    /// The trades that lock a gain now, at least 1mm each, the largest gain first: a quote
    /// against the chain of others that gives it better. Each set of quotes once, seen from its
    /// longest outright if there is one.
    pub fn arbitrages(&self, pv01: &Pv01) -> Vec<Arbitrage> {
        let mut from: Vec<Product> = self.quotes.keys().copied().collect();
        from.sort_by_key(|p| match p {
            Product::Outright(t) => (0, u32::MAX - t.n_years(), *p),
            _ => (1, 0, *p),
        });
        let mut seen: BTreeSet<Vec<(Product, Side)>> = BTreeSet::new();
        let mut all: Vec<Arbitrage> = Vec::new();
        for product in from {
            let z = self.around(product);
            for side in [Side::Buy, Side::Sell] {
                let found = self.quote(product).against(side).and_then(|price| {
                    // Bought here, sold where the others bid for it.
                    let chain = chain::best(&self.quotes, &z, product, side)?;
                    chain::arbitrage(price, &chain, pv01, |t| z.get(&t).copied())
                });
                if let Some(a) = found {
                    let mut of: Vec<_> = a.links.iter().map(|l| (l.product, l.side)).collect();
                    of.sort();
                    if seen.insert(of) {
                        all.push(a);
                    }
                }
            }
        }
        all.sort_by(|a, b| b.edge_eur.total_cmp(&a.edge_eur));
        all
    }

    /// Where forwards are linear: the mids, if one is involved.
    fn around(&self, target: Product) -> BTreeMap<Tenor, f64> {
        let forward = |p: &Product| matches!(p, Product::Forward { .. });
        if !forward(&target) && !self.quotes.keys().any(forward) {
            return BTreeMap::new();
        }
        self.mids().iter().map(|(t, m)| (t, m.bp)).collect()
    }
}
