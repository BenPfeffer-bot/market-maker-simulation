//! Asset swaps: the spread over €STR a bond pays once its flows are swapped.
//!
//! The holder pays the bond's flows to a swap and receives €STR compounded + spread on a
//! notional until maturity. A linker's flows are swapped with the inflation swap curve, a
//! nominal's with the interest rate swap curve: here both are the project's €STR curve, which
//! also discounts (D: no separate curve, no bid/offer, no credit risk in the swap).
//!
//! `V` value of the flows on the swap curves, `P` dirty cash price, both per 100 of face and
//! at settlement, `A` value of one unit a year until maturity:
//! - **proceeds** (market value): notional P, which the swap exchanges at maturity:
//!   `V = P + s·P·A`, so `s = (V − P)/(P·A)`;
//! - **par**: the package costs 100, the swap pays 100 − P or receives P − 100 at the start:
//!   `s = (V − P)/(100·A)`.
//!
//! `A` is paid on the dates of the bond's coupons, ACT/360 from settlement.
//!
//! Par/par is what the euro market quotes by habit ("How to read asset swap prices on
//! inflation-linked bonds", *Risk*, 2007-2008); it inflates the spread of a bond that is worth
//! 125 and shrinks that of one worth 75. Proceeds is per euro invested.
//!
//! The **z-spread** is the spread of the same trade on each flow's own time: what is added to
//! every zero rate for the flows to be worth the price. The sheet is built on it, because on
//! one z-curve two bonds of an issuer agree whatever their coupons, and iotas use it (D).

use chrono::NaiveDate;
use infl_core::daycount::act_365f;
use infl_curves::DiscountCurve;

use crate::PricingError;
use crate::bond::falling_root;

/// ACT/360, the day count of €STR swaps (ECB, €STR compounded average rates).
pub(crate) fn act_360(from: NaiveDate, to: NaiveDate) -> f64 {
    (to - from).num_days() as f64 / 360.0
}

/// Convention of an asset swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AswKind {
    Par,
    Proceeds,
}

/// The swap side of a bond, at settlement and per 100 of face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwapValue {
    /// Value of the bond's flows on the swap curves.
    pub value: f64,
    /// Value of one unit a year until maturity.
    pub annuity: f64,
}

impl SwapValue {
    /// `payments`: day and amount, in order; the last is the maturity.
    pub fn of(payments: &[(NaiveDate, f64)], settle: NaiveDate, curve: &DiscountCurve) -> Self {
        let at_settle = curve.df(settle);
        let mut out = Self {
            value: 0.0,
            annuity: 0.0,
        };
        let mut from = settle;
        for (pay, amount) in payments {
            let df = curve.df(*pay) / at_settle;
            out.value += amount * df;
            out.annuity += act_360(from, *pay) * df;
            from = *pay;
        }
        out
    }

    /// Spread (decimal) of a bond at this dirty cash price.
    pub fn spread(&self, kind: AswKind, dirty: f64) -> f64 {
        let notional = match kind {
            AswKind::Par => 100.0,
            AswKind::Proceeds => dirty,
        };
        (self.value - dirty) / (notional * self.annuity)
    }
}

/// Dirty price of `payments` with `z` (decimal, continuous, ACT/365F from settlement) more on
/// every zero rate of the curve.
pub fn dirty_at_z(
    payments: &[(NaiveDate, f64)],
    settle: NaiveDate,
    curve: &DiscountCurve,
    z: f64,
) -> f64 {
    let at_settle = curve.df(settle);
    let payments = payments.iter();
    payments
        .map(|(pay, amount)| {
            let spread = (-z * act_365f(settle, *pay)).exp();
            amount * spread * curve.df(*pay) / at_settle
        })
        .sum()
}

/// Z-spread of a dirty price: the inverse of [`dirty_at_z`].
pub fn z_spread(
    payments: &[(NaiveDate, f64)],
    settle: NaiveDate,
    curve: &DiscountCurve,
    dirty: f64,
) -> Result<f64, PricingError> {
    let at = |z| dirty_at_z(payments, settle, curve, z);
    falling_root(at, dirty, (-0.5, 1.0))
        .ok_or_else(|| PricingError::Bond(format!("no z-spread at a price of {dirty}")))
}

/// **Iota**: asset swap spread of a linker less that of its nominal comparator, both in the
/// same convention. Positive: the linker is cheap to its comparator, and the inflation swap
/// breakeven is above the cash breakeven by about as much; a buyer of inflation in cash is
/// paid the iota. `PLAN.md` §2.3 has the other sign (cash less swap) (D).
///
/// **The iota is the one in z-spreads (D).** On the shipped sheet it is within 5 bp of the
/// swap breakeven less the cash breakeven, what is left being the comparator's maturity. In
/// proceeds (also given) it agrees on short bonds and of good credits, and not on long ones:
/// 81 bp against 25 for France 2047. A proceeds spread is per year of a discounted annuity,
/// and a linker with next to no coupon has a longer duration than its comparator for the same
/// annuity: part of the credit spread of the issuer would pass for an iota.
pub fn iota(linker: f64, comparator: f64) -> f64 {
    linker - comparator
}
