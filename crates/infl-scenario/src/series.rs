//! Published history of the series of the macro calendar, release by release.
//!
//! Optional `series.toml` next to `scenario.toml`, display only. A value is seen once its
//! release is out, so what a series was known to be on any day is kept, revisions included.
//!
//! ```toml
//! [[series]]
//! id = "ea_hicp"                    # `series` of a calendar entry
//! title = "Euro-area HICP, all items, y/y"
//! about = "What it measures, who publishes it, how it is revised."
//! unit = "%"
//! [[series.releases]]
//! period = "2026-01"                # month, or quarter `2025-Q4`
//! value = 1.7
//! at = "2026-02-25T11:00"           # local to the scenario
//! stage = "final"                   # free word: flash, final, first, revised
//! source = "https://..."
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use infl_core::SimTime;
use serde::Deserialize;

use crate::ScenarioError;
use crate::link::web_url;

/// One published value.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub period: String,
    pub value: f64,
    pub at: NaiveDateTime,
    pub stage: String,
    pub source: String,
}

/// A value that a later release changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Revision {
    pub period: String,
    pub from: f64,
    pub to: f64,
    /// Of the later release.
    pub at: NaiveDateTime,
    pub stage: String,
}

/// One series, its releases in order of publication.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub id: String,
    pub title: String,
    pub about: String,
    pub unit: String,
    releases: Vec<Release>,
}

impl Series {
    /// What was out on `day` at `now`.
    pub fn known(&self, day: NaiveDate, now: SimTime) -> &[Release] {
        let limit = moment(day, now);
        let n = self.releases.partition_point(|r| r.at <= limit);
        &self.releases[..n]
    }

    /// The latest value known of each period, oldest period first.
    pub fn history(&self, day: NaiveDate, now: SimTime) -> Vec<&Release> {
        let mut last = BTreeMap::new();
        for r in self.known(day, now) {
            last.insert(&r.period, r);
        }
        last.into_values().collect()
    }

    /// The changes made to values already published, oldest first.
    pub fn revisions(&self, day: NaiveDate, now: SimTime) -> Vec<Revision> {
        let mut last: BTreeMap<&String, f64> = BTreeMap::new();
        let mut out = Vec::new();
        for r in self.known(day, now) {
            if let Some(from) = last.insert(&r.period, r.value)
                && (from - r.value).abs() > 1e-9
            {
                out.push(Revision {
                    period: r.period.clone(),
                    from,
                    to: r.value,
                    at: r.at,
                    stage: r.stage.clone(),
                });
            }
        }
        out
    }

    /// Of the periods that were published more than once, how many moved. `(moved, of)`.
    pub fn revised(&self, day: NaiveDate, now: SimTime) -> (usize, usize) {
        let mut times: BTreeMap<&String, usize> = BTreeMap::new();
        for r in self.known(day, now) {
            *times.entry(&r.period).or_default() += 1;
        }
        let moved: BTreeSet<String> = self
            .revisions(day, now)
            .into_iter()
            .map(|r| r.period)
            .collect();
        (moved.len(), times.values().filter(|n| **n > 1).count())
    }
}

fn moment(day: NaiveDate, now: SimTime) -> NaiveDateTime {
    day.and_time(NaiveTime::MIN) + chrono::TimeDelta::milliseconds(now.0)
}

/// The series of a scenario.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesBook {
    series: BTreeMap<String, Series>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBook {
    #[serde(default)]
    series: Vec<RawSeries>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSeries {
    id: String,
    title: String,
    about: String,
    unit: String,
    #[serde(default)]
    releases: Vec<RawRelease>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRelease {
    period: String,
    value: f64,
    at: String,
    stage: String,
    source: String,
}

/// `2026-01` or `2025-Q4`; both sort in time order within a series.
fn is_period(s: &str) -> bool {
    let Some((year, rest)) = s.split_once('-') else {
        return false;
    };
    let month = |r: &str| r.len() == 2 && r.parse().is_ok_and(|m: u32| (1..=12).contains(&m));
    let quarter = |r: &str| matches!(r, "Q1" | "Q2" | "Q3" | "Q4");
    year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()) && (month(rest) || quarter(rest))
}

impl RawSeries {
    fn validate(self) -> Result<Series, ScenarioError> {
        let id = self.id.clone();
        let bad = |why: String| Err(ScenarioError::Series(format!("{id}: {why}")));
        if [&self.id, &self.title, &self.about]
            .iter()
            .any(|s| s.trim().is_empty())
        {
            return bad("id, title and about are required".into());
        }
        let mut releases = Vec::new();
        for r in self.releases {
            let Ok(at) = NaiveDateTime::parse_from_str(&r.at, "%Y-%m-%dT%H:%M") else {
                return bad(format!("{}: bad time `{}`", r.period, r.at));
            };
            if !is_period(&r.period) || !r.value.is_finite() {
                return bad(format!("{}: bad period or value", r.period));
            }
            if web_url(&r.source).is_none() {
                return bad(format!("{}: source must be an http(s) address", r.period));
            }
            releases.push(Release {
                period: r.period,
                value: r.value,
                at,
                stage: r.stage,
                source: r.source,
            });
        }
        releases.sort_by(|a, b| (a.at, &a.period).cmp(&(b.at, &b.period)));
        if releases
            .windows(2)
            .any(|w| w[0].at == w[1].at && w[0].period == w[1].period)
        {
            return bad("one value per period and release".into());
        }
        Ok(Series {
            id: self.id,
            title: self.title,
            about: self.about,
            unit: self.unit,
            releases,
        })
    }
}

impl SeriesBook {
    /// Parses and validates `series.toml`.
    pub fn from_toml(text: &str) -> Result<Self, ScenarioError> {
        let raw: RawBook =
            toml::from_str(text).map_err(|e| ScenarioError::Series(e.to_string()))?;
        let mut series = BTreeMap::new();
        for s in raw.series {
            let s = s.validate()?;
            if let Some(twice) = series.insert(s.id.clone(), s) {
                return Err(ScenarioError::Series(format!("{} twice", twice.id)));
            }
        }
        Ok(Self { series })
    }

    /// Loads `<dir>/series.toml`; an absent file is an empty book.
    pub fn load(dir: &Path) -> Result<Self, ScenarioError> {
        let path = dir.join("series.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::from_toml(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ScenarioError::Io {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Series> {
        self.series.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Series> {
        self.series.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }

    const BOOK: &str = r#"
[[series]]
id = "s"
title = "S"
about = "A series."
unit = "%"
[[series.releases]]
period = "2026-02"
value = 1.9
at = "2026-03-03T11:00"
stage = "flash"
source = "https://example.org/c"
[[series.releases]]
period = "2025-12"
value = 2.0
at = "2026-01-07T11:00"
stage = "flash"
source = "https://example.org/a"
[[series.releases]]
period = "2025-12"
value = 1.9
at = "2026-01-19T11:00"
stage = "final"
source = "https://example.org/b"
[[series.releases]]
period = "2026-01"
value = 1.7
at = "2026-02-04T11:00"
stage = "flash"
source = "https://example.org/d"
[[series.releases]]
period = "2026-01"
value = 1.7
at = "2026-02-25T11:00"
stage = "final"
source = "https://example.org/e"
"#;

    #[test]
    fn a_value_is_seen_once_its_release_is_out() {
        let b = SeriesBook::from_toml(BOOK).unwrap();
        let s = b.get("s").unwrap();
        let values = |d: &str, at: &str| -> Vec<(String, f64)> {
            s.history(day(d), t(at))
                .iter()
                .map(|r| (r.period.clone(), r.value))
                .collect()
        };
        assert!(values("2026-01-07", "10:59:59").is_empty());
        assert_eq!(values("2026-01-07", "11:00"), [("2025-12".into(), 2.0)]);
        assert_eq!(values("2026-01-31", "08:00"), [("2025-12".into(), 1.9)]);
        assert_eq!(values("2026-03-03", "10:59:59").len(), 2);
        assert_eq!(values("2026-03-03", "11:00")[2], ("2026-02".into(), 1.9));
    }

    #[test]
    fn revisions_are_the_changes_of_what_was_published() {
        let b = SeriesBook::from_toml(BOOK).unwrap();
        let s = b.get("s").unwrap();
        assert!(s.revisions(day("2026-01-18"), t("23:00")).is_empty());
        let r = s.revisions(day("2026-03-03"), t("08:00"));
        assert_eq!(r.len(), 1, "January was confirmed");
        assert_eq!(
            (r[0].from, r[0].to, r[0].stage.as_str()),
            (2.0, 1.9, "final")
        );
        assert_eq!(s.revised(day("2026-03-03"), t("08:00")), (1, 2));
    }

    #[test]
    fn bad_books_are_refused() {
        for (from, to, why) in [
            ("2026-03-03T11:00", "3 March", "bad time"),
            ("period = \"2026-02\"", "period = \"2026-13\"", "period"),
            ("period = \"2026-02\"", "period = \"Feb\"", "period"),
            ("https://example.org/c", "x", "http"),
            ("about = \"A series.\"", "about = \"\"", "required"),
            ("2026-02-25T11:00", "2026-02-04T11:00", "one value"),
            ("unit = \"%\"", "unit = \"%\"\nwho = 1", "unknown field"),
        ] {
            let text = BOOK.replace(from, to);
            assert_ne!(text, BOOK);
            let e = SeriesBook::from_toml(&text).unwrap_err().to_string();
            assert!(e.contains(why), "{to}: {e}");
        }
        let twice = format!("{BOOK}{BOOK}");
        assert!(SeriesBook::from_toml(&twice).is_err());
        assert!(is_period("2025-Q4") && !is_period("2025-Q5") && !is_period("25-01"));
    }
}
