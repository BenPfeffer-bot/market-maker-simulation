//! `provenance.toml`: where every number of a scenario comes from, and when the market
//! could know it.
//!
//! One `[[item]]` per number or group of numbers. Paths:
//! ```text
//! curves.inflation, curves.discount
//! prints.<id>.actual, .consensus, .prior
//! drivers.<driver>[HH:MM] or [HH:MM-HH:MM]   every anchor of the driver, both ends included
//! headlines[HH:MM]                           then [HH:MM#2] for a second one at that time
//! prev_settle.<driver>, brent_bridge_vol     when the scenario states them
//! ```
//! `published_at` is an instant (`2026-03-03T11:00+01:00`) or a day, which counts from its
//! end: a figure published some time that day was not known that morning. It must not be
//! after the figure's first use: a print's own time, an anchor's own time, the session
//! start for what is known from the open. A figure quoted as it was published (`public`
//! from the issuer, `press` from anyone else) carries no `method`; a `derived` or
//! `synthetic` one explains itself with it. There is no official consensus, so a consensus
//! is never `public`. `raw_sha256` names a cached raw download, which press and synthetic
//! figures do not have.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, NaiveTime};
use infl_core::{DriverId, SimTime};
use serde::Deserialize;

use crate::Scenario;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Public,
    Press,
    Derived,
    Synthetic,
}

/// `first`: as published on the day. `revised`: a later value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Vintage {
    First,
    Revised,
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    path: String,
    status: Status,
    #[serde(default)]
    source: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    retrieved: String,
    vintage: Option<Vintage>,
    #[serde(default)]
    raw_sha256: String,
    #[serde(default)]
    method: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    item: Vec<Item>,
    /// Vendored snapshot files, checked by [`crate::snapshot::check`].
    #[serde(default, rename = "snapshot")]
    _snapshot: Vec<toml::Table>,
}

/// When a figure is used, hence the latest it may have been published.
#[derive(Clone, Copy, Debug)]
enum Use {
    From(SimTime),
    /// The figure of a print: known at its time, neither before nor after.
    Exactly(SimTime),
}

/// One thing the scenario states.
struct Slot {
    path: String,
    used: Use,
    items: usize,
}

/// `HH:MM`, with the seconds only if there are some.
fn clock(t: SimTime) -> String {
    let s = t.to_string();
    s.strip_suffix(":00").unwrap_or(&s).to_owned()
}

/// Everything `s` states.
fn slots(s: &Scenario) -> Vec<Slot> {
    let open = Use::From(s.session_start);
    let mut out: Vec<(String, Use)> = vec![
        ("curves.inflation".into(), open),
        ("curves.discount".into(), open),
    ];
    for p in &s.prints {
        let id = &p.print.id;
        out.push((format!("prints.{id}.actual"), Use::Exactly(p.time)));
        out.push((format!("prints.{id}.consensus"), open));
        out.push((format!("prints.{id}.prior"), open));
    }
    for a in &s.driver_anchors {
        let path = format!("drivers.{}[{}]", a.driver.name(), clock(a.time));
        out.push((path, Use::From(a.time)));
    }
    let mut at: BTreeMap<SimTime, usize> = BTreeMap::new();
    for h in &s.headlines {
        let n = at.entry(h.time).or_default();
        *n += 1;
        let nth = if *n > 1 {
            format!("#{n}")
        } else {
            String::new()
        };
        let path = format!("headlines[{}{nth}]", clock(h.time));
        out.push((path, Use::From(h.time)));
    }
    for d in s.prev_settle.keys() {
        out.push((format!("prev_settle.{}", d.name()), open));
    }
    if s.brent_bridge_vol.is_some() {
        out.push(("brent_bridge_vol".into(), open));
    }
    out.into_iter()
        .map(|(path, used)| Slot {
            path,
            used,
            items: 0,
        })
        .collect()
}

/// Paths of the anchors a `drivers.<driver>[from-to]` item covers; its own path otherwise.
fn covered(path: &str, s: &Scenario) -> Vec<String> {
    let range = path
        .strip_prefix("drivers.")
        .and_then(|r| r.strip_suffix(']'))
        .and_then(|r| r.split_once('['))
        .and_then(|(driver, times)| {
            let (from, to) = times.split_once('-').unwrap_or((times, times));
            let from: SimTime = from.parse().ok()?;
            let to: SimTime = to.parse().ok()?;
            Some((DriverId::from_name(driver)?, from, to))
        });
    match range {
        Some((driver, from, to)) => s
            .anchors(driver)
            .iter()
            .filter(|a| from <= a.time && a.time <= to)
            .map(|a| format!("drivers.{}[{}]", driver.name(), clock(a.time)))
            .collect(),
        None => vec![path.to_owned()],
    }
}

/// A publication: when it counts from on the scenario's clock, and its day.
fn instant(text: &str, s: &Scenario) -> Option<(SimTime, NaiveDate)> {
    if let Ok(day) = text.parse::<NaiveDate>() {
        let from_its_end = (day - s.date).num_days() * SimTime::DAY + SimTime::DAY;
        return Some((SimTime(from_its_end), day));
    }
    let at = DateTime::parse_from_rfc3339(text)
        .or_else(|_| DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M%:z"))
        .ok()?;
    let midnight = s.date.and_time(NaiveTime::MIN);
    let since = (at.naive_utc() - midnight).num_milliseconds();
    let offset = i64::from(s.utc_offset_hours) * SimTime::HOUR;
    Some((SimTime(since + offset), at.date_naive()))
}

/// The problems of an item on its own; `uses` are those of what it covers.
fn check_item(item: &Item, uses: &[Use], s: &Scenario) -> Vec<String> {
    let mut out = Vec::new();
    let quoted = matches!(item.status, Status::Public | Status::Press);
    let blank = |t: &str| t.trim().is_empty();

    if item.status != Status::Synthetic && blank(&item.source) {
        out.push("needs a source".into());
    }
    if quoted && !blank(&item.method) {
        out.push("a quoted figure has no method: is it derived?".into());
    }
    if !quoted && blank(&item.method) {
        out.push("derived and synthetic figures need a method".into());
    }
    if quoted && item.vintage.is_none() {
        out.push("needs a vintage".into());
    }
    if item.status == Status::Public && item.path.ends_with(".consensus") {
        out.push("a consensus is never public: no official source exists".into());
    }

    let sha = &item.raw_sha256;
    if !sha.is_empty() {
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        if matches!(item.status, Status::Press | Status::Synthetic) {
            out.push("raw_sha256 is for public and derived figures".into());
        } else if sha.len() != 64 || !sha.chars().all(hex) {
            out.push("raw_sha256 is not a SHA-256 in lower-case hex".into());
        }
    }

    let mut published_day = None;
    if blank(&item.published_at) {
        if item.status != Status::Synthetic {
            out.push("needs published_at".into());
        }
    } else if let Some((at, day)) = instant(&item.published_at, s) {
        published_day = Some(day);
        for used in uses {
            match *used {
                Use::Exactly(t) if at != t => out.push(format!(
                    "published_at {} must be the print's own time, {}",
                    item.published_at,
                    clock(t)
                )),
                Use::From(t) if at > t => out.push(format!(
                    "look-ahead: published_at {} is after its use at {}",
                    item.published_at,
                    clock(t)
                )),
                _ => continue,
            }
            break;
        }
    } else {
        out.push(format!(
            "published_at `{}` is neither YYYY-MM-DD nor YYYY-MM-DDTHH:MM+01:00",
            item.published_at
        ));
    }

    if blank(&item.retrieved) {
        if quoted {
            out.push("needs retrieved".into());
        }
    } else {
        match item.retrieved.parse::<NaiveDate>() {
            Err(_) => out.push(format!("retrieved `{}` is not a date", item.retrieved)),
            Ok(day) if published_day.is_some_and(|p| day < p) => {
                out.push(format!("retrieved {day} is before its publication"));
            }
            Ok(_) => {}
        }
    }
    out
}

/// Checks the text of `provenance.toml` against the scenario: the problems, each with the
/// path it is about. Empty when every number is accounted for.
pub fn check(scenario: &Scenario, text: &str) -> Vec<String> {
    let file: File = match toml::from_str(text) {
        Ok(f) => f,
        Err(e) => return vec![format!("provenance.toml: {e}")],
    };
    let mut slots = slots(scenario);
    let mut out = Vec::new();
    for item in &file.item {
        let paths = covered(&item.path, scenario);
        let mut uses = Vec::new();
        for slot in slots.iter_mut().filter(|s| paths.contains(&s.path)) {
            slot.items += 1;
            uses.push(slot.used);
        }
        if uses.is_empty() {
            out.push(format!("{}: the scenario has no such thing", item.path));
        }
        for p in check_item(item, &uses, scenario) {
            out.push(format!("{}: {p}", item.path));
        }
    }
    for s in &slots {
        match s.items {
            0 => out.push(format!("{}: no item", s.path)),
            1 => {}
            _ => out.push(format!("{}: covered twice", s.path)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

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
[prev_settle]
brent = 77.74
[[prints]]
id = "flash"
time = "11:00"
kind = "hicp_flash_headline"
reference_month = "2026-02"
actual = 1.9
consensus = 1.7
prior = 1.7
source = "test"
[[headlines]]
time = "15:00"
text = "a"
[[headlines]]
time = "15:00"
text = "b"
"#;
    const CSV: &str = "06:00,brent,78\n12:00,brent,80\n19:00,brent,81\n";

    fn scenario() -> Scenario {
        Scenario::from_strs(TOML, CSV).unwrap()
    }

    const ACTUAL: &str = r#"
[[item]]
path = "prints.flash.actual"
status = "public"
source = "Eurostat 2-03032026-ap"
published_at = "2026-03-03T11:00+01:00"
retrieved = "2026-11-22"
vintage = "first"
"#;
    const CONSENSUS: &str = r#"
[[item]]
path = "prints.flash.consensus"
status = "press"
source = "MNI"
published_at = "2026-02-26"
retrieved = "2026-11-22"
vintage = "unknown"
"#;
    const PRIOR: &str = r#"
[[item]]
path = "prints.flash.prior"
status = "public"
source = "Eurostat 2-25022026-ap"
published_at = "2026-02-25T11:00+01:00"
retrieved = "2026-11-22"
vintage = "first"
"#;
    const SETTLE: &str = r#"
[[item]]
path = "prev_settle.brent"
status = "press"
source = "press"
published_at = "2026-03-02"
retrieved = "2026-11-22"
vintage = "first"
"#;

    fn synthetic(path: &str) -> String {
        format!("\n[[item]]\npath = \"{path}\"\nstatus = \"synthetic\"\nmethod = \"made up\"\n")
    }

    /// One item per thing the scenario states.
    fn items() -> Vec<String> {
        let mut v: Vec<String> = [ACTUAL, CONSENSUS, PRIOR, SETTLE].map(String::from).into();
        for p in [
            "curves.inflation",
            "curves.discount",
            "drivers.brent[06:00-12:00]",
            "drivers.brent[19:00]",
            "headlines[15:00]",
            "headlines[15:00#2]",
        ] {
            v.push(synthetic(p));
        }
        v
    }

    fn problems(items: &[String]) -> Vec<String> {
        check(&scenario(), &items.concat())
    }

    /// The only problem when `from` becomes `to` in the items.
    #[track_caller]
    fn problem(from: &str, to: &str) -> String {
        let text = items().concat();
        assert!(text.contains(from), "{from}");
        let p = check(&scenario(), &text.replacen(from, to, 1));
        assert_eq!(p.len(), 1, "{p:?}");
        p[0].clone()
    }

    #[track_caller]
    fn refused(from: &str, to: &str, path: &str, why: &str) {
        let p = problem(from, to);
        assert!(p.contains(path) && p.contains(why), "`{p}`: {path}, {why}");
    }

    #[test]
    fn complete_provenance_has_no_problem() {
        assert_eq!(problems(&items()), Vec::<String>::new());
    }

    #[test]
    fn each_missing_item_is_named() {
        for (i, path) in [
            "prints.flash.actual",
            "prints.flash.consensus",
            "prints.flash.prior",
            "prev_settle.brent",
            "curves.inflation",
            "curves.discount",
            "drivers.brent[06:00]",
            "drivers.brent[19:00]",
            "headlines[15:00]",
            "headlines[15:00#2]",
        ]
        .into_iter()
        .enumerate()
        {
            let mut v = items();
            v.remove(i);
            let p = problems(&v);
            assert!(
                p.iter().any(|p| p.contains(path) && p.contains("no item")),
                "{path}: {p:?}"
            );
        }
        let all = check(&scenario(), "");
        assert_eq!(all.len(), 10 + 1, "12:00 is an anchor of its own: {all:?}");
    }

    #[test]
    fn a_stated_bridge_vol_needs_an_item() {
        let toml = TOML.replace("[session]", "brent_bridge_vol = 0.04\n[session]");
        let s = Scenario::from_strs(&toml, CSV).unwrap();
        let p = check(&s, &items().concat());
        assert!(p.len() == 1 && p[0].contains("brent_bridge_vol"), "{p:?}");
        let mut v = items();
        v.push(synthetic("brent_bridge_vol"));
        assert_eq!(check(&s, &v.concat()), Vec::<String>::new());
    }

    #[test]
    fn unknown_and_duplicate_paths_are_refused() {
        for path in [
            "curves.nominal",
            "prints.other.actual",
            "drivers.risk_off[06:00]",
            "drivers.brent[07:00]",
            "headlines[15:00#3]",
        ] {
            let mut v = items();
            v.push(synthetic(path));
            let p = problems(&v);
            assert!(p.len() == 1 && p[0].contains(path), "{path}: {p:?}");
        }
        for path in ["curves.inflation", "drivers.brent[12:00]"] {
            let mut v = items();
            v.push(synthetic(path));
            let p = problems(&v);
            assert!(p.len() == 1 && p[0].contains("twice"), "{path}: {p:?}");
        }
    }

    #[test]
    fn look_ahead_is_refused() {
        let (p, why) = ("prints.flash.prior", "look-ahead");
        refused("2026-02-25T11:00+01:00", "2026-03-03T07:01+01:00", p, why);
        // 06:30 UTC is 07:30 on the desk.
        refused("2026-02-25T11:00+01:00", "2026-03-03T06:30+00:00", p, why);
        // A day without a time counts from its end.
        refused("2026-02-25T11:00+01:00", "2026-03-03", p, why);
        let ok = items()
            .concat()
            .replacen("2026-02-25T11:00+01:00", "2026-03-03T07:00+01:00", 1);
        assert_eq!(check(&scenario(), &ok), Vec::<String>::new());
    }

    #[test]
    fn a_print_is_published_exactly_at_its_time() {
        for at in [
            "2026-03-03T10:59+01:00",
            "2026-03-03T11:01+01:00",
            "2026-03-03",
        ] {
            refused("2026-03-03T11:00+01:00", at, "prints.flash.actual", "11:00");
        }
    }

    #[test]
    fn an_anchor_published_after_its_own_time_is_refused() {
        let mut v = items();
        v[7] = SETTLE
            .replace("prev_settle.brent", "drivers.brent[19:00]")
            .replace("2026-03-02", "2026-03-03T19:00+01:00");
        assert_eq!(problems(&v), Vec::<String>::new());
        v[7] = v[7].replace("19:00+01:00", "19:01+01:00");
        let p = problems(&v);
        assert!(p.len() == 1 && p[0].contains("look-ahead"), "{p:?}");
    }

    #[test]
    fn status_rules() {
        let consensus = "prints.flash.consensus";
        refused(
            "status = \"press\"",
            "status = \"public\"",
            consensus,
            "public",
        );
        refused(
            "method = \"made up\"",
            "method = \"\"",
            "curves.inflation",
            "method",
        );
        refused("method = \"made up\"", "", "curves.inflation", "method");
        // A quoted figure is not worked out.
        refused(
            "vintage = \"first\"",
            "vintage = \"first\"\nmethod = \"rounded\"",
            "prints.flash.actual",
            "method",
        );
        refused("source = \"MNI\"", "source = \" \"", consensus, "source");
        refused(
            "published_at = \"2026-02-26\"\n",
            "",
            consensus,
            "published_at",
        );
        refused(
            "retrieved = \"2026-11-22\"\n",
            "",
            "prints.flash.actual",
            "retrieved",
        );
        refused(
            "vintage = \"first\"\n",
            "",
            "prints.flash.actual",
            "vintage",
        );
        refused(
            "retrieved = \"2026-11-22\"",
            "retrieved = \"2026-03-02\"",
            "prints.flash.actual",
            "before",
        );
    }

    #[test]
    fn a_derived_item_needs_a_method_and_a_publication() {
        let derived = "\n[[item]]\npath = \"curves.discount\"\nstatus = \"derived\"\n\
                       source = \"ECB YC\"\npublished_at = \"2026-03-02\"\nmethod = \"spread\"\n";
        let with = |text: String| {
            let mut v = items();
            v[5] = text;
            problems(&v)
        };
        assert_eq!(with(derived.into()), Vec::<String>::new());
        for (cut, why) in [
            ("method = \"spread\"\n", "method"),
            ("published_at = \"2026-03-02\"\n", "published_at"),
            ("source = \"ECB YC\"\n", "source"),
        ] {
            let p = with(derived.replace(cut, ""));
            assert!(p.len() == 1 && p[0].contains(why), "{why}: {p:?}");
        }
    }

    #[test]
    fn a_raw_sha256_is_checked() {
        let with = |sha: &str| format!("vintage = \"first\"\nraw_sha256 = \"{sha}\"");
        let path = "prints.flash.actual";
        refused("vintage = \"first\"", &with("abc"), path, "raw_sha256");
        let sha = "0123456789abcdef".repeat(4);
        let ok = items()
            .concat()
            .replacen("vintage = \"first\"", &with(&sha), 1);
        assert_eq!(check(&scenario(), &ok), Vec::<String>::new());
        refused(
            "vintage = \"unknown\"",
            &format!("vintage = \"unknown\"\nraw_sha256 = \"{sha}\""),
            "prints.flash.consensus",
            "raw_sha256",
        );
    }

    #[test]
    fn unknown_fields_statuses_and_dates_are_refused() {
        for (from, to) in [
            ("vintage = \"first\"", "vintage = \"first\"\nfoo = 1"),
            ("vintage = \"first\"", "vintage = \"latest\""),
            ("status = \"press\"", "status = \"rumour\""),
        ] {
            let p = check(&scenario(), &items().concat().replacen(from, to, 1));
            assert!(p.len() == 1 && p[0].contains("provenance.toml"), "{p:?}");
        }
        for bad in ["yesterday", "2026-03-03T11:00", "2026-02-30"] {
            refused(
                "2026-02-25T11:00+01:00",
                bad,
                "prints.flash.prior",
                "published_at",
            );
        }
    }

    fn shipped() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios")
    }

    #[test]
    fn every_shipped_scenario_has_complete_provenance() {
        for dir in std::fs::read_dir(shipped()).unwrap() {
            let dir = dir.unwrap().path();
            if !dir.is_dir() {
                continue; // banks.toml
            }
            let text = std::fs::read_to_string(dir.join("provenance.toml")).unwrap();
            let s = Scenario::load(&dir).unwrap();
            assert_eq!(check(&s, &text), Vec::<String>::new(), "{}", dir.display());
        }
    }

    #[test]
    fn removing_any_shipped_item_is_noticed() {
        let dir = shipped().join("2026-03-03");
        let s = Scenario::load(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join("provenance.toml")).unwrap();
        let items: Vec<&str> = text.split("[[item]]").skip(1).collect();
        assert!(items.len() > 10);
        for i in 0..items.len() {
            let mut left = items.clone();
            let path = left.remove(i).lines().nth(1).unwrap();
            let p = check(&s, &format!("[[item]]{}", left.join("[[item]]")));
            assert!(!p.is_empty(), "{path}");
        }
    }
}
