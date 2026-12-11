//! The sheet of the bonds: every quote of the universe from one set of curves. Read only:
//! nothing here trades.
//!
//! **Static coherence.** Three things are given: the €STR curve and the HICPxT zero-coupon
//! swap curve of the scenario, and the synthetic spreads of `bonds.toml`. Every price follows:
//! 1. a nominal is worth its flows on the €STR curve plus the z-spread of its issuer at its
//!    maturity;
//! 2. a linker is worth its projected flows (swap curve of its index, floor included) on the
//!    €STR curve plus the z-spread of its comparator and its issuer's iota at its maturity;
//! 3. FRCPIxT swaps are the HICPxT ones plus the spread curve, on French fixings.
//!
//! Yields, asset swaps, breakevens, flies, forwards and carry are read from those prices, so
//! no package of bonds and swaps on the sheet earns more or less than the spreads it states.
//!
//! **Map of the moves** (documented, deterministic, no state; placeholders (D)). `ΔK(τ)` is
//! the move of the τ-year swap since the opening, read on the mids of the screen; `D(τ)` is
//! what the drivers that are out (Brent, the prints) explain of it, in bp: the betas of
//! `infl_market::MarketParams`, given by the caller. Then:
//! - zero rates move by `rate_pass_through · D(τ)`: half of an inflation shock is in nominal
//!   yields, half in real ones;
//! - iotas move by `iota_flow_share · (ΔK(τ) − D(τ))`: the rest of a swap move is flow, which
//!   cash follows only in part;
//! - the z-spreads of nominals and the FRCPIxT spread do not move.

use std::collections::BTreeMap;

use chrono::{Months, NaiveDate};
use infl_core::bond::{BondSetup, BondTerms, Indexation, Issuer, LinkerIndex};
use infl_core::{BusinessDayConvention, Target, Tenor, YearMonth};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality, SpreadCurve};

use crate::PricingError;
use crate::asw::{AswKind, SwapValue, act_360, dirty_at_z, iota};
use crate::bond::{Cashflows, settlement};
use crate::breakeven::{
    cash_breakeven, fisher_breakeven, fly, forward_breakeven, forward_yield, matched_swap_breakeven,
};
use crate::linker::{deseasonalised, index_ratio, project};

/// A price index: what is published and its seasonality.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexData {
    pub fixings: FixingSeries,
    pub seasonality: Seasonality,
}

/// The scenario's side of the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetInputs {
    pub trade_date: NaiveDate,
    /// €STR zero rates at the opening, decimal, continuous.
    pub discount: Vec<(Tenor, f64)>,
    /// HICPxT zero-coupon swap mids at the opening, decimal.
    pub swaps: Vec<(Tenor, f64)>,
    pub hicpxt: IndexData,
    pub frcpixt: IndexData,
}

/// What a linker adds to a bond's quote.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkerQuote {
    pub index: LinkerIndex,
    pub comparator: String,
    /// Index ratio of settlement.
    pub ratio: f64,
    /// EUR lost per basis point of real yield for 1mm of real face, before the index ratio:
    /// set beside the comparator's `dv01_per_mm`, the longer real duration of back-loaded
    /// indexed flows (Deacon et al., ch. 2.2). The bond's `dv01_per_mm` is this times `ratio`.
    pub real_dv01_per_mm: f64,
    /// Real yield without the seasonality of the index, decimal.
    pub adjusted_yield: f64,
    /// Nominal yield of the comparator less the real yield, decimal.
    pub breakeven: f64,
    /// The same by the Fisher quotient (see [`fisher_breakeven`]), decimal.
    pub fisher_breakeven: f64,
    /// The same on the adjusted yield, decimal.
    pub adjusted_breakeven: f64,
    /// Inflation swap rate over the same references, decimal.
    pub swap_breakeven: f64,
    /// Z-spread less the comparator's, bp: the iota (see [`crate::asw::iota`]).
    pub iota_bp: f64,
    /// The same in proceeds asset swap spreads, bp.
    pub proceeds_iota_bp: f64,
    /// Swap breakeven less cash breakeven, bp: the iota as read on yields.
    pub yield_iota_bp: f64,
    /// Carry of the breakeven (long this, short the comparator) over a month, bp of yield.
    pub breakeven_carry_bp: f64,
    /// What the floor adds to the redemption, per 100: zero when it is out of the money.
    pub floor: f64,
}

/// A bond on the sheet. Prices are per 100 of face.
#[derive(Clone, Debug, PartialEq)]
pub struct BondQuote {
    pub code: String,
    pub isin: String,
    pub issuer: Issuer,
    pub maturity: NaiveDate,
    /// Years to maturity, as the yield counts them.
    pub years: f64,
    /// As quoted: real for a linker.
    pub clean: f64,
    /// Same unit as `clean`.
    pub accrued: f64,
    /// Cash paid at settlement, accrued and index ratio included.
    pub dirty: f64,
    /// Decimal, annual; real for a linker.
    pub annual_yield: f64,
    /// EUR lost per basis point of that yield, for 1mm of face.
    pub dv01_per_mm: f64,
    pub z_bp: f64,
    pub proceeds_bp: f64,
    pub par_bp: f64,
    /// Yield gained by holding it a month at the repo rate, bp.
    pub carry_bp: f64,
    pub linker: Option<LinkerQuote>,
}

/// Forward breakeven between two linkers of an issuer and index, from adjusted breakevens.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardQuote {
    pub near: String,
    pub far: String,
    pub rate: f64,
}

/// Fly of adjusted breakevens on three linkers of an issuer and index.
#[derive(Clone, Debug, PartialEq)]
pub struct FlyQuote {
    pub short: String,
    pub belly: String,
    pub long: String,
    pub bp: f64,
}

/// The quotes of the universe at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct BondSheet {
    pub settle: NaiveDate,
    /// In the order of the universe.
    pub quotes: Vec<BondQuote>,
    pub forwards: Vec<ForwardQuote>,
    pub flies: Vec<FlyQuote>,
}

impl BondSheet {
    pub fn get(&self, code: &str) -> Option<&BondQuote> {
        self.quotes.iter().find(|q| q.code == code)
    }
}

/// The universe and the curves it is priced from.
#[derive(Clone, Debug, PartialEq)]
pub struct BondMarket {
    setup: BondSetup,
    inputs: SheetInputs,
    settle: NaiveDate,
}

impl BondMarket {
    pub fn new(setup: BondSetup, inputs: SheetInputs) -> Result<Self, PricingError> {
        let settle = settlement(inputs.trade_date);
        let market = Self {
            setup,
            inputs,
            settle,
        };
        // Everything that can fail does at the opening.
        market.open()?;
        Ok(market)
    }

    /// The universe and its levels.
    pub fn setup(&self) -> &BondSetup {
        &self.setup
    }

    /// Settlement date of the day's trades.
    pub fn settle(&self) -> NaiveDate {
        self.settle
    }

    /// The sheet at the opening.
    pub fn open(&self) -> Result<BondSheet, PricingError> {
        self.quote(&self.inputs.swaps, &|_| 0.0, &|_| 0.0)
    }

    /// The sheet when the swaps are at `swaps`; `drivers_bp` is what the drivers explain of
    /// their move at a maturity in years, in bp; `fr_ea_bp` how far the FR–EA swap spread has
    /// moved since the opening there (French CPI news), which only the FRCPIxT projection takes.
    pub fn quote(
        &self,
        swaps: &[(Tenor, f64)],
        drivers_bp: &dyn Fn(f64) -> f64,
        fr_ea_bp: &dyn Fn(f64) -> f64,
    ) -> Result<BondSheet, PricingError> {
        let curves = Curves::new(self, swaps, drivers_bp, fr_ea_bp)?;
        let nominals = self.setup.bonds.iter().filter(|b| b.indexation.is_none());
        let nominals: Vec<Priced> = nominals
            .map(|t| self.nominal(t, &curves))
            .collect::<Result<_, _>>()?;
        let mut quotes = Vec::with_capacity(self.setup.bonds.len());
        for t in &self.setup.bonds {
            let quote = match &t.indexation {
                None => nominals.iter().find(|p| p.quote.code == t.code),
                Some(x) => nominals.iter().find(|p| p.quote.code == x.comparator),
            };
            let nominal = quote.ok_or_else(|| missing(t, "comparator"))?;
            quotes.push(match &t.indexation {
                None => nominal.quote.clone(),
                Some(x) => self.linker(t, x, nominal, &curves)?,
            });
        }
        let (forwards, flies) = packages(&quotes);
        Ok(BondSheet {
            settle: self.settle,
            quotes,
            forwards,
            flies,
        })
    }

    fn nominal(&self, t: &BondTerms, curves: &Curves) -> Result<Priced, PricingError> {
        let flows = Cashflows::new(t, self.settle)?;
        let payments: Vec<(NaiveDate, f64)> = flows
            .flows
            .iter()
            .map(|f| (f.pay, f.coupon + f.principal))
            .collect();
        let swap = SwapValue::of(&payments, self.settle, &curves.discount);
        let years = flows.years_to_maturity();
        let z = BP * issuer_spread(self, t)?.at(years);
        let dirty = dirty_at_z(&payments, self.settle, &curves.discount, z);
        let annual_yield = flows.annual_yield(dirty)?;
        let forward = forward_yield(&flows, dirty, curves.repo, curves.horizon, |_| Ok(1.0))?;
        Ok(Priced {
            z,
            quote: BondQuote {
                code: t.code.clone(),
                isin: t.isin.clone(),
                issuer: t.issuer,
                maturity: t.maturity,
                years,
                clean: dirty - flows.accrued,
                accrued: flows.accrued,
                dirty,
                annual_yield,
                dv01_per_mm: flows.dv01(annual_yield) * PER_MM,
                z_bp: z / BP,
                proceeds_bp: swap.spread(AswKind::Proceeds, dirty) / BP,
                par_bp: swap.spread(AswKind::Par, dirty) / BP,
                carry_bp: (forward - annual_yield) / BP,
                linker: None,
            },
        })
    }

    fn linker(
        &self,
        t: &BondTerms,
        x: &Indexation,
        comparator: &Priced,
        curves: &Curves,
    ) -> Result<BondQuote, PricingError> {
        let (curve, data) = match x.index {
            LinkerIndex::HicpXt => (&curves.hicpxt, &self.inputs.hicpxt),
            LinkerIndex::FrCpiXt => (
                curves
                    .frcpixt
                    .as_ref()
                    .ok_or_else(|| missing(t, "FRCPIxT curve"))?,
                &self.inputs.frcpixt,
            ),
        };
        let flows = Cashflows::new(t, self.settle)?;
        let years = flows.years_to_maturity();
        let projection = project(&flows, curve, x.base_index)?;
        let swap = SwapValue::of(&projection.payments, self.settle, &curves.discount);
        let levels = &self.setup.levels.iota;
        let points = levels
            .iter()
            .find(|(issuer, index, _)| *issuer == t.issuer && *index == x.index)
            .map(|(_, _, points)| points.clone())
            .ok_or_else(|| missing(t, "iota"))?;
        let iota_bp = SpreadCurve::new(points)?.at(years) + curves.iota_move.at(years);
        let z = comparator.z + BP * iota_bp;
        let dirty = dirty_at_z(&projection.payments, self.settle, &curves.discount, z);

        let ratio = |date| index_ratio(curve, x.base_index, date);
        let at_settle = ratio(self.settle)?;
        let real = dirty / at_settle;
        let annual_yield = flows.annual_yield(real)?;
        let adjusted = deseasonalised(&flows, real, t.maturity, &data.seasonality);
        let adjusted_yield = flows.annual_yield(adjusted)?;
        let forward = forward_yield(&flows, dirty, curves.repo, curves.horizon, ratio)?;
        let carry_bp = (forward - annual_yield) / BP;
        let nominal = &comparator.quote;
        let breakeven = cash_breakeven(nominal.annual_yield, annual_yield);
        let swap_breakeven = matched_swap_breakeven(curve, self.settle, t.maturity, years)?;
        let proceeds_bp = swap.spread(AswKind::Proceeds, dirty) / BP;
        Ok(BondQuote {
            code: t.code.clone(),
            isin: t.isin.clone(),
            issuer: t.issuer,
            maturity: t.maturity,
            years,
            clean: real - flows.accrued,
            accrued: flows.accrued,
            dirty,
            annual_yield,
            dv01_per_mm: flows.dv01(annual_yield) * at_settle * PER_MM,
            z_bp: z / BP,
            proceeds_bp,
            par_bp: swap.spread(AswKind::Par, dirty) / BP,
            carry_bp,
            linker: Some(LinkerQuote {
                index: x.index,
                comparator: x.comparator.clone(),
                ratio: at_settle,
                real_dv01_per_mm: flows.dv01(annual_yield) * PER_MM,
                adjusted_yield,
                breakeven,
                fisher_breakeven: fisher_breakeven(nominal.annual_yield, annual_yield),
                adjusted_breakeven: cash_breakeven(nominal.annual_yield, adjusted_yield),
                swap_breakeven,
                proceeds_iota_bp: iota(proceeds_bp, nominal.proceeds_bp),
                iota_bp: iota(z, comparator.z) / BP,
                yield_iota_bp: (swap_breakeven - breakeven) / BP,
                breakeven_carry_bp: carry_bp - nominal.carry_bp,
                floor: projection.floor,
            }),
        })
    }
}

const BP: f64 = 1e-4;
/// From a price per 100 to euros for 1mm of face.
const PER_MM: f64 = 1e4;
/// Months of carry.
const HORIZON_MONTHS: u32 = 1;

/// A nominal and the z-spread it is priced at.
struct Priced {
    /// Decimal.
    z: f64,
    quote: BondQuote,
}

/// Curves of one moment.
struct Curves {
    discount: DiscountCurve,
    hicpxt: InflationCurve,
    /// Only when an FRCPIxT linker is listed: a day may have no FRCPIxT fixing at its base.
    frcpixt: Option<InflationCurve>,
    /// Move of the iotas since the opening.
    iota_move: SpreadCurve,
    /// Settlement the carry runs to, and the rate it is financed at.
    horizon: NaiveDate,
    repo: f64,
}

impl Curves {
    fn new(
        market: &BondMarket,
        swaps: &[(Tenor, f64)],
        drivers_bp: &dyn Fn(f64) -> f64,
        fr_ea_bp: &dyn Fn(f64) -> f64,
    ) -> Result<Self, PricingError> {
        let (inputs, levels) = (&market.inputs, &market.setup.levels);
        let years = |t: &Tenor| f64::from(t.n_years());
        let shift = |t: &Tenor| BP * levels.rate_pass_through * drivers_bp(years(t));
        let zeros = inputs.discount.iter().map(|(t, z)| (*t, z + shift(t)));
        let discount = DiscountCurve::new(inputs.trade_date, zeros.collect())?;

        let frcpi = SpreadCurve::new(levels.frcpi_spread.clone())?;
        let french = swaps.iter().map(|(t, r)| {
            let y = years(t);
            (*t, r + BP * frcpi.at(y) + BP * fr_ea_bp(y))
        });
        let base = YearMonth::of(market.settle).add_months(-3);
        let build = |pillars, data: &IndexData| {
            InflationCurve::new(base, pillars, data.seasonality, data.fixings.clone())
        };

        if swaps.len() != inputs.swaps.len()
            || swaps.iter().zip(&inputs.swaps).any(|(a, b)| a.0 != b.0)
        {
            return Err(PricingError::Bond(
                "the swaps are not those of the opening".into(),
            ));
        }
        let flow = swaps
            .iter()
            .zip(&inputs.swaps)
            .map(|((t, now), (_, open))| {
                let moved_bp = (now - open) / BP;
                let flow_bp = moved_bp - drivers_bp(years(t));
                (years(t), levels.iota_flow_share * flow_bp)
            });
        let iota_move = SpreadCurve::new(flow.collect())?;

        let horizon = market.settle + Months::new(HORIZON_MONTHS);
        let horizon = Target.adjust(horizon, BusinessDayConvention::ModifiedFollowing);
        let period = act_360(market.settle, horizon);
        let growth = discount.df(market.settle) / discount.df(horizon);
        Ok(Self {
            hicpxt: build(swaps.to_vec(), &inputs.hicpxt)?,
            frcpixt: market
                .setup
                .bonds
                .iter()
                .any(|b| {
                    b.indexation
                        .as_ref()
                        .is_some_and(|x| x.index == LinkerIndex::FrCpiXt)
                })
                .then(|| build(french.collect(), &inputs.frcpixt))
                .transpose()?,
            iota_move,
            horizon,
            repo: (growth - 1.0) / period + BP * levels.repo_spread_bp,
            discount,
        })
    }
}

fn missing(t: &BondTerms, what: &str) -> PricingError {
    PricingError::Bond(format!("{} has no {what}", t.code))
}

fn issuer_spread(market: &BondMarket, t: &BondTerms) -> Result<SpreadCurve, PricingError> {
    let levels = &market.setup.levels.z_spread;
    let points = levels.iter().find(|(issuer, _)| *issuer == t.issuer);
    let (_, points) = points.ok_or_else(|| missing(t, "z-spread curve"))?;
    Ok(SpreadCurve::new(points.clone())?)
}

/// Forwards of neighbours and flies of three in a row, among the linkers of one issuer and
/// index, by maturity.
fn packages(quotes: &[BondQuote]) -> (Vec<ForwardQuote>, Vec<FlyQuote>) {
    let mut groups: BTreeMap<(Issuer, LinkerIndex), Vec<(&BondQuote, f64)>> = BTreeMap::new();
    for q in quotes {
        if let Some(l) = &q.linker {
            let group = groups.entry((q.issuer, l.index)).or_default();
            group.push((q, l.adjusted_breakeven));
        }
    }
    let (mut forwards, mut flies) = (Vec::new(), Vec::new());
    for mut group in groups.into_values() {
        group.sort_by_key(|(q, _)| q.maturity);
        for w in group.windows(2) {
            let ((a, ba), (b, bb)) = (w[0], w[1]);
            forwards.push(ForwardQuote {
                near: a.code.clone(),
                far: b.code.clone(),
                rate: forward_breakeven((ba, a.years), (bb, b.years)),
            });
        }
        for w in group.windows(3) {
            flies.push(FlyQuote {
                short: w[0].0.code.clone(),
                belly: w[1].0.code.clone(),
                long: w[2].0.code.clone(),
                bp: fly(w[0].1, w[1].1, w[2].1) / BP,
            });
        }
    }
    (forwards, flies)
}
