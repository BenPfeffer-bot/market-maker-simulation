//! The player's trades as the desk names them: a package is one line, with its two legs.

use std::fmt;

use infl_core::{Bp8, Instrument, Party, Side, SimTime, SpreadId, spread_px_text};
use infl_risk::{TradeRecord, TradeRole, TradeVenue};

/// What is traded at one price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    Outright(Instrument),
    Spread(SpreadId),
}

impl Product {
    /// A price of it, in decimal bp: the unit is written for a spread only, whose price is
    /// next to outright levels.
    pub fn px_text(self, px: Bp8) -> String {
        match self {
            Self::Outright(_) => px.to_string(),
            Self::Spread(_) => format!("{} bp", spread_px_text(px)),
        }
    }
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outright(i) => i.fmt(f),
            Self::Spread(s) => s.fmt(f),
        }
    }
}

impl From<Instrument> for Product {
    fn from(i: Instrument) -> Self {
        Self::Outright(i)
    }
}

/// One trade of the player: an outright, or a package.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeLine {
    pub t: SimTime,
    pub what: Product,
    pub side: Side,
    pub px: Bp8,
    /// EUR mm; of the long leg for a package.
    pub size_mm: i64,
    pub counterparty: Party,
    pub role: TradeRole,
    /// Indices of its records: one, or the short leg and the long leg of a package.
    pub legs: Vec<usize>,
}

impl TradeLine {
    pub fn is_package(&self) -> bool {
        matches!(self.what, Product::Spread(_))
    }
}

/// The records of `Book::trades` as lines, in order. The legs of a package are consecutive,
/// the short one first, and their prices differ by exactly that of the package.
pub fn trade_lines(trades: &[TradeRecord]) -> Vec<TradeLine> {
    let mut lines = Vec::new();
    let mut k = 0;
    while let Some(first) = trades.get(k) {
        let package = trades.get(k + 1).and_then(|long| package(first, long));
        let legs: Vec<usize> = match package {
            Some(_) => vec![k, k + 1],
            None => vec![k],
        };
        k += legs.len();
        // Of a package, the long leg has its side and its size.
        let t = &trades[k - 1];
        let (what, px) = package.unwrap_or((t.instr.into(), t.px));
        lines.push(TradeLine {
            t: t.t,
            what,
            side: t.side,
            px,
            size_mm: t.size_mm,
            counterparty: t.counterparty,
            role: t.role,
            legs,
        });
    }
    lines
}

/// The package two records are the legs of, and its price.
fn package(short: &TradeRecord, long: &TradeRecord) -> Option<(Product, Bp8)> {
    let TradeVenue::Spread(_) = short.venue else {
        return None;
    };
    if short.venue != long.venue {
        return None;
    }
    let spread = SpreadId::new(short.instr.tenor(), long.instr.tenor())?;
    Some((Product::Spread(spread), Bp8(long.px.0 - short.px.0)))
}

/// Outright trades and packages, counted apart: the two legs of a package are neither two
/// trades nor volume of their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub trades: usize,
    /// Of the outright trades, EUR mm.
    pub volume_mm: i64,
    pub packages: usize,
    /// Of the long legs of the packages, EUR mm.
    pub packages_mm: i64,
}

impl Counts {
    pub fn of<'a>(lines: impl IntoIterator<Item = &'a TradeLine>) -> Self {
        let mut c = Self::default();
        for l in lines {
            if l.is_package() {
                c.packages += 1;
                c.packages_mm += l.size_mm;
            } else {
                c.trades += 1;
                c.volume_mm += l.size_mm;
            }
        }
        c
    }
}

/// `1 trade, volume 25mm, 2 packages, size 35mm`; no packages, no mention of them.
impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let (n, mm) = (self.trades, self.volume_mm);
        write!(f, "{n} trade{}, volume {mm}mm", s(n))?;
        if self.packages > 0 {
            let (n, mm) = (self.packages, self.packages_mm);
            write!(f, ", {n} package{}, size {mm}mm", s(n))?;
        }
        Ok(())
    }
}
