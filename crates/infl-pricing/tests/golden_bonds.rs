//! Golden tests of bonds, linkers, asset swaps and breakevens. Every figure comes from
//! 34-digit decimal arithmetic outside this crate; the derivation is next to it. Terms are
//! those of real bonds, prices and yields are made up.

use chrono::NaiveDate;
use infl_core::Tenor;
use infl_core::bond::{BondTerms, Indexation, Issuer, LinkerIndex};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::PricingError;
use infl_pricing::asw::{AswKind, SwapValue, dirty_at_z, iota, z_spread};
use infl_pricing::bond::{Cashflows, settlement};
use infl_pricing::breakeven::{
    cash_breakeven, fisher_breakeven, fly, forward_breakeven, forward_yield, matched_swap_breakeven,
};
use infl_pricing::linker::{deseasonalised, index_ratio, project};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
fn ty(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}
fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

fn bond(coupon: f64, maturity: NaiveDate, frequency: u32) -> BondTerms {
    BondTerms {
        code: "TEST".into(),
        isin: String::new(),
        issuer: Issuer::Germany,
        coupon,
        maturity,
        frequency,
        indexation: None,
    }
}

/// Germany 0.10% real, 15 April 2033, base 104.47500.
fn linker_33() -> BondTerms {
    BondTerms {
        indexation: Some(Indexation {
            index: LinkerIndex::HicpXt,
            base_index: 104.475,
            comparator: String::new(),
        }),
        ..bond(0.001, d(2033, 4, 15), 1)
    }
}

/// Trade on Tuesday 3 March 2026.
const SETTLE: (i32, u32, u32) = (2026, 3, 5);
fn settle() -> NaiveDate {
    d(SETTLE.0, SETTLE.1, SETTLE.2)
}

#[test]
fn golden_settlement_is_two_target_days_later() {
    assert_eq!(settlement(d(2026, 3, 3)), settle());
    // Thursday 2 April: Good Friday and Easter Monday are closed.
    assert_eq!(settlement(d(2026, 4, 2)), d(2026, 4, 8));
}

#[test]
fn golden_nominal_annual() {
    // Germany 2.30% 15 Feb 2033 at 2.60%. Last coupon 15 Feb 2026, 18 days accrued out of 365:
    // 2.30 · 18/365 = 0.113424657534. First period 347/365 = 0.950684931507; seven flows:
    // Σ 2.30 · 1.026^−(0.95068+i) + 100 · 1.026^−6.95068 = 98.226669208006.
    let c = Cashflows::new(&bond(0.023, d(2033, 2, 15), 1), settle()).unwrap();
    assert_eq!(c.flows.len(), 7);
    assert!(close(c.accrued, 0.113_424_657_534_246_6, 1e-12));
    assert!(close(c.years(0), 0.950_684_931_506_849_3, 1e-12));
    let dirty = c.dirty(0.026);
    assert!(close(dirty, 98.226_669_208_006_02, 1e-9));
    assert!(close(dirty - c.accrued, 98.113_244_550_471_77, 1e-9));
    assert!(close(c.annual_yield(dirty).unwrap(), 0.026, 1e-10));
    // −dP/dy · 1 bp = 0.0621391886540 per 100 of face.
    assert!(close(c.dv01(0.026), 0.062_139_188_654, 1e-8));
}

#[test]
fn golden_nominal_semi_annual_with_an_annual_yield() {
    // Italy 4.40% 1 May 2033 at 3.40% annual. Last coupon 1 Nov 2025, 124 days accrued out of
    // 181: 2.20 · 124/181 = 1.507182320442. First period 57/181 of a half-year; fifteen flows
    // of 2.20, discounted at 1.034^−((57/181 + i)/2): 107.995000451917.
    let c = Cashflows::new(&bond(0.044, d(2033, 5, 1), 2), settle()).unwrap();
    assert_eq!(c.flows.len(), 15);
    assert!(close(c.accrued, 1.507_182_320_441_989, 1e-12));
    assert!(close(c.years_to_maturity(), 7.157_458_563_535_912, 1e-12));
    let dirty = c.dirty(0.034);
    assert!(close(dirty, 107.995_000_451_916_7, 1e-9));
    assert!(close(dirty - c.accrued, 106.487_818_131_474_6, 1e-9));
    assert!(close(c.annual_yield(dirty).unwrap(), 0.034, 1e-10));
}

#[test]
fn a_coupon_date_starts_a_period() {
    // Settled on the coupon date: nothing accrued, that coupon is the seller's.
    let c = Cashflows::new(&bond(0.023, d(2033, 2, 15), 1), d(2027, 2, 15)).unwrap();
    assert!(close(c.accrued, 0.0, 1e-15));
    assert_eq!(c.flows.len(), 6);
    assert!(close(c.years(0), 1.0, 1e-15));
    // At a yield equal to the coupon the bond is worth par.
    assert!(close(c.dirty(0.023), 100.0, 1e-10));
}

#[test]
fn end_of_month_coupons_do_not_drift() {
    // 30 November, and the 31st of October in a 30-day month chain of half-years.
    let c = Cashflows::new(&bond(0.01, d(2033, 8, 31), 2), settle()).unwrap();
    let dates: Vec<NaiveDate> = c.flows.iter().take(3).map(|f| f.date).collect();
    assert_eq!(dates, [d(2026, 8, 31), d(2027, 2, 28), d(2027, 8, 31)]);
    // 28 Feb 2027 is a Sunday: the money moves on Monday.
    assert_eq!(c.flows[1].pay, d(2027, 3, 1));
}

#[test]
fn a_matured_bond_or_a_silly_price_is_an_error() {
    assert!(Cashflows::new(&bond(0.01, d(2026, 3, 5), 1), settle()).is_err());
    assert!(Cashflows::new(&bond(0.01, d(2030, 3, 5), 3), settle()).is_err());
    let c = Cashflows::new(&bond(0.01, d(2030, 3, 5), 1), settle()).unwrap();
    assert!(c.annual_yield(0.0).is_err());
    assert!(c.annual_yield(f64::NAN).is_err());
}

/// HICPxT published to February 2026 (Eurostat, `data/fixings/SOURCES.md`), then made up.
fn index(extra: &[(&str, f64)], seasonality: Seasonality) -> InflationCurve {
    let known = [("2025-12", 128.91), ("2026-01", 128.15)];
    let fx = known.iter().chain(extra);
    let fx = FixingSeries::from_pairs(fx.map(|(m, v)| (m.parse().unwrap(), *v)));
    let pillars = vec![(ty(1), 0.02), (ty(10), 0.02), (ty(30), 0.02)];
    InflationCurve::new("2025-12".parse().unwrap(), pillars, seasonality, fx).unwrap()
}

#[test]
fn golden_linker_prices() {
    // Reference of 5 March: 128.91 + 4/31 · (128.15 − 128.91) = 128.81194; ratio
    // 128.81194/104.475 = 1.232945… → 1.23295.
    let curve = index(&[], Seasonality::none());
    let terms = linker_33();
    let ratio = index_ratio(&curve, 104.475, settle()).unwrap();
    assert!(close(ratio, 1.232_95, 1e-12));
    // Real yield 0.60%: last coupon 15 Apr 2025, 324 of 365 days: 0.10 · 324/365 =
    // 0.0887671232877 real; eight flows, the first in 41/365 of a year: 96.617565549237.
    let c = Cashflows::new(&terms, settle()).unwrap();
    assert_eq!(c.flows.len(), 8);
    assert!(close(c.accrued, 0.088_767_123_287_671_2, 1e-12));
    let real = c.dirty(0.006);
    assert!(close(real, 96.617_565_549_237_22, 1e-9));
    assert!(close(real - c.accrued, 96.528_798_425_949_55, 1e-9));
    // Cash: × 1.23295 = 119.124627443932, of which accrued 0.109445424658.
    assert!(close(real * ratio, 119.124_627_443_932, 1e-9));
    assert!(close(c.accrued * ratio, 0.109_445_424_657_534_2, 1e-12));
    // DV01: 0.0680328927667 real, 0.0838811551367 cash, per 100 of face.
    assert!(close(c.dv01(0.006), 0.068_032_892_767, 1e-8));
    assert!(close(c.dv01(0.006) * ratio, 0.083_881_155_137, 1e-8));
}

#[test]
fn golden_seasonal_adjustment() {
    // Raw January −0.012, so January −0.011 and +0.001 elsewhere. The reference of 5 March has
    // 4/31 of January's effect, −0.00141935; that of 15 April has January's and 14/30 of
    // February's, −0.01053333. The adjusted real price is 96.617565549237 ·
    // e^(−0.00141935 + 0.01053333) = 97.502160932299, its yield 0.470651861182%: the linker
    // that is paid on a low month is cheap for the season, not for real.
    let mut raw = [0.0; 12];
    raw[0] = -0.012;
    let s = Seasonality::from_factors(raw);
    let terms = linker_33();
    let c = Cashflows::new(&terms, settle()).unwrap();
    let p = deseasonalised(&c, c.dirty(0.006), terms.maturity, &s);
    assert!(close(p, 97.502_160_932_299_4, 1e-9));
    assert!(close(
        c.annual_yield(p).unwrap(),
        0.004_706_518_611_815_6,
        1e-11
    ));
}

/// €STR zero rate 2% continuous, anchored on the trade date.
fn flat() -> DiscountCurve {
    DiscountCurve::new(d(2026, 3, 3), vec![(ty(1), 0.02), (ty(30), 0.02)]).unwrap()
}

/// Amounts of a nominal bond.
fn paid(c: &Cashflows) -> Vec<(NaiveDate, f64)> {
    let amounts = c.flows.iter();
    amounts.map(|f| (f.pay, f.coupon + f.principal)).collect()
}

#[test]
fn golden_asset_swap_of_a_nominal() {
    // 3% 5 March 2029 from 5 March 2026; 5 March 2028 is a Sunday, paid on the 6th. Discount
    // factors e^(−0.02·days/365) from settlement, days 365, 732, 1096:
    // V = 3·(…) + 3·(…) + 103·(…) = 102.819080419284;
    // A = 365/360·(…) + 367/360·(…) + 364/360·(…) = 2.925353074816.
    // At P = 99: proceeds 3.819080419/(99·A) = 131.869791116 bp, par 3.819080419/(100·A) =
    // 130.551093205 bp.
    let c = Cashflows::new(&bond(0.03, d(2029, 3, 5), 1), settle()).unwrap();
    let swap = SwapValue::of(&paid(&c), settle(), &flat());
    assert!(close(swap.value, 102.819_080_419_283_8, 1e-9));
    assert!(close(swap.annuity, 2.925_353_074_816, 1e-11));
    assert!(close(
        swap.spread(AswKind::Proceeds, 99.0),
        0.013_186_979_111_6,
        1e-11
    ));
    assert!(close(
        swap.spread(AswKind::Par, 99.0),
        0.013_055_109_320_5,
        1e-11
    ));
}

#[test]
fn golden_z_spread_of_a_nominal() {
    // Same bond with 1% more on every zero rate: each flow × e^(−0.01·days/365) from
    // settlement = 99.863341092574, where its proceeds spread is 101.176988 bp. A proceeds
    // spread is per year of a discounted annuity, a z-spread on each flow's own time.
    let c = Cashflows::new(&bond(0.03, d(2029, 3, 5), 1), settle()).unwrap();
    let dirty = dirty_at_z(&paid(&c), settle(), &flat(), 0.01);
    assert!(close(dirty, 99.863_341_092_573_72, 1e-9));
    let z = z_spread(&paid(&c), settle(), &flat(), dirty).unwrap();
    assert!(close(z, 0.01, 1e-11));
    let swap = SwapValue::of(&paid(&c), settle(), &flat());
    let s = swap.spread(AswKind::Proceeds, dirty);
    assert!(close(s, 0.010_117_698_820_2, 1e-11));
    assert!(z_spread(&paid(&c), settle(), &flat(), 0.0).is_err());
}

#[test]
fn golden_asset_swap_of_a_linker_and_iota() {
    // 0.5% real 5 March 2029, base 120. The curve says 128.91 · 1.02^(k/12) at month k past the
    // 1y: references of 5 March 2027, 28, 29 are I(k) + 4/31 · (I(k+1) − I(k)), k = 12, 24, 36;
    // ratios 1.095968509089, 1.117887879271, 1.140245636855. V = 0.5·(…) + 0.5·(…) + 100.5·(…)
    // discounted as above = 108.989400182144. Price: 99 real at the ratio 1.07343
    // (128.81194/120) = 106.26957 cash.
    // Proceeds 87.489226099 bp, par 92.974424371 bp (larger: the notional is 106, not 100).
    let terms = bond(0.005, d(2029, 3, 5), 1);
    let curve = index(&[], Seasonality::none());
    let c = Cashflows::new(&terms, settle()).unwrap();
    let ratio = index_ratio(&curve, 120.0, settle()).unwrap();
    assert!(close(ratio, 1.073_43, 1e-12));
    let projection = project(&c, &curve, 120.0).unwrap();
    assert!(close(
        projection.payments[0].1,
        0.5 * 1.095_968_509_088_757,
        1e-10
    ));
    assert!(close(
        projection.payments[2].1,
        100.5 * 1.140_245_636_855_942,
        1e-8
    ));
    assert!(close(projection.floor, 0.0, 1e-15));
    let swap = SwapValue::of(&projection.payments, settle(), &flat());
    assert!(close(swap.value, 108.989_400_182_143_9, 1e-9));
    let s = swap.spread(AswKind::Proceeds, 99.0 * ratio);
    assert!(close(s, 0.008_748_922_609_877_4, 1e-11));
    let par = swap.spread(AswKind::Par, 99.0 * ratio);
    assert!(close(par, 0.009_297_442_437_149_5, 1e-11));
    // Against the nominal above: 87.489 − 131.870 = −44.380565 bp: rich to its comparator.
    assert!(close(
        iota(s, 0.013_186_979_111_635),
        -0.004_438_056_501_757_6,
        1e-11
    ));
}

#[test]
fn golden_deflation_floor_is_on_the_redemption_only() {
    // Same linker with a base of 150: the projected ratio of 2029 is 0.912196509, so 100 is
    // repaid and not 91.22 (the floor adds 8.780349052); the coupons stay below 0.5.
    // V = 95.460088390285.
    let c = Cashflows::new(&bond(0.005, d(2029, 3, 5), 1), settle()).unwrap();
    let curve = index(&[], Seasonality::none());
    let p = project(&c, &curve, 150.0).unwrap();
    assert!(close(p.floor, 8.780_349_051_524_66, 1e-8));
    assert!(close(
        p.payments[1].1,
        0.5 * 1.117_887_879_270_532 * 0.8,
        1e-9
    ));
    assert!(close(
        p.payments[2].1,
        100.0 + 0.5 * 0.912_196_509_484_754,
        1e-8
    ));
    let swap = SwapValue::of(&p.payments, settle(), &flat());
    assert!(close(swap.value, 95.460_088_390_285, 1e-8));
}

#[test]
fn golden_breakeven_arithmetic() {
    assert!(close(cash_breakeven(0.026, 0.006), 0.02, 1e-15));
    // 2 · 2.10 − 1.90 − 2.20 = 10 bp: the belly is high.
    assert!(close(fly(0.019, 0.021, 0.022), 0.001, 1e-15));
    // 1.90% over 3 years and 2.10% over 10: (1.021^10/1.019^3)^(1/7) − 1 = 2.185834406654%.
    let f = forward_breakeven((0.019, 3.0), (0.021, 10.0));
    assert!(close(f, 0.021_858_344_066_538_3, 1e-12));
    // Matched swap: reference of 5 March 2029, 1.140245636855942 · 120, over that of 5 March
    // 2026, 128.81194, over three years: 2.033123409545%. Above 2%: January's fixing is below
    // the curve's trend, so the settlement reference is low.
    let curve = index(&[], Seasonality::none());
    let b = matched_swap_breakeven(&curve, settle(), d(2029, 3, 5), 3.0).unwrap();
    assert!(close(b, 0.020_331_234_095_447_2, 1e-11));
}

/// France 0.10% real, 1 March 2029 (OAT€i, AFT), and its comparator, France 2.75% 25 February
/// 2029: same maturity within four days.
fn oatei_29() -> BondTerms {
    BondTerms {
        indexation: Some(Indexation {
            index: LinkerIndex::HicpXt,
            base_index: 103.85,
            comparator: "OAT29".into(),
        }),
        ..bond(0.001, d(2029, 3, 1), 1)
    }
}

#[test]
fn golden_real_dv01_is_longer_than_the_nominal_one() {
    // DV01 per 100 = 1e-4 · Σ t·CF·(1 + y)^−(t+1).
    // OAT€i 2029 at 0.50% real: last coupon 1 March 2026, 361 of 365 days to the next, t =
    // 0.98904110, 1.98904110, 2.98904110 on 0.10, 0.10, 100.10: 0.029360293254 per 100 of real
    // face, 293.60 EUR per bp for 1mm real (real dirty price 98.817301752188).
    let c = Cashflows::new(&oatei_29(), settle()).unwrap();
    assert!(close(c.dirty(0.005), 98.817_301_752_187_53, 1e-9));
    let real = 1e4 * c.dv01(0.005);
    assert!(close(real, 293.602_932_544_927_3, 1e-4));
    // OAT 2.75% 2029 at 2.50%: 357 of 365 days to 25 Feb 2027, t = 0.97808219 + i on 2.75,
    // 2.75, 102.75: 0.028498467635 per 100, 284.98 EUR per bp for 1mm (dirty 100.768527863715).
    let n = Cashflows::new(&bond(0.0275, d(2029, 2, 25), 1), settle()).unwrap();
    assert!(close(n.dirty(0.025), 100.768_527_863_715_3, 1e-9));
    let nominal = 1e4 * n.dv01(0.025);
    assert!(close(nominal, 284.984_676_347_928_5, 1e-4));
    // Same maturity, yet the low real coupon and yield put more weight on the redemption.
    assert!(real > nominal);
}

#[test]
fn golden_fisher_breakeven() {
    // (1 + y_nom)/(1 + y_real) − 1 = (y_nom − y_real)/(1 + y_real).
    // 2.60% nominal, 0.60% real: 0.02/1.006 = 1.988071570577%, 1.19 bp below the 2% simple
    // difference: a positive real yield puts the exact one below.
    let simple = cash_breakeven(0.026, 0.006);
    let exact = fisher_breakeven(0.026, 0.006);
    assert!(close(exact, 0.019_880_715_705_765_41, 1e-15));
    assert!(close(1e4 * (exact - simple), -1.192_842_942_345_93, 1e-9));
    // 2.60% nominal, −0.50% real: 0.031/0.995 = 3.115577889447%, 1.56 bp above the 3.10%.
    let exact = fisher_breakeven(0.026, -0.005);
    assert!(close(exact, 0.031_155_778_894_472_36, 1e-15));
}

#[test]
fn golden_carry_of_a_linker() {
    // 0.10% Apr 2033 at 0.60% real, cash 119.124627443932, repo 2%. To 2 April: the reference
    // is 128.15 + 1/30 · (128.98 − 128.15) = 128.17767, ratio 1.22687: January's fall comes
    // through. 119.1246… · (1 + 0.02 · 28/360)/1.22687 = 97.247412048510 real, 13/365 of a
    // year from the next coupon: 0.513337036678%. Carry −8.666296332 bp.
    let curve = index(
        &[("2026-02", 128.98), ("2026-03", 129.50)],
        Seasonality::none(),
    );
    let c = Cashflows::new(&linker_33(), settle()).unwrap();
    let cash = c.dirty(0.006) * 1.232_95;
    let ratio = |date| -> Result<f64, PricingError> { index_ratio(&curve, 104.475, date) };
    let y = forward_yield(&c, cash, 0.02, d(2026, 4, 2), ratio).unwrap();
    assert!(close(y, 0.005_133_370_366_782, 1e-10));
    // To 5 May, over the coupon of 15 April: 0.10 · 1.23032 paid then and kept 20 days at 2%;
    // the reference of 5 May is 128.98 + 4/31 · 0.52 → ratio 1.23520;
    // 96.668684316749 real, 345/365 from the next coupon: 0.591804946831%, carry −0.8195 bp.
    let y = forward_yield(&c, cash, 0.02, d(2026, 5, 5), ratio).unwrap();
    assert!(close(y, 0.005_918_049_468_308, 1e-10));
}

#[test]
fn golden_carry_of_a_nominal_and_of_a_breakeven() {
    // 2.30% Feb 2033 at 2.60% to 2 April: 98.226669208 · (1 + 0.02 · 28/360) = 98.379466249,
    // 2.606633831%: +0.663383099 bp. A holder of the breakeven is long the linker and short
    // this: −8.666296 − 0.663383 = −9.329679 bp of breakeven.
    let c = Cashflows::new(&bond(0.023, d(2033, 2, 15), 1), settle()).unwrap();
    let y = forward_yield(&c, c.dirty(0.026), 0.02, d(2026, 4, 2), |_| Ok(1.0)).unwrap();
    assert!(close(y, 0.026_066_338_309_912, 1e-10));
    // The bond must outlive the forward date.
    let short = Cashflows::new(&bond(0.01, d(2026, 4, 1), 1), settle()).unwrap();
    assert!(forward_yield(&short, 99.0, 0.02, d(2026, 4, 2), |_| Ok(1.0)).is_err());
}
