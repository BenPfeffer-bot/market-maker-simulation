//! Scenario schema, loader and validator.
//!
//! A scenario is a directory:
//! ```text
//! scenarios/<id>/
//!   scenario.toml   meta, session, opening curves, macro prints, headlines, optional
//!                   previous settlement per driver
//!   drivers.csv     time,driver,value anchors (e.g. Brent); intraday path built by the
//!                   replay source between anchors
//!   provenance.toml where each of those numbers comes from (see [`provenance`])
//!   calendar.toml   optional macro calendar, display only (see [`calendar`])
//!   bonds.toml      optional government bonds, not traded (see [`bonds`])
//!   news.toml       optional news wire, display only (see [`news`])
//!   macro.toml      optional macro prints, read only with the header flag `macro` (see
//!                   [`macro_prints`])
//!   series.toml     optional published history of the calendar's series, display only (see
//!                   [`series`])
//!   snapshots/      optional rows vendored from a curves snapshot (see [`snapshot`])
//!   SOURCES.md      provenance of every number
//! ```

pub mod banks;
pub mod bonds;
pub mod calendar;
pub mod frcpi;
pub mod link;
pub mod macro_prints;
pub mod news;
pub mod platforms;
pub mod provenance;
pub mod series;
pub mod shipped;
pub mod snapshot;

use std::collections::BTreeMap;
use std::path::Path;

use chrono::NaiveDate;
use infl_core::{DriverId, Headline, MacroPrint, PrintKind, SimTime, Tenor};
use serde::Deserialize;

/// Current schema version.
pub const SCHEMA_VERSION: u32 = 1;

/// Errors raised while loading or validating a scenario.
#[derive(Debug, thiserror::Error)]
pub enum ScenarioError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("scenario.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("calendar.toml: {0}")]
    Calendar(String),
    #[error("news.toml: {0}")]
    News(String),
    #[error("series.toml: {0}")]
    Series(String),
    #[error("drivers.csv line {line}: {reason}")]
    Drivers { line: usize, reason: String },
    #[error("invalid scenario: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScenario {
    schema_version: u32,
    id: String,
    date: String,
    title: String,
    utc_offset_hours: i32,
    default_seed: u64,
    session: RawSession,
    curves: RawCurves,
    #[serde(default)]
    prints: Vec<RawPrint>,
    #[serde(default)]
    headlines: Vec<RawHeadline>,
    #[serde(default)]
    prev_settle: BTreeMap<String, f64>,
    #[serde(default)]
    brent_bridge_vol: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSession {
    start: String,
    end: String,
    step_ms: i64,
    snapshot_every_s: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCurves {
    inflation: Vec<(String, f64)>,
    discount: Vec<(String, f64)>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPrint {
    id: String,
    time: String,
    kind: String,
    reference_month: String,
    actual: f64,
    consensus: f64,
    prior: f64,
    source: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHeadline {
    time: String,
    text: String,
    #[serde(default)]
    tags: Vec<String>,
}

/// A scheduled macro print.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledPrint {
    pub time: SimTime,
    pub reference_month: infl_core::YearMonth,
    pub source: String,
    pub print: MacroPrint,
    /// 1 (minor) to 3 (market mover): sets its window ([`infl_core::Window`]). The prints of
    /// `scenario.toml`, EA flashes, are all 3.
    pub importance: u8,
    /// Where its figures come from; the prints of `scenario.toml` are public.
    pub status: macro_prints::Status,
}

/// A timed headline.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledHeadline {
    pub time: SimTime,
    pub headline: Headline,
}

/// A driver anchor point (observed or documented level at a time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriverAnchor {
    pub time: SimTime,
    pub driver: DriverId,
    pub value: f64,
}

/// A validated scenario day.
#[derive(Clone, Debug, PartialEq)]
pub struct Scenario {
    pub id: String,
    pub date: NaiveDate,
    pub title: String,
    pub utc_offset_hours: i32,
    pub default_seed: u64,
    pub session_start: SimTime,
    pub session_end: SimTime,
    pub step_ms: i64,
    pub snapshot_every_ms: i64,
    /// Opening HICPxT ZC mids, decimal.
    pub inflation_open: Vec<(Tenor, f64)>,
    /// Opening €STR zero rates (continuous), decimal.
    pub discount_open: Vec<(Tenor, f64)>,
    pub prints: Vec<ScheduledPrint>,
    pub headlines: Vec<ScheduledHeadline>,
    /// Sorted by (driver, time).
    pub driver_anchors: Vec<DriverAnchor>,
    /// Previous session's settlement per driver. Display only: not an event, and neither
    /// the sim nor the agents read it.
    pub prev_settle: BTreeMap<DriverId, f64>,
    /// Volatility of the Brent bridge between anchors, relative, per √day; the replay
    /// source has a default.
    pub brent_bridge_vol: Option<f64>,
}

fn invalid(msg: impl Into<String>) -> ScenarioError {
    ScenarioError::Invalid(msg.into())
}

fn time(s: &str, what: &str) -> Result<SimTime, ScenarioError> {
    s.parse()
        .map_err(|_| invalid(format!("{what}: bad time `{s}`")))
}

fn pillars(raw: &[(String, f64)], what: &str) -> Result<Vec<(Tenor, f64)>, ScenarioError> {
    let mut out = Vec::with_capacity(raw.len());
    for (t, r) in raw {
        let tenor: Tenor = t
            .parse()
            .map_err(|_| invalid(format!("{what}: bad tenor `{t}`")))?;
        if !r.is_finite() || r.abs() > 20.0 {
            return Err(invalid(format!("{what}: implausible rate {r}% at {t}")));
        }
        out.push((tenor, r / 100.0));
    }
    if out.is_empty() || out.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err(invalid(format!(
            "{what}: pillars must be non-empty with increasing tenors"
        )));
    }
    Ok(out)
}

/// Parses `drivers.csv`: header `time,driver,value`, `#` comments allowed.
pub fn parse_drivers(text: &str) -> Result<Vec<DriverAnchor>, ScenarioError> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("time") {
            continue;
        }
        let err = |reason: &str| ScenarioError::Drivers {
            line: i + 1,
            reason: reason.to_owned(),
        };
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if cols.len() != 3 {
            return Err(err("expected `time,driver,value`"));
        }
        let time: SimTime = cols[0].parse().map_err(|_| err("bad time"))?;
        let driver = DriverId::from_name(cols[1]).ok_or_else(|| err("unknown driver"))?;
        let value: f64 = cols[2].parse().map_err(|_| err("bad value"))?;
        if !value.is_finite() {
            return Err(err("value must be finite"));
        }
        out.push(DriverAnchor {
            time,
            driver,
            value,
        });
    }
    out.sort_by_key(|a| (a.driver, a.time));
    Ok(out)
}

/// The files a [`Scenario`] is parsed from, as they are on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioText {
    /// `scenario.toml`.
    pub scenario: String,
    /// `drivers.csv`.
    pub drivers: String,
}

impl ScenarioText {
    pub fn read(dir: &Path) -> Result<Self, ScenarioError> {
        Ok(Self {
            scenario: read_file(&dir.join("scenario.toml"))?,
            drivers: read_file(&dir.join("drivers.csv"))?,
        })
    }
}

fn read_file(path: &Path) -> Result<String, ScenarioError> {
    std::fs::read_to_string(path).map_err(|source| ScenarioError::Io {
        path: path.display().to_string(),
        source,
    })
}

impl Scenario {
    /// What follows the day's id wherever it is named: a day whose prints are made up (the
    /// training day) says so, so that no synthetic figure passes for a published one.
    pub fn synthetic_note(&self) -> &'static str {
        let synthetic = |p: &ScheduledPrint| p.status == macro_prints::Status::Synthetic;
        match self.prints.iter().any(synthetic) {
            true => "  training day, synthetic prints",
            false => "",
        }
    }

    /// Parses and validates a scenario from its TOML text and drivers CSV text.
    pub fn from_strs(toml_text: &str, drivers_csv: &str) -> Result<Self, ScenarioError> {
        let raw: RawScenario = toml::from_str(toml_text)?;
        if raw.schema_version != SCHEMA_VERSION {
            return Err(invalid(format!(
                "schema_version {} unsupported (expected {SCHEMA_VERSION})",
                raw.schema_version
            )));
        }
        let date: NaiveDate = raw.date.parse().map_err(|_| invalid("bad date"))?;
        let session_start = time(&raw.session.start, "session.start")?;
        let session_end = time(&raw.session.end, "session.end")?;
        if session_end <= session_start {
            return Err(invalid("session.end must be after session.start"));
        }
        if raw.session.step_ms <= 0 || raw.session.snapshot_every_s <= 0 {
            return Err(invalid(
                "session.step_ms and snapshot_every_s must be positive",
            ));
        }
        let snapshot_every_ms = raw.session.snapshot_every_s * SimTime::SECOND;
        if snapshot_every_ms % raw.session.step_ms != 0 {
            return Err(invalid("snapshot interval must be a multiple of step_ms"));
        }
        let in_session = |t: SimTime| t >= session_start && t <= session_end;

        let mut prints = Vec::new();
        for p in &raw.prints {
            let t = time(&p.time, &p.id)?;
            if !in_session(t) {
                return Err(invalid(format!("print {} outside the session", p.id)));
            }
            let kind = match p.kind.as_str() {
                "hicp_flash_headline" => PrintKind::HicpFlashHeadline,
                "hicp_flash_core" => PrintKind::HicpFlashCore,
                other => return Err(invalid(format!("print {}: unknown kind `{other}`", p.id))),
            };
            prints.push(ScheduledPrint {
                time: t,
                reference_month: p
                    .reference_month
                    .parse()
                    .map_err(|_| invalid(format!("print {}: bad reference_month", p.id)))?,
                source: p.source.clone(),
                print: MacroPrint {
                    id: p.id.clone(),
                    kind,
                    actual: p.actual,
                    consensus: p.consensus,
                    prior: p.prior,
                },
                importance: 3,
                status: macro_prints::Status::Public,
            });
        }
        prints.sort_by_key(|p| p.time);

        let mut headlines = Vec::new();
        for h in &raw.headlines {
            let t = time(&h.time, "headline")?;
            if !in_session(t) {
                return Err(invalid(format!("headline at {t} outside the session")));
            }
            headlines.push(ScheduledHeadline {
                time: t,
                headline: Headline {
                    text: h.text.clone(),
                    tags: h.tags.clone(),
                },
            });
        }
        headlines.sort_by_key(|h| h.time);

        let driver_anchors = parse_drivers(drivers_csv)?;
        let brent: Vec<_> = driver_anchors
            .iter()
            .filter(|a| a.driver == DriverId::Brent)
            .collect();
        if brent.is_empty() {
            return Err(invalid("drivers.csv needs Brent anchors"));
        }
        for d in [DriverId::Brent, DriverId::RiskOff] {
            let a: Vec<_> = driver_anchors.iter().filter(|x| x.driver == d).collect();
            if a.is_empty() {
                continue;
            }
            if a[0].time > session_start || a[a.len() - 1].time < session_end {
                return Err(invalid(format!(
                    "{} anchors must cover the whole session",
                    d.name()
                )));
            }
            if a.windows(2).any(|w| w[0].time == w[1].time) {
                return Err(invalid(format!("duplicate {} anchor time", d.name())));
            }
        }
        if brent.iter().any(|a| a.value <= 0.0) {
            return Err(invalid("Brent must be positive"));
        }

        let mut prev_settle = BTreeMap::new();
        for (name, v) in &raw.prev_settle {
            let driver = DriverId::from_name(name)
                .ok_or_else(|| invalid(format!("prev_settle: unknown driver `{name}`")))?;
            if !v.is_finite() || (driver == DriverId::Brent && *v <= 0.0) {
                return Err(invalid(format!("prev_settle: bad {name} value {v}")));
            }
            prev_settle.insert(driver, *v);
        }

        if let Some(v) = raw.brent_bridge_vol
            && !(0.0..=1.0).contains(&v)
        {
            return Err(invalid(format!("brent_bridge_vol {v} must be in [0, 1]")));
        }

        Ok(Self {
            id: raw.id,
            date,
            title: raw.title,
            utc_offset_hours: raw.utc_offset_hours,
            default_seed: raw.default_seed,
            session_start,
            session_end,
            step_ms: raw.session.step_ms,
            snapshot_every_ms,
            inflation_open: pillars(&raw.curves.inflation, "curves.inflation")?,
            discount_open: pillars(&raw.curves.discount, "curves.discount")?,
            prints,
            headlines,
            driver_anchors,
            prev_settle,
            brent_bridge_vol: raw.brent_bridge_vol,
        })
    }

    /// Loads `<dir>/scenario.toml` and `<dir>/drivers.csv`.
    pub fn load(dir: &Path) -> Result<Self, ScenarioError> {
        let text = ScenarioText::read(dir)?;
        Self::from_strs(&text.scenario, &text.drivers)
    }

    /// Previous settlement of one driver, if the scenario states one.
    pub fn prev_settle(&self, driver: DriverId) -> Option<f64> {
        self.prev_settle.get(&driver).copied()
    }

    /// Anchors for one driver, in time order.
    pub fn anchors(&self, driver: DriverId) -> Vec<DriverAnchor> {
        self.driver_anchors
            .iter()
            .filter(|a| a.driver == driver)
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = r#"
schema_version = 1
id = "t"
date = "2026-03-03"
title = "test"
utc_offset_hours = 1
default_seed = 7
[session]
start = "07:00"
end = "18:00"
step_ms = 1000
snapshot_every_s = 60
[curves]
inflation = [["1y", 2.5], ["10y", 2.1]]
discount = [["1y", 2.0], ["30y", 2.5]]
[[prints]]
id = "flash"
time = "11:00"
kind = "hicp_flash_headline"
reference_month = "2026-02"
actual = 1.9
consensus = 1.7
prior = 1.7
source = "test"
"#;
    const CSV: &str = "time,driver,value\n06:00,brent,78\n12:00,brent,80\n19:00,brent,81\n";

    #[test]
    fn loads_valid() {
        let s = Scenario::from_strs(TOML, CSV).unwrap();
        assert_eq!(s.session_start.to_string(), "07:00:00");
        assert_eq!(s.prints.len(), 1);
        assert!((s.prints[0].print.surprise() - 0.2).abs() < 1e-12);
        assert!((s.inflation_open[1].1 - 0.021).abs() < 1e-15);
        assert_eq!(s.anchors(DriverId::Brent).len(), 3);
    }

    #[test]
    fn rejects_anchors_not_covering_session() {
        let csv = "08:00,brent,78\n19:00,brent,81\n";
        assert!(Scenario::from_strs(TOML, csv).is_err());
    }

    #[test]
    fn rejects_print_outside_session() {
        let t = TOML.replace("time = \"11:00\"", "time = \"19:00\"");
        assert!(Scenario::from_strs(&t, CSV).is_err());
    }

    #[test]
    fn rejects_unknown_fields_and_versions() {
        assert!(
            Scenario::from_strs(
                &TOML.replace("schema_version = 1", "schema_version = 2"),
                CSV
            )
            .is_err()
        );
        assert!(Scenario::from_strs(&format!("{TOML}\nfoo = 1\n"), CSV).is_err());
    }

    #[test]
    fn prev_settle_is_optional_and_per_driver() {
        let s = Scenario::from_strs(TOML, CSV).unwrap();
        assert_eq!(s.prev_settle(DriverId::Brent), None);
        let with = format!("{TOML}\n[prev_settle]\nbrent = 77.74\n");
        let s = Scenario::from_strs(&with, CSV).unwrap();
        assert!((s.prev_settle(DriverId::Brent).unwrap() - 77.74).abs() < 1e-12);
        assert_eq!(s.prev_settle(DriverId::RiskOff), None);
    }

    #[test]
    fn rejects_bad_prev_settle() {
        for line in ["wti = 70.0", "brent = 0.0", "brent = -1.0", "brent = nan"] {
            let t = format!("{TOML}\n[prev_settle]\n{line}\n");
            let e = Scenario::from_strs(&t, CSV).unwrap_err().to_string();
            assert!(e.contains("prev_settle"), "{line}: {e}");
        }
    }

    #[test]
    fn shipped_scenario_states_the_public_brent_settlement() {
        // SOURCES.md: 77.74 on Mon 2 Mar 2026; 81.40 - 3.66 = 77.74 from the 3 Mar line.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03");
        let s = Scenario::load(&dir).unwrap();
        assert!((s.prev_settle(DriverId::Brent).unwrap() - (81.40 - 3.66)).abs() < 1e-9);
    }

    #[test]
    fn loads_shipped_scenario() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03");
        let s = Scenario::load(&dir).unwrap();
        assert_eq!(s.id, "2026-03-03");
        assert!(
            s.prints
                .iter()
                .any(|p| p.print.kind == PrintKind::HicpFlashHeadline)
        );
    }

    #[test]
    fn a_day_with_a_synthetic_print_is_named_a_training_day() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03");
        let mut s = Scenario::load(&dir).unwrap();
        assert_eq!(s.synthetic_note(), "", "published prints");
        s.prints[0].status = macro_prints::Status::Synthetic;
        assert_eq!(s.synthetic_note(), "  training day, synthetic prints");
    }

    #[test]
    fn rejects_non_finite_anchors_of_every_driver() {
        for driver in ["brent", "risk_off"] {
            for v in ["nan", "inf", "-inf", "1e999"] {
                let csv = format!("{CSV}06:30,{driver},{v}\n");
                let e = Scenario::from_strs(TOML, &csv).unwrap_err().to_string();
                assert!(e.contains("finite"), "{driver} {v}: {e}");
            }
        }
    }

    #[test]
    fn brent_bridge_vol_is_optional_and_checked() {
        let with = |line: &str| TOML.replace("[session]", &format!("{line}\n[session]"));
        let vol = |line: &str| Scenario::from_strs(&with(line), CSV).map(|s| s.brent_bridge_vol);
        assert_eq!(vol("").unwrap(), None);
        assert!((vol("brent_bridge_vol = 0.04").unwrap().unwrap() - 0.04).abs() < 1e-15);
        for bad in ["nan", "inf", "-0.01", "1.5"] {
            let e = vol(&format!("brent_bridge_vol = {bad}")).unwrap_err();
            assert!(e.to_string().contains("brent_bridge_vol"), "{bad}: {e}");
        }
    }
}
