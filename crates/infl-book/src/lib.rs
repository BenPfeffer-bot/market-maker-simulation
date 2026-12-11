//! What the player concretely holds, from its trades and the public marks only.
//!
//! - [`line`]: what a position is in, as a trait, so that a bond is a line like a swap;
//! - [`fill`]: the player's trades, and where each was done;
//! - [`position`]: net and gross, average entry, realised and open PnL, PnL by origin;
//! - [`risk`]: ladder, buckets, level, slope and curvature, forwards and adjacent spreads;
//! - [`hedge`]: what each trade offsets, what is left over and since when;
//! - [`whatif`]: curve moves, the cost of going flat, the smallest trades that flatten;
//! - [`carry`]: carry and roll-down per day of a ZC swap;
//! - [`history`]: the position over the day.
//!
//! Pure: no clock, no I/O, and nothing here reaches the sim.

pub mod carry;
pub mod fill;
pub mod hedge;
pub mod history;
pub mod line;
pub mod position;
pub mod risk;
pub mod whatif;

pub use carry::{CarryBase, CarryTerms, MonthAccrual};
pub use fill::{Channel, Feed, Fill, fills};
pub use hedge::{Hedges, Lot, Offset, hedges};
pub use history::{Point, path};
pub use line::{CarryRoll, Line, LineId, ZcLine};
pub use position::{Origins, Position, origins, positions};
pub use risk::{Exposure, Shape, adjacent_spreads, forwards, ladder_buckets};
pub use whatif::{Exit, Move, Suggestion, Target, go_flat, suggest, surprise_bp};
