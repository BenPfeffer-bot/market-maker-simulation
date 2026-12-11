//! Trading vocabulary shared by venues, agents, risk and the UI.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{BondId, Tenor};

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
    /// French CPI ex-tobacco zero-coupon inflation swap, spot-starting (M8, header flag
    /// `frcpi`). Conventions: `infl_pricing::frzcis`.
    FrZc(Tenor),
    /// The FR–EA spread of a tenor: FR ZC − EA ZC in bp, a package of the two swaps with equal
    /// notionals, bought = FR bought and EA sold (M8). Booked as its two legs, never held.
    FrEa(Tenor),
    /// A government bond of the scenario's universe (with bonds on). Bonds trade on their own
    /// screens, events and book: never on the swap paths.
    Bond(BondId),
}

/// The price index an instrument is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CpiIndex {
    /// Euro-area HICP ex-tobacco (Eurostat).
    HicpXt,
    /// French CPI ex-tobacco (INSEE).
    FrCpiXt,
}

impl fmt::Display for CpiIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CpiIndex::HicpXt => "HICPxT",
            CpiIndex::FrCpiXt => "FRCPIxT",
        })
    }
}

impl Instrument {
    /// The tenor of a swap. Only swaps reach the paths that ask (pillars, PV01, buckets of the
    /// swap book); a bond there is a bug.
    pub fn tenor(self) -> Tenor {
        match self {
            Instrument::HicpZc(t) | Instrument::FrZc(t) | Instrument::FrEa(t) => t,
            Instrument::Bond(b) => panic!("{b} has no tenor: bonds never reach the swap paths"),
        }
    }

    /// The index of the instrument; of its FR leg for an FR–EA package.
    pub fn index(self) -> CpiIndex {
        match self {
            Instrument::HicpZc(_) => CpiIndex::HicpXt,
            Instrument::FrZc(_) | Instrument::FrEa(_) => CpiIndex::FrCpiXt,
            Instrument::Bond(b) => {
                panic!("{b} has no swap index: bonds never reach the swap paths")
            }
        }
    }

    /// An EUR HICPxT outright: the instruments of the outright books, auctions, RFQs and brokers.
    pub fn is_hicp(self) -> bool {
        matches!(self, Instrument::HicpZc(_))
    }

    /// Traded as a package of two legs.
    pub fn is_package(self) -> bool {
        matches!(self, Instrument::FrEa(_))
    }
}

impl fmt::Display for Instrument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Instrument::HicpZc(t) => write!(f, "{t}"),
            Instrument::FrZc(t) => write!(f, "fr{t}"),
            Instrument::FrEa(t) => write!(f, "frea{t}"),
            Instrument::Bond(b) => write!(f, "{b}"),
        }
    }
}

/// Error for an invalid instrument string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown instrument `{0}` (e.g. 10y, fr10y, frea10y)")]
pub struct ParseInstrumentError(String);

impl std::str::FromStr for Instrument {
    type Err = ParseInstrumentError;

    /// `10y`, `fr10y`, `frea10y`, in any case.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let lower = s.trim().to_ascii_lowercase();
        let (make, rest): (fn(Tenor) -> Instrument, &str) =
            if let Some(rest) = lower.strip_prefix("frea") {
                (Instrument::FrEa, rest)
            } else if let Some(rest) = lower.strip_prefix("fr") {
                (Instrument::FrZc, rest)
            } else {
                (Instrument::HicpZc, lower.as_str())
            };
        rest.parse::<Tenor>()
            .map(make)
            .map_err(|_| ParseInstrumentError(s.to_owned()))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    #[test]
    fn fr_instruments_are_typed_and_shown_alike() {
        for (text, instr) in [
            ("fr10y", Instrument::FrZc(ty(10))),
            ("frea5y", Instrument::FrEa(ty(5))),
            ("10y", Instrument::HicpZc(ty(10))),
        ] {
            assert_eq!(text.parse::<Instrument>().unwrap(), instr);
            assert_eq!(instr.to_string(), text);
        }
        assert_eq!(
            "FR10Y".parse::<Instrument>().unwrap(),
            Instrument::FrZc(ty(10))
        );
        assert!("fr".parse::<Instrument>().is_err());
        assert!("frx10y".parse::<Instrument>().is_err());
    }

    #[test]
    fn every_instrument_has_its_tenor_and_index() {
        assert_eq!(Instrument::FrZc(ty(10)).tenor(), ty(10));
        assert_eq!(Instrument::FrEa(ty(5)).tenor(), ty(5));
        assert_eq!(Instrument::HicpZc(ty(2)).index(), CpiIndex::HicpXt);
        assert_eq!(Instrument::FrZc(ty(2)).index(), CpiIndex::FrCpiXt);
        // A package: its long leg is the FR swap; it is never held as a position.
        assert_eq!(Instrument::FrEa(ty(2)).index(), CpiIndex::FrCpiXt);
        assert!(Instrument::FrEa(ty(2)).is_package());
        assert!(!Instrument::FrZc(ty(2)).is_package());
        assert!(Instrument::HicpZc(ty(2)).is_hicp() && !Instrument::FrZc(ty(2)).is_hicp());
    }
}
