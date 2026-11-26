//! `Bp8`: a rate expressed as an integer number of eighths of a basis point.
//!
//! Desk convention: EUR inflation swap levels are quoted
//! in basis points with a tick of 1/8 bp, e.g. 244.875 bp = 2.44875%
//! (decision of 2026-11-24; it replaces the percent of the desk review of 2026-11-23).
//! 1 bp8 = 0.125 bp = 0.00125% = 0.0000125 (decimal rate).

use std::fmt;
use std::str::FromStr;

/// A rate on the 1/8 bp grid. `Bp8(1959)` = 244.875 bp = 2.44875%.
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
pub struct Bp8(pub i64);

/// Error returned when a price string cannot be parsed into a [`Bp8`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid price `{input}`: {reason}")]
pub struct ParseBp8Error {
    input: String,
    reason: String,
}

impl ParseBp8Error {
    fn new(input: &str, reason: impl Into<String>) -> Self {
        Self {
            input: input.to_owned(),
            reason: reason.into(),
        }
    }
}

impl Bp8 {
    /// Number of ticks in one basis point.
    pub const PER_BP: i64 = 8;

    /// Rate in basis points (e.g. 244.875).
    pub fn as_bp(self) -> f64 {
        self.0 as f64 / 8.0
    }

    /// Rate in percent (e.g. 2.44875).
    pub fn as_percent(self) -> f64 {
        self.0 as f64 / 800.0
    }

    /// Rate as a decimal (e.g. 0.0244875). Use this in pricing.
    pub fn as_rate(self) -> f64 {
        self.0 as f64 / 80_000.0
    }

    /// Nearest tick to a decimal rate (ties away from zero).
    pub fn from_rate_nearest(rate: f64) -> Self {
        Bp8((rate * 80_000.0).round() as i64)
    }

    /// Decimal bp string with exactly 3 decimals, e.g. `244.875`.
    pub fn to_bp_string(self) -> String {
        // 1 bp8 = 125 thousandths of a bp.
        let a = u128::from(self.0.unsigned_abs()) * 125;
        let sign = if self.0 < 0 { "-" } else { "" };
        format!("{sign}{}.{:03}", a / 1_000, a % 1_000)
    }
}

/// Displays in decimal bp, as ZC outrights are shown on screen (decision of 2026-11-24):
/// `208.750`, never `208 3/4` nor a percent. Three decimals so that columns align. Fractions
/// are spoken by the broker only.
impl fmt::Display for Bp8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_bp_string())
    }
}

/// Parses a non-negative decimal string into an integer number of `10^-scale` units,
/// without floating point. Returns `None` if malformed or more than `scale` decimals.
pub(crate) fn parse_fixed(s: &str, scale: u32) -> Option<i64> {
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, f),
        None => (s, ""),
    };
    if int.is_empty() && frac.is_empty() {
        return None;
    }
    if !int.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if frac.len() > scale as usize {
        return None;
    }
    let int_v: i64 = if int.is_empty() { 0 } else { int.parse().ok()? };
    let mut frac_v: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().ok()?
    };
    frac_v *= 10_i64.pow(scale - frac.len() as u32);
    int_v.checked_mul(10_i64.pow(scale))?.checked_add(frac_v)
}

/// How a price is written.
const DECIMALS: &str = "write decimals (244.875)";

/// The price a short form the desk does not write stands for: `244+7` or `244 7/8` are
/// 244.875. `None` if `s` is no such form, `Some(None)` if it is one of no price.
pub(crate) fn short_form(s: &str) -> Option<Option<Bp8>> {
    let s = s.trim();
    let (neg, body) = match s.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, s),
    };
    if !body.contains(['+', '/']) && !body.contains(char::is_whitespace) {
        return None;
    }
    let digits = |s: &str| {
        let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| s.parse::<i64>().ok()).flatten()
    };
    let value = || {
        let (bp, eighths) = if let Some((bp, eighth)) = body.split_once('+') {
            (bp, digits(eighth).filter(|e| *e < 8 && eighth.len() == 1)?)
        } else {
            let (bp, fraction) = body.split_once(char::is_whitespace)?;
            let (num, den) = fraction.trim().split_once('/')?;
            let (num, den) = (digits(num)?, digits(den)?);
            let fraction = matches!(den, 2 | 4 | 8) && 0 < num && num < den;
            (bp, fraction.then(|| num * (8 / den))?)
        };
        let ticks = digits(bp)?.checked_mul(Bp8::PER_BP)?.checked_add(eighths)?;
        Some(Bp8(if neg { -ticks } else { ticks }))
    };
    Some(value())
}

/// How a price is written, for the refusal of a short form that stands for `px`.
pub(crate) fn write_decimals(px: Option<String>) -> String {
    px.map_or_else(|| DECIMALS.to_owned(), |px| format!("write {px}"))
}

const NOT_A_PRICE: &str = "not a price in bp (244.875)";
const OFF_GRID: &str = "off the 1/8 bp grid; prices are in bp (244.875)";
const TOO_MANY_DECIMALS: &str = "more than 3 decimals; prices are in bp (244.875)";

/// Decimal bp on the tick grid, with an optional leading `-`: `245`, `245.5`, `244.875`. Any
/// other form is refused (decision of 2026-11-25), a short one with its decimals.
impl FromStr for Bp8 {
    type Err = ParseBp8Error;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let s = input.trim();
        let (neg, body) = match s.strip_prefix('-') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, s),
        };
        if body.is_empty() {
            return Err(ParseBp8Error::new(input, "empty"));
        }
        if let Some(px) = short_form(s) {
            let write = write_decimals(px.map(Self::to_bp_string));
            let reason = format!("prices are in bp, {write}");
            return Err(ParseBp8Error::new(input, reason));
        }
        // Thousandths of a bp; one tick is 125 of them.
        let units = parse_fixed(body, 3).ok_or_else(|| {
            let decimals = body.split_once('.').map_or(0, |(_, d)| d.len());
            let reason = if decimals > 3 {
                TOO_MANY_DECIMALS
            } else {
                NOT_A_PRICE
            };
            ParseBp8Error::new(input, reason)
        })?;
        if units % 125 != 0 {
            return Err(ParseBp8Error::new(input, OFF_GRID));
        }
        let ticks = units / 125;
        Ok(Bp8(if neg { -ticks } else { ticks }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn p(s: &str) -> i64 {
        s.parse::<Bp8>().unwrap().0
    }

    /// Why `s` is not a price.
    fn refused(s: &str) -> String {
        s.parse::<Bp8>().expect_err(s).to_string()
    }

    // Golden: 244.875 × 8 = 1959 ticks.
    #[test]
    fn golden_parse_decimal() {
        assert_eq!(p("244.875"), 1959);
        assert_eq!(p(" 244.875 "), 1959);
    }

    // Decision of 2026-11-25: only decimals; a refusal shows the same price as it is written.
    #[test]
    fn a_short_form_is_refused_and_told_how_to_write_it() {
        for (bad, says) in [
            ("244+7", "write 244.875"),
            ("244 7/8", "write 244.875"),
            ("245 1/4", "write 245.250"),
            ("245 1/2", "write 245.500"),
            ("245+0", "write 245.000"),
            ("-1 1/8", "write -1.125"),
            ("-244+7", "write -244.875"),
            // No price to show.
            ("244+8", "write decimals"),
            ("244+", "write decimals"),
            ("244.5+1", "write decimals"),
            ("+3", "write decimals"),
            ("244 3/5", "write decimals"),
            ("244 8/8", "write decimals"),
            ("244 7", "write decimals"),
            ("7/8", "write decimals"),
            ("9223372036854775807+7", "write decimals"),
        ] {
            let e = refused(bad);
            assert!(e.contains(says), "{bad}: {e}");
            assert!(e.contains("prices are in bp"), "{bad}: {e}");
        }
    }

    // Golden: 245 bp = 1960 ticks; 245 1/4 = 1962; 245 1/2 = 1964; 245 3/4 = 1966.
    #[test]
    fn golden_parse_whole_quarters_halves() {
        assert_eq!(p("245"), 1960);
        assert_eq!(p("245.000"), 1960);
        assert_eq!(p("245.25"), 1962);
        assert_eq!(p("245.5"), 1964);
        assert_eq!(p("245.75"), 1966);
    }

    // Golden: -0.125 bp = -1 tick; -1.125 bp = -9; half a bp = 4; 2.5 bp = 20, not 2.5%.
    #[test]
    fn golden_parse_negative_and_small() {
        assert_eq!(p("-0.125"), -1);
        assert_eq!(p("-1.125"), -9);
        assert_eq!(p("-244.875"), -1959);
        assert_eq!(p("0"), 0);
        assert_eq!(p(".5"), 4);
        assert_eq!(p("2.5"), 20);
    }

    #[test]
    fn rejects_off_grid_and_malformed_with_a_plain_reason() {
        for (bad, says) in [
            ("244.8", "1/8 bp grid"),
            ("244.06", "1/8 bp grid"),
            ("244.8750", "3 decimals"),
            ("abc", "not a price in bp"),
            ("", "empty"),
            ("  ", "empty"),
            ("-", "empty"),
            ("--8", "not a price in bp"),
            (".", "not a price in bp"),
        ] {
            let e = refused(bad);
            assert!(e.contains(says), "{bad}: {e}");
        }
    }

    // 2.45 bp = 19.6 ticks: a percent typed by habit, and the trader is told.
    #[test]
    fn a_percent_typed_by_habit_is_told_that_prices_are_in_bp() {
        for bad in ["2.45", "2.44875", "2.0875", "2.44+7", "2.44 7/8", "-0.01"] {
            let e = refused(bad);
            assert!(e.contains("prices are in bp"), "{bad}: {e}");
        }
    }

    // 1959 / 8 = 244.875; 1962 / 8 = 245.25; 1960 / 8 = 245; -1 / 8 = -0.125.
    #[test]
    fn golden_display() {
        assert_eq!(Bp8(1959).to_string(), "244.875");
        assert_eq!(Bp8(1962).to_string(), "245.250");
        assert_eq!(Bp8(1960).to_string(), "245.000");
        assert_eq!(Bp8(-1).to_string(), "-0.125");
        assert_eq!(Bp8(-9).to_string(), "-1.125");
        assert_eq!(Bp8(0).to_string(), "0.000");
        assert_eq!(Bp8(1959).to_bp_string(), "244.875");
        assert_eq!(Bp8(-1).to_bp_string(), "-0.125");
    }

    #[test]
    fn golden_conversions() {
        let x = Bp8(1959);
        assert!((x.as_bp() - 244.875).abs() < 1e-12);
        assert!((x.as_percent() - 2.44875).abs() < 1e-12);
        assert!((x.as_rate() - 0.0244875).abs() < 1e-15);
        assert_eq!(Bp8::from_rate_nearest(0.0244875), x);
        assert_eq!(Bp8::from_rate_nearest(0.02449), Bp8(1959)); // 1959.2 → 1959
    }

    // i64::MAX = 9,223,372,036,854,775,807 ticks; / 8 = 1,152,921,504,606,846,975 bp and 7
    // eighths; i64::MIN is one tick further from zero: 1,152,921,504,606,846,976 bp.
    #[test]
    fn golden_display_of_the_largest_price() {
        let text = |x| Bp8(x).to_bp_string();
        assert_eq!(text(i64::MAX), "1152921504606846975.875");
        assert_eq!(text(i64::MIN), "-1152921504606846976.000");
    }

    // A price is read in thousandths of a bp, which overflow above 9,223,372,036,854,775.807 bp:
    // the largest one on the grid below it is 9,223,372,036,854,775.75 = 73,786,976,294,838,206
    // ticks (× 8). Nothing the sim could mean is near it (`MAX_OUTRIGHT_PX`).
    #[test]
    fn a_price_too_large_for_its_type_is_refused() {
        for bad in [
            "9223372036854775807.875",
            "1152921504606846976.000",
            "-1152921504606846976.875",
            "1152921504606846976",
            "92233720368547758070",
        ] {
            assert!(bad.parse::<Bp8>().is_err(), "{bad}");
        }
        assert_eq!(p("9223372036854775.75"), 73_786_976_294_838_206);
        assert!("9223372036854775.875".parse::<Bp8>().is_err());
    }

    proptest! {
        #[test]
        fn every_price_displays(n in any::<i64>()) {
            let _ = Bp8(n).to_string();
        }

        // The sane range is ± 2,000 bp = 16,000 ticks (`MAX_OUTRIGHT_PX`).
        #[test]
        fn display_round_trips(n in -100_000i64..100_000) {
            let x = Bp8(n);
            prop_assert_eq!(x.to_string().parse::<Bp8>().unwrap(), x);
            prop_assert_eq!(x.to_bp_string().parse::<Bp8>().unwrap(), x);
        }

        #[test]
        fn ordering_matches_rate(a in -100_000i64..100_000, b in -100_000i64..100_000) {
            prop_assert_eq!(Bp8(a) < Bp8(b), Bp8(a).as_rate() < Bp8(b).as_rate());
        }
    }
}
