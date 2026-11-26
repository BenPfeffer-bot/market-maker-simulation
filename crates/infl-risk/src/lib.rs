//! Positions, DV01 buckets, PnL, limits and head-of-desk rules.
//!
//! M3 marks PnL linearly: Σ sign·size·PV01(tenor)·(mark − trade price), with PV01 per
//! EUR mm taken from the full pricer at the session open. Intraday this is within a few
//! EUR per million of a full revaluation. `attribution` splits that PnL by cause and
//! `markout` follows the mid after each flow (M6 debrief).

pub mod attribution;
pub mod book;
pub mod exit;
pub mod hod;
pub mod limits;
pub mod markout;

pub use attribution::{Attribution, PnlSplit, attribute};
pub use book::{BUCKETS, Book, Pv01Table, TradeRecord, TradeRole, TradeVenue, bucket_weights};
pub use exit::exit_pnl;
pub use hod::HeadOfDesk;
pub use limits::{Limits, LimitsConfig};
pub use markout::{Flow, HORIZONS, Horizon, markout_eur, markouts_bp};
