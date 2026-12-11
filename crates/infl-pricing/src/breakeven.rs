//! Cash breakevens, flies and forwards on them, matched swap breakeven, carry.

use chrono::NaiveDate;
use infl_curves::InflationCurve;
use infl_curves::reference::{daily_reference, projected_reference};

use crate::PricingError;
use crate::asw::act_360;
use crate::bond::Cashflows;

/// Nominal yield of the comparator less real yield of the linker: a simple difference, as
/// screens quote it, not the Fisher quotient (PLAN.md §2.3).
pub fn cash_breakeven(nominal_yield: f64, real_yield: f64) -> f64 {
    nominal_yield - real_yield
}

/// Fisher-exact breakeven: the inflation rate at which the comparator and the linker return the
/// same, `(1 + y_nom)/(1 + y_real) − 1`, on the annual yields `cash_breakeven` takes. It is the
/// simple difference divided by `1 + y_real`: below it when the real yield is positive, above
/// it when negative (Deacon, Derry and Mirfendereski, *Inflation-indexed Securities*, 2nd ed.,
/// ch. 5.4).
pub fn fisher_breakeven(nominal_yield: f64, real_yield: f64) -> f64 {
    (1.0 + nominal_yield) / (1.0 + real_yield) - 1.0
}

/// Twice the belly less both wings: positive when the belly is high, like a ZC fly.
pub fn fly(short: f64, belly: f64, long: f64) -> f64 {
    2.0 * belly - short - long
}

/// Annual rate between two breakevens given with their years:
/// `((1 + b₂)^t₂ / (1 + b₁)^t₁)^(1/(t₂ − t₁)) − 1`.
pub fn forward_breakeven(near: (f64, f64), far: (f64, f64)) -> f64 {
    let ((b1, t1), (b2, t2)) = (near, far);
    ((1.0 + b2).powf(t2) / (1.0 + b1).powf(t1)).powf(1.0 / (t2 - t1)) - 1.0
}

/// Zero-coupon inflation swap rate from the reference index of settlement to that of the
/// linker's maturity, over the linker's `years`. Same index and lag as the linker, so it
/// carries the same seasonality: compare it with the raw breakeven.
pub fn matched_swap_breakeven(
    curve: &InflationCurve,
    settle: NaiveDate,
    maturity: NaiveDate,
    years: f64,
) -> Result<f64, PricingError> {
    let ratio = projected_reference(curve, maturity)? / daily_reference(curve, settle)?;
    Ok(ratio.powf(1.0 / years) - 1.0)
}

/// Yield at which a bond bought at `dirty` and financed at `repo` (ACT/360) can be sold on
/// `forward` without gain: its coupons are kept at the same rate until then. `ratio` is the
/// index ratio of a date, 1 for a nominal; `dirty` is the cash price, the yield a real one for
/// a linker. The carry of the holder is this yield less that of `dirty`: for a linker it has
/// the inflation accrued between the two settlements.
pub fn forward_yield(
    flows: &Cashflows,
    dirty: f64,
    repo: f64,
    forward: NaiveDate,
    ratio: impl Fn(NaiveDate) -> Result<f64, PricingError>,
) -> Result<f64, PricingError> {
    let grown = |from: NaiveDate| 1.0 + repo * act_360(from, forward);
    let mut owed = dirty * grown(flows.settle);
    let received = flows.flows.iter().filter(|f| f.date <= forward);
    for f in received {
        owed -= f.coupon * ratio(f.date)? * grown(f.pay.min(forward));
    }
    flows.forward(forward)?.annual_yield(owed / ratio(forward)?)
}
