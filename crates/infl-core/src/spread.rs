//! ZC spreads: the pair of tenors, its price and its two outright legs.
//!
//! Conventions (defaults awaiting the desk, PLAN.md Q5 and Q8; no public source): `AsBs` is
//! ZC(B) − ZC(A), quoted in bp in eighths, and may be negative; buying it is a steepener, long
//! inflation in B and short in A; its size is the notional of B. Each convention lives in one
//! function or constant of this module.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::tick::{parse_fixed, short_form, write_decimals};
use crate::{Bp8, Instrument, Side, Tenor};

/// A ZC spread between two tenors, the short one first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SpreadId {
    short: Tenor,
    long: Tenor,
}

/// Error for input that is not a spread or a spread price.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseSpreadError(String);

/// The spreads the broker quotes, as (short, long) years (default awaiting the desk).
const LISTED: [(u32, u32); 4] = [(2, 5), (2, 10), (5, 10), (10, 30)];

impl SpreadId {
    /// `None` unless `short` is shorter than `long`.
    pub fn new(short: Tenor, long: Tenor) -> Option<Self> {
        (short < long).then_some(Self { short, long })
    }

    /// The spreads the broker quotes.
    pub fn listed() -> Vec<Self> {
        let of = |(a, b)| Self::new(Tenor::years(a)?, Tenor::years(b)?);
        LISTED.into_iter().filter_map(of).collect()
    }

    pub fn short(self) -> Tenor {
        self.short
    }

    pub fn long(self) -> Tenor {
        self.long
    }

    pub fn short_leg(self) -> Instrument {
        Instrument::HicpZc(self.short)
    }

    pub fn long_leg(self) -> Instrument {
        Instrument::HicpZc(self.long)
    }

    /// What a trade of the spread on `side` does: (instrument, side) of the short leg, then of
    /// the long leg.
    pub fn legs(self, side: Side) -> [(Instrument, Side); 2] {
        [(self.short_leg(), side.opposite()), (self.long_leg(), side)]
    }
}

impl fmt::Display for SpreadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}s{}s", self.short.n_years(), self.long.n_years())
    }
}

impl From<SpreadId> for String {
    fn from(s: SpreadId) -> Self {
        s.to_string()
    }
}

impl TryFrom<String> for SpreadId {
    type Error = ParseSpreadError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl FromStr for SpreadId {
    type Err = ParseSpreadError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let tenor = |years: &str| {
            let digits = !years.is_empty() && years.bytes().all(|b| b.is_ascii_digit());
            Tenor::years(digits.then(|| years.parse().ok())??)
        };
        input
            .strip_suffix(['s', 'S'])
            .and_then(|s| s.split_once(['s', 'S']))
            .and_then(|(a, b)| Self::new(tenor(a)?, tenor(b)?))
            .ok_or_else(|| ParseSpreadError(format!("unknown spread `{input}` (e.g. 5s10s)")))
    }
}

/// Notional of the short leg for `size_mm` of the long leg, EUR mm: DV01-neutral with the PV01s
/// of the day (EUR/bp per mm), to the nearest mm, at least 1 (default awaiting the desk).
pub fn spread_legs(size_mm: i64, pv01_short: f64, pv01_long: f64) -> i64 {
    ((size_mm as f64 * pv01_long / pv01_short).round() as i64).max(1)
}

/// Prices of the (short, long) legs of a spread done at `px`, from the screen mid of the short
/// leg in eighths of a bp (default awaiting the desk): the short leg at that mid, to the
/// nearest eighth, half away from zero; the long leg at the short one plus the spread, exactly.
pub fn leg_prices(short_mid_bp8: f64, px: Bp8) -> (Bp8, Bp8) {
    let short = Bp8(short_mid_bp8.round() as i64);
    (short, Bp8(short.0 + px.0))
}

/// Parses a spread price in decimal bp: `8.5`, `-21.25`. Refused unless it is a multiple of
/// 1/8 bp; a short form is refused with its decimals.
pub fn parse_spread_px(input: &str) -> Result<Bp8, ParseSpreadError> {
    if let Some(px) = short_form(input) {
        let write = write_decimals(px.map(spread_px_text));
        return Err(ParseSpreadError(format!(
            "bad spread price `{input}`: in bp, {write}"
        )));
    }
    let (negative, body) = match input.trim().strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, input.trim()),
    };
    // Thousandths of a bp: an eighth is 125 of them.
    let eighths = parse_fixed(body, 3)
        .filter(|thousandths| thousandths % 125 == 0)
        .map(|thousandths| thousandths / 125);
    match eighths {
        Some(e) => Ok(Bp8(if negative { -e } else { e })),
        None => Err(ParseSpreadError(format!(
            "bad spread price `{input}`: in bp, a multiple of 1/8 (8.5, -21.25)"
        ))),
    }
}

/// A spread price in decimal bp: `8.5`, `-21.25`, `0`.
pub fn spread_px_text(px: Bp8) -> String {
    let thousandths = u128::from(px.0.unsigned_abs()) * 125;
    let sign = if px.0 < 0 { "-" } else { "" };
    let text = format!("{sign}{}.{:03}", thousandths / 1_000, thousandths % 1_000);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> SpreadId {
        s.parse().unwrap()
    }

    #[test]
    fn a_spread_is_two_tenors_the_short_one_first() {
        let s = id("5s10s");
        assert_eq!((s.short().n_years(), s.long().n_years()), (5, 10));
        assert_eq!(s.to_string(), "5s10s");
        assert_eq!(id("5S10S"), s);
        for bad in [
            "", "s", "5s", "10s5s", "5s5s", "0s5s", "5s10", "5y10y", "s10s", "5s10s30s", "-5s10s",
            "+5s10s", "10y", "5s 10s",
        ] {
            assert!(bad.parse::<SpreadId>().is_err(), "{bad}");
        }
        assert_eq!(SpreadId::new(s.long(), s.short()), None);
        assert_eq!(SpreadId::new(s.short(), s.short()), None);
    }

    #[test]
    fn a_spread_is_journaled_as_its_name() {
        let j = serde_json::to_string(&id("10s30s")).unwrap();
        assert_eq!(j, "\"10s30s\"");
        assert_eq!(serde_json::from_str::<SpreadId>(&j).unwrap(), id("10s30s"));
        assert!(serde_json::from_str::<SpreadId>("\"30s10s\"").is_err());
    }

    #[test]
    fn four_spreads_are_listed_in_order() {
        let listed: Vec<String> = SpreadId::listed().iter().map(|s| s.to_string()).collect();
        assert_eq!(listed, ["2s5s", "2s10s", "5s10s", "10s30s"]);
        assert!(SpreadId::listed().windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn golden_text_of_the_largest_price() {
        // i64::MAX eighths = 1,152,921,504,606,846,975 bp and 7/8.
        assert_eq!(spread_px_text(Bp8(i64::MAX)), "1152921504606846975.875");
        assert_eq!(spread_px_text(Bp8(i64::MIN)), "-1152921504606846976");
    }

    #[test]
    fn buying_a_spread_buys_the_long_tenor_and_sells_the_short_one() {
        let zc = |y| Instrument::HicpZc(Tenor::years(y).unwrap());
        let s = id("10s30s");
        assert_eq!(
            s.legs(Side::Buy),
            [(zc(10), Side::Sell), (zc(30), Side::Buy)]
        );
        assert_eq!(
            s.legs(Side::Sell),
            [(zc(10), Side::Buy), (zc(30), Side::Sell)]
        );
        assert_eq!((s.short_leg(), s.long_leg()), (zc(10), zc(30)));
    }

    #[test]
    fn golden_sizes_of_10s30s() {
        // PV01 of 100mm: 10y 92,000 EUR/bp, 30y 243,000, so 920 and 2,430 per mm: 2.641304mm
        // of 10y per mm of 30y.
        // 10mm of 30y = 24,300 EUR/bp = 26.413mm of 10y → 26mm (23,920 EUR/bp, 380 left over).
        // 25mm: 66.03 → 66. 100mm: 264.13 → 264. 1mm: 2.64 → 3.
        let short = |mm| spread_legs(mm, 920.0, 2_430.0);
        assert_eq!([10, 25, 100, 1].map(short), [26, 66, 264, 3]);
    }

    #[test]
    fn golden_sizes_of_2s5s_and_their_rounding() {
        // 195 and 480 EUR/bp per mm, 2.461538 per mm: 25mm of 5y = 12,000 EUR/bp = 61.54mm of
        // 2y → 62mm. 2mm = 4.92 → 5. 13mm = exactly 32mm.
        let short = |mm| spread_legs(mm, 195.0, 480.0);
        assert_eq!([25, 2, 13].map(short), [62, 5, 32]);
        // Half a mm rounds away from zero (2.5 → 3), and a leg is never empty (0.25 → 1).
        assert_eq!(spread_legs(1, 400.0, 1_000.0), 3);
        assert_eq!(spread_legs(1, 400.0, 100.0), 1);
        // An absurd size saturates.
        assert_eq!(spread_legs(i64::MAX, 100.0, 200.0), i64::MAX);
    }

    #[test]
    fn golden_leg_prices_of_2s5s_at_a_negative_price() {
        // 2y 223.5 / 224.5: mid 224 bp = 1792 eighths. 2s5s done at −21.25 bp = −170 eighths:
        // 5y at 1792 − 170 = 1622 eighths = 202.75 bp.
        let (short, long) = leg_prices(1_792.0, Bp8(-170));
        assert_eq!((short, long), (Bp8(1_792), Bp8(1_622)));
        assert!((long.as_bp() - 202.75).abs() < 1e-12);
    }

    #[test]
    fn golden_rounding_of_the_short_leg_at_half_an_eighth() {
        // Mids are halves of an eighth: half goes away from zero, on both sides of zero. The
        // long leg is the rounded short leg plus the spread, so their difference is the price.
        for (mid, short) in [
            (1_664.5, 1_665),
            (1_664.0, 1_664),
            (0.5, 1),
            (-0.5, -1),
            (-12.5, -13),
            (-12.0, -12),
        ] {
            for px in [Bp8(68), Bp8(-170), Bp8(0)] {
                let (s, l) = leg_prices(mid, px);
                assert_eq!(s, Bp8(short), "{mid}");
                assert_eq!(l.0 - s.0, px.0, "{mid}");
            }
        }
    }

    #[test]
    fn prices_are_bp_on_the_eighths() {
        // 8.5 bp = 68 eighths; −21.25 = −170.
        for (text, eighths) in [
            ("8.5", 68),
            ("9", 72),
            ("-21.25", -170),
            ("0", 0),
            ("-0.125", -1),
            (".875", 7),
            ("8.500", 68),
        ] {
            assert_eq!(parse_spread_px(text).unwrap(), Bp8(eighths), "{text}");
        }
        for bad in [
            "",
            "-",
            "8.1",
            "8.0625",
            "8.3",
            "8+",
            "8+8",
            "8.5+4",
            "+4",
            "8 1/2",
            "x",
            "--8",
            "8,5",
            "1e3",
            "8.1250001",
            "99999999999999999999",
            "9223372036854775807",
            "8+12",
        ] {
            assert!(parse_spread_px(bad).is_err(), "{bad}");
        }
        assert!(
            parse_spread_px("8.1")
                .unwrap_err()
                .to_string()
                .contains("1/8"),
            "the refusal says why"
        );
        for (bad, says) in [
            ("8+4", "write 8.5"),
            ("8+0", "write 8"),
            ("-21+2", "write -21.25"),
            ("8 1/2", "write 8.5"),
            ("8+12", "write decimals"),
        ] {
            let e = parse_spread_px(bad).unwrap_err().to_string();
            assert!(e.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn prices_read_back_in_decimal_bp() {
        for (eighths, text) in [
            (68, "8.5"),
            (-170, "-21.25"),
            (0, "0"),
            (-1, "-0.125"),
            (72, "9"),
            (65, "8.125"),
        ] {
            assert_eq!(spread_px_text(Bp8(eighths)), text);
            assert_eq!(parse_spread_px(text).unwrap(), Bp8(eighths));
        }
    }
}
