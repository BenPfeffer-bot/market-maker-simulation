//! Prices given to a broker by voice or message: who, and how a check or a show ends.
//!
//! Mechanics: reference/broker_protocol.md ("Check / repeat / spin").

use std::fmt;

use serde::{Deserialize, Serialize};

/// How many brokers there are (placeholder, reference/assumptions.md).
pub const BROKERS: u8 = 3;

/// A broker, 1 to [`BROKERS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BrokerId(pub u8);

impl BrokerId {
    /// The one called when none is named.
    pub const DEFAULT: Self = Self(1);

    pub fn exists(self) -> bool {
        (1..=BROKERS).contains(&self.0)
    }
}

impl fmt::Display for BrokerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BRK{}", self.0)
    }
}

/// What makes a price given to a broker moot: nothing of it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Moot {
    /// Taken back by the party that gave it.
    Withdrawn,
    /// A print is due or just out.
    Print,
    /// The party that gave it is stopped out.
    StoppedOut,
    /// The instrument is in an auction that opens.
    Auction,
    SessionEnd,
}

impl fmt::Display for Moot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Moot::Withdrawn => "withdrawn",
            Moot::Print => "print",
            Moot::StoppedOut => "stopped out",
            Moot::Auction => "auction",
            Moot::SessionEnd => "end of the session",
        })
    }
}

/// How a check ends, for the owner of the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CheckEnd {
    /// The owner dealt at the price.
    Dealt,
    /// The owner keeps its order.
    Repeated,
    /// No answer by the deadline: the order is killed.
    NoAnswer,
    /// The order traded on the screen meanwhile.
    Filled,
    /// The owner pulled the order meanwhile.
    Pulled,
    /// The limits of the party that gave the price refused it: the order stays.
    Refused,
    Moot(Moot),
}

impl fmt::Display for CheckEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckEnd::Dealt => f.write_str("dealt"),
            CheckEnd::Repeated => f.write_str("repeated"),
            CheckEnd::NoAnswer => f.write_str("no answer, order killed"),
            CheckEnd::Filled => f.write_str("the order traded"),
            CheckEnd::Pulled => f.write_str("the order was pulled"),
            CheckEnd::Refused => f.write_str("the price is off"),
            CheckEnd::Moot(why) => write!(f, "over: {why}"),
        }
    }
}

/// How a show ends, for the party that gave the price.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShowEnd {
    /// Traded in full with the party checked.
    Dealt,
    /// On the screen, or dealt there; what traded with the party checked is not in it.
    Opened {
        order_id: u64,
    },
    /// It was only for the order checked: nothing is shown.
    Private,
    /// Refused by the venue or the limits when it should have been opened or dealt.
    Refused {
        reason: String,
    },
    Moot(Moot),
}

impl fmt::Display for ShowEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ShowEnd::Dealt => f.write_str("dealt"),
            ShowEnd::Opened { order_id } => write!(f, "opened, order #{order_id}"),
            ShowEnd::Private => f.write_str("private, nothing shown"),
            ShowEnd::Refused { reason } => write!(f, "refused: {reason}"),
            ShowEnd::Moot(why) => write!(f, "over: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_three_brokers() {
        let exist: Vec<u8> = (0..=255).filter(|b| BrokerId(*b).exists()).collect();
        assert_eq!(exist, [1, 2, 3]);
        assert!(BrokerId::DEFAULT.exists());
        assert_eq!(BrokerId(2).to_string(), "BRK2");
    }
}
