//! Optional `bonds.toml` of a scenario: the government bonds and their synthetic levels.
//! Nothing here is traded, and neither the sim nor the agents read it.
//!
//! Terms are real and public, each with its source; every level is synthetic, and the file
//! says so (`prices = "synthetic"`). The format is the committed file of 3 March 2026.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use infl_core::bond::{
    BondLevels, BondSetup, BondTerms, BpPoints, Indexation, Issuer, LinkerIndex,
};
use serde::Deserialize;

const SCHEMA_VERSION: u32 = 1;
/// Most a comparator may mature away from its linker, days: a year and a half (D).
const COMPARATOR_GAP_DAYS: i64 = 548;

/// Errors raised while loading the bonds.
#[derive(Debug, thiserror::Error)]
pub enum BondsError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("bonds.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("bonds.toml: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    schema_version: u32,
    prices: String,
    levels: RawLevels,
    bond: Vec<RawBond>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLevels {
    frcpi_spread: BpPoints,
    repo_spread_bp: f64,
    rate_pass_through: f64,
    iota_flow_share: f64,
    z_spread: BTreeMap<String, BpPoints>,
    iota: BTreeMap<String, BTreeMap<String, BpPoints>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBond {
    code: String,
    isin: String,
    issuer: String,
    /// Percent.
    coupon: f64,
    maturity: String,
    frequency: u32,
    index: Option<String>,
    base_date: Option<String>,
    base_index: Option<f64>,
    base_status: Option<String>,
    comparator: Option<String>,
    source: String,
}

/// ISO 6166: two letters, nine characters, and a check digit (Luhn on the digits, a letter
/// counting for two).
fn isin_ok(isin: &str) -> bool {
    let shape = isin.len() == 12
        && isin.bytes().take(2).all(|b| b.is_ascii_uppercase())
        && isin
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if !shape {
        return false;
    }
    let digits: String = isin
        .chars()
        .filter_map(|c| c.to_digit(36))
        .map(|d| d.to_string())
        .collect();
    let sum: u32 = digits
        .chars()
        .rev()
        .filter_map(|c| c.to_digit(10))
        .enumerate()
        .map(|(i, d)| {
            let d = if i % 2 == 1 { 2 * d } else { d };
            d / 10 + d % 10
        })
        .sum();
    sum.is_multiple_of(10)
}

/// Parses and validates the text of a `bonds.toml`.
pub fn parse(text: &str) -> Result<BondSetup, BondsError> {
    let raw: RawFile = toml::from_str(text)?;
    let invalid = |m: String| Err(BondsError::Invalid(m));
    if raw.schema_version != SCHEMA_VERSION {
        return invalid(format!("schema_version {} unsupported", raw.schema_version));
    }
    if raw.prices != "synthetic" {
        return invalid("prices must be \"synthetic\": no real level is allowed".into());
    }
    let mut bonds = Vec::with_capacity(raw.bond.len());
    for b in raw.bond {
        let code = b.code.clone();
        bonds.push(terms(b).map_err(|m| BondsError::Invalid(format!("{code}: {m}")))?);
    }
    let mut codes = BTreeSet::new();
    let mut isins = BTreeSet::new();
    for b in &bonds {
        if !codes.insert(&b.code) || !isins.insert(&b.isin) {
            return invalid(format!("{} is there twice", b.code));
        }
    }
    for b in &bonds {
        check_comparator(b, &bonds).map_err(BondsError::Invalid)?;
    }
    let levels = levels(raw.levels).map_err(BondsError::Invalid)?;
    for b in &bonds {
        if !levels.z_spread.iter().any(|(i, _)| *i == b.issuer) {
            return invalid(format!("{}: its issuer has no z_spread", b.code));
        }
        let Some(x) = &b.indexation else { continue };
        let has = |(i, k, _): &(Issuer, LinkerIndex, BpPoints)| *i == b.issuer && *k == x.index;
        if !levels.iota.iter().any(has) {
            return invalid(format!("{}: its issuer has no iota on this index", b.code));
        }
    }
    Ok(BondSetup { bonds, levels })
}

fn date(text: &str) -> Result<NaiveDate, String> {
    text.parse().map_err(|_| format!("bad date `{text}`"))
}

fn issuer(name: &str) -> Result<Issuer, String> {
    Issuer::from_name(name).ok_or_else(|| format!("unknown issuer `{name}`"))
}

fn index(name: &str) -> Result<LinkerIndex, String> {
    LinkerIndex::from_name(name).ok_or_else(|| format!("unknown index `{name}`"))
}

fn terms(b: RawBond) -> Result<BondTerms, String> {
    if b.code.trim().is_empty() || b.source.trim().is_empty() {
        return Err("needs a code and a source".into());
    }
    if !isin_ok(&b.isin) {
        return Err(format!("`{}` is not an ISIN", b.isin));
    }
    if !(0.0..=15.0).contains(&b.coupon) {
        return Err(format!("implausible coupon {}%", b.coupon));
    }
    if !matches!(b.frequency, 1 | 2) {
        return Err("frequency must be 1 or 2".into());
    }
    let maturity = date(&b.maturity)?;
    // The command line reads a bond as its code, letters then these digits (`parse_bond_target`).
    if !b.code.ends_with(&format!("{:02}", maturity.year() % 100)) {
        return Err(format!(
            "its code ends with the year of its maturity, {}",
            maturity.year()
        ));
    }
    let indexation = match (b.index, b.comparator) {
        (None, None) => None,
        (Some(i), Some(comparator)) => {
            let base_date = date(b.base_date.as_deref().ok_or("needs a base_date")?)?;
            if base_date >= maturity {
                return Err("base_date is not before maturity".into());
            }
            let base_index = b.base_index.ok_or("needs a base_index")?;
            if !(base_index.is_finite() && base_index > 0.0) {
                return Err("base_index must be positive".into());
            }
            if !matches!(b.base_status.as_deref(), Some("published" | "derived")) {
                return Err("base_status must be published or derived".into());
            }
            Some(Indexation {
                index: index(&i)?,
                base_index,
                comparator,
            })
        }
        _ => return Err("a linker has both an index and a comparator".into()),
    };
    Ok(BondTerms {
        code: b.code,
        isin: b.isin,
        issuer: issuer(&b.issuer)?,
        coupon: b.coupon / 100.0,
        maturity,
        frequency: b.frequency,
        indexation,
    })
}

/// A comparator is a nominal of the same issuer with about the same maturity.
fn check_comparator(b: &BondTerms, bonds: &[BondTerms]) -> Result<(), String> {
    let Some(x) = &b.indexation else {
        return Ok(());
    };
    let error = |m: &str| Err(format!("{}: comparator {} {m}", b.code, x.comparator));
    let Some(c) = bonds.iter().find(|c| c.code == x.comparator) else {
        return error("is not in the universe");
    };
    if c.indexation.is_some() || c.issuer != b.issuer {
        return error("is not a nominal of the same issuer");
    }
    if (c.maturity - b.maturity).num_days().abs() > COMPARATOR_GAP_DAYS {
        return error("matures too far from it");
    }
    Ok(())
}

fn points(points: BpPoints, what: &str) -> Result<BpPoints, String> {
    if points.is_empty() || points.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err(format!("{what}: points must have increasing years"));
    }
    let sane = |(t, s): &(f64, f64)| (0.0..=60.0).contains(t) && s.abs() <= 500.0;
    if !points.iter().all(sane) {
        return Err(format!("{what}: implausible point"));
    }
    Ok(points)
}

fn levels(raw: RawLevels) -> Result<BondLevels, String> {
    for (what, x) in [
        ("rate_pass_through", raw.rate_pass_through),
        ("iota_flow_share", raw.iota_flow_share),
    ] {
        if !(0.0..=1.0).contains(&x) {
            return Err(format!("{what} must be between 0 and 1"));
        }
    }
    if !(-200.0..=200.0).contains(&raw.repo_spread_bp) {
        return Err("implausible repo_spread_bp".into());
    }
    let mut z_spread = Vec::new();
    for (name, p) in raw.z_spread {
        z_spread.push((issuer(&name)?, points(p, &name)?));
    }
    let mut iota = Vec::new();
    for (index_name, by_issuer) in raw.iota {
        for (name, p) in by_issuer {
            let what = format!("iota.{index_name}.{name}");
            iota.push((issuer(&name)?, index(&index_name)?, points(p, &what)?));
        }
    }
    Ok(BondLevels {
        z_spread,
        iota,
        frcpi_spread: points(raw.frcpi_spread, "frcpi_spread")?,
        repo_spread_bp: raw.repo_spread_bp,
        rate_pass_through: raw.rate_pass_through,
        iota_flow_share: raw.iota_flow_share,
    })
}

/// The bonds of the scenario in `dir`, if it has any.
pub fn load(dir: &Path) -> Result<Option<BondSetup>, BondsError> {
    let path = dir.join("bonds.toml");
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|source| BondsError::Io {
        path: path.display().to_string(),
        source,
    })?;
    parse(&text).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../scenarios/2026-03-03/bonds.toml");

    /// Error of the shipped file with one text replaced.
    fn broken(from: &str, to: &str) -> String {
        assert!(SHIPPED.contains(from), "{from}");
        parse(&SHIPPED.replacen(from, to, 1))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn the_shipped_universe_loads() {
        let setup = parse(SHIPPED).unwrap();
        assert_eq!(setup.bonds.len(), 15);
        let of = |i: Issuer| setup.bonds.iter().filter(move |b| b.issuer == i);
        assert_eq!(Issuer::ALL.map(|i| of(i).count()), [7, 4, 2, 2]);
        let linkers = setup.bonds.iter().filter(|b| b.indexation.is_some());
        assert_eq!(linkers.count(), 8);
        let bund = &setup.bonds.iter().find(|b| b.code == "DBRI33").unwrap();
        assert!((bund.coupon - 0.001).abs() < 1e-15);
        assert_eq!(bund.maturity, "2033-04-15".parse().unwrap());
        let indexation = bund.indexation.as_ref().unwrap();
        assert_eq!(indexation.index, LinkerIndex::HicpXt);
        assert_eq!(indexation.comparator, "DBR33");
        let levels = &setup.levels;
        assert_eq!(levels.z_spread.len(), 4);
        assert_eq!(levels.iota.len(), 5);
    }

    #[test]
    fn isin_check_digits() {
        // Public examples of ISO 6166: a US and a German security.
        assert!(isin_ok("US0378331005") && isin_ok("DE0001030583"));
        assert!(!isin_ok("DE0001030584"));
        assert!(!isin_ok("DE000103058") && !isin_ok("de0001030583") && !isin_ok(""));
        assert!(broken("DE0001030583", "DE0001030584").contains("ISIN"));
    }

    #[test]
    fn levels_must_say_they_are_synthetic() {
        assert!(broken("prices = \"synthetic\"", "prices = \"market\"").contains("synthetic"));
    }

    #[test]
    fn a_bond_needs_its_source_and_sane_terms() {
        let source = SHIPPED.find("source = \"").unwrap();
        let end = source + SHIPPED[source..].find("\"\n").unwrap();
        assert!(broken(&SHIPPED[source..end], "source = \"").contains("source"));
        assert!(broken("coupon = 2.75", "coupon = 27.5").contains("coupon"));
        assert!(broken("frequency = 2", "frequency = 4").contains("frequency"));
        assert!(broken("issuer = \"france\"", "issuer = \"belgium\"").contains("belgium"));
        assert!(broken("code = \"OAT29\"", "code = \"OATEI29\"").contains("twice"));
    }

    /// A bond is typed as its code, which the command line reads as letters then the maturity
    /// year: a code that does not end with it (`DBRI33A`, `DBRI34` for 2033) could not be typed
    /// or would read as another bond.
    #[test]
    fn a_code_ends_with_its_maturity_year() {
        let to = |c: &str| format!("code = \"{c}\"");
        for code in ["DBRI33A", "DBRI34", "DBRI2033X"] {
            let e = broken(&to("DBRI33"), &to(code));
            assert!(e.contains(code) && e.contains("2033"), "{e}");
        }
        assert_eq!(infl_core::bond_trade::parse_bond_target("DBRI33A"), None);
    }

    #[test]
    fn a_linker_needs_its_indexation_and_a_nominal_comparator_nearby() {
        assert!(broken("base_index = 103.85\n", "").contains("base_index"));
        assert!(
            broken("base_status = \"published\"", "base_status = \"guess\"").contains("status")
        );
        let to = |c: &str| format!("comparator = \"{c}\"");
        assert!(broken(&to("OAT29"), &to("NONE")).contains("comparator"));
        assert!(broken(&to("OAT29"), &to("DBRI30")).contains("comparator"));
        assert!(broken(&to("OAT29"), &to("DBR30")).contains("comparator"));
        assert!(broken(&to("OAT29"), &to("OAT36")).contains("comparator"));
    }

    #[test]
    fn every_issuer_and_index_in_use_has_its_levels() {
        assert!(broken("spain = [[2.0, 15.0]", "italy2 = [[2.0, 15.0]").contains("italy2"));
        assert!(
            broken(
                "[levels.iota.frcpixt]\nfrance",
                "[levels.iota.frcpixt]\nspain"
            )
            .contains("iota")
        );
        assert!(broken("[[7.0, 28.0]]", "[[7.0, 28.0], [5.0, 1.0]]").contains("increasing"));
        assert!(
            broken("iota_flow_share = 0.25", "iota_flow_share = 1.5").contains("iota_flow_share")
        );
    }
}
