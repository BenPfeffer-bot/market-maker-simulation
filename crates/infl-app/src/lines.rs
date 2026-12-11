//! The session's tradable lines, in one order: the HICPxT pillars, then the FR lines (with
//! `frcpi`), then each linker's screen and its breakeven's (with `bonds`). Panels read them here
//! rather than assume a line is an HICP pillar.

use std::fmt;

use infl_core::{BondBook, Bp8, Instrument, Side};
use infl_venue::OrderBook;

use crate::session::Session;

/// A line with a book of its own on the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// An outright swap line on the IDB: an HICPxT pillar, an FR ZC or an FR–EA spread.
    Swap(Instrument),
    /// A linker's screen (real yield) or its cash breakeven's (bp), by the linker's code.
    Bond { code: String, book: BondBook },
}

impl fmt::Display for Line {
    /// As the command bar takes it: `10y`, `fr10y`, `frea10y`, `DBRI33`, `DBRI33BE`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Line::Swap(i) => i.fmt(f),
            Line::Bond { code, book } => write!(f, "{code}{}", book.suffix()),
        }
    }
}

impl Line {
    /// Its prices are spreads, signed: an FR–EA spread, a real yield, a breakeven.
    pub fn is_spread(&self) -> bool {
        match self {
            Line::Swap(i) => i.is_package(),
            Line::Bond { .. } => true,
        }
    }
}

/// Every line of the session, in the order of the module.
pub fn lines(s: &Session) -> Vec<Line> {
    let sim = s.sim();
    let pillars = sim.pillars().iter().map(|t| Instrument::HicpZc(*t));
    let swaps = pillars.chain(sim.fr_lines()).map(Line::Swap);
    let bonds = sim.bond_linkers().into_iter().flat_map(|code| {
        let iota = sim
            .bond_screen(&code)
            .is_some_and(|s| s.sheet_iota_bp.is_some());
        let books = [BondBook::Linker, BondBook::Breakeven, BondBook::Iota];
        let books = &books[..if iota { 3 } else { 2 }];
        books
            .iter()
            .map(|&book| Line::Bond {
                code: code.clone(),
                book,
            })
            .collect::<Vec<_>>()
    });
    let nominals = sim.bond_nominals().into_iter().map(|code| Line::Bond {
        code,
        book: BondBook::Linker,
    });
    swaps.chain(bonds).chain(nominals).collect()
}

/// The swap lines only: the pillars, then the FR lines.
pub fn swap_lines(s: &Session) -> Vec<Instrument> {
    let sim = s.sim();
    let pillars = sim.pillars().iter().map(|t| Instrument::HicpZc(*t));
    pillars.chain(sim.fr_lines()).collect()
}

/// The IDB book of a swap line.
pub fn swap_book(s: &Session, instr: Instrument) -> Option<&OrderBook> {
    let sim = s.sim();
    match sim.pillar_of(instr) {
        Some(k) => Some(sim.order_book(k)),
        None => sim.fr_book(instr),
    }
}

/// Best bid and offer of a line with their sizes, in the line's own terms (a linker's bid is
/// a buyer of the bond, at the higher yield).
pub fn top(s: &Session, line: &Line) -> [Option<(Bp8, i64)>; 2] {
    match line {
        Line::Swap(i) => match swap_book(s, *i) {
            Some(b) => [s.best(b, Side::Buy), s.best(b, Side::Sell)],
            None => [None, None],
        },
        Line::Bond { code, book } => match (s.sim().bond_screen(code), book) {
            (Some(sc), BondBook::Linker) => [sc.linker_bid, sc.linker_offer],
            (Some(sc), BondBook::Breakeven) => [sc.be_bid, sc.be_offer],
            (Some(sc), BondBook::Iota) => [sc.iota_bid, sc.iota_offer],
            // A nominal's own book (`nominals`).
            (None, BondBook::Linker) => match s.sim().nominal_screen(code) {
                Some(n) => [n.bid, n.offer],
                None => [None, None],
            },
            (None, BondBook::Breakeven | BondBook::Iota) => [None, None],
        },
    }
}

/// What a click on a price of `line` prepares: the bid is hit, the offer lifted, for the size
/// shown there.
pub fn take(line: &Line, side: Side, size_mm: i64) -> String {
    let verb = match side {
        Side::Buy => "hit",
        Side::Sell => "lift",
    };
    format!("{verb} {line} {size_mm}")
}
