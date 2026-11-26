//! The calculator: two prices typed, and what they imply.

use std::collections::BTreeMap;

use infl_core::{Side, Tenor};
use infl_implied::{Board, Chain, Price, Product, Quote};

/// What two prices imply of a product: the trades that give each side.
#[derive(Clone, Debug, PartialEq)]
pub struct Implied {
    pub product: Product,
    pub bid: Option<Chain>,
    pub offer: Option<Chain>,
}

/// Size a typed price is taken to be good for: the calculator is about levels.
const MM: i64 = 1_000_000;

/// The products that the two prices give, from `10y 210/212`, `10s30s 13/`, `10y 210` (its
/// mid) and the like; refused with how to write them.
pub fn calculate(a: &str, b: &str) -> Result<Vec<Implied>, String> {
    let (pa, qa) = typed(a)?;
    let (pb, qb) = typed(b)?;
    if pa == pb {
        return Err("les deux prix portent sur le même produit".into());
    }
    let mut board = Board::new(BTreeMap::new());
    board.set(pa, qa);
    board.set(pb, qb);
    let mut tenors: Vec<Tenor> = pa.tenors();
    tenors.extend(pb.tenors());
    tenors.sort_unstable();
    tenors.dedup();
    let mut out = Vec::new();
    for p in products(&tenors) {
        if p == pa || p == pb {
            continue;
        }
        let bid = board.implied(p, Side::Buy);
        let offer = board.implied(p, Side::Sell);
        if bid.is_some() || offer.is_some() {
            out.push(Implied {
                product: p,
                bid,
                offer,
            });
        }
    }
    Ok(out)
}

/// Every product of the tenors: outrights, spreads, flies, forwards.
fn products(tenors: &[Tenor]) -> Vec<Product> {
    let mut out: Vec<Product> = tenors.iter().map(|t| Product::Outright(*t)).collect();
    for (i, a) in tenors.iter().enumerate() {
        for b in &tenors[i + 1..] {
            out.extend(Product::spread(*a, *b));
            out.extend(b.n_years().checked_sub(a.n_years()).and_then(|n| {
                let length = Tenor::years(n)?;
                Product::forward(*a, length)
            }));
            for c in tenors.iter().filter(|c| **c > *b) {
                out.extend(Product::fly(*a, *b, *c));
            }
        }
    }
    out
}

/// `10y 210/212`, `10y 210/`, `10y /212` or `10y 210` (both sides at 210).
fn typed(text: &str) -> Result<(Product, Quote), String> {
    const EXAMPLE: &str = "écris par exemple `10y 210/212`, `10s30s 13/`, `10y /212` ou `10y 210`";
    let mut words = text.split_whitespace();
    let (Some(name), Some(price), None) = (words.next(), words.next(), words.next()) else {
        return Err(EXAMPLE.into());
    };
    let product: Product = name
        .parse()
        .map_err(|_| format!("produit inconnu `{name}` ; {EXAMPLE}"))?;
    let number = |s: &str| -> Result<f64, String> {
        s.replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("prix illisible `{price}` ; {EXAMPLE}"))
    };
    let quote = match price.split_once('/') {
        None => {
            let p = number(price)?;
            side_quote(Some(p), Some(p))
        }
        Some((bid, offer)) => {
            let bid = (!bid.is_empty()).then(|| number(bid)).transpose()?;
            let offer = (!offer.is_empty()).then(|| number(offer)).transpose()?;
            side_quote(bid, offer)
        }
    };
    if let (Some(b), Some(o)) = (quote.bid, quote.offer)
        && b.bp > o.bp
    {
        return Err(format!("le bid est au-dessus de l'offer dans `{price}`"));
    }
    if quote.bid.is_none() && quote.offer.is_none() {
        return Err(EXAMPLE.into());
    }
    Ok((product, quote))
}

fn side_quote(bid: Option<f64>, offer: Option<f64>) -> Quote {
    let price = |bp: f64| Price { bp, mm: MM };
    Quote {
        bid: bid.map(price),
        offer: offer.map(price),
    }
}
