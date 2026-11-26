//! Swap tenors in whole years (`2y`, `10y`, …).

use std::fmt;
use std::str::FromStr;

/// A tenor in whole years. EUR ZC inflation swaps trade on yearly tenors.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Tenor {
    years: u32,
}

/// Error for an invalid tenor string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid tenor `{0}` (expected e.g. 10y)")]
pub struct ParseTenorError(String);

impl Tenor {
    /// Tenor of `years` years (must be ≥ 1).
    pub fn years(years: u32) -> Option<Self> {
        (years >= 1).then_some(Self { years })
    }

    /// Number of years.
    pub fn n_years(self) -> u32 {
        self.years
    }

    /// Number of months.
    pub fn n_months(self) -> u32 {
        self.years * 12
    }
}

impl fmt::Display for Tenor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}y", self.years)
    }
}

impl FromStr for Tenor {
    type Err = ParseTenorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseTenorError(s.to_owned());
        let digits = s.trim().strip_suffix(['y', 'Y']).ok_or_else(err)?;
        let n: u32 = digits.parse().map_err(|_| err())?;
        Self::years(n).ok_or_else(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tenors() {
        assert_eq!("10y".parse::<Tenor>().unwrap().n_years(), 10);
        assert_eq!("30Y".parse::<Tenor>().unwrap().n_months(), 360);
        assert_eq!("5y".parse::<Tenor>().unwrap().to_string(), "5y");
        for bad in ["0y", "10", "y", "10m", "-1y"] {
            assert!(bad.parse::<Tenor>().is_err(), "{bad}");
        }
    }
}
