//! Abstraction over where exogenous market inputs come from (replay, live-hybrid).

use infl_core::{DriverId, Headline, MacroPrint, SimTime};

/// One exogenous input to the market engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MarketInput {
    Driver { driver: DriverId, value: f64 },
    Print(MacroPrint),
    Headline(Headline),
}

/// A time-ordered stream of market inputs. Implementations must be deterministic for
/// a given seed (replay) or journal everything they emit (live).
pub trait MarketDataSource {
    /// Time of the next input, if any.
    fn peek_time(&self) -> Option<SimTime>;
    /// Next input, in non-decreasing time order.
    fn pop(&mut self) -> Option<(SimTime, MarketInput)>;
}
