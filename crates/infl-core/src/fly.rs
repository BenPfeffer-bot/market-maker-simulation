//! ZC flies: three tenors, the price of the belly against the wings, and the three outright legs.
//!
//! Conventions (defaults awaiting
//! the desk, PLAN.md Q5 and Q8): `AsBsCs` is 2·ZC(B) − ZC(A) − ZC(C), quoted in bp in eighths, and
//! may be negative (PLAN.md §2.3; the usual butterfly of rates, twice the body less the wings:
//! Huggins & Schaller, *Fixed Income Relative Value Analysis*, Bloomberg Press 2013, ch. 6).
//! Buying it is long inflation in the belly and short in both wings; its size is the notional of
//! the belly; each wing carries half the belly's DV01 (the "50:50" weighting, same source). Each
//! convention lives in one function or constant of this module. Prices are typed and shown as
//! spread prices (`crate::spread::parse_spread_px`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Bp8, Instrument, Side, Tenor};

/// A ZC fly on three tenors, shortest first: the wings around the belly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct FlyId {
    short: Tenor,
    belly: Tenor,
    long: Tenor,
}

/// Error for input that is not a fly.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ParseFlyError(String);

/// The flies the broker quotes, as (short, belly, long) years (default awaiting the desk).
const LISTED: [(u32, u32, u32); 2] = [(2, 5, 10), (5, 10, 30)];

impl FlyId {
    /// `None` unless the tenors are in increasing order.
    pub fn new(short: Tenor, belly: Tenor, long: Tenor) -> Option<Self> {
        (short < belly && belly < long).then_some(Self { short, belly, long })
    }

    /// The flies the broker quotes.
    pub fn listed() -> Vec<Self> {
        let of = |(a, b, c)| Self::new(Tenor::years(a)?, Tenor::years(b)?, Tenor::years(c)?);
        LISTED.into_iter().filter_map(of).collect()
    }

    pub fn short(self) -> Tenor {
        self.short
    }

    pub fn belly(self) -> Tenor {
        self.belly
    }

    pub fn long(self) -> Tenor {
        self.long
    }

    /// The (short, belly, long) legs.
    pub fn instruments(self) -> [Instrument; 3] {
        [self.short, self.belly, self.long].map(Instrument::HicpZc)
    }

    /// What a trade of the fly on `side` does: (instrument, side) of the short wing, the belly,
    /// the long wing.
    pub fn legs(self, side: Side) -> [(Instrument, Side); 3] {
        let [short, belly, long] = self.instruments();
        let wing = side.opposite();
        [(short, wing), (belly, side), (long, wing)]
    }
}

impl fmt::Display for FlyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = [self.short, self.belly, self.long].map(Tenor::n_years);
        write!(f, "{a}s{b}s{c}s")
    }
}

impl From<FlyId> for String {
    fn from(s: FlyId) -> Self {
        s.to_string()
    }
}

impl TryFrom<String> for FlyId {
    type Error = ParseFlyError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl FromStr for FlyId {
    type Err = ParseFlyError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let tenor = |years: &str| {
            let digits = !years.is_empty() && years.bytes().all(|b| b.is_ascii_digit());
            Tenor::years(digits.then(|| years.parse().ok())??)
        };
        let parts: Option<Vec<Tenor>> = input
            .strip_suffix(['s', 'S'])
            .map(|s| s.split(['s', 'S']).map(tenor).collect())
            .unwrap_or(None);
        match parts.as_deref() {
            Some(&[a, b, c]) => Self::new(a, b, c),
            _ => None,
        }
        .ok_or_else(|| ParseFlyError(format!("unknown fly `{input}` (e.g. 2s5s10s)")))
    }
}

/// A fly trades in whole lots of this much belly, EUR mm (default awaiting the desk): every order,
/// so every fill. A wing is rounded to a whole mm per fill, so a small fill is not DV01-neutral:
/// 1mm of 5s10s30s carries 1mm of 30y for 0.19mm neutral, and the wing trades at its mid. At a
/// lot of 10mm a wing is within about 20 % of neutral.
pub const FLY_LOT_MM: i64 = 10;

/// A fly's size when none is typed: the outright clip, in whole lots.
pub const DEFAULT_FLY_MM: i64 = fly_lots(crate::DEFAULT_CLIP_MM);

/// `size_mm` rounded down to whole lots.
pub const fn fly_lots(size_mm: i64) -> i64 {
    size_mm / FLY_LOT_MM * FLY_LOT_MM
}

/// Notional of one wing for `size_mm` of the belly, EUR mm: half the belly's DV01, with the PV01s
/// of the day (EUR/bp per mm), to the nearest mm, half away from zero, at least 1 (default
/// awaiting the desk).
pub fn fly_legs(size_mm: i64, pv01_belly: f64, pv01_wing: f64) -> i64 {
    ((size_mm as f64 * pv01_belly / (2.0 * pv01_wing)).round() as i64).max(1)
}

/// Prices of the (short, belly, long) legs of a fly done at `px`, from the screen mids of the
/// wings in eighths of a bp (default awaiting the desk): each wing at its mid, to the nearest
/// eighth, half away from zero; the long wing one eighth up when the belly would otherwise fall
/// on half an eighth; the belly at `(px + short + long) / 2`, so that `2·belly − short − long`
/// is the price exactly.
pub fn fly_leg_prices(short_mid_bp8: f64, long_mid_bp8: f64, px: Bp8) -> (Bp8, Bp8, Bp8) {
    let short = short_mid_bp8.round() as i64;
    let long = long_mid_bp8.round() as i64;
    let long = long + (px.0 + short + long).rem_euclid(2);
    let belly = (px.0 + short + long) / 2;
    (Bp8(short), Bp8(belly), Bp8(long))
}

/// The price of a fly from prices of its legs: 2·belly − short − long.
pub fn fly_px(short: Bp8, belly: Bp8, long: Bp8) -> Bp8 {
    Bp8(2 * belly.0 - short.0 - long.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> FlyId {
        s.parse().unwrap()
    }

    fn zc(years: u32) -> Instrument {
        Instrument::HicpZc(Tenor::years(years).unwrap())
    }

    #[test]
    fn a_fly_is_three_tenors_shortest_first() {
        let f = id("2s5s10s");
        let years = [f.short(), f.belly(), f.long()].map(Tenor::n_years);
        assert_eq!(years, [2, 5, 10]);
        assert_eq!(f.to_string(), "2s5s10s");
        assert_eq!(id("2S5S10S"), f);
        for bad in [
            "",
            "s",
            "2s5s",
            "5s10s",
            "5s2s10s",
            "2s2s10s",
            "2s5s5s",
            "10s5s2s",
            "0s5s10s",
            "2s5s10",
            "2y5y10y",
            "2s5s10s30s",
            "s5s10s",
            "-2s5s10s",
            "+2s5s10s",
            "2s 5s10s",
            "2ss5s10s",
        ] {
            assert!(bad.parse::<FlyId>().is_err(), "{bad}");
        }
        let (a, b, c) = (f.short(), f.belly(), f.long());
        assert_eq!(FlyId::new(b, a, c), None);
        assert_eq!(FlyId::new(a, a, c), None);
        assert_eq!(FlyId::new(a, c, c), None);
        assert_eq!(FlyId::new(a, b, c), Some(f));
        assert!(
            "5s2s10s"
                .parse::<FlyId>()
                .unwrap_err()
                .to_string()
                .contains("2s5s10s"),
            "the refusal shows how a fly is written"
        );
    }

    #[test]
    fn a_fly_is_journaled_as_its_name() {
        let j = serde_json::to_string(&id("5s10s30s")).unwrap();
        assert_eq!(j, "\"5s10s30s\"");
        assert_eq!(serde_json::from_str::<FlyId>(&j).unwrap(), id("5s10s30s"));
        assert!(serde_json::from_str::<FlyId>("\"10s5s30s\"").is_err());
    }

    #[test]
    fn two_flies_are_listed_in_order() {
        let listed: Vec<String> = FlyId::listed().iter().map(|f| f.to_string()).collect();
        assert_eq!(listed, ["2s5s10s", "5s10s30s"]);
        assert!(FlyId::listed().windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn buying_a_fly_buys_the_belly_and_sells_the_wings() {
        let f = id("5s10s30s");
        assert_eq!(
            f.legs(Side::Buy),
            [
                (zc(5), Side::Sell),
                (zc(10), Side::Buy),
                (zc(30), Side::Sell)
            ]
        );
        assert_eq!(
            f.legs(Side::Sell),
            [
                (zc(5), Side::Buy),
                (zc(10), Side::Sell),
                (zc(30), Side::Buy)
            ]
        );
        assert_eq!(f.instruments(), [zc(5), zc(10), zc(30)]);
    }

    #[test]
    fn golden_wings_of_2s5s10s() {
        // PV01 per mm: 2y 195, 5y 480, 10y 920 EUR/bp. 25mm of 5y = 12,000 EUR/bp; each wing
        // carries half, 6,000: 2y 6,000 / 195 = 30.77 → 31mm; 10y 6,000 / 920 = 6.52 → 7mm.
        assert_eq!(fly_legs(25, 480.0, 195.0), 31);
        assert_eq!(fly_legs(25, 480.0, 920.0), 7);
        // 100mm: 24,000 / 195 = 123.08 → 123; 24,000 / 920 = 26.09 → 26.
        assert_eq!(fly_legs(100, 480.0, 195.0), 123);
        assert_eq!(fly_legs(100, 480.0, 920.0), 26);
    }

    #[test]
    fn golden_wings_of_5s10s30s_and_their_rounding() {
        // 10y 920, 5y 480, 30y 2,430 EUR/bp per mm. 25mm of 10y = 23,000 EUR/bp, half 11,500:
        // 5y 11,500 / 480 = 23.96 → 24mm; 30y 11,500 / 2,430 = 4.73 → 5mm.
        assert_eq!(fly_legs(25, 920.0, 480.0), 24);
        assert_eq!(fly_legs(25, 920.0, 2_430.0), 5);
        // 1mm of belly: 460 / 2,430 = 0.19: a wing is never empty.
        assert_eq!(fly_legs(1, 920.0, 2_430.0), 1);
        // Half a mm rounds away from zero: 1 × 1,000 / (2 × 200) = 2.5 → 3.
        assert_eq!(fly_legs(1, 1_000.0, 200.0), 3);
        // An absurd size saturates.
        assert_eq!(fly_legs(i64::MAX, 200.0, 100.0), i64::MAX);
    }

    #[test]
    fn sizes_round_down_to_whole_lots() {
        assert_eq!([9, 10, 25, 40].map(fly_lots), [0, 10, 20, 40]);
        assert_eq!(DEFAULT_FLY_MM, 20);
    }

    #[test]
    fn golden_leg_prices_of_2s5s10s() {
        // 2y mid 224 bp = 1,792 eighths; 10y mid 240.5 bp = 1,924 eighths. Fly done at −3.5 bp =
        // −28 eighths: −28 + 1,792 + 1,924 = 3,688, even, so the 5y is 1,844 eighths = 230.5 bp.
        // Check: 2 × 230.5 − 224 − 240.5 = −3.5.
        let (a, b, c) = fly_leg_prices(1_792.0, 1_924.0, Bp8(-28));
        assert_eq!((a, b, c), (Bp8(1_792), Bp8(1_844), Bp8(1_924)));
        assert!((b.as_bp() - 230.5).abs() < 1e-12);
        // At −3.375 bp = −27 eighths the sum is 3,689, odd: the 10y goes up to 1,925 and the 5y
        // is 3,690 / 2 = 1,845. Check: 2 × 1,845 − 1,792 − 1,925 = −27.
        let (a, b, c) = fly_leg_prices(1_792.0, 1_924.0, Bp8(-27));
        assert_eq!((a, b, c), (Bp8(1_792), Bp8(1_845), Bp8(1_925)));
    }

    #[test]
    fn golden_rounding_of_the_wings_on_both_sides_of_zero() {
        // Wings at half an eighth go away from zero: −12.5 → −13, 0.5 → 1. At px 0 the sum
        // −13 + 1 = −12 is even, belly −6; at px 1 it is odd, the long wing goes to 2 and the
        // belly is (1 − 13 + 2) / 2 = −5. Check: 2 × −5 + 13 − 2 = 1.
        assert_eq!(
            fly_leg_prices(-12.5, 0.5, Bp8(0)),
            (Bp8(-13), Bp8(-6), Bp8(1))
        );
        assert_eq!(
            fly_leg_prices(-12.5, 0.5, Bp8(1)),
            (Bp8(-13), Bp8(-5), Bp8(2))
        );
        // Whatever the mids and the price, the legs give the price back exactly.
        for (short, long) in [
            (1_664.5, 1_700.0),
            (1_664.0, -3.5),
            (0.0, 0.0),
            (-7.5, -8.5),
        ] {
            for px in [Bp8(68), Bp8(-170), Bp8(0), Bp8(-1), Bp8(3)] {
                let (a, b, c) = fly_leg_prices(short, long, px);
                assert_eq!(fly_px(a, b, c), px, "{short} {long} {px:?}");
                assert_eq!(a.0 as f64, short.abs().round().copysign(short));
                assert!((c.0 as f64 - long).abs() <= 1.5, "{long} → {c:?}");
            }
        }
    }

    #[test]
    fn golden_price_of_three_legs() {
        // 2 × 230.5 − 224 − 240.5 = −3.5 bp: 2 × 1,844 − 1,792 − 1,924 = −28 eighths.
        assert_eq!(fly_px(Bp8(1_792), Bp8(1_844), Bp8(1_924)), Bp8(-28));
        assert_eq!(fly_px(Bp8(0), Bp8(0), Bp8(0)), Bp8(0));
    }
}
