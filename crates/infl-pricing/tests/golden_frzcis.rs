//! Golden tests for the French CPI ex-tobacco ZCIS pricer (M8).
//!
//! Every expected value was computed independently (Python, closed-form formulas written out
//! below), not by calling this crate. Conventions: `infl_pricing::frzcis` (3-month lag, daily
//! interpolation as the OATi, Q7 (D)). Common setup:
//! - valuation / trade date Tue 2026-03-03, spot Thu 2026-03-05, so every reference is that of
//!   day 5 of a March: `I(Dec) + 4/31 · (I(Jan) − I(Dec))`;
//! - fixings: 2025-12 = 100, 2026-01 = 100.2 (round numbers, not INSEE's);
//! - inflation curve base 2025-12, one pillar 10y 2.00%, no seasonality. The January fixing
//!   is 0.2 above the trend and the surprise fades to zero at the 10y pillar (k = 120 months),
//!   so from there `E[I(Dec + k)] = 100 · 1.02^(k/12)`;
//! - discount: flat 2.5% continuously compounded, ACT/365F from 2026-03-03;
//! - swap: 10y, 10mm, fixed 200 bp = 2.00%, pay fixed (long inflation).

use chrono::NaiveDate;
use infl_core::{Bp8, Tenor, YearMonth};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality};
use infl_pricing::{Direction, FrZcis};

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}
fn ty(n: u32) -> Tenor {
    Tenor::years(n).unwrap()
}
fn ym(s: &str) -> YearMonth {
    s.parse().unwrap()
}

fn curves(rate: f64) -> (InflationCurve, DiscountCurve) {
    let fx = FixingSeries::from_pairs([(ym("2025-12"), 100.0), (ym("2026-01"), 100.2)]);
    let infl =
        InflationCurve::new(ym("2025-12"), vec![(ty(10), rate)], Seasonality::none(), fx).unwrap();
    let disc = DiscountCurve::new(d(2026, 3, 3), vec![(ty(1), 0.025), (ty(30), 0.025)]).unwrap();
    (infl, disc)
}

fn swap(dir: Direction) -> FrZcis {
    FrZcis::spot_start(d(2026, 3, 3), ty(10), Bp8(1600), 10_000_000, dir)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn golden_dates_and_reference_days() {
    let s = swap(Direction::PayFixed);
    assert_eq!(s.effective, d(2026, 3, 5));
    assert_eq!(s.maturity(), d(2036, 3, 5));
    // 2036-03-05 is a Wednesday.
    assert_eq!(s.payment_date(), d(2036, 3, 5));
}

#[test]
fn golden_base_reference_is_interpolated_and_rounded() {
    // 100 + 4/31 · 0.2 = 100.0258064516… → truncated 100.025806 → rounded 100.02581.
    let (infl, _) = curves(0.02);
    let base = swap(Direction::PayFixed).base_reference(&infl).unwrap();
    assert!(close(base, 100.025_81, 1e-12), "{base}");
}

#[test]
fn golden_base_reference_on_insee_fixings() {
    // FRCPIxT 2025-12 = 119.76, 2026-01 = 119.30468 (data/fixings/SOURCES.md):
    // 119.76 + 4/31 · (119.30468 − 119.76) = 119.701249032… → 119.70125.
    let fx = FixingSeries::from_csv_str(include_str!("../../../data/fixings/frcpixt_fr_i15.csv"))
        .unwrap();
    let infl = InflationCurve::new(
        ym("2025-12"),
        vec![(ty(10), 0.017)],
        Seasonality::none(),
        fx,
    )
    .unwrap();
    let base = swap(Direction::PayFixed).base_reference(&infl).unwrap();
    assert!(close(base, 119.701_25, 1e-12), "{base}");
}

#[test]
fn golden_end_reference_is_projected_unrounded() {
    // Dec 2035 = 100 · 1.02^10, Jan 2036 = 100 · 1.02^(121/12):
    // 100 · 1.02^10 · (1 + 4/31 · (1.02^(1/12) − 1)) = 121.92541965613648.
    let (infl, _) = curves(0.02);
    let end = swap(Direction::PayFixed).end_reference(&infl).unwrap();
    assert!(close(end, 121.925_419_656_136_48, 1e-9), "{end}");
}

#[test]
fn golden_pv_and_fair_rate() {
    // ratio = 121.92541965613648 / 100.02581 = 1.2189395882536365;
    // fair = ratio^(1/10) − 1 = 199.9541 bp: under the 200 bp pillar because the base holds the
    // January fixing above the trend;
    // DF = exp(−0.025 · 3655/365) = 0.7785341161392149;
    // PV = 10e6 · DF · (ratio − 1.02^10) = −426.88381109906334.
    let (infl, disc) = curves(0.02);
    let s = swap(Direction::PayFixed);
    let v = s.value(&infl, &disc).unwrap();
    assert!(close(v.index_ratio, 1.218_939_588_253_636_5, 1e-12));
    assert!(close(v.fixed_compound, 1.02_f64.powi(10), 1e-12));
    assert!(close(v.df, 0.778_534_116_139_214_9, 1e-13));
    assert!(close(v.pv, -426.883_811_099_063_34, 1e-4), "{}", v.pv);
    let fair = s.fair_rate(&infl).unwrap();
    assert!(
        close(fair * 1e4, 199.954_118_323_157_9, 1e-8),
        "{}",
        fair * 1e4
    );
    let rec = swap(Direction::ReceiveFixed).value(&infl, &disc).unwrap();
    assert!(close(rec.pv, -v.pv, 1e-9));
}

#[test]
fn golden_pv01_is_the_pillar_bump() {
    // The 10y pillar at 2.01%: end = 100 · 1.0201^10 · (1 + 4/31 · (1.0201^(1/12) − 1)),
    // PV(2.01%) − PV(2.00%) = 9,317.9183699033 EUR/bp (≈ N · 10 · 1.02^9 · DF · 1e-4 · I/I0 =
    // 9,304 to first order).
    let (infl, disc) = curves(0.02);
    let r = swap(Direction::PayFixed).risk(&infl, &disc).unwrap();
    assert!(close(r.pv01, 9_317.918_369_903_3, 1e-4), "{}", r.pv01);
    assert_eq!(r.pv01_by_pillar.len(), 1);
    assert!(close(r.pv01_by_pillar[0].1, r.pv01, 1e-9));
    assert!(
        r.discount_dv01.abs() < 1.0,
        "an almost par swap: {}",
        r.discount_dv01
    );
}
