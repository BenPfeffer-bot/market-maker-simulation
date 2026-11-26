//! `SimTime`: simulation time, driven only by the event clock (never the wall clock).

use std::fmt;
use std::str::FromStr;

/// Milliseconds since the scenario epoch (00:00 local time on the scenario date).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct SimTime(pub i64);

/// Error for an invalid `HH:MM[:SS]` string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid time `{0}` (expected HH:MM or HH:MM:SS)")]
pub struct ParseSimTimeError(String);

impl SimTime {
    pub const SECOND: i64 = 1_000;
    pub const MINUTE: i64 = 60 * Self::SECOND;
    pub const HOUR: i64 = 60 * Self::MINUTE;
    pub const DAY: i64 = 24 * Self::HOUR;

    pub fn from_hms(h: i64, m: i64, s: i64) -> Self {
        SimTime(h * Self::HOUR + m * Self::MINUTE + s * Self::SECOND)
    }

    pub fn millis(self) -> i64 {
        self.0
    }

    /// `self` plus `ms` milliseconds.
    pub fn plus(self, ms: i64) -> Self {
        SimTime(self.0 + ms)
    }

    /// Elapsed time from `earlier` to `self`, in days of 24 hours.
    pub fn days_since(self, earlier: SimTime) -> f64 {
        (self.0 - earlier.0) as f64 / Self::DAY as f64
    }
}

impl fmt::Display for SimTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.0.div_euclid(Self::SECOND);
        write!(f, "{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }
}

impl FromStr for SimTime {
    type Err = ParseSimTimeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseSimTimeError(s.to_owned());
        let parts: Vec<&str> = s.trim().split(':').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(err());
        }
        let num = |p: &str, max: i64| p.parse::<i64>().ok().filter(|v| (0..max).contains(v));
        let h = num(parts[0], 48).ok_or_else(err)?;
        let m = num(parts[1], 60).ok_or_else(err)?;
        let sec = if parts.len() == 3 {
            num(parts[2], 60).ok_or_else(err)?
        } else {
            0
        };
        Ok(Self::from_hms(h, m, sec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_parse_display() {
        let t: SimTime = "11:00".parse().unwrap();
        assert_eq!(t.millis(), 39_600_000);
        assert_eq!(t.to_string(), "11:00:00");
        assert_eq!(
            "07:30:15".parse::<SimTime>().unwrap(),
            SimTime::from_hms(7, 30, 15)
        );
        for bad in ["7", "25:61", "aa:00", "10:00:00:00"] {
            assert!(bad.parse::<SimTime>().is_err(), "{bad}");
        }
        assert!(
            (SimTime::from_hms(18, 0, 0).days_since(SimTime::from_hms(6, 0, 0)) - 0.5).abs()
                < 1e-15
        );
    }
}
