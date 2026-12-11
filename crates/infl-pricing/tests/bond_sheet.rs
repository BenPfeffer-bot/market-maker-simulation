//! The sheet of the shipped bonds: its numbers agree with each other and with the swap curve
//! (no free lunch), and move as documented.

use chrono::NaiveDate;
use infl_core::Tenor;
use infl_core::bond::{BondSetup, BondTerms, Issuer, LinkerIndex};
use infl_curves::reference::{reference_months, seasonal_log};
use infl_curves::{DiscountCurve, FixingSeries, InflationCurve, Seasonality, SpreadCurve};
use infl_market::MarketParams;
use infl_pricing::bond::Cashflows;
use infl_pricing::sheet::{BondMarket, BondQuote, BondSheet, IndexData, SheetInputs};
use infl_scenario::{Scenario, bonds};

const SCENARIO: &str = include_str!("../../../scenarios/2026-03-03/scenario.toml");
const DRIVERS: &str = include_str!("../../../scenarios/2026-03-03/drivers.csv");
const BONDS: &str = include_str!("../../../scenarios/2026-03-03/bonds.toml");
const HICPXT: &str = include_str!("../../../data/fixings/hicpxt_ea_i15.csv");
const FRCPIXT: &str = include_str!("../../../data/fixings/frcpixt_fr_i15.csv");

fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, dd).unwrap()
}

/// Ten years of seasonality up to the last fixing known, as the book of the desk does it.
fn index_data(csv: &str, date: NaiveDate) -> IndexData {
    let fixings = FixingSeries::from_csv_str(csv).unwrap().known_as_of(date);
    let (last, _) = fixings.last().unwrap();
    let seasonality = Seasonality::estimate(&fixings, last, 10).unwrap();
    IndexData {
        fixings,
        seasonality,
    }
}

struct World {
    setup: BondSetup,
    inputs: SheetInputs,
    market: BondMarket,
}

fn world() -> World {
    let s = Scenario::from_strs(SCENARIO, DRIVERS).unwrap();
    let setup = bonds::parse(BONDS).unwrap();
    let inputs = SheetInputs {
        trade_date: s.date,
        discount: s.discount_open.clone(),
        swaps: s.inflation_open.clone(),
        hicpxt: index_data(HICPXT, s.date),
        frcpixt: index_data(FRCPIXT, s.date),
    };
    let market = BondMarket::new(setup.clone(), inputs.clone()).unwrap();
    World {
        setup,
        inputs,
        market,
    }
}

impl World {
    fn terms(&self, code: &str) -> &BondTerms {
        self.setup.bonds.iter().find(|b| b.code == code).unwrap()
    }

    /// Swap curve of an index at the opening, built here and not by the sheet.
    fn index_curve(&self, index: LinkerIndex) -> InflationCurve {
        let spread = SpreadCurve::new(self.setup.levels.frcpi_spread.clone()).unwrap();
        let (data, shift) = match index {
            LinkerIndex::HicpXt => (&self.inputs.hicpxt, 0.0),
            LinkerIndex::FrCpiXt => (&self.inputs.frcpixt, 1e-4),
        };
        let pillars = self.inputs.swaps.iter();
        let pillars = pillars.map(|(t, r)| (*t, r + shift * spread.at(f64::from(t.n_years()))));
        InflationCurve::new(
            "2025-12".parse().unwrap(),
            pillars.collect(),
            data.seasonality,
            data.fixings.clone(),
        )
        .unwrap()
    }

    fn discount(&self) -> DiscountCurve {
        DiscountCurve::new(self.inputs.trade_date, self.inputs.discount.clone()).unwrap()
    }
}

fn linkers(sheet: &BondSheet) -> impl Iterator<Item = &BondQuote> {
    sheet.quotes.iter().filter(|q| q.linker.is_some())
}

/// Level of a spread of `bonds.toml` at `years`, bp.
fn level(points: &[(f64, f64)], years: f64) -> f64 {
    SpreadCurve::new(points.to_vec()).unwrap().at(years)
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

#[test]
fn golden_one_pair_from_the_scenario_files() {
    // Germany 0.10% real Apr 2033 and 2.30% Feb 2033, recomputed outside this repository (a
    // Python script of 100 lines) from scenario.toml, bonds.toml and the fixings file: zero
    // rates linear in z·t, ln I linear in months from January's fixing with the ten-year
    // seasonality, payments on TARGET days. 15 April 2033 is Good Friday, paid on the 19th;
    // 15 April 2028 a Saturday before Easter, paid on the 18th.
    let sheet = world().market.open().unwrap();
    let n = sheet.get("DBR33").unwrap();
    // z 12.681643836 bp at 6.950685 y; V 98.278426567, A 6.409760621.
    assert!(close(n.dirty, 97.472_628_326_196_5, 1e-8));
    assert!(close(n.clean, 97.359_203_668_662, 1e-8));
    assert!(close(n.annual_yield, 0.027_219_077_859_287, 1e-10));
    assert!(close(n.z_bp, 12.681_643_835_6, 1e-6));
    assert!(close(n.proceeds_bp, 12.897_389_850_4, 1e-6));
    assert!(close(n.par_bp, 12.571_424_872_7, 1e-6));
    assert!(close(n.carry_bp, 0.849_973_766, 1e-5));
    // Iota 24 bp at 7.112329 y (the curve is flat after 7): z 36.681643836; V 118.966807361,
    // A 6.553727480; ratio 1.23295.
    let q = sheet.get("DBRI33").unwrap();
    let l = q.linker.as_ref().unwrap();
    assert!(close(q.dirty, 115.908_577_948_481, 1e-8));
    assert!(close(q.clean, 93.920_380_002_290, 1e-8));
    assert!(close(q.annual_yield, 0.009_894_431_398_590, 1e-10));
    assert!(close(q.proceeds_bp, 40.259_289_377_3, 1e-6));
    assert!(close(q.par_bp, 46.663_969_809_4, 1e-6));
    assert!(close(l.iota_bp, 24.0, 1e-6));
    assert!(close(l.proceeds_iota_bp, 27.361_899_526_9, 1e-6));
    assert!(close(l.breakeven, 0.017_324_646_460_697, 1e-10));
    assert!(close(l.adjusted_yield, 0.009_140_068_323_504, 1e-10));
    assert!(close(l.adjusted_breakeven, 0.018_079_009_535_783, 1e-10));
    assert!(close(l.swap_breakeven, 0.019_863_322_952_648, 1e-10));
    assert!(close(l.yield_iota_bp, 25.386_764_919_5, 1e-5));
    // To 7 April (5 April is a Sunday, the 6th Easter Monday), repo 2.0732003743%, ratio
    // 1.22763: the linker loses 7.698439 bp, its comparator gains 0.849974.
    assert!(close(q.carry_bp, -7.698_439_129, 1e-5));
    assert!(close(l.breakeven_carry_bp, -8.548_412_894, 1e-5));
}

#[test]
fn no_free_lunch_every_linker_is_worth_its_flows_hedged_on_the_swap_curve() {
    // By hand from the curves: each real flow becomes fixed euros on the inflation swap curve,
    // discounted on €STR and at the spread of bonds.toml, no more and no less.
    let w = world();
    let sheet = w.market.open().unwrap();
    let disc = w.discount();
    let at = |t| disc.df(t) / disc.df(sheet.settle);
    for q in linkers(&sheet) {
        let t = w.terms(&q.code);
        let x = t.indexation.as_ref().unwrap();
        let curve = w.index_curve(x.index);
        let flows = Cashflows::new(t, sheet.settle).unwrap();
        let comparator = sheet.get(&x.comparator).unwrap();
        let levels = &w.setup.levels;
        let mut nominals = levels.z_spread.iter();
        let (_, z) = nominals.find(|(i, _)| *i == t.issuer).unwrap();
        let mut iotas = levels.iota.iter();
        let (_, _, iota) = iotas
            .find(|(i, k, _)| *i == t.issuer && *k == x.index)
            .unwrap();
        let spread = 1e-4 * (level(z, comparator.years) + level(iota, q.years));
        let (mut value, mut worth, mut annuity, mut from) = (0.0, 0.0, 0.0, sheet.settle);
        for f in &flows.flows {
            let (a, b, weight) = reference_months(f.date);
            let i = curve.expected_index(a).unwrap() * (1.0 - weight)
                + curve.expected_index(b).unwrap() * weight;
            let euros = (f.coupon + f.principal) * i / x.base_index * at(f.pay);
            let years = (f.pay - sheet.settle).num_days() as f64 / 365.0;
            value += euros;
            worth += euros * (-spread * years).exp();
            annuity += (f.pay - from).num_days() as f64 / 360.0 * at(f.pay);
            from = f.pay;
        }
        assert!((worth - q.dirty).abs() < 1e-9, "{}", q.code);
        // Swapped, what is left over the price pays the asset swap spread on the cash.
        let left = value - q.dirty - 1e-4 * q.proceeds_bp * q.dirty * annuity;
        assert!(left.abs() < 1e-9, "{}", q.code);
    }
}

#[test]
fn no_free_lunch_the_columns_of_a_bond_agree() {
    let w = world();
    let sheet = w.market.open().unwrap();
    assert_eq!(sheet.settle, d(2026, 3, 5));
    for q in &sheet.quotes {
        let flows = Cashflows::new(w.terms(&q.code), sheet.settle).unwrap();
        let ratio = q.linker.as_ref().map_or(1.0, |l| l.ratio);
        // Cash is clean plus accrued times the ratio, and is the price of the yield.
        assert!(
            ((q.clean + q.accrued) * ratio - q.dirty).abs() < 1e-9,
            "{}",
            q.code
        );
        assert!(
            (flows.dirty(q.annual_yield) * ratio - q.dirty).abs() < 1e-9,
            "{}",
            q.code
        );
        // A basis point of yield costs the DV01.
        let lost = (q.dirty - flows.dirty(q.annual_yield + 1e-6) * ratio) * 1e4 * 100.0;
        assert!(
            (lost - q.dv01_per_mm).abs() < 1e-3 * q.dv01_per_mm,
            "{}",
            q.code
        );
        // One money: par and proceeds spreads of a bond earn the same euros.
        assert!(
            (q.proceeds_bp * q.dirty - q.par_bp * 100.0).abs() < 1e-6,
            "{}",
            q.code
        );
    }
}

#[test]
fn no_free_lunch_breakevens_iotas_flies_and_forwards_agree() {
    let sheet = world().market.open().unwrap();
    for q in linkers(&sheet) {
        let l = q.linker.as_ref().unwrap();
        let c = sheet.get(&l.comparator).unwrap();
        assert!((l.breakeven - (c.annual_yield - q.annual_yield)).abs() < 1e-12);
        let fisher = (1.0 + c.annual_yield) / (1.0 + q.annual_yield) - 1.0;
        assert!((l.fisher_breakeven - fisher).abs() < 1e-12);
        assert!((l.real_dv01_per_mm * l.ratio - q.dv01_per_mm).abs() < 1e-6);
        assert!((l.proceeds_iota_bp - (q.proceeds_bp - c.proceeds_bp)).abs() < 1e-9);
        let gap = (l.swap_breakeven - l.breakeven) * 1e4;
        assert!((l.yield_iota_bp - gap).abs() < 1e-9);
        assert!((l.iota_bp - (q.z_bp - c.z_bp)).abs() < 1e-6);
        // Read on yields it is the same trade: positive, and near. What separates them is the
        // maturity of the comparator (9 months away at most, on curves that slope 10 bp a year
        // at most: 7.5 bp) and the compounding of the yields (5% of it at most: 1.5 bp).
        assert!(l.iota_bp > 0.0 && l.yield_iota_bp > 0.0, "{}", q.code);
        let apart = l.iota_bp - l.yield_iota_bp;
        assert!(apart.abs() < 9.0, "{} {apart}", q.code);
    }
    for f in &sheet.forwards {
        let (n, r) = (sheet.get(&f.near).unwrap(), sheet.get(&f.far).unwrap());
        let be = |q: &BondQuote| q.linker.as_ref().unwrap().adjusted_breakeven;
        // Compounding the near breakeven and the forward is the far breakeven.
        let both = (1.0 + be(n)).powf(n.years) * (1.0 + f.rate).powf(r.years - n.years);
        assert!((both - (1.0 + be(r)).powf(r.years)).abs() < 1e-12);
        assert!(f.rate > 0.0 && f.rate < 0.05, "{f:?}");
    }
    for f in &sheet.flies {
        let be = |c: &str| {
            let q = sheet.get(c).unwrap();
            q.linker.as_ref().unwrap().adjusted_breakeven
        };
        let bp = (2.0 * be(&f.belly) - be(&f.short) - be(&f.long)) * 1e4;
        assert!((f.bp - bp).abs() < 1e-9);
    }
    // France: 29-36-47 on HICPxT; Germany: 30-33.
    assert_eq!(sheet.forwards.len(), 3);
    assert_eq!(sheet.flies.len(), 1);
}

#[test]
fn no_free_lunch_matched_swaps_are_the_scenario_curve() {
    // Without its seasonal part, the swap matched to a HICPxT linker is the zero-coupon curve
    // of the scenario at that maturity.
    let w = world();
    let sheet = w.market.open().unwrap();
    let curve: Vec<(f64, f64)> = w
        .inputs
        .swaps
        .iter()
        .map(|(t, r)| (f64::from(t.n_years()), r * 1e4))
        .collect();
    let s = &w.inputs.hicpxt.seasonality;
    for q in linkers(&sheet) {
        let l = q.linker.as_ref().unwrap();
        if l.index != LinkerIndex::HicpXt {
            continue;
        }
        let seasonal = seasonal_log(s, q.maturity) - seasonal_log(s, sheet.settle);
        let swap = (1.0 + l.swap_breakeven) * (-seasonal / q.years).exp() - 1.0;
        let gap = swap * 1e4 - level(&curve, q.years);
        assert!(gap.abs() < 5.0, "{} {gap}", q.code);
    }
}

#[test]
fn the_sheet_is_a_plausible_one() {
    // Sanity of synthetic levels: what a trader would call impossible.
    let sheet = world().market.open().unwrap();
    for q in &sheet.quotes {
        match &q.linker {
            None => assert!((0.02..0.05).contains(&q.annual_yield), "{q:?}"),
            Some(l) => {
                assert!((-0.005..0.025).contains(&q.annual_yield), "{q:?}");
                assert!((0.01..0.025).contains(&l.breakeven), "{q:?}");
                assert!(l.ratio > 1.03 && l.ratio < 1.4, "{q:?}");
                assert!(l.floor.abs() < 1e-12, "{q:?}");
            }
        }
    }
}

#[test]
fn base_indices_marked_derived_follow_the_rule_of_the_issuers() {
    // The reference of the dated date, from the committed fixings; Germany 2030 is derived
    // from its factsheet instead (77.39993 on base 2025 · 128.89/100.61).
    let w = world();
    for (code, date) in [
        ("OATEI29", d(2019, 3, 1)),
        ("OATEI36", d(2017, 7, 25)),
        ("OATEI47", d(2016, 7, 25)),
        ("OATI36", d(2020, 3, 1)),
        ("DBRI33", d(2021, 2, 11)),
        ("BTPEI33", d(2021, 11, 15)),
        ("BONOEI36", d(2023, 11, 30)),
    ] {
        let x = w.terms(code).indexation.as_ref().unwrap();
        let data = match x.index {
            LinkerIndex::HicpXt => &w.inputs.hicpxt,
            LinkerIndex::FrCpiXt => &w.inputs.frcpixt,
        };
        let (a, b, weight) = reference_months(date);
        let (ia, ib) = (data.fixings.get(a).unwrap(), data.fixings.get(b).unwrap());
        let reference = ia + weight * (ib - ia);
        assert!(
            (x.base_index - reference).abs() < 5.1e-6,
            "{code} {reference}"
        );
    }
    let x = w.terms("DBRI30").indexation.as_ref().unwrap();
    assert!((x.base_index - 77.399_93 * 128.89 / 100.61).abs() < 1e-5);
}

#[test]
fn ratios_are_near_the_ones_the_issuers_published() {
    // Spain, BOE-A-2026-4949: 1.03725 on 10 March 2026, the settlement of the auction of 5
    // March; here from today's vintage of the index, 2 hundredths of a percent higher.
    let w = world();
    let x = w.terms("BONOEI36").indexation.as_ref().unwrap();
    let curve = w.index_curve(LinkerIndex::HicpXt);
    let r = infl_pricing::linker::index_ratio(&curve, x.base_index, d(2026, 3, 10)).unwrap();
    assert!((r / 1.037_25 - 1.0).abs() < 3e-4, "{r}");
}

fn moved(w: &World, by: impl Fn(f64) -> f64) -> Vec<(Tenor, f64)> {
    let swaps = w.inputs.swaps.iter();
    swaps
        .map(|(t, r)| (*t, r + 1e-4 * by(f64::from(t.n_years()))))
        .collect()
}

#[test]
fn a_driver_moves_cash_and_swaps_together() {
    // Brent +3% and a headline flash 0.2 above consensus, all of it in the swap curve.
    let w = world();
    let p = MarketParams::default();
    let drivers = |t: f64| 3.0 * p.brent_beta(t) + p.flash_jump_bp(t, 0.2, 0.0);
    let before = w.market.open().unwrap();
    let after = w
        .market
        .quote(&moved(&w, drivers), &drivers, &|_| 0.0)
        .unwrap();
    for (a, b) in before.quotes.iter().zip(&after.quotes) {
        let rate = (b.annual_yield - a.annual_yield) * 1e4;
        let Some((la, lb)) = a.linker.as_ref().zip(b.linker.as_ref()) else {
            // Nominal yields take half of it.
            assert!(
                (rate - 0.5 * drivers(a.years)).abs() < 1.0,
                "{} {rate}",
                a.code
            );
            continue;
        };
        // Iotas stay, and breakevens follow the swaps.
        assert!((la.iota_bp - lb.iota_bp).abs() < 1e-6, "{}", a.code);
        let cash = (lb.breakeven - la.breakeven) * 1e4;
        let swap = (lb.swap_breakeven - la.swap_breakeven) * 1e4;
        assert!((cash - swap).abs() < 0.5, "{} {cash} {swap}", a.code);
        // The real yield falls by the other half.
        assert!(rate < 0.0, "{} {rate}", a.code);
    }
}

#[test]
fn flow_in_swaps_moves_iotas_and_not_nominals() {
    // 2 bp on every swap that no driver explains: a quarter of it is iota.
    let w = world();
    let before = w.market.open().unwrap();
    let after = w
        .market
        .quote(&moved(&w, |_| 2.0), &|_| 0.0, &|_| 0.0)
        .unwrap();
    for (a, b) in before.quotes.iter().zip(&after.quotes) {
        if let Some((la, lb)) = a.linker.as_ref().zip(b.linker.as_ref()) {
            assert!((lb.iota_bp - la.iota_bp - 0.5).abs() < 1e-6, "{}", a.code);
            let cash = (lb.breakeven - la.breakeven) * 1e4;
            assert!((cash - 1.5).abs() < 0.2, "{} {cash}", a.code);
        } else {
            assert!((a.dirty - b.dirty).abs() < 1e-12, "{}", a.code);
        }
    }
}

#[test]
fn the_sheet_is_a_function_of_its_inputs() {
    let w = world();
    let p = MarketParams::default();
    let drivers = |t: f64| p.brent_beta(t);
    let there = w
        .market
        .quote(&moved(&w, |t| 1.0 + t / 10.0), &drivers, &|_| 0.0)
        .unwrap();
    let again = w
        .market
        .quote(&moved(&w, |t| 1.0 + t / 10.0), &drivers, &|_| 0.0)
        .unwrap();
    assert_eq!(there, again);
    // No path: back at the opening, the opening's sheet.
    assert_eq!(
        w.market.quote(&w.inputs.swaps, &|_| 0.0, &|_| 0.0).unwrap(),
        w.market.open().unwrap()
    );
}

#[test]
fn seasonality_lifts_the_breakeven_of_low_months_and_lowers_that_of_high_ones() {
    // Same curve, linkers of March to November: the adjustment has the sign of the seasonal
    // part of their references, and vanishes with the years.
    let w = world();
    let sheet = w.market.open().unwrap();
    for q in linkers(&sheet) {
        let l = q.linker.as_ref().unwrap();
        let s = match l.index {
            LinkerIndex::HicpXt => &w.inputs.hicpxt.seasonality,
            LinkerIndex::FrCpiXt => &w.inputs.frcpixt.seasonality,
        };
        let seasonal = seasonal_log(s, q.maturity) - seasonal_log(s, sheet.settle);
        let adjustment = l.adjusted_breakeven - l.breakeven;
        let expected = -seasonal / q.years;
        assert!(
            (adjustment - expected).abs() < 1.5e-4,
            "{} {adjustment} {expected}",
            q.code
        );
    }
}

#[test]
fn a_universe_that_cannot_be_priced_is_refused() {
    let w = world();
    let mut setup = w.setup.clone();
    setup.levels.iota.retain(|(i, _, _)| *i != Issuer::Spain);
    assert!(BondMarket::new(setup, w.inputs.clone()).is_err());
    let mut setup = w.setup.clone();
    setup.bonds.retain(|b| b.code != "DBR33");
    assert!(BondMarket::new(setup, w.inputs.clone()).is_err());
    let mut inputs = w.inputs.clone();
    inputs.frcpixt.fixings = FixingSeries::default();
    assert!(BondMarket::new(w.setup, inputs).is_err());
}

#[test]
fn a_fr_ea_spread_move_reaches_the_frcpi_linkers_only() {
    // The FR–EA spread 3 bp wider at every tenor (French CPI news): the FRCPIxT curve, EA swaps
    // + opening spread + 3 bp, projects each OATi flow ≈ 3 bp a year higher, the z-spread to its
    // nominal stays, so its real yield falls and its cash breakeven rises by ≈ 3 bp. Nominals
    // and HICPxT linkers do not move at all.
    let w = world();
    let before = w.market.open().unwrap();
    let after = w.market.quote(&w.inputs.swaps, &|_| 0.0, &|_| 3.0).unwrap();
    let mut frcpi = 0;
    for ((a, b), t) in before.quotes.iter().zip(&after.quotes).zip(&w.setup.bonds) {
        let fr = t
            .indexation
            .as_ref()
            .is_some_and(|x| x.index == LinkerIndex::FrCpiXt);
        if !fr {
            assert_eq!(a, b, "{}", a.code);
            continue;
        }
        frcpi += 1;
        let (la, lb) = (a.linker.as_ref().unwrap(), b.linker.as_ref().unwrap());
        let cash = (lb.breakeven - la.breakeven) * 1e4;
        assert!((cash - 3.0).abs() < 0.3, "{} {cash}", a.code);
    }
    assert!(frcpi > 0, "the universe has an OATi");
}

/// The day of 10 December 2026 prices on the snapshots it vendors (scenarios/2026-12-10): its
/// Bunds within 2 bp of the Bund zero curve of the 9 Dec close (made annual), its Bund€i
/// within 4 bp of the Bund€i breakevens (coupon and interpolation apart),
/// with FRCPIxT fixings that stop in January 2026 as in the repository (no OATi that day).
#[test]
fn the_snapshot_day_prices_on_its_snapshots() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/2026-12-10");
    let read = |f: &str| std::fs::read_to_string(format!("{dir}/{f}")).unwrap();
    let s = Scenario::from_strs(&read("scenario.toml"), &read("drivers.csv")).unwrap();
    let rows = read("snapshots/bund_curve_observations.csv")
        + &read("snapshots/breakeven_observations.csv");
    let snap = |id: &str| -> f64 {
        let row = rows
            .lines()
            .find(|l| l.starts_with(&format!("{id},")))
            .unwrap();
        row.split(',').nth(2).unwrap().parse::<f64>().unwrap() / 100.0
    };
    let fr = FixingSeries::from_csv_str(FRCPIXT)
        .unwrap()
        .known_by_m_plus_2(s.date);
    let (last, _) = fr.last().unwrap();
    let inputs = SheetInputs {
        trade_date: s.date,
        discount: s.discount_open.clone(),
        swaps: s.inflation_open.clone(),
        hicpxt: index_data(HICPXT, s.date),
        frcpixt: IndexData {
            seasonality: Seasonality::estimate(&fr, last, 10).unwrap(),
            fixings: fr,
        },
    };
    let sheet = BondMarket::new(bonds::parse(&read("bonds.toml")).unwrap(), inputs)
        .unwrap()
        .open()
        .unwrap();
    let bund = |years: f64| {
        let pts =
            [1, 2, 3, 5, 7, 10, 15, 20, 30].map(|t| (f64::from(t), snap(&format!("bund_zc_{t}y"))));
        // Continuous zero rate to annual compounding, as the bond yields are quoted.
        level(&pts, years).exp_m1()
    };
    // Seasonally adjusted on both sides; flat below 5y, as the snapshot's 1y and 2y.
    let be = |years: f64| {
        level(
            &[(5.0, snap("be_zc_de_5y")), (10.0, snap("be_zc_de_10y"))],
            years,
        )
    };
    let mut seen = (0, 0);
    for q in sheet.quotes.iter().filter(|q| q.issuer == Issuer::Germany) {
        match &q.linker {
            None => {
                seen.0 += 1;
                // 0.6 bp at most today; leaving the Bund z-spread in the €STR curve adds 3.5 bp
                // on DBR30.
                assert!(close(q.annual_yield, bund(q.years), 0.0002), "{q:?}");
            }
            Some(l) => {
                seen.1 += 1;
                let be = be(q.years);
                // 2.5 bp at most today (DBRI30, below the 5y the snapshot holds flat).
                assert!(close(l.adjusted_breakeven, be, 0.0004), "{q:?} vs {be}");
            }
        }
    }
    assert!(seen.0 > 0 && seen.1 > 0, "{seen:?}");
}
