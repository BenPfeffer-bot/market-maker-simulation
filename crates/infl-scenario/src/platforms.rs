//! The auction platforms of a day: `platforms.toml` of a scenario. Schema and validation only;
//! what happens on a platform is in `infl-venue` and `infl-sim`.

use std::path::Path;

use infl_core::{BrokerId, FlyId, Instrument, PlatformKind, PlatformLine, SimTime, SpreadId};
use serde::Deserialize;

use crate::Scenario;

/// Current schema version of `platforms.toml`.
const SCHEMA_VERSION: u32 = 1;
/// Nothing is frozen this close to a print: from the pull of the dealers to their return.
const BEFORE_PRINT: i64 = 5 * SimTime::MINUTE;
const AFTER_PRINT: i64 = 10 * SimTime::MINUTE;

/// Errors raised while loading the platforms.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("platforms.toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("platforms.toml: {0}")]
    Invalid(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlatforms {
    schema_version: u32,
    invite_min: i64,
    window_min: i64,
    #[serde(default)]
    platform: Vec<RawPlatform>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlatform {
    name: String,
    kind: PlatformKind,
    broker: u8,
    open: String,
}

/// A platform of the day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformSpec {
    /// Its place in the day, from 1.
    pub id: u64,
    pub name: String,
    pub kind: PlatformKind,
    pub broker: BrokerId,
    pub invites_at: SimTime,
    pub opens_at: SimTime,
    pub closes_at: SimTime,
    /// Every line of the day its kind holds, sorted.
    pub lines: Vec<PlatformLine>,
}

impl PlatformSpec {
    fn instruments(&self) -> Vec<Instrument> {
        let lines = self.lines.iter();
        lines.flat_map(|l| l.instruments()).collect()
    }
}

/// The text of `platforms.toml` of a scenario's directory.
pub fn read_platforms(dir: &Path) -> Result<String, PlatformError> {
    let path = dir.join("platforms.toml");
    std::fs::read_to_string(&path).map_err(|source| PlatformError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Parses and checks `platforms.toml` of `scenario`, in order of time.
pub fn platforms_from_str(
    text: &str,
    scenario: &Scenario,
) -> Result<Vec<PlatformSpec>, PlatformError> {
    let raw: RawPlatforms = toml::from_str(text)?;
    check(raw, scenario).map_err(PlatformError::Invalid)
}

fn check(raw: RawPlatforms, scenario: &Scenario) -> Result<Vec<PlatformSpec>, String> {
    if raw.schema_version != SCHEMA_VERSION {
        let v = raw.schema_version;
        return Err(format!("schema_version {v} unsupported"));
    }
    for (what, min, range) in [
        ("invite_min", raw.invite_min, 0..=60),
        ("window_min", raw.window_min, 1..=60),
    ] {
        if !range.contains(&min) {
            return Err(format!("{what} is {min}, not in {range:?}"));
        }
    }
    let (invite, window) = (
        raw.invite_min * SimTime::MINUTE,
        raw.window_min * SimTime::MINUTE,
    );
    let mut all = raw
        .platform
        .into_iter()
        .map(|p| spec(p, invite, window, scenario))
        .collect::<Result<Vec<_>, String>>()?;
    all.sort_by_key(|p| p.opens_at);
    for (n, p) in (1..).zip(&mut all) {
        p.id = n;
    }
    for (k, p) in all.iter().enumerate() {
        for other in all[..k].iter().filter(|o| p.opens_at < o.closes_at) {
            let theirs = other.instruments();
            let (a, b) = (&other.name, &p.name);
            if let Some(i) = p.instruments().into_iter().find(|i| theirs.contains(i)) {
                return Err(format!("{a} and {b} overlap and share {i}"));
            }
            // Their lines come with the session, unknown here: a linker and a nominals platform
            // both list the cash breakevens, two of fixings or of rolls the same lines (review C4).
            if shares_session_lines(p.kind, other.kind) {
                return Err(format!("{a} and {b} overlap and share their lines"));
            }
        }
    }
    Ok(all)
}

/// Two platforms of these kinds would list some of the same lines that the session adds.
fn shares_session_lines(a: PlatformKind, b: PlatformKind) -> bool {
    use PlatformKind::*;
    matches!(
        (a, b),
        (IlBonds | Nominals, IlBonds | Nominals) | (Fixings, Fixings) | (Rolls, Rolls)
    )
}

/// Every line traded on the day: its pillars and the listed spreads and flies of them, sorted.
fn every_line(scenario: &Scenario) -> Vec<PlatformLine> {
    let pillars: Vec<Instrument> = scenario
        .inflation_open
        .iter()
        .map(|(t, _)| Instrument::HicpZc(*t))
        .collect();
    let spreads = SpreadId::listed().into_iter().map(PlatformLine::Spread);
    let flies = FlyId::listed().into_iter().map(PlatformLine::Fly);
    let outrights = pillars.iter().map(|i| PlatformLine::Outright(*i));
    let mut lines: Vec<PlatformLine> = outrights.chain(spreads).chain(flies).collect();
    lines.retain(|l| l.instruments().iter().all(|i| pillars.contains(i)));
    lines.sort();
    lines
}

/// `id`: not known yet.
fn spec(
    raw: RawPlatform,
    invite: i64,
    window: i64,
    scenario: &Scenario,
) -> Result<PlatformSpec, String> {
    let name = raw.name.trim().to_owned();
    if name.is_empty() {
        return Err("a platform has no name".into());
    }
    let refuse = |why: String| Err(format!("{name} at {}: {why}", raw.open));
    let broker = BrokerId(raw.broker);
    if !broker.exists() {
        return refuse(format!("there is no broker {}", raw.broker));
    }
    let Ok(opens_at) = raw.open.parse::<SimTime>() else {
        return refuse("not a time".into());
    };
    let (invites_at, closes_at) = (opens_at.plus(-invite), opens_at.plus(window));
    if invites_at < scenario.session_start {
        return refuse("its invitation is before the open".into());
    }
    if closes_at > scenario.session_end {
        return refuse("it closes after the close of the session".into());
    }
    for print in &scenario.prints {
        let from = print.time.plus(-BEFORE_PRINT);
        let to = print.time.plus(AFTER_PRINT);
        if opens_at < to && from < closes_at {
            return refuse(format!("too close to the print at {}", print.time));
        }
    }
    let mut lines = every_line(scenario);
    lines.retain(|l| raw.kind.holds(*l));
    // A linker, nominals, fixings or rolls platform's lines are the session's, when it has
    // them.
    let bonds = matches!(
        raw.kind,
        PlatformKind::IlBonds
            | PlatformKind::Nominals
            | PlatformKind::Fixings
            | PlatformKind::Rolls
    );
    if lines.is_empty() && !bonds {
        return refuse(format!("a platform of {} has no line yet", raw.kind));
    }
    Ok(PlatformSpec {
        id: 0,
        name,
        kind: raw.kind,
        broker,
        invites_at,
        opens_at,
        closes_at,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../../../scenarios/2026-03-03/platforms.toml");

    fn day() -> Scenario {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios/2026-03-03");
        Scenario::load(Path::new(dir)).unwrap()
    }

    fn shipped() -> Vec<PlatformSpec> {
        platforms_from_str(SHIPPED, &day()).unwrap()
    }

    /// The shipped file with one edit is refused, and says why.
    #[track_caller]
    fn refused(from: &str, to: &str, why: &str) {
        assert!(SHIPPED.contains(from), "{from}");
        let text = SHIPPED.replacen(from, to, 1);
        let e = platforms_from_str(&text, &day()).unwrap_err().to_string();
        assert!(e.contains(why), "`{e}` does not say `{why}`");
    }

    #[test]
    fn the_shipped_day_has_four_swap_platforms_and_six_of_the_other_kinds() {
        let all = shipped();
        assert_eq!(all.len(), 10);
        let ids: Vec<u64> = all.iter().map(|p| p.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        let count = |kind| all.iter().filter(|p| p.kind == kind).count();
        assert_eq!(count(PlatformKind::SwapsDark), 3);
        assert_eq!(count(PlatformKind::SwapsFlash), 1);
        assert_eq!(count(PlatformKind::IlBonds), 2);
        assert_eq!(count(PlatformKind::Nominals), 2);
        assert_eq!(count(PlatformKind::Fixings), 1);
        assert_eq!(count(PlatformKind::Rolls), 1);
        let first = &all[0];
        assert_eq!(first.invites_at, SimTime::from_hms(7, 40, 0));
        assert_eq!(first.opens_at, SimTime::from_hms(7, 45, 0));
        assert_eq!(first.closes_at, SimTime::from_hms(7, 50, 0));
        assert_eq!((first.name.as_str(), first.broker), ("Swaps", BrokerId(1)));
    }

    #[test]
    fn every_platform_lists_every_line_of_the_day() {
        let pillars: Vec<PlatformLine> = day()
            .inflation_open
            .iter()
            .map(|(t, _)| Instrument::HicpZc(*t).into())
            .collect();
        let spreads = SpreadId::listed().into_iter().map(PlatformLine::Spread);
        let flies = FlyId::listed().into_iter().map(PlatformLine::Fly);
        let mut every: Vec<PlatformLine> =
            pillars.into_iter().chain(spreads).chain(flies).collect();
        every.sort();
        assert_eq!(every.len(), 18);
        for p in shipped() {
            let bonds = matches!(
                p.kind,
                PlatformKind::IlBonds
                    | PlatformKind::Nominals
                    | PlatformKind::Fixings
                    | PlatformKind::Rolls
            );
            let lines = if bonds { Vec::new() } else { every.clone() };
            assert_eq!(p.lines, lines, "#{} {}", p.id, p.name);
        }
    }

    #[test]
    fn a_bad_file_is_refused_and_says_why() {
        refused("schema_version = 1", "schema_version = 2", "schema_version");
        refused("window_min = 5", "window_min = 0", "window_min");
        refused("invite_min = 5", "invite_min = -1", "invite_min");
        refused("name = \"Swaps\"", "name = \" \"", "no name");
        refused("broker = 1", "broker = 4", "no broker 4");
        refused("open = \"07:45\"", "open = \"7h45\"", "7h45");
        refused("open = \"07:45\"", "open = \"07:03\"", "before the open");
        refused("open = \"16:30\"", "open = \"18:28\"", "after the close");
        refused("open = \"10:15\"", "open = \"10:52\"", "print");
        refused("open = \"10:15\"", "open = \"11:09\"", "print");
        refused("broker = 1", "broker = 1\nlines = [\"5y\"]", "lines");
    }

    #[test]
    fn windows_do_not_overlap() {
        refused("open = \"08:30\"", "open = \"07:49\"", "share 1y");
        // Back to back is fine.
        let text = SHIPPED.replacen("open = \"08:30\"", "open = \"07:50\"", 1);
        let moved = platforms_from_str(&text, &day()).unwrap();
        assert_eq!(moved[1].opens_at, SimTime::from_hms(7, 50, 0));
        // The bond kinds' lines come with the session: a nominals platform inside the linkers'
        // window would freeze the breakevens twice.
        refused("open = \"10:15\"", "open = \"11:47\"", "share their lines");
    }
}
