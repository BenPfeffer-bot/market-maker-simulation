//! The debrief sets each index print beside what the curve priced at the open.

use std::path::Path;

use infl_core::SimTime;
use infl_sim::debrief::Debrief;
use infl_sim::load_session;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

/// The shipped day, no trade, stopped at `end`.
fn debrief_at(end: SimTime) -> Debrief {
    let (_, _, sim) = load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(42),
        false,
    )
    .unwrap();
    Debrief::run(sim, &[], end).unwrap()
}

/// Derivation, in 34-digit decimals outside the crate. The shipped day, Tuesday 3 March 2026:
/// spot 5 March, base month December 2025 (HICPxT 128.91), 1y ZC 2.45%. Published before the
/// day: up to January 2026, 128.15 (final of 25 February). Seasonality over the 120 monthly
/// changes to January 2026, mean log change by calendar month less the mean of the twelve:
/// January −0.71838%, February +0.20655%.
/// - quoted trend at k months: ln 128.91 + k/12 · ln 1.0245;
/// - January's surprise: ln 128.15 + 0.0071838 − trend(1) = −0.00074630, ten elevenths of it
///   left in February (it fades to nothing at the 1y pillar);
/// - February 2026: exp(trend(2) − 0.00074630 · 10/11 − 0.0071838 + 0.0020655) = 128.682982.
///
/// Over February 2025, 126.65: 1.605197% priced. The flash printed 1.9% on HICP all items, not
/// on HICPxT: HICPxT estimated from it, 126.65 · 1.019 = 129.05635, 0.373368 index points and
/// 29.480 bp above, both estimates. (The final HICPxT came out at 128.98, 1.84%: the open priced
/// neither.)
#[test]
fn golden_the_flash_against_the_open_on_the_shipped_day() {
    let before = debrief_at(SimTime::from_hms(10, 59, 0));
    assert!(before.prints.is_empty(), "no line before the print");
    let d = debrief_at(SimTime::from_hms(11, 1, 0));
    // The core flash is no index print.
    assert_eq!(d.prints.len(), 1, "{:?}", d.prints);
    let p = &d.prints[0];
    assert_eq!(p.t, SimTime::from_hms(11, 0, 0));
    assert_eq!(p.month, "2026-02".parse().unwrap());
    assert!(close(p.year_ago, 126.65, 1e-12));
    assert!(close(p.priced_index, 128.682_982_301_607_3, 1e-9));
    assert!(close(p.priced(), 0.016_051_972_377_475_63, 1e-11));
    assert!(close(p.estimated_index(), 129.056_35, 1e-9));
    assert!(close(p.gap_points(), 0.373_367_698_392_711, 1e-9));
    assert!(close(p.gap_bp(), 29.480_276_225_243_66, 1e-7));
    let text = p.text();
    // The flash is HICP all items: the HICPxT level and its gap are estimates, not prints.
    for part in [
        "flash 2026-02: HICP all items printed 1.90% y/y",
        "the open priced 1.61% y/y on HICPxT (128.68)",
        "+29.5 bp",
        "HICPxT estimated at 129.06, +0.37 index points",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(!text.contains("it printed"), "{text}");
}
