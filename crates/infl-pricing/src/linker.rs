//! Inflation-linked government bonds: index ratio, cash price, projected payments.
//!
//! Conventions (OAT€i, OATi, Bund€i, BTP€i, Bono€i; sources in `infl_curves::reference` and
//! `scenarios/<id>/SOURCES.md`):
//! - quoted in real clean price; cash price = real price × index ratio of settlement, the
//!   accrued interest included;
//! - index ratio = daily reference index / base index, truncated then rounded to 5 decimals;
//! - coupon = real coupon × the ratio of its date; redemption = 100 × the ratio of maturity,
//!   and never less than 100 (Finanzagentur terms, § 3(2); Orden ETD/1132/2023, art. 3 e);
//!   the AFT and the MEF floor their own the same way). **The floor is on the redemption
//!   only, never on a coupon.** It is valued at its intrinsic value on the projected ratio:
//!   the optionality is left out (D). With ratios above 1.03 it is far out of the money;
//! - the ratio of settlement is rounded; projected ones are not, so that prices move
//!   smoothly.

use chrono::NaiveDate;
use infl_curves::reference::{daily_reference, projected_reference, round_reference, seasonal_log};
use infl_curves::{InflationCurve, Seasonality};

use crate::PricingError;
use crate::bond::Cashflows;

/// Index ratio of `date` as the issuer publishes it.
pub fn index_ratio(
    curve: &InflationCurve,
    base_index: f64,
    date: NaiveDate,
) -> Result<f64, PricingError> {
    Ok(round_reference(daily_reference(curve, date)? / base_index))
}

/// What a linker is projected to pay, in euro per 100 of face.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection {
    /// Payment day and amount, the floor included.
    pub payments: Vec<(NaiveDate, f64)>,
    /// What the floor adds to the redemption.
    pub floor: f64,
}

/// Payments of the real `flows` on the curve's forecasts.
pub fn project(
    flows: &Cashflows,
    curve: &InflationCurve,
    base_index: f64,
) -> Result<Projection, PricingError> {
    let mut payments = Vec::with_capacity(flows.flows.len());
    let mut floor = 0.0;
    for f in &flows.flows {
        let ratio = projected_reference(curve, f.date)? / base_index;
        let shortfall = f.principal * (1.0 - ratio).max(0.0);
        floor += shortfall;
        payments.push((f.pay, (f.coupon + f.principal) * ratio + shortfall));
    }
    Ok(Projection { payments, floor })
}

/// Real dirty price without the seasonality of the index: the buyer of a linker pays for the
/// index of settlement and is paid on that of maturity, so its price carries the difference of
/// their seasonal parts. `p · exp(S(settlement) − S(maturity))`, the factor of maturity
/// standing for that of the coupons (exact with annual ones).
pub fn deseasonalised(
    flows: &Cashflows,
    real_dirty: f64,
    maturity: NaiveDate,
    seasonality: &Seasonality,
) -> f64 {
    let bought = seasonal_log(seasonality, flows.settle);
    let paid = seasonal_log(seasonality, maturity);
    real_dirty * (bought - paid).exp()
}
