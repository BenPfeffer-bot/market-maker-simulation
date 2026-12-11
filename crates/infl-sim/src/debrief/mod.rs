//! Debrief: re-runs a session from its journaled commands, records it, and reveals the
//! agents' intentions (PLAN.md §8, M6).

mod brokers;
mod build;
mod limits;
mod lines;
mod policies;
mod prints;
mod record;
mod reveal;

pub use brokers::{BrokerLine, CheckLine, broker_lines};
pub use build::{CompositeRow, Debrief, FlowRow, Group, LineRow, Markouts, TradeRow};
pub use limits::{
    FirstWarning, LimitUse, LimitsReport, PrintRisk, humanise, limit_name, limits_report,
};
pub use lines::{Counts, Product, TradeLine, trade_lines};
pub use policies::{PolicyLine, policy_lines};
pub use prints::{MOVES_TITLE, PricedPrint, PrintMove, STALE_MS, priced_prints, print_moves};
pub use record::{Recording, Sample, Timeline, record};
pub use reveal::{FlowOutcome, RevealedFlow, reveal};
