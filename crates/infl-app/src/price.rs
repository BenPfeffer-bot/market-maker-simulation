//! Prices as the desk shows them: one format by kind.

use infl_core::Bp8;
use infl_sim::debrief::Product;

/// A spread price, in decimal bp: signed and in thousandths, so that a column of them lines up.
pub fn spread_px(p: Bp8) -> String {
    let sign = if p.0 < 0 { "" } else { "+" };
    format!("{sign}{p}")
}

/// A price of `what`, in decimal bp: outrights as `208.750`, spreads signed as `+8.500`, an
/// FR–EA spread among them.
pub fn product_px(what: Product, px: Bp8) -> String {
    match what {
        Product::Outright(i) if !i.is_package() => px.to_string(),
        Product::Outright(_) | Product::Spread(_) | Product::Fly(_) => spread_px(px),
    }
}
