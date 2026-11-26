//! Trading vocabulary shared by venues, agents, risk and the UI.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Tenor;

/// Who is acting. Dealers and clients are simulated agents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Party {
    Player,
    Dealer(u8),
    Client(u16),
}

impl fmt::Display for Party {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Party::Player => write!(f, "YOU"),
            Party::Dealer(i) => write!(f, "DLR{i}"),
            Party::Client(i) => write!(f, "CLI{i}"),
        }
    }
}

/// Side of an inflation trade. `Buy` = pay fixed / receive inflation = long inflation
/// (desk wording to confirm, PLAN.md Q6). A higher breakeven price is worse for a buyer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    /// +1 for Buy, −1 for Sell.
    pub fn sign(self) -> i64 {
        match self {
            Side::Buy => 1,
            Side::Sell => -1,
        }
    }

    pub fn opposite(self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }

    /// True if `a` is a better price than `b` for someone on this side.
    pub fn prefers(self, a: crate::Bp8, b: crate::Bp8) -> bool {
        match self {
            Side::Buy => a < b,
            Side::Sell => a > b,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        })
    }
}

/// A tradable instrument. M3 covers HICPxT ZC outrights; spreads, flies, FRCPI, linkers
/// and nominals extend this enum later without changing the venue or risk APIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Instrument {
    /// EUR HICPxT zero-coupon inflation swap, spot-starting.
    HicpZc(Tenor),
}

impl Instrument {
    pub fn tenor(self) -> Tenor {
        match self {
            Instrument::HicpZc(t) => t,
        }
    }
}

impl fmt::Display for Instrument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Instrument::HicpZc(t) => write!(f, "{t}"),
        }
    }
}

/// What a broker's auction covers. Only swaps are modelled so far; the other segments open
/// no session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Segment {
    Swaps,
    Nominals,
    Fixings,
    IlBonds,
}

impl fmt::Display for Segment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Segment::Swaps => "swaps",
            Segment::Nominals => "nominals",
            Segment::Fixings => "fixings",
            Segment::IlBonds => "IL bonds",
        })
    }
}
