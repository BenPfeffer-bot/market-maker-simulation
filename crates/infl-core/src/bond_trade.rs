//! Trading government bonds: which bond, which book, cash prices, and the conventions of the
//! linker and cash breakeven screens.
//!
//! Conventions ((D) placeholders awaiting the desk, bonds design §2 and §7):
//! - a linker is quoted in real yield and a cash breakeven in bp, both on the quarter of a bp
//!   (two eighths of [`Bp8`]) (D);
//! - a linker book is a book of yield where **buying the bond is selling yield**: its bid yield
//!   is above its offer yield, as yield screens show it ([`book_side`]);
//! - buying a breakeven buys the linker and sells its comparator: long inflation, like `mine` on
//!   a swap;
//! - the comparator's face is DV01-neutral in yield, to the whole mm, at least 1 (D);
//! - the legs of a breakeven: the linker at its screen mid to the nearest quarter, half away
//!   from zero, and the comparator at that plus the breakeven, exactly (D, as the spreads');
//! - the quoted real clean price is rounded to 0.001 (D): [`Price`].

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Bp8, Side};

/// A bond of the scenario's universe, by its place in `bonds.toml` (from 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BondId(pub u16);

impl fmt::Display for BondId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bond#{}", self.0)
    }
}

/// Which screen of a bond an order is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BondBook {
    /// The outright bond, in yield: a linker in real yield, or a nominal on its own book
    /// (`nominals`).
    Linker,
    /// The cash breakeven against its comparator, in bp.
    Breakeven,
    /// The iota (`iotas`, PLAN.md C6): the cash breakeven less the ZC swap breakeven at the
    /// linker's maturity, bp; buying it buys the cash breakeven and receives the ZC swaps.
    Iota,
}

impl BondBook {
    /// What follows a bond's code when it is typed: `DBRI33BE`, `DBRI33IO`.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Linker => "",
            Self::Breakeven => "BE",
            Self::Iota => "IO",
        }
    }
}

/// A price in thousandths of a point (per 100 of face): exact in journals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Price(pub i64);

impl Price {
    /// The nearest thousandth, half away from zero (D).
    pub fn nearest(points: f64) -> Self {
        Price((points * 1000.0).round() as i64)
    }

    pub fn as_points(self) -> f64 {
        self.0 as f64 / 1000.0
    }
}

impl fmt::Display for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let a = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:03}", a / 1000, a % 1000)
    }
}

/// The tick of bond screens, in eighths: a quarter of a bp (D).
pub const BOND_TICK: i64 = 2;

/// On the quarter of a bp.
pub fn on_quarter(px: Bp8) -> bool {
    px.0 % BOND_TICK == 0
}

/// The nearest quarter of a level in eighths, half away from zero.
pub fn nearest_quarter(bp8: f64) -> Bp8 {
    Bp8(((bp8 / BOND_TICK as f64).round() as i64) * BOND_TICK)
}

/// The quarter at or above a level in eighths.
pub fn quarter_up(bp8: f64) -> Bp8 {
    Bp8(((bp8 / BOND_TICK as f64).ceil() as i64) * BOND_TICK)
}

/// The quarter at or below a level in eighths.
pub fn quarter_down(bp8: f64) -> Bp8 {
    Bp8(((bp8 / BOND_TICK as f64).floor() as i64) * BOND_TICK)
}

/// The side an order of `side` on `book` takes in a book of its price: buying a linker is
/// selling its yield.
pub fn book_side(book: BondBook, side: Side) -> Side {
    match book {
        BondBook::Linker => side.opposite(),
        BondBook::Breakeven | BondBook::Iota => side,
    }
}

/// Face of the comparator for `face_mm` of the linker, DV01-neutral in yield with the DV01s of
/// the day (EUR/bp per mm), to the whole mm, at least 1 (D).
pub fn comparator_mm(face_mm: i64, dv01_linker: f64, dv01_comparator: f64) -> i64 {
    ((face_mm as f64 * dv01_linker / dv01_comparator).round() as i64).max(1)
}

/// A switch of two bonds of one family, or a fly of three (`switches`, iotas spec §4): bonds
/// of one issuer on one index, maturities consecutive. Its price is the long less the short
/// (a fly's twice the belly less the wings), bp of real yield, of nominal yield or (`book`
/// [`BondBook::Breakeven`]) of cash breakeven. Buying it buys the long (the belly) and sells the
/// short (the wings), as buying a bond or a breakeven on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BondSwitch {
    pub short: BondId,
    pub belly: Option<BondId>,
    pub long: BondId,
    pub book: BondBook,
}

impl BondSwitch {
    /// Its bonds, short to long, with their coefficient in its price: the short −1 and the
    /// long +1; a fly's wings −1 and its belly +2.
    pub fn legs(self) -> Vec<(BondId, i64)> {
        match self.belly {
            None => vec![(self.short, -1), (self.long, 1)],
            Some(b) => vec![(self.short, -1), (b, 2), (self.long, -1)],
        }
    }
}

impl fmt::Display for BondSwitch {
    /// As journaled: `bond#0/3`, a breakeven one `bond#0/3be`, a fly `bond#0/3/5`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bond#{}", self.short.0)?;
        if let Some(b) = self.belly {
            write!(f, "/{}", b.0)?;
        }
        let suffix = self.book.suffix().to_ascii_lowercase();
        write!(f, "/{}{suffix}", self.long.0)
    }
}

impl std::str::FromStr for BondSwitch {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let n = s.strip_prefix("bond#").ok_or(())?;
        let (n, book) = match n.strip_suffix("be") {
            Some(n) => (n, BondBook::Breakeven),
            None => (n, BondBook::Linker),
        };
        let ids: Vec<BondId> = n
            .split('/')
            .map(|x| x.parse().map(BondId).map_err(|_| ()))
            .collect::<Result<_, _>>()?;
        let (short, belly, long) = match ids[..] {
            [a, b] => (a, None, b),
            [a, b, c] => (a, Some(b), c),
            _ => return Err(()),
        };
        Ok(Self {
            short,
            belly,
            long,
            book,
        })
    }
}

/// Prices of the legs of a switch done at `px` (D, as the spreads'): each leg of negative
/// coefficient at its mid in eighths (`mids_bp8`) to the nearest quarter, half away from zero;
/// the leg of positive coefficient at what makes Σ coefficient × leg the price, to the nearest
/// eighth, half away from zero (a fly's belly may fall on an eighth).
pub fn switch_leg_px(mids_bp8: &[f64], coefs: &[i64], px: Bp8) -> Vec<Bp8> {
    let mut legs: Vec<Bp8> = mids_bp8.iter().map(|m| nearest_quarter(*m)).collect();
    let main = coefs.iter().position(|c| *c > 0).expect("a long leg");
    let rest: i64 = (0..legs.len())
        .filter(|&i| i != main)
        .map(|i| coefs[i] * legs[i].0)
        .sum();
    legs[main] = Bp8(((px.0 - rest) as f64 / coefs[main] as f64).round() as i64);
    legs
}

/// Faces of the legs of a switch for `size_mm` of its leg of positive coefficient, by the DV01s
/// of the day (EUR/bp per mm): each other leg carries its coefficient's share of that leg's
/// DV01 (a fly's wings half each), to the whole mm, at least 1 (D, as the comparator's).
pub fn switch_faces(size_mm: i64, dv01: &[f64], coefs: &[i64]) -> Vec<i64> {
    let main = coefs.iter().position(|c| *c > 0).expect("a long leg");
    let risk = size_mm as f64 * dv01[main] / coefs[main] as f64;
    (0..coefs.len())
        .map(|i| match i == main {
            true => size_mm,
            false => ((risk * coefs[i].abs() as f64 / dv01[i]).round() as i64).max(1),
        })
        .collect()
}

/// Yields of the (linker, comparator) legs of a breakeven done at `px`, from the mid of the
/// linker's screen in eighths: the linker at that mid to the nearest quarter, the comparator at
/// the linker plus the breakeven, exactly (D).
pub fn breakeven_leg_yields(linker_mid_bp8: f64, px: Bp8) -> (Bp8, Bp8) {
    let linker = nearest_quarter(linker_mid_bp8);
    (linker, Bp8(linker.0 + px.0))
}

/// Yields of the (linker, comparator) legs of a breakeven done at `px` when the comparator has a
/// book (`nominals`, D, nominal book design §6): the comparator at its book's mid in eighths to
/// the nearest quarter, the linker at that less the breakeven, exactly.
pub fn breakeven_leg_yields_on_comparator(comparator_mid_bp8: f64, px: Bp8) -> (Bp8, Bp8) {
    let comparator = nearest_quarter(comparator_mid_bp8);
    (Bp8(comparator.0 - px.0), comparator)
}

/// Bid and offer of a breakeven implied by the linker book and the comparator's book, both
/// (bid yield, offer yield) of the bond: selling it sells the linker at its bid yield and buys
/// the comparator at its offer yield; buying it buys the linker at its offer yield and sells
/// the comparator at its bid yield.
pub fn implied_breakeven_on_books(
    linker: (Option<Bp8>, Option<Bp8>),
    comparator: (Option<Bp8>, Option<Bp8>),
) -> (Option<f64>, Option<f64>) {
    let be = |n: Option<Bp8>, y: Option<Bp8>| Some(n?.as_bp() - y?.as_bp());
    (be(comparator.1, linker.0), be(comparator.0, linker.1))
}

/// Bid and offer of a breakeven implied by the linker screen and the comparator's fixed-width
/// price, bp: selling it sells the linker at its bid yield `bid_yield` (the higher) and buys the
/// comparator at `nominal_bp − half_bp`; buying it buys the linker at its offer yield
/// `offer_yield` and sells the comparator at `nominal_bp + half_bp`.
pub fn implied_breakeven_bp(
    bid_yield: Option<Bp8>,
    offer_yield: Option<Bp8>,
    nominal_bp: f64,
    half_bp: f64,
) -> (Option<f64>, Option<f64>) {
    let bid = bid_yield.map(|y| nominal_bp - half_bp - y.as_bp());
    let offer = offer_yield.map(|y| nominal_bp + half_bp - y.as_bp());
    (bid, offer)
}

/// Weights of the ZC pillars a maturity of `years` is read on, linearly in years between the two
/// around it, the nearest outside (D, nominal book design and iotas spec §1): `pillars` in
/// years, increasing. Each weight is (pillar index, weight), the weights summing to one.
pub fn iota_weights(years: f64, pillars: &[f64]) -> Vec<(usize, f64)> {
    let last = pillars.len() - 1;
    if years <= pillars[0] {
        return vec![(0, 1.0)];
    }
    if years >= pillars[last] {
        return vec![(last, 1.0)];
    }
    let hi = pillars.iter().position(|p| *p >= years).expect("inside");
    let (a, b) = (pillars[hi - 1], pillars[hi]);
    let w = (years - a) / (b - a);
    vec![(hi - 1, 1.0 - w), (hi, w)]
}

/// The iota quoted, bp (D, iotas spec §1, review B1): the cash breakeven `cash_be_bp` less
/// the ZC breakeven read with `weights` ([`iota_weights`]) on the pillars' marks `marks_bp`,
/// what [`iota_leg_prices`] books at.
pub fn iota_quote_bp(cash_be_bp: f64, weights: &[(usize, f64)], marks_bp: &[f64]) -> f64 {
    cash_be_bp - weights.iter().map(|&(p, w)| w * marks_bp[p]).sum::<f64>()
}

/// Prices of the legs of an iota done at `px` (D, iotas spec §1): each ZC swap at its screen
/// mid in eighths to the nearest eighth, the cash breakeven at the ZC breakeven read on the
/// unrounded mids (`(weight, mid)` of each pillar) to the nearest eighth plus the iota.
pub fn iota_leg_prices(swaps: &[(f64, f64)], px: Bp8) -> (Vec<Bp8>, Bp8) {
    let zc: f64 = swaps.iter().map(|(w, mid)| w * mid).sum();
    let legs = swaps
        .iter()
        .map(|(_, mid)| Bp8(mid.round() as i64))
        .collect();
    (legs, Bp8(zc.round() as i64 + px.0))
}

/// Notional of the ZC swap on a pillar of weight `weight` against `face_mm` of a linker, whole
/// mm: the linker's inflation DV01 (`dv01_linker` EUR/bp per mm) times the weight over the
/// swap's (`pv01` EUR/bp per mm) (D).
pub fn iota_swap_mm(face_mm: i64, dv01_linker: f64, weight: f64, pv01: f64) -> i64 {
    (face_mm as f64 * dv01_linker * weight / pv01).round() as i64
}

/// What a bond typed on the keyboard is: its code in capitals, and the breakeven book when it
/// ends with `BE` (`DBRI33BE`), the iota book with `IO` (`DBRI33IO`). A code starts with a
/// letter, ends with a digit (its maturity year), and has only letters and digits: `10y`,
/// `5s10s` and a mistyped swap line such as `frx10y` are not bonds. A switch is a code and the
/// other maturities' two digits after slashes (`OATEI29/36`, `OATEI29/36BE`, `OAT29/36/48`).
pub fn parse_bond_target(input: &str) -> Option<(String, BondBook)> {
    let code = input.to_ascii_uppercase();
    let bond = |c: &str| {
        c.len() >= 3
            && c.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && c.ends_with(|ch: char| ch.is_ascii_digit())
            && c.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    let plain = |c: &str| {
        let mut parts = c.split('/');
        let years = |y: &str| y.len() == 2 && y.bytes().all(|b| b.is_ascii_digit());
        parts.next().is_some_and(bond) && parts.clone().count() <= 2 && parts.all(years)
    };
    for book in [BondBook::Breakeven, BondBook::Iota] {
        if let Some(linker) = code.strip_suffix(book.suffix())
            && plain(linker)
        {
            return Some((linker.to_owned(), book));
        }
    }
    plain(&code).then_some((code, BondBook::Linker))
}

/// One bond of a trade, as it settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BondLeg {
    pub bond: BondId,
    /// The yield it was dealt at: real for a linker.
    pub yield_px: Bp8,
    /// Face, EUR mm (not indexed).
    pub face_mm: i64,
    /// Quoted clean price at that yield, rounded: real for a linker.
    pub clean: Price,
    /// Index ratio of settlement in 1e-5 (100000 for a nominal).
    pub ratio_e5: i64,
    /// Settlement amount, EUR cents: face / 100 × (clean + accrued) × index ratio.
    pub cash_cents: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_print_in_thousandths() {
        assert_eq!(Price::nearest(100.99254968936415), Price(100_993));
        assert_eq!(Price::nearest(103.39549649336237), Price(103_395));
        // Half away from zero.
        assert_eq!(Price::nearest(99.9995), Price(100_000));
        assert_eq!(Price(100_993).to_string(), "100.993");
        assert_eq!(Price(-1_050).to_string(), "-1.050");
        assert!((Price(100_993).as_points() - 100.993).abs() < 1e-12);
    }

    /// A switch at 15 bp (120 eighths): the short at its mid 800.3 eighths to the quarter, 800,
    /// the long at 800 + 120 = 920. A fly at 5 bp (40): wings 801 → 802 (half away from zero)
    /// and 1000, belly (40 + 802 + 1000) / 2 = 921; at 41 the belly is 921.5 → 922.
    #[test]
    fn golden_switch_leg_prices() {
        assert_eq!(
            switch_leg_px(&[800.3, 0.0], &[-1, 1], Bp8(120)),
            vec![Bp8(800), Bp8(920)]
        );
        let fly = [801.0, 0.0, 1000.0];
        assert_eq!(
            switch_leg_px(&fly, &[-1, 2, -1], Bp8(40)),
            vec![Bp8(802), Bp8(921), Bp8(1000)]
        );
        assert_eq!(switch_leg_px(&fly, &[-1, 2, -1], Bp8(41))[1], Bp8(922));
    }

    /// 10mm of a long of DV01 8 against a short of 5: 10 × 8 / 5 = 16mm. A fly of 10mm of a
    /// belly of 8, wings of 5 and 10: half of 80 each, 40 / 5 = 8mm and 40 / 10 = 4mm.
    #[test]
    fn golden_switch_faces() {
        assert_eq!(switch_faces(10, &[5.0, 8.0], &[-1, 1]), vec![16, 10]);
        assert_eq!(
            switch_faces(10, &[5.0, 8.0, 10.0], &[-1, 2, -1]),
            vec![8, 10, 4]
        );
        assert_eq!(switch_faces(1, &[500.0, 1.0], &[-1, 1])[0], 1, "at least 1");
    }

    #[test]
    fn a_switch_is_journaled_by_its_bonds() {
        let s = BondSwitch {
            short: BondId(0),
            belly: None,
            long: BondId(2),
            book: BondBook::Breakeven,
        };
        assert_eq!(s.to_string(), "bond#0/2be");
        assert_eq!("bond#0/2be".parse(), Ok(s));
        let fly = BondSwitch {
            belly: Some(BondId(2)),
            long: BondId(5),
            book: BondBook::Linker,
            ..s
        };
        assert_eq!(fly.to_string(), "bond#0/2/5");
        assert_eq!("bond#0/2/5".parse(), Ok(fly));
        assert_eq!(fly.legs().iter().map(|l| l.1).sum::<i64>(), 0);
        assert!("bond#3".parse::<BondSwitch>().is_err());
        assert!("bond#3be".parse::<BondSwitch>().is_err());
    }

    #[test]
    fn the_tick_is_the_quarter() {
        assert!(on_quarter(Bp8(682)) && !on_quarter(Bp8(683)));
        assert!(on_quarter(Bp8(-2)) && !on_quarter(Bp8(-3)));
        // 85.3 bp = 682.4 eighths: nearest quarter 682, up 684, down 682.
        assert_eq!(nearest_quarter(682.4), Bp8(682));
        assert_eq!(quarter_up(682.4), Bp8(684));
        assert_eq!(quarter_down(682.4), Bp8(682));
        // Negative real yields: -25.1 bp = -200.8 eighths.
        assert_eq!(nearest_quarter(-200.8), Bp8(-200));
        assert_eq!(quarter_up(-200.8), Bp8(-200));
        assert_eq!(quarter_down(-200.8), Bp8(-202));
        // Half away from zero: 683 is between 682 and 684.
        assert_eq!(nearest_quarter(683.0), Bp8(684));
        assert_eq!(nearest_quarter(-683.0), Bp8(-684));
    }

    #[test]
    fn buying_a_linker_sells_its_yield() {
        assert_eq!(book_side(BondBook::Linker, Side::Buy), Side::Sell);
        assert_eq!(book_side(BondBook::Linker, Side::Sell), Side::Buy);
        assert_eq!(book_side(BondBook::Breakeven, Side::Buy), Side::Buy);
    }

    /// 10mm of a linker of DV01 1,000 EUR/bp per mm against a comparator of 800: 12.5mm, to
    /// 13mm (half away from zero); a tiny one is at least 1mm.
    #[test]
    fn golden_comparator_face() {
        assert_eq!(comparator_mm(10, 1_000.0, 800.0), 13);
        assert_eq!(comparator_mm(10, 1_000.0, 1_250.0), 8);
        assert_eq!(comparator_mm(1, 10.0, 1_000.0), 1);
    }

    /// Linker mid 85.3 bp (682.4 eighths) → 85.25 bp; a breakeven at 120.5 bp (964 eighths)
    /// puts the comparator at 205.75 bp (1646 eighths).
    #[test]
    fn golden_breakeven_legs() {
        assert_eq!(breakeven_leg_yields(682.4, Bp8(964)), (Bp8(682), Bp8(1646)));
        assert_eq!(
            breakeven_leg_yields(-200.8, Bp8(964)),
            (Bp8(-200), Bp8(764))
        );
    }

    /// Comparator mid 205.8 bp (1646.4 eighths) → 205.75 bp (1646); a breakeven at 120.5 bp
    /// (964 eighths) puts the linker at 205.75 − 120.5 = 85.25 bp (682 eighths).
    #[test]
    fn golden_breakeven_legs_on_the_comparator() {
        assert_eq!(
            breakeven_leg_yields_on_comparator(1646.4, Bp8(964)),
            (Bp8(682), Bp8(1646))
        );
        assert_eq!(
            breakeven_leg_yields_on_comparator(-0.9, Bp8(964)),
            (Bp8(-964), Bp8(0))
        );
    }

    /// Linker 85.50 bid (yield) / 84.50 offer; comparator 205.50 bid / 205.00 offer: selling the
    /// breakeven gets 205.00 − 85.50 = 119.50; buying it pays 205.50 − 84.50 = 121.00.
    #[test]
    fn golden_implied_breakeven_on_books() {
        let linker = (Some(Bp8(684)), Some(Bp8(676)));
        let (bid, offer) = implied_breakeven_on_books(linker, (Some(Bp8(1644)), Some(Bp8(1640))));
        assert!((bid.unwrap() - 119.5).abs() < 1e-9);
        assert!((offer.unwrap() - 121.0).abs() < 1e-9);
        let (bid, offer) = implied_breakeven_on_books(linker, (None, Some(Bp8(1640))));
        assert!((bid.unwrap() - 119.5).abs() < 1e-9 && offer.is_none());
    }

    /// Linker screen 85.50 bid (yield) / 84.50 offer; comparator mid 205.30, half width 0.375:
    /// selling the breakeven gets 205.30 − 0.375 − 85.50 = 119.425; buying it pays
    /// 205.30 + 0.375 − 84.50 = 121.175.
    #[test]
    fn golden_implied_breakeven() {
        let (bid, offer) = implied_breakeven_bp(Some(Bp8(684)), Some(Bp8(676)), 205.30, 0.375);
        assert!((bid.unwrap() - 119.425).abs() < 1e-9);
        assert!((offer.unwrap() - 121.175).abs() < 1e-9);
        assert_eq!(implied_breakeven_bp(None, None, 205.3, 0.375), (None, None));
    }

    /// A 7-year linker on pillars 5y and 10y: 0.6 of 5y and 0.4 of 10y; outside, the nearest.
    #[test]
    fn golden_iota_weights() {
        let pillars = [1.0, 5.0, 10.0, 30.0];
        let w = iota_weights(7.0, &pillars);
        assert_eq!((w[0].0, w[1].0), (1, 2));
        assert!((w[0].1 - 0.6).abs() < 1e-12 && (w[1].1 - 0.4).abs() < 1e-12);
        for (years, pillar) in [(0.5, 0), (40.0, 3)] {
            let w = iota_weights(years, &pillars);
            assert_eq!((w.len(), w[0].0), (1, pillar), "{years}");
            assert!((w[0].1 - 1.0).abs() < 1e-12);
        }
    }

    /// 5y mid 200.30 bp (1602.4 eighths), 10y 210.10 bp (1680.8), weights 0.6 / 0.4: the ZC
    /// breakeven is 204.22 bp = 1633.76 eighths → 1634; an iota of −12.5 bp (−100 eighths) puts
    /// the cash breakeven at 1534 eighths (191.75 bp); the swaps at 1602 and 1681 eighths.
    /// Notional: 10mm of a linker of 700 EUR/bp per mm, 0.6 on a 5y of 480 EUR/bp per mm:
    /// 10 × 700 × 0.6 / 480 = 8.75 → 9mm.
    /// A cash breakeven of 173 bp, a 7.1-year linker on pillars 5y, 7y, 10y: 0.9667 of the 7y at
    /// 206 bp and 0.0333 of the 10y at 210 bp, a ZC breakeven of 199.1333 + 7.0 = 206.1333 bp:
    /// the iota is 173 − 206.1333 = −33.1333 bp.
    #[test]
    fn golden_iota_quote() {
        let w = iota_weights(7.1, &[5.0, 7.0, 10.0]);
        assert_eq!((w[0].0, w[1].0), (1, 2));
        let iota = iota_quote_bp(173.0, &w, &[190.0, 206.0, 210.0]);
        assert!((iota + 33.1333).abs() < 1e-4, "{iota}");
    }

    #[test]
    fn golden_iota_legs() {
        let (swaps, be) = iota_leg_prices(&[(0.6, 1602.4), (0.4, 1680.8)], Bp8(-100));
        assert_eq!((swaps, be), (vec![Bp8(1602), Bp8(1681)], Bp8(1534)));
        assert_eq!(iota_swap_mm(10, 700.0, 0.6, 480.0), 9);
        assert_eq!(iota_swap_mm(10, 700.0, 0.4, 920.0), 3);
    }

    #[test]
    fn bonds_are_typed_by_code() {
        let linker = |c: &str| Some((c.to_owned(), BondBook::Linker));
        let be = |c: &str| Some((c.to_owned(), BondBook::Breakeven));
        assert_eq!(
            parse_bond_target("dbri33io"),
            Some(("DBRI33".into(), BondBook::Iota))
        );
        assert_eq!(parse_bond_target("dbri33"), linker("DBRI33"));
        assert_eq!(parse_bond_target("DBRI33be"), be("DBRI33"));
        assert_eq!(parse_bond_target("OATEI29BE"), be("OATEI29"));
        assert_eq!(parse_bond_target("bonoei36"), linker("BONOEI36"));
        assert_eq!(parse_bond_target("oatei29/36"), linker("OATEI29/36"));
        assert_eq!(parse_bond_target("oatei29/36be"), be("OATEI29/36"));
        assert_eq!(parse_bond_target("oat29/36/48"), linker("OAT29/36/48"));
        for not in [
            "10y",
            "5s10s",
            "all",
            "be",
            "x1",
            "dbri-33",
            "33dbr",
            "frx10y",
            "oat29/",
            "oat29/3",
            "oat29/36/48/50",
            "29/36",
        ] {
            assert_eq!(parse_bond_target(not), None, "{not}");
        }
    }
}
