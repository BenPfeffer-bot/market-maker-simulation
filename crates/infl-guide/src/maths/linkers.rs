//! The example of the bond lessons: the opening sheet of 3 March 2026, as the BONDS panel shows
//! it (`reference/bonds.md`). Real terms and made-up levels from the shipped scenario, priced by
//! the engine's sheet.

use std::sync::LazyLock;

use infl_core::bond::{BondSetup, BondTerms, Issuer, LinkerIndex};
use infl_curves::{FixingSeries, Seasonality};
use infl_pricing::sheet::{BondMarket, BondQuote, BondSheet, IndexData, LinkerQuote, SheetInputs};
use infl_scenario::Scenario;

use super::numbers::{FRCPIXT, HICPXT, SEASONAL_YEARS, date_name, lesson_day};
use crate::content::amount;

const BONDS: &str = include_str!("../../../../scenarios/2026-03-03/bonds.toml");
const SCENARIO: &str = include_str!("../../../../scenarios/2026-03-03/scenario.toml");
const DRIVERS: &str = include_str!("../../../../scenarios/2026-03-03/drivers.csv");

/// The bonds of the shipped scenario and their levels.
pub(super) static SETUP: LazyLock<BondSetup> = LazyLock::new(|| {
    infl_scenario::bonds::parse(BONDS).expect("shipped bonds, see the scenario's tests")
});

/// What was published on the lesson day, and ten years of seasonality up to it, as the desk
/// builds it.
pub(super) fn known(csv: &str) -> IndexData {
    let all = FixingSeries::from_csv_str(csv).expect("shipped fixings, see SOURCES.md");
    let fixings = all.known_as_of(lesson_day());
    let (last, _) = fixings.last().expect("fixings before the lesson day");
    let seasonality =
        Seasonality::estimate(&fixings, last, SEASONAL_YEARS).expect("ten years of fixings");
    IndexData {
        fixings,
        seasonality,
    }
}

/// The sheet at the opening of the shipped scenario.
static SHEET: LazyLock<BondSheet> = LazyLock::new(|| {
    let s = Scenario::from_strs(SCENARIO, DRIVERS).expect("shipped scenario");
    let inputs = SheetInputs {
        trade_date: s.date,
        discount: s.discount_open.clone(),
        swaps: s.inflation_open.clone(),
        hicpxt: known(HICPXT),
        frcpixt: known(FRCPIXT),
    };
    let market = BondMarket::new(SETUP.clone(), inputs).expect("shipped bonds");
    market.open().expect("the opening sheet")
});

/// The linker the lessons follow: Germany 0.10% real, 15 April 2033.
const EXAMPLE: &str = "DBRI33";
/// Made-up adjusted breakevens of a fly, bp, and the DV01 of its legs, EUR/bp per mm.
const FLY: [f64; 3] = [206.0, 192.4, 197.2];
const DV01: [f64; 3] = [700.0, 1_230.0, 2_150.0];
/// A made-up move: the comparator's yield up 10 bp, the linker's real yield up 6.
const BETA_MOVES: (f64, f64) = (10.0, 6.0);

fn quote(code: &str) -> &'static BondQuote {
    SHEET.get(code).expect("on the sheet")
}

fn linker(q: &BondQuote) -> &LinkerQuote {
    q.linker.as_ref().expect("a linker")
}

/// EUR per bp of 1 mm of face of the example linker, its index ratio included.
pub(super) fn linker_dv01_per_mm() -> f64 {
    quote(EXAMPLE).dv01_per_mm
}

pub(super) fn bond_facts() -> Vec<(&'static str, String)> {
    let q = quote(EXAMPLE);
    let l = linker(q);
    let n = quote(&l.comparator);
    let ex = SETUP.bonds.iter().find(|b| b.code == EXAMPLE);
    let ex = ex.expect("in the scenario");
    let base = ex.indexation.as_ref().expect("a linker").base_index;
    let linkers: Vec<&BondTerms> = SETUP
        .bonds
        .iter()
        .filter(|b| b.indexation.is_some())
        .collect();
    let count = |issuer: Issuer| linkers.iter().filter(|b| b.issuer == issuer).count();
    let on_frcpi = |b: &BondTerms| {
        b.indexation
            .as_ref()
            .is_some_and(|i| i.index == LinkerIndex::FrCpiXt)
    };
    let codes = |keep: &dyn Fn(&BondTerms) -> bool| {
        let kept: Vec<&str> = linkers
            .iter()
            .filter(|b| keep(b))
            .map(|b| b.code.as_str())
            .collect();
        kept.join(", ")
    };
    // The HICPxT linker with the least inflation behind it: the closest to its floor.
    let ratio = |b: &&BondTerms| linker(quote(&b.code)).ratio;
    let young = linkers
        .iter()
        .filter(|b| !on_frcpi(b))
        .min_by(|a, b| ratio(a).total_cmp(&ratio(b)))
        .expect("linkers");
    // How far the index must fall for 100 × ratio to reach 100.
    let fall = |r: f64| format!("{:.1}", (1.0 - 1.0 / r) * 100.0);
    let pct = |x: f64| format!("{:.3}", x * 100.0);
    let bp1 = |x: f64| format!("{:.1}", x * 10_000.0);
    let belly = 25.0 * DV01[1];
    let wing = |dv01: f64| (belly / 2.0 / dv01).round();
    let fly = infl_pricing::breakeven::fly(FLY[0], FLY[1], FLY[2]);
    // Beta: the hedge of 25 mm of the linker, point for point and at the beta.
    let dv_linker = 25.0 * q.dv01_per_mm;
    let beta = BETA_MOVES.1 / BETA_MOVES.0;
    let full = dv_linker / n.dv01_per_mm;
    vec![
        ("ex_coupon", format!("{:.2}", ex.coupon * 100.0)),
        ("ex_maturity", date_name(ex.maturity)),
        ("ex_years", format!("{:.1}", q.years)),
        ("base", format!("{base:.3}")),
        ("ratio", format!("{:.5}", l.ratio)),
        ("clean", format!("{:.3}", q.clean)),
        ("accrued", format!("{:.3}", q.accrued)),
        ("cash", format!("{:.3}", q.dirty)),
        ("floor_fall", fall(l.ratio)),
        ("young_code", young.code.clone()),
        ("young_ratio", format!("{:.5}", ratio(young))),
        ("young_fall", fall(ratio(young))),
        ("n_linkers", linkers.len().to_string()),
        ("n_fr", count(Issuer::France).to_string()),
        ("n_de", count(Issuer::Germany).to_string()),
        ("n_it", count(Issuer::Italy).to_string()),
        ("n_es", count(Issuer::Spain).to_string()),
        ("frcpi_codes", codes(&on_frcpi)),
        ("semiannual_codes", codes(&|b| b.frequency == 2)),
        ("nominal", pct(n.annual_yield)),
        ("real", pct(q.annual_yield)),
        ("cash_be", bp1(l.breakeven)),
        ("fisher_be", bp1(l.fisher_breakeven)),
        ("fisher_gap", bp1(l.breakeven - l.fisher_breakeven)),
        ("swap_be", bp1(l.swap_breakeven)),
        ("iota_y", format!("{:.1}", l.yield_iota_bp)),
        ("z_linker", format!("{:.1}", q.z_bp)),
        ("z_comparator", format!("{:.1}", n.z_bp)),
        ("iota_z", format!("{:.1}", l.iota_bp)),
        ("real_dv01", amount(l.real_dv01_per_mm)),
        ("cash_dv01", amount(q.dv01_per_mm)),
        ("repo_spread", format!("{:.0}", SETUP.levels.repo_spread_bp)),
        ("beta_dy", format!("{:.0}", BETA_MOVES.0)),
        ("beta_dr", format!("{:.0}", BETA_MOVES.1)),
        ("beta", format!("{beta:.2}")),
        ("beta_dv_linker", amount(dv_linker)),
        ("beta_dv_nominal", amount(n.dv01_per_mm)),
        ("beta_full", format!("{full:.0}")),
        ("beta_hedge", format!("{:.0}", beta * full)),
        ("carry_real", format!("{:.1}", q.carry_bp)),
        ("carry_nominal", format!("{:.1}", n.carry_bp)),
        ("carry_be", format!("{:.1}", l.breakeven_carry_bp)),
        ("fly_short", format!("{:.1}", FLY[0])),
        ("fly_belly", format!("{:.1}", FLY[1])),
        ("fly_long", format!("{:.1}", FLY[2])),
        ("bfly", format!("{fly:.1}")),
        ("dv_short", amount(DV01[0])),
        ("dv_belly", amount(DV01[1])),
        ("dv_long", amount(DV01[2])),
        ("wing_short", format!("{:.0}", wing(DV01[0]))),
        ("wing_long", format!("{:.0}", wing(DV01[2]))),
    ]
}
