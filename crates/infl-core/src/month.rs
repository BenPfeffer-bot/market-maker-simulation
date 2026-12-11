//! `YearMonth`: a calendar month, the unit of CPI fixings.

use std::fmt;
use std::str::FromStr;

use chrono::{Datelike, NaiveDate};

/// A calendar month (e.g. 2025-12), ordered chronologically.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct YearMonth {
    year: i32,
    month: u32,
}

/// Error for an invalid `YYYY-MM` string or month number.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid month `{0}` (expected YYYY-MM)")]
pub struct ParseYearMonthError(String);

impl YearMonth {
    /// Builds a month; `month` must be 1–12.
    pub fn new(year: i32, month: u32) -> Option<Self> {
        (1..=12).contains(&month).then_some(Self { year, month })
    }

    /// Month containing `date`.
    pub fn of(date: NaiveDate) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
        }
    }

    pub fn year(self) -> i32 {
        self.year
    }

    /// Month number 1–12.
    pub fn month(self) -> u32 {
        self.month
    }

    fn ordinal(self) -> i64 {
        i64::from(self.year) * 12 + i64::from(self.month) - 1
    }

    fn from_ordinal(o: i64) -> Self {
        Self {
            year: o.div_euclid(12) as i32,
            month: (o.rem_euclid(12) + 1) as u32,
        }
    }

    /// `self` shifted by `n` months (negative goes back).
    pub fn add_months(self, n: i32) -> Self {
        Self::from_ordinal(self.ordinal() + i64::from(n))
    }

    /// Number of months from `self` to `later` (negative if `later` is earlier).
    pub fn months_until(self, later: Self) -> i32 {
        (later.ordinal() - self.ordinal()) as i32
    }

    /// First calendar day of the month.
    pub fn first_day(self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.year, self.month, 1).expect("valid month")
    }

    /// A month as the desk types a fixing: `mar27` (March 2027), any case, in the 2000s.
    pub fn parse_short(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        let (name, yy) = (s.get(..3)?, s.get(3..)?);
        if yy.len() != 2 || !yy.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let month = SHORT.iter().position(|m| *m == name)? as u32 + 1;
        Self::new(2000 + yy.parse::<i32>().ok()?, month)
    }

    /// As [`Self::parse_short`] reads it: `mar27`.
    pub fn short(self) -> String {
        format!("{}{:02}", SHORT[self.month as usize - 1], self.year % 100)
    }
}

const SHORT: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

impl fmt::Display for YearMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl FromStr for YearMonth {
    type Err = ParseYearMonthError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseYearMonthError(s.to_owned());
        let (y, m) = s.trim().split_once('-').ok_or_else(err)?;
        let y: i32 = y.parse().map_err(|_| err())?;
        let m: u32 = m.parse().map_err(|_| err())?;
        Self::new(y, m).ok_or_else(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixing_month_is_typed_short() {
        assert_eq!(YearMonth::parse_short("Mar27"), YearMonth::new(2027, 3));
        assert_eq!(YearMonth::new(2026, 12).unwrap().short(), "dec26");
        for bad in [
            "mar2027", "xyz27", "mar", "mar2x", "dbr33", "10y", "mar-1", "mar+1",
        ] {
            assert_eq!(YearMonth::parse_short(bad), None, "{bad}");
        }
    }

    fn ym(s: &str) -> YearMonth {
        s.parse().unwrap()
    }

    #[test]
    fn golden_month_arithmetic() {
        // Swap effective 2026-03-05, 3-month lag → reference month 2025-12.
        assert_eq!(ym("2026-03").add_months(-3), ym("2025-12"));
        assert_eq!(ym("2025-12").add_months(120), ym("2035-12"));
        assert_eq!(ym("2025-12").add_months(1), ym("2026-01"));
        assert_eq!(ym("2025-12").months_until(ym("2036-03")), 123);
        assert_eq!(ym("2026-01").months_until(ym("2025-12")), -1);
    }

    #[test]
    fn parse_and_display() {
        assert_eq!(ym("2025-07").to_string(), "2025-07");
        assert!("2025-13".parse::<YearMonth>().is_err());
        assert!("2025".parse::<YearMonth>().is_err());
        assert!(ym("2025-12") < ym("2026-01"));
    }
}
