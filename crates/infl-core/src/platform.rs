//! A broker's auction platforms: their kinds, their lines, and how an axe or an enquiry ends.
//!
//! Mechanics: `reference/assumptions.md` ("Platforms"). A platform freezes a mid per line; the
//! traders are invited, and those who join post interests at the frozen mids.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Bp8, Instrument, Side, SpreadId, Tenor, spread_px_text};

/// Smallest interest on a platform and smallest axe, EUR mm (D, reference/assumptions.md): below
/// it one would only look for who is there.
pub const PLATFORM_MIN_MM: i64 = 10;

/// What a platform trades, and what its members see of the interests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    /// Nothing is shown.
    SwapsDark,
    /// A line with interest flashes, without side or size.
    SwapsFlash,
    Fixings,
    Rolls,
    Nominals,
    IlBonds,
}

impl PlatformKind {
    /// Its members see which lines have interest.
    pub fn flashes(self) -> bool {
        self != Self::SwapsDark
    }

    /// It may hold that line. The instruments of the other kinds do not exist yet.
    pub fn holds(self, line: PlatformLine) -> bool {
        match line {
            PlatformLine::Outright(Instrument::HicpZc(_)) | PlatformLine::Spread(_) => {
                matches!(self, Self::SwapsDark | Self::SwapsFlash)
            }
        }
    }
}

impl fmt::Display for PlatformKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SwapsDark => "swaps dark",
            Self::SwapsFlash => "swaps flash",
            Self::Fixings => "fixings",
            Self::Rolls => "rolls",
            Self::Nominals => "nominals",
            Self::IlBonds => "IL bonds",
        })
    }
}

/// What is traded at one frozen mid on a platform. Bonds, fixings and rolls are added here
/// with their instruments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum PlatformLine {
    Outright(Instrument),
    Spread(SpreadId),
}

/// Error for input that is not a line of a platform.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown line `{0}` (e.g. 10y or 5s10s)")]
pub struct ParseLineError(String);

impl PlatformLine {
    /// The outrights it trades.
    pub fn instruments(self) -> Vec<Instrument> {
        match self {
            Self::Outright(i) => vec![i],
            Self::Spread(s) => vec![s.short_leg(), s.long_leg()],
        }
    }
}

impl PlatformLine {
    /// A price of it, as it is shown: `209.000`, of a spread `8.5`.
    pub fn px_text(self, px: Bp8) -> String {
        match self {
            Self::Outright(_) => px.to_string(),
            Self::Spread(_) => spread_px_text(px),
        }
    }
}

impl fmt::Display for PlatformLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outright(i) => i.fmt(f),
            Self::Spread(s) => s.fmt(f),
        }
    }
}

impl FromStr for PlatformLine {
    type Err = ParseLineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let spread = s.parse().map(Self::Spread);
        let outright = || s.parse::<Tenor>().map(|t| Instrument::HicpZc(t).into());
        spread
            .or_else(|_| outright())
            .map_err(|_| ParseLineError(s.to_owned()))
    }
}

impl From<Instrument> for PlatformLine {
    fn from(i: Instrument) -> Self {
        Self::Outright(i)
    }
}

impl From<PlatformLine> for String {
    fn from(l: PlatformLine) -> Self {
        l.to_string()
    }
}

impl TryFrom<String> for PlatformLine {
    type Error = ParseLineError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

/// Why an axe left the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AxeEnd {
    /// Traded in full.
    Done,
    /// Taken down by its owner.
    Withdrawn,
    /// Its owner passed on an enquiry, or did not answer it.
    NotFirm,
    /// Too old.
    Expired,
    /// A print is due or just out.
    Print,
    /// Its owner is stopped out.
    StoppedOut,
}

impl fmt::Display for AxeEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Done => "done",
            Self::Withdrawn => "withdrawn",
            Self::NotFirm => "taken down: an enquiry was not dealt",
            Self::Expired => "expired",
            Self::Print => "print",
            Self::StoppedOut => "stopped out",
        })
    }
}

/// How an enquiry on an axe ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnquiryEnd {
    Dealt,
    /// The owner of the axe passed.
    Passed,
    NoAnswer,
    /// The owner's price was not good enough.
    Away,
    /// The axe is gone.
    Moot,
}

impl fmt::Display for EnquiryEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dealt => "dealt",
            Self::Passed => "passed",
            Self::NoAnswer => "no answer",
            Self::Away => "price not accepted",
            Self::Moot => "moot",
        })
    }
}

/// A side as a trader types it: buy or sell.
pub fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_an_outright_or_a_spread_and_is_journaled_as_its_name() {
        for name in ["10y", "5s10s", "1y", "10s30s"] {
            let line: PlatformLine = name.parse().unwrap();
            assert_eq!(line.to_string(), name);
            let j = serde_json::to_string(&line).unwrap();
            assert_eq!(j, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<PlatformLine>(&j).unwrap(), line);
        }
        for bad in ["", "10", "10s5s", "bund"] {
            assert!(bad.parse::<PlatformLine>().is_err(), "{bad}");
        }
        let legs = |s: &str| s.parse::<PlatformLine>().unwrap().instruments();
        assert_eq!(legs("5s10s"), [legs("5y"), legs("10y")].concat());
    }

    #[test]
    fn only_the_swap_kinds_hold_the_lines_that_exist() {
        for name in ["10y", "5s10s"] {
            let line = name.parse().unwrap();
            for (kind, holds) in [
                (PlatformKind::SwapsDark, true),
                (PlatformKind::SwapsFlash, true),
                (PlatformKind::Fixings, false),
                (PlatformKind::Rolls, false),
                (PlatformKind::Nominals, false),
                (PlatformKind::IlBonds, false),
            ] {
                assert_eq!(kind.holds(line), holds, "{kind} {name}");
            }
        }
        assert!(!PlatformKind::SwapsDark.flashes() && PlatformKind::SwapsFlash.flashes());
    }
}
