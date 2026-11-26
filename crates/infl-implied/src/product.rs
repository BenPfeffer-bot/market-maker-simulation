//! What has a price: outrights, spreads, flies and forwards, as functions of the outrights.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use infl_core::{Side, SpreadId, Tenor};
use infl_curves::forward_zc;

/// EUR/bp of 1mm, by tenor.
pub type Pv01 = BTreeMap<Tenor, f64>;

const BP: f64 = 10_000.0;

/// A level made of zero-coupon rates, in bp.
///
/// Spread `AsBs` = B − A and fly `AsBsCs` = 2·B − A − C (PLAN.md §2.3). Forward `AyNy` starts
/// in A years and lasts N, see [`forward_zc`] for its public source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Product {
    Outright(Tenor),
    Spread(SpreadId),
    Fly {
        short: Tenor,
        belly: Tenor,
        long: Tenor,
    },
    Forward {
        start: Tenor,
        end: Tenor,
    },
}

/// One outright of a product.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leg {
    pub tenor: Tenor,
    pub side: Side,
    pub mm: i64,
}

impl Product {
    /// `None` unless `short` is shorter than `long`.
    pub fn spread(short: Tenor, long: Tenor) -> Option<Self> {
        SpreadId::new(short, long).map(Self::Spread)
    }

    /// `None` unless the tenors grow.
    pub fn fly(short: Tenor, belly: Tenor, long: Tenor) -> Option<Self> {
        (short < belly && belly < long).then_some(Self::Fly { short, belly, long })
    }

    /// The forward that starts in `start` and lasts `length`: (10y, 20y) is the 10y20y, which
    /// ends in 30 years.
    pub fn forward(start: Tenor, length: Tenor) -> Option<Self> {
        let end = Tenor::years(start.n_years().checked_add(length.n_years())?)?;
        Some(Self::Forward { start, end })
    }

    /// Its tenors, the shortest first.
    pub fn tenors(self) -> Vec<Tenor> {
        match self {
            Self::Outright(t) => vec![t],
            Self::Spread(s) => vec![s.short(), s.long()],
            Self::Fly { short, belly, long } => vec![short, belly, long],
            Self::Forward { start, end } => vec![start, end],
        }
    }

    /// The tenor its size is the notional of: the long leg of a spread, the belly of a fly,
    /// the end of a forward.
    pub fn reference(self) -> Tenor {
        match self {
            Self::Outright(t) => t,
            Self::Spread(s) => s.long(),
            Self::Fly { belly, .. } => belly,
            Self::Forward { end, .. } => end,
        }
    }

    /// Its level for the outrights `z`, bp.
    pub fn level(self, z: impl Fn(Tenor) -> Option<f64>) -> Option<f64> {
        match self {
            Self::Outright(t) => z(t),
            Self::Spread(s) => Some(z(s.long())? - z(s.short())?),
            Self::Fly { short, belly, long } => Some(2.0 * z(belly)? - z(short)? - z(long)?),
            Self::Forward { start, end } => {
                forward_zc(start, z(start)? / BP, end, z(end)? / BP).map(|f| f * BP)
            }
        }
    }

    /// How much its level moves by bp of each of its outrights, at the outrights `z`. They are
    /// also its DV01 weights: a package of D EUR/bp has D times them in its legs.
    ///
    /// Forward from a to b: `(b/(b−a))·(1+f)/(1+z_b)` and `−(a/(b−a))·(1+f)/(1+z_a)`.
    pub fn weights(self, z: impl Fn(Tenor) -> Option<f64>) -> Option<Vec<(Tenor, f64)>> {
        Some(match self {
            Self::Outright(t) => vec![(t, 1.0)],
            Self::Spread(s) => vec![(s.short(), -1.0), (s.long(), 1.0)],
            Self::Fly { short, belly, long } => vec![(short, -1.0), (belly, 2.0), (long, -1.0)],
            Self::Forward { start, end } => {
                let growth = 1.0 + self.level(&z)? / BP;
                let (a, b) = (f64::from(start.n_years()), f64::from(end.n_years()));
                let by = |years: f64, rate: f64| years / (b - a) * growth / (1.0 + rate / BP);
                vec![(start, -by(a, z(start)?)), (end, by(b, z(end)?))]
            }
        })
    }

    /// The outrights of `mm` of it (of its reference tenor) on `side`, to the nearest mm and at
    /// least 1, the shortest tenor first.
    pub fn legs(
        self,
        side: Side,
        mm: i64,
        pv01: &Pv01,
        z: impl Fn(Tenor) -> Option<f64>,
    ) -> Option<Vec<Leg>> {
        let weights = self.weights(z)?;
        let unit = self.unit_dv01(mm, &weights, pv01)?;
        let leg = |&(tenor, w): &(Tenor, f64)| {
            let exact = unit * w.abs() / pv01.get(&tenor)?;
            Some(Leg {
                tenor,
                side: if w > 0.0 { side } else { side.opposite() },
                mm: if tenor == self.reference() {
                    mm
                } else {
                    (exact.round() as i64).max(1)
                },
            })
        };
        weights.iter().map(leg).collect()
    }

    /// EUR/bp of its level for `mm` of its reference tenor.
    pub(crate) fn unit_dv01(self, mm: i64, weights: &[(Tenor, f64)], pv01: &Pv01) -> Option<f64> {
        let reference = self.reference();
        let (_, w) = weights.iter().find(|(t, _)| *t == reference)?;
        Some(mm as f64 * pv01.get(&reference)? / w)
    }
}

/// The zero-coupon rate at `end` that the one at `start` and the forward between them give, bp.
pub fn long_from_forward(start: Tenor, z_start: f64, end: Tenor, forward: f64) -> Option<f64> {
    let (a, b) = years(start, end)?;
    let growth = powers([(z_start, a), (forward, b - a)])?;
    Some((growth.powf(1.0 / b) - 1.0) * BP)
}

/// The zero-coupon rate at `start` that the one at `end` and the forward between them give, bp.
pub fn short_from_forward(start: Tenor, end: Tenor, z_end: f64, forward: f64) -> Option<f64> {
    let (a, b) = years(start, end)?;
    let growth = powers([(z_end, b), (forward, a - b)])?;
    Some((growth.powf(1.0 / a) - 1.0) * BP)
}

fn years(start: Tenor, end: Tenor) -> Option<(f64, f64)> {
    let years = (f64::from(start.n_years()), f64::from(end.n_years()));
    (start < end).then_some(years)
}

/// Product of the (1 + rate in bp) to their powers; `None` at or below −100%.
fn powers(of: [(f64, f64); 2]) -> Option<f64> {
    let base = |rate: f64| Some(1.0 + rate / BP).filter(|x| *x > 0.0);
    Some(base(of[0].0)?.powf(of[0].1) * base(of[1].0)?.powf(of[1].1))
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outright(t) => write!(f, "{t}"),
            Self::Spread(s) => write!(f, "{s}"),
            Self::Fly { short, belly, long } => {
                let [a, b, c] = [short, belly, long].map(|t| t.n_years());
                write!(f, "{a}s{b}s{c}s")
            }
            Self::Forward { start, end } => {
                write!(f, "{start}{}y", end.n_years() - start.n_years())
            }
        }
    }
}

/// Error for input that is not a product.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown product `{0}` (10y, 10s30s, 2s5s10s, 10y20y)")]
pub struct ParseProductError(String);

impl FromStr for Product {
    type Err = ParseProductError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let text = input.to_ascii_lowercase();
        let tenor = |years: &str| {
            let digits = !years.is_empty() && years.bytes().all(|b| b.is_ascii_digit());
            Tenor::years(digits.then(|| years.parse().ok())??)
        };
        let parts = |mark: char| -> Option<Vec<Tenor>> {
            text.strip_suffix(mark)?.split(mark).map(tenor).collect()
        };
        let product = || match (parts('y').as_deref(), parts('s').as_deref()) {
            (Some([t]), _) => Some(Self::Outright(*t)),
            (Some([start, length]), _) => Self::forward(*start, *length),
            (_, Some([a, b])) => Self::spread(*a, *b),
            (_, Some([a, b, c])) => Self::fly(*a, *b, *c),
            _ => None,
        };
        product().ok_or_else(|| ParseProductError(input.to_owned()))
    }
}
