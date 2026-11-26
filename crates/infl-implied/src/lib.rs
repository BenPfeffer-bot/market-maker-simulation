//! Implied prices of EUR ZC inflation swaps: what live outrights, spreads, flies and forwards
//! say of one another. Pure arithmetic: no I/O, no clock, no randomness.
//!
//! Levels are in bp, sizes in EUR mm. A package trades in DV01: one unit of it is one EUR/bp
//! times its weights, so that its PnL is its DV01 times the move of its level.

pub mod board;
pub mod chain;
pub mod legging;
pub mod mids;
pub mod product;

pub use board::{Board, Price, Quote};
pub use chain::{Arbitrage, Chain, Link, MAX_LINKS, Order, Plan};
pub use legging::{Fill, Legging, legging};
pub use mids::{Basis, Mid, Mids};
pub use product::{Leg, ParseProductError, Product, Pv01, long_from_forward, short_from_forward};
