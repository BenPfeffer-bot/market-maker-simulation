//! French CPI ex-tobacco zero-coupon inflation swap (FR ZCIS, M8).
//!
//! Conventions:
//! - index: INSEE CPI, all households, France, excluding tobacco, NSA (FRCPIxT), the
//!   reference index of the OATi (INSEE BDM series 001763852, `data/fixings/SOURCES.md`);
//! - dates as the HICPxT ZCIS ([`crate::Zcis`]): effective T+2 TARGET, maturity = effective + N
//!   years unadjusted, payment Modified Following TARGET (ISDA 2008 Inflation Derivatives
//!   Definitions);
//! - reference index of a date: 3-month lag, **daily linear interpolation** between CPI(M−3)
//!   and CPI(M−2), as the AFT's daily reference of the OATi (aft.gouv.fr, OATi overview).
//!   Interbank FR swaps are taken to use it, as the bonds do (GlobalCapital, *The Inflation
//!   Derivative Toolbox – Part I*); **(D) PLAN.md Q7**, to confirm with the desk;
//! - the base reference (published months) is truncated at the sixth decimal and rounded to
//!   the fifth like the AFT's; the projected end reference is not rounded, so that prices move
//!   smoothly (as `crate::linker`). (D): the rounding of an interpolated swap reference;
//! - single exchange at maturity: N·(I_end/I_base − 1) against N·((1 + K)^N − 1).

use chrono::{Months, NaiveDate};
use infl_core::{Bp8, BusinessDayConvention, Target, Tenor};
use infl_curves::reference::{daily_reference, projected_reference};
use infl_curves::{DiscountCurve, InflationCurve};

use crate::{Direction, PricingError, ZcisRisk, ZcisValuation};

const ONE_BP: f64 = 1e-4;

/// A zero-coupon FRCPIxT inflation swap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrZcis {
    pub effective: NaiveDate,
    pub tenor: Tenor,
    pub fixed: Bp8,
    /// EUR, positive.
    pub notional: i64,
    pub direction: Direction,
}

impl FrZcis {
    /// A spot-starting swap traded on `trade_date`.
    pub fn spot_start(
        trade_date: NaiveDate,
        tenor: Tenor,
        fixed: Bp8,
        notional: i64,
        direction: Direction,
    ) -> Self {
        Self {
            effective: Target.add_business_days(trade_date, 2),
            tenor,
            fixed,
            notional,
            direction,
        }
    }

    /// Unadjusted maturity date.
    pub fn maturity(&self) -> NaiveDate {
        self.effective + Months::new(self.tenor.n_months())
    }

    /// Payment date: maturity, Modified Following on TARGET.
    pub fn payment_date(&self) -> NaiveDate {
        Target.adjust(self.maturity(), BusinessDayConvention::ModifiedFollowing)
    }

    /// Reference index of the effective date, rounded as the AFT rounds its daily reference.
    pub fn base_reference(&self, infl: &InflationCurve) -> Result<f64, PricingError> {
        Ok(daily_reference(infl, self.effective)?)
    }

    /// Expected reference index of the maturity date, not rounded.
    pub fn end_reference(&self, infl: &InflationCurve) -> Result<f64, PricingError> {
        Ok(projected_reference(infl, self.maturity())?)
    }

    /// Values the swap; PV is discounted to the discount curve's anchor date.
    pub fn value(
        &self,
        infl: &InflationCurve,
        disc: &DiscountCurve,
    ) -> Result<ZcisValuation, PricingError> {
        let base_index = self.base_reference(infl)?;
        let end_index = self.end_reference(infl)?;
        let index_ratio = end_index / base_index;
        let fixed_compound = (1.0 + self.fixed.as_rate()).powi(self.tenor.n_years() as i32);
        let df = disc.df(self.payment_date());
        let pv = self.direction.sign() * self.notional as f64 * df * (index_ratio - fixed_compound);
        Ok(ZcisValuation {
            base_index,
            end_index,
            index_ratio,
            fixed_compound,
            df,
            pv,
        })
    }

    /// Full risk: bump-and-reprice PV01s (one-sided, +1 bp), carry and roll-down, as
    /// [`crate::Zcis::risk`].
    pub fn risk(
        &self,
        infl: &InflationCurve,
        disc: &DiscountCurve,
    ) -> Result<ZcisRisk, PricingError> {
        let valuation = self.value(infl, disc)?;
        let pv = valuation.pv;
        let pv01 = self.value(&infl.bumped_parallel(ONE_BP), disc)?.pv - pv;
        let mut pv01_by_pillar = Vec::new();
        for (i, (tenor, _)) in infl.pillars().iter().enumerate() {
            let d = self.value(&infl.bumped_pillar(i, ONE_BP), disc)?.pv - pv;
            if d.abs() > 1e-9 {
                pv01_by_pillar.push((*tenor, d));
            }
        }
        let discount_dv01 = self.value(infl, &disc.bumped_parallel(ONE_BP))?.pv - pv;
        let next = Target.add_business_days(disc.anchor(), 1);
        let carry_1d = pv / disc.df(next) - pv;
        let rolled_anchor = disc.anchor() + Months::new(1);
        let rolled = self
            .value(&infl.rolled(1)?, &disc.rolled(rolled_anchor))?
            .pv;
        Ok(ZcisRisk {
            valuation,
            pv01,
            pv01_by_pillar,
            discount_dv01,
            carry_1d,
            carry_roll_1m: rolled - pv,
        })
    }

    /// Fair (par) ZC rate implied by the curve for this swap's dates, as a decimal.
    pub fn fair_rate(&self, infl: &InflationCurve) -> Result<f64, PricingError> {
        let ratio = self.end_reference(infl)? / self.base_reference(infl)?;
        Ok(ratio.powf(1.0 / f64::from(self.tenor.n_years())) - 1.0)
    }
}
