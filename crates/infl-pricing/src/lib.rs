//! Instrument pricing: ZCIS, spreads, flies, linkers, nominals, cash breakevens, IOTA,
//! PV01, carry and roll-down.

pub mod asw;
pub mod bond;
pub mod breakeven;
pub mod linker;
pub mod sheet;
pub mod zcis;

pub use zcis::{Direction, Zcis, ZcisRisk, ZcisValuation};

/// Errors raised while pricing.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PricingError {
    #[error(transparent)]
    Curve(#[from] infl_curves::CurveError),
    #[error("bond: {0}")]
    Bond(String),
}
