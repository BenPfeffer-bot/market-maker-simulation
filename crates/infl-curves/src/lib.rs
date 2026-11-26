//! Term structures: CPI fixings, seasonality, inflation index curve, EUR discount curve,
//! nominal govie curves.

pub mod discount;
pub mod fixings;
pub mod forwards;
pub mod inflation;
pub mod reference;
pub mod releases;
pub mod seasonality;
pub mod spread;

pub use discount::DiscountCurve;
pub use fixings::FixingSeries;
pub use forwards::forward_zc;
pub use inflation::InflationCurve;
pub use seasonality::Seasonality;
pub use spread::SpreadCurve;

/// Errors raised while building or querying curves.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CurveError {
    #[error("fixings file line {line}: {reason}")]
    FixingsParse { line: usize, reason: String },
    #[error("missing fixing for {0}")]
    MissingFixing(infl_core::YearMonth),
    #[error("seasonality needs {needed} monthly changes ending {end}, found {found}")]
    SeasonalityWindow {
        end: infl_core::YearMonth,
        needed: usize,
        found: usize,
    },
    #[error("curve needs at least one pillar, with strictly increasing tenors")]
    BadPillars,
}
