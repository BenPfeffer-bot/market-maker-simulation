//! EUR HICPxT zero-coupon inflation swap (ZCIS).
//!
//! Conventions (interbank EUR market; ISDA 2008 Inflation Derivatives Definitions):
//! - effective date = trade date + 2 TARGET business days (spot);
//! - maturity = effective + N years, unadjusted; payment on maturity rolled Modified
//!   Following (TARGET);
//! - reference index: HICP ex-tobacco NSA, 3-month lag, no interpolation:
//!   base month = month(effective) − 3, end month = month(maturity) − 3;
//! - single exchange at maturity: inflation leg N·(I_end/I_base − 1) against fixed leg
//!   N·((1 + K)^N − 1); the net is N·(I_end/I_base − (1 + K)^N).
//!
//! Direction: "pay" = pay fixed / receive inflation = long inflation (desk wording, to be
//! confirmed — PLAN.md Q6).

use chrono::{Months, NaiveDate};
use infl_core::{Bp8, BusinessDayConvention, Target, Tenor, YearMonth};
use infl_curves::{DiscountCurve, InflationCurve};

use crate::PricingError;

/// Which leg the book pays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Pay fixed, receive inflation: long inflation.
    PayFixed,
    /// Receive fixed, pay inflation: short inflation.
    ReceiveFixed,
}

impl Direction {
    pub(crate) fn sign(self) -> f64 {
        match self {
            Direction::PayFixed => 1.0,
            Direction::ReceiveFixed => -1.0,
        }
    }
}

/// A zero-coupon HICPxT inflation swap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zcis {
    pub effective: NaiveDate,
    pub tenor: Tenor,
    pub fixed: Bp8,
    /// EUR, positive.
    pub notional: i64,
    pub direction: Direction,
}

/// Valuation breakdown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZcisValuation {
    pub base_index: f64,
    pub end_index: f64,
    /// E[I_end] / I_base.
    pub index_ratio: f64,
    /// (1 + K)^N.
    pub fixed_compound: f64,
    pub df: f64,
    /// EUR, from the book's point of view.
    pub pv: f64,
}

/// Risk and carry figures, all EUR from the book's point of view.
#[derive(Clone, Debug, PartialEq)]
pub struct ZcisRisk {
    pub valuation: ZcisValuation,
    /// PV change for +1 bp on every inflation pillar.
    pub pv01: f64,
    /// PV change for +1 bp on each inflation pillar separately (non-zero entries only).
    pub pv01_by_pillar: Vec<(Tenor, f64)>,
    /// PV change for +1 bp on every discount zero rate.
    pub discount_dv01: f64,
    /// Next-business-day PV change with forwards realised (pure discounting).
    pub carry_1d: f64,
    /// PV change over one month with ZC quotes and discount zeros unchanged by tenor.
    pub carry_roll_1m: f64,
}

const ONE_BP: f64 = 1e-4;

impl Zcis {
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

    pub fn base_month(&self) -> YearMonth {
        YearMonth::of(self.effective).add_months(-3)
    }

    pub fn end_month(&self) -> YearMonth {
        YearMonth::of(self.maturity()).add_months(-3)
    }

    /// Values the swap; PV is discounted to the discount curve's anchor date.
    pub fn value(
        &self,
        infl: &InflationCurve,
        disc: &DiscountCurve,
    ) -> Result<ZcisValuation, PricingError> {
        let base_index = infl.expected_index(self.base_month())?;
        let end_index = infl.expected_index(self.end_month())?;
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

    /// Full risk: bump-and-reprice PV01s (one-sided, +1 bp), carry and roll-down.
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
        let carry_roll_1m = rolled - pv;

        Ok(ZcisRisk {
            valuation,
            pv01,
            pv01_by_pillar,
            discount_dv01,
            carry_1d,
            carry_roll_1m,
        })
    }

    /// Fair (par) ZC rate implied by the curve for this swap's dates, as a decimal.
    pub fn fair_rate(&self, infl: &InflationCurve) -> Result<f64, PricingError> {
        let ratio =
            infl.expected_index(self.end_month())? / infl.expected_index(self.base_month())?;
        Ok(ratio.powf(1.0 / f64::from(self.tenor.n_years())) - 1.0)
    }
}
