//! Schedule, accrued, price and yield of a government bond; the real side of a linker is the
//! same arithmetic, on its real coupon.
//!
//! Conventions (euro government bonds):
//! - settlement: two TARGET days after the trade;
//! - coupon dates are unadjusted, counted back from maturity; a payment on a closed day is
//!   made the next TARGET day, without more interest (Finanzagentur terms of issue, § 4(3));
//! - accrued: ACT/ACT ICMA, `coupon/f · days since the last coupon / days of the period`
//!   (same terms, § 2(8); Orden ETD/1132/2023, art. 3 c)); no ex-coupon period;
//! - yield: ICMA (ISMA) formula, annual compounding for every issuer, also when coupons are
//!   semi-annual (BTP, BTP€i), so that yields of two bonds can be compared (D); the first
//!   period is a fraction of a period, compounded even inside the last coupon.
//!
//! Prices are per 100 of face.

use chrono::{Months, NaiveDate};
use infl_core::bond::BondTerms;
use infl_core::{BusinessDayConvention, Target};

use crate::PricingError;

/// Settlement date of a trade: two TARGET days after it.
pub fn settlement(trade_date: NaiveDate) -> NaiveDate {
    Target.add_business_days(trade_date, 2)
}

/// A payment after settlement, before any indexation, per 100 of face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flow {
    /// Unadjusted date: that of the yield and of the reference index.
    pub date: NaiveDate,
    /// Day the money moves.
    pub pay: NaiveDate,
    pub coupon: f64,
    pub principal: f64,
}

/// What a bond still pays after a settlement date.
#[derive(Clone, Debug, PartialEq)]
pub struct Cashflows {
    pub settle: NaiveDate,
    /// At least one; the last has the principal.
    pub flows: Vec<Flow>,
    /// Interest since the last coupon.
    pub accrued: f64,
    /// Coupon periods to the first flow, in (0, 1].
    first: f64,
    terms: BondTerms,
}

const ONE_BP: f64 = 1e-4;
/// Half of the step of the numerical derivatives of a price.
const YIELD_STEP: f64 = 1e-6;

impl Cashflows {
    pub fn new(terms: &BondTerms, settle: NaiveDate) -> Result<Self, PricingError> {
        let error = |what: &str| PricingError::Bond(format!("{}: {what}", terms.code));
        if !matches!(terms.frequency, 1 | 2) {
            return Err(error("coupons are paid once or twice a year"));
        }
        if terms.maturity <= settle {
            return Err(error("matured"));
        }
        // Counted from maturity each time: month ends do not drift.
        let months = 12 / terms.frequency;
        let date = |k: u32| {
            let back = terms.maturity.checked_sub_months(Months::new(k * months));
            back.ok_or_else(|| error("date out of range"))
        };
        let mut dates = vec![terms.maturity];
        while dates[dates.len() - 1] > settle {
            dates.push(date(dates.len() as u32)?);
        }
        let previous = dates.pop().expect("at least maturity and one before");
        dates.reverse();
        let coupon = 100.0 * terms.coupon / f64::from(terms.frequency);
        let flows: Vec<Flow> = dates
            .iter()
            .map(|d| Flow {
                date: *d,
                pay: Target.adjust(*d, BusinessDayConvention::Following),
                coupon,
                principal: if *d == terms.maturity { 100.0 } else { 0.0 },
            })
            .collect();
        let days = |from: NaiveDate, to: NaiveDate| (to - from).num_days() as f64;
        let period = days(previous, dates[0]);
        Ok(Self {
            settle,
            accrued: coupon * days(previous, settle) / period,
            first: days(settle, dates[0]) / period,
            terms: terms.clone(),
            flows,
        })
    }

    /// The same bond settled on `date`, later.
    pub fn forward(&self, date: NaiveDate) -> Result<Self, PricingError> {
        Self::new(&self.terms, date)
    }

    /// Years to flow `i`, as the yield counts them.
    pub fn years(&self, i: usize) -> f64 {
        (self.first + i as f64) / f64::from(self.terms.frequency)
    }

    /// Years to the last flow.
    pub fn years_to_maturity(&self) -> f64 {
        self.years(self.flows.len() - 1)
    }

    /// Dirty price at a yield (decimal, annual).
    pub fn dirty(&self, annual_yield: f64) -> f64 {
        let discount = |i: usize| (1.0 + annual_yield).powf(-self.years(i));
        let flows = self.flows.iter().enumerate();
        flows
            .map(|(i, f)| (f.coupon + f.principal) * discount(i))
            .sum()
    }

    /// Yield (decimal, annual) of a dirty price.
    pub fn annual_yield(&self, dirty: f64) -> Result<f64, PricingError> {
        falling_root(|y| self.dirty(y), dirty, (-0.5, 1.0))
            .ok_or_else(|| PricingError::Bond(format!("no yield at a price of {dirty}")))
    }

    /// Price lost for one basis point of yield, per 100 of face: positive.
    pub fn dv01(&self, annual_yield: f64) -> f64 {
        let down = self.dirty(annual_yield - YIELD_STEP);
        let up = self.dirty(annual_yield + YIELD_STEP);
        (down - up) / (2.0 * YIELD_STEP) * ONE_BP
    }
}

/// Where the decreasing `f` is `target`, between bounds no quote reaches; by bisection.
pub(crate) fn falling_root(
    f: impl Fn(f64) -> f64,
    target: f64,
    (mut low, mut high): (f64, f64),
) -> Option<f64> {
    if !(f(high) < target && target < f(low)) {
        return None;
    }
    for _ in 0..60 {
        let mid = f64::midpoint(low, high);
        if f(mid) > target {
            low = mid;
        } else {
            high = mid;
        }
    }
    Some(f64::midpoint(low, high))
}
