//! The FRCPI market of a day (M8, journal header flag `frcpi`): `frcpi.toml` of a scenario.
//! Schema and validation only; the market is in `infl-sim/src/frcpi.rs`.

use std::path::Path;

use infl_core::Tenor;
use serde::Deserialize;

/// Current schema version of `frcpi.toml`.
const SCHEMA_VERSION: u32 = 1;

/// Errors raised while loading the FRCPI market.
#[derive(Debug, thiserror::Error)]
pub enum FrcpiError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("frcpi.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("frcpi.toml: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFrcpi {
    schema_version: u32,
    listed: Vec<String>,
    spread: Vec<(String, f64)>,
    half_life_days: f64,
    vol_bp_per_sqrt_day: f64,
}

/// The FRCPI market of a day.
#[derive(Clone, Debug, PartialEq)]
pub struct FrcpiSpec {
    /// Tenors of the FR ZC and FR–EA lines on the broker screen, increasing.
    pub listed: Vec<Tenor>,
    /// Opening FR–EA ZC spread, (tenor, bp), increasing tenors; linear in years between them,
    /// flat outside.
    pub spread_bp: Vec<(Tenor, f64)>,
    /// Half-life of the latent FR–EA spread factor, days.
    pub half_life_days: f64,
    /// Its volatility, bp per √day.
    pub vol_bp_per_sqrt_day: f64,
}

/// The text of `frcpi.toml` of a scenario's directory.
pub fn read_frcpi(dir: &Path) -> Result<String, FrcpiError> {
    let path = dir.join("frcpi.toml");
    std::fs::read_to_string(&path).map_err(|source| FrcpiError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Parses and checks `frcpi.toml`.
pub fn frcpi_from_str(text: &str) -> Result<FrcpiSpec, FrcpiError> {
    let raw: RawFrcpi = toml::from_str(text)?;
    let invalid = |m: String| FrcpiError::Invalid(m);
    if raw.schema_version != SCHEMA_VERSION {
        return Err(invalid(format!(
            "schema_version {} (expected {SCHEMA_VERSION})",
            raw.schema_version
        )));
    }
    let tenor = |s: &str| {
        s.parse::<Tenor>()
            .map_err(|e| FrcpiError::Invalid(e.to_string()))
    };
    let listed = raw
        .listed
        .iter()
        .map(|s| tenor(s))
        .collect::<Result<Vec<_>, _>>()?;
    let spread_bp = raw
        .spread
        .iter()
        .map(|(t, bp)| Ok((tenor(t)?, *bp)))
        .collect::<Result<Vec<_>, FrcpiError>>()?;
    let increasing = |ts: &mut dyn Iterator<Item = Tenor>| {
        let ts: Vec<Tenor> = ts.collect();
        !ts.is_empty() && ts.windows(2).all(|w| w[0] < w[1])
    };
    if !increasing(&mut listed.iter().copied()) {
        return Err(invalid(
            "listed: tenors must be increasing, at least one".into(),
        ));
    }
    if !increasing(&mut spread_bp.iter().map(|(t, _)| *t))
        || spread_bp.iter().any(|(_, bp)| !bp.is_finite())
    {
        return Err(invalid(
            "spread: increasing tenors, finite bp, at least one".into(),
        ));
    }
    if !(raw.half_life_days.is_finite() && raw.half_life_days > 0.0) {
        return Err(invalid("half_life_days must be positive".into()));
    }
    if !(raw.vol_bp_per_sqrt_day.is_finite() && raw.vol_bp_per_sqrt_day >= 0.0) {
        return Err(invalid("vol_bp_per_sqrt_day must not be negative".into()));
    }
    Ok(FrcpiSpec {
        listed,
        spread_bp,
        half_life_days: raw.half_life_days,
        vol_bp_per_sqrt_day: raw.vol_bp_per_sqrt_day,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    const OK: &str = r#"
schema_version = 1
listed = ["2y", "10y"]
spread = [["1y", -95.0], ["10y", -32.0]]
half_life_days = 5.0
vol_bp_per_sqrt_day = 1.5
"#;

    #[test]
    fn parses_a_market() {
        let s = frcpi_from_str(OK).unwrap();
        assert_eq!(s.listed, vec![ty(2), ty(10)]);
        assert_eq!(s.spread_bp, vec![(ty(1), -95.0), (ty(10), -32.0)]);
        assert!((s.half_life_days - 5.0).abs() < 1e-12);
        assert!((s.vol_bp_per_sqrt_day - 1.5).abs() < 1e-12);
    }

    #[test]
    fn refuses_what_no_market_means() {
        for (from, to) in [
            ("schema_version = 1", "schema_version = 2"),
            (r#"listed = ["2y", "10y"]"#, r#"listed = ["10y", "2y"]"#),
            (r#"listed = ["2y", "10y"]"#, "listed = []"),
            (r#"["10y", -32.0]"#, r#"["1y", -32.0]"#),
            ("half_life_days = 5.0", "half_life_days = 0.0"),
            ("vol_bp_per_sqrt_day = 1.5", "vol_bp_per_sqrt_day = -1.0"),
            (
                "vol_bp_per_sqrt_day = 1.5",
                "vol_bp_per_sqrt_day = 1.5\nextra = 1",
            ),
            (r#"listed = ["2y", "10y"]"#, r#"listed = ["2x"]"#),
        ] {
            let bad = OK.replace(from, to);
            assert!(frcpi_from_str(&bad).is_err(), "{to}");
        }
    }

    #[test]
    fn the_shipped_day_has_a_market() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03");
        let s = frcpi_from_str(&read_frcpi(&dir).unwrap()).unwrap();
        let listed: Vec<u32> = s.listed.iter().map(|t| t.n_years()).collect();
        assert_eq!(listed, vec![2, 5, 10, 15, 20, 30]);
        // FR below EA all along the curve, most at the front (SOURCES.md).
        assert!(s.spread_bp.iter().all(|(_, bp)| *bp < 0.0));
        assert!(s.spread_bp[0].1 < s.spread_bp[s.spread_bp.len() - 1].1);
    }
}
