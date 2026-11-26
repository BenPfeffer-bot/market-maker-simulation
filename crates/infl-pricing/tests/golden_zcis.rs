//! Golden tests for the EUR HICPxT ZCIS pricer.
//!
//! Every expected value was computed independently (Python, closed-form formulas written
//! out below), not by calling this crate. Common setup:
//! - valuation / trade date Tue 2026-03-03, spot Thu 2026-03-05;
//! - fixings: only 2025-12 = 128.91 (Eurostat HICPxT 2015=100);
//! - inflation curve base 2025-12, pillars 1y 2.50%, 10y 2.10%, no seasonality;
//! - discount: flat 2% continuously compounded, ACT/365F from 2026-03-03;
//! - swap: 25mm, fixed 244.875 bp = 2.44875%, pay fixed (long inflation).

use chrono::NaiveDate;
use infl_core::{Bp8, Tenor, YearMonth};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::{Direction, Zcis};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
fn ty(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}
fn ym(s: &str) -> YearMonth {
    s.parse().unwrap()
}

fn curves() -> (InflationCurve, DiscountCurve) {
    let fx = FixingSeries::from_pairs([(ym("2025-12"), 128.91)]);
    let infl = InflationCurve::new(
        ym("2025-12"),
        vec![(ty(1), 0.025), (ty(10), 0.021)],
        Seasonality::none(),
        fx,
    )
    .unwrap();
    let disc = DiscountCurve::new(d(2026, 3, 3), vec![(ty(1), 0.02), (ty(30), 0.02)]).unwrap();
    (infl, disc)
}

fn swap(tenor: u32, dir: Direction) -> Zcis {
    Zcis::spot_start(
        d(2026, 3, 3),
        ty(tenor),
        "244.875".parse().unwrap(),
        25_000_000,
        dir,
    )
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn golden_dates_10y() {
    let s = swap(10, Direction::PayFixed);
    assert_eq!(s.effective, d(2026, 3, 5));
    assert_eq!(s.maturity(), d(2036, 3, 5));
    assert_eq!(s.payment_date(), d(2036, 3, 5));
    assert_eq!(s.base_month(), ym("2025-12"));
    assert_eq!(s.end_month(), ym("2035-12"));
}

#[test]
fn golden_dates_7y_weekend_maturity() {
    // 2033-03-05 is a Saturday → payment Mon 2033-03-07; end month still 2032-12.
    let s = swap(7, Direction::PayFixed);
    assert_eq!(s.maturity(), d(2033, 3, 5));
    assert_eq!(s.payment_date(), d(2033, 3, 7));
    assert_eq!(s.end_month(), ym("2032-12"));
}

#[test]
fn golden_pv_10y_off_market() {
    // DF = exp(−0.02 · 3655/365) = 0.8185064740071812
    // PV = 25e6 · DF · (1.021^10 − 1.0244875^10) = −873,761.6935968194
    let (infl, disc) = curves();
    let v = swap(10, Direction::PayFixed).value(&infl, &disc).unwrap();
    assert!(close(v.df, 0.818_506_474_007_181_2, 1e-13));
    assert!(close(v.index_ratio, 1.021_f64.powi(10), 1e-12));
    assert!(close(v.pv, -873_761.693_596_819_4, 1e-4));
}

#[test]
fn golden_receive_is_mirror() {
    let (infl, disc) = curves();
    let pay = swap(10, Direction::PayFixed)
        .value(&infl, &disc)
        .unwrap()
        .pv;
    let rec = swap(10, Direction::ReceiveFixed)
        .value(&infl, &disc)
        .unwrap()
        .pv;
    assert!(close(pay, -rec, 1e-9));
}

#[test]
fn golden_at_market_is_zero() {
    // Fixed = 10y pillar 2.10% exactly (on the tick grid: 1680 bp8) → PV = 0.
    let (infl, disc) = curves();
    let s = Zcis::spot_start(
        d(2026, 3, 3),
        ty(10),
        Bp8(1680),
        25_000_000,
        Direction::PayFixed,
    );
    assert!(close(s.value(&infl, &disc).unwrap().pv, 0.0, 1e-6));
    assert!(close(s.fair_rate(&infl).unwrap(), 0.021, 1e-14));
}

#[test]
fn golden_pv_7y_interpolated() {
    // End month 2032-12 = 84 months: ln I = L1 + (84−12)/108 · (L10 − L1),
    // L1 = ln 128.91 + ln 1.025, L10 = ln 128.91 + 10 ln 1.021 → ratio 1.1581004642500923.
    // DF = exp(−0.02 · 2561/365) (pay date 2033-03-07); PV = 25e6 · DF · (ratio − 1.0244875^7) = −574,264.0676571025
    let (infl, disc) = curves();
    let v = swap(7, Direction::PayFixed).value(&infl, &disc).unwrap();
    assert!(close(v.index_ratio, 1.158_100_464_250_092_3, 1e-12));
    assert!(close(v.pv, -574_264.067_657_102_5, 1e-4));
}

#[test]
fn golden_pv01_10y() {
    // One-sided +1bp on the 10y pillar: 25e6 · DF · (1.0211^10 − 1.021^10) = 24,682.27728481295
    // (analytic N·DF·10·1.021^9·1e-4 = 24,671.40, the difference is convexity).
    // The 1y pillar does not affect a 10y end month, so parallel = pillar PV01.
    let (infl, disc) = curves();
    let r = swap(10, Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert!(close(r.pv01, 24_682.277_284_812_95, 1e-4));
    assert_eq!(r.pv01_by_pillar.len(), 1);
    assert_eq!(r.pv01_by_pillar[0].0, ty(10));
    assert!(close(r.pv01_by_pillar[0].1, r.pv01, 1e-9));
}

#[test]
fn golden_pv01_7y_spreads_over_pillars() {
    // 7y end month = 2/3 of the way from the 1y to the 10y pillar in log-index space:
    // d ln ratio = (1/3)·ln(1.0251/1.025) for the 1y bump, (2/3)·10·ln(1.0211/1.021) for 10y.
    // PV01_i = N·DF·ratio·(exp(d_i) − 1), DF = exp(−0.02·2561/365) (pay date 2033-03-07):
    // 1y = 818.2443067055997, 10y = 16,434.09355100648, parallel = 17,252.872282395976
    // (parallel ≠ sum by cross-convexity, ~0.5 EUR).
    let (infl, disc) = curves();
    let r = swap(7, Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert_eq!(r.pv01_by_pillar.len(), 2);
    assert!(close(r.pv01_by_pillar[0].1, 818.244_306_705_599_7, 1e-4));
    assert!(close(r.pv01_by_pillar[1].1, 16_434.093_551_006_48, 1e-4));
    assert!(close(r.pv01, 17_252.872_282_395_976, 1e-4));
}

#[test]
fn golden_discount_dv01() {
    // 25e6 · (1.021^10 − 1.0244875^10) · (exp(−0.0201·3655/365) − DF) = 874.5206950128397
    let (infl, disc) = curves();
    let r = swap(10, Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert!(close(r.discount_dv01, 874.520_695_012_839_7, 1e-6));
}

#[test]
fn golden_carry_1d() {
    // PV · (exp(0.02/365) − 1) = −47.87866480609401 (next business day 2026-03-04).
    let (infl, disc) = curves();
    let r = swap(10, Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert!(close(r.carry_1d, -47.878_664_806_094_01, 1e-6));
}

#[test]
fn golden_carry_roll_1m() {
    // Rolled world: base 2026-01 at 128.91·1.025^(1/12), same ZC quotes by tenor; the
    // swap's 2035-12 end month is 119 months after the new base:
    // ratio' = 1.2314439644300144; DF' = exp(−0.02 · (2036-03-05 − 2026-04-03)/365);
    // PV' = −866,110.29158259 → carry+roll = +7,651.402014229447.
    let (infl, disc) = curves();
    let r = swap(10, Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert!(close(r.carry_roll_1m, 7_651.402_014_229_447, 1e-4));
}
