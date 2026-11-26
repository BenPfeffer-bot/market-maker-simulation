//! Macro calendar of a scenario: what a trader reads on the calendar page (data,
//! auctions, speeches, central banks).
//!
//! Optional `calendar.toml` next to `scenario.toml`. Display only: it is not an event
//! source, it is not part of [`Scenario`](crate::Scenario), and neither the sim nor the
//! agents read it. Times are local to the scenario, like every [`SimTime`].
//!
//! ```toml
//! [[entries]]
//! date = "2026-03-04"
//! time = "11:00"                    # optional
//! country = "EA"                    # two capital letters
//! title = "Unemployment rate (Jan)"
//! kind = "data"                     # data auction speech central_bank holiday other
//! importance = 2                    # 1 to 3
//! prior = 6.2                       # data only: consensus, prior, actual, unit
//! unit = "%"
//! series = "ea_unemployment"        # data only: its history in series.toml
//! known_on = "2026-01-30"           # day the figures or the auction details came out
//! source = "https://..."
//! status = "public"                 # public press synthetic
//! ```

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::path::Path;

pub use chrono::NaiveDate;
use chrono::{Datelike, Days};
use infl_core::SimTime;
use serde::Deserialize;

use crate::ScenarioError;

/// What an entry is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Data,
    Auction,
    Speech,
    CentralBank,
    Holiday,
    Other,
}

/// Where an entry comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Published by the issuer, the office or the central bank itself.
    Public,
    /// Reported by the press.
    Press,
    Synthetic,
}

/// One calendar entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub date: NaiveDate,
    pub time: Option<SimTime>,
    pub country: String,
    pub title: String,
    pub kind: EntryKind,
    /// 1 (minor) to 3 (market mover).
    pub importance: u8,
    pub consensus: Option<f64>,
    pub prior: Option<f64>,
    pub actual: Option<f64>,
    pub unit: String,
    pub issuer: Option<String>,
    pub instruments: Option<String>,
    pub size: Option<String>,
    /// Day the figures (consensus, prior) or the auction details were published.
    pub known_on: Option<NaiveDate>,
    /// Scheduled print of the scenario this entry stands for: the print supplies the
    /// figures, so the entry carries none.
    pub print_id: Option<String>,
    /// Its history in `series.toml`.
    pub series: Option<String>,
    pub source: String,
    pub status: Status,
}

/// The entries of a scenario, in date and time order (untimed ones first in their
/// day, the most important first at the same time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroCalendar {
    entries: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCalendar {
    #[serde(default)]
    entries: Vec<RawEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    date: String,
    time: Option<String>,
    country: String,
    title: String,
    kind: EntryKind,
    importance: u8,
    consensus: Option<f64>,
    prior: Option<f64>,
    actual: Option<f64>,
    unit: Option<String>,
    issuer: Option<String>,
    instruments: Option<String>,
    size: Option<String>,
    known_on: Option<String>,
    print_id: Option<String>,
    series: Option<String>,
    source: String,
    status: Status,
}

impl RawEntry {
    fn validate(self) -> Result<Entry, ScenarioError> {
        let name = format!("{} {} `{}`", self.date, self.country, self.title);
        let bad = |why: &str| Err(ScenarioError::Calendar(format!("{name}: {why}")));
        let Ok(date) = self.date.parse::<NaiveDate>() else {
            return bad("bad date");
        };
        let time = match self.time.as_deref().map(str::parse::<SimTime>) {
            None => None,
            Some(Ok(t)) if (0..SimTime::DAY).contains(&t.0) => Some(t),
            Some(_) => return bad("bad time"),
        };
        let known_on = match self.known_on.as_deref().map(str::parse::<NaiveDate>) {
            None => None,
            Some(Ok(k)) if k <= date => Some(k),
            Some(_) => return bad("bad known_on, or known_on after the entry"),
        };
        if self.country.len() != 2 || !self.country.bytes().all(|b| b.is_ascii_uppercase()) {
            return bad("country must be two capital letters");
        }
        if self.title.trim().is_empty() {
            return bad("empty title");
        }
        if self.source.trim().is_empty() {
            return bad("empty source");
        }
        if !(1..=3).contains(&self.importance) {
            return bad("importance must be 1 to 3");
        }
        let figures = [self.consensus, self.prior, self.actual];
        if figures.iter().flatten().any(|x| !x.is_finite()) {
            return bad("figures must be finite");
        }
        let has_figures = figures.iter().any(Option::is_some);
        if self.kind != EntryKind::Data && (has_figures || self.unit.is_some()) {
            return bad("figures and unit are for data only");
        }
        let details = [&self.issuer, &self.instruments, &self.size];
        if self.kind != EntryKind::Auction && details.iter().any(|x| x.is_some()) {
            return bad("issuer, instruments and size are for an auction only");
        }
        if self.print_id.is_some() && (self.kind != EntryKind::Data || has_figures) {
            return bad("print_id is for data, whose figures come from the print");
        }
        if self.series.is_some() && self.kind != EntryKind::Data {
            return bad("a series is for data only");
        }
        Ok(Entry {
            date,
            time,
            country: self.country,
            title: self.title,
            kind: self.kind,
            importance: self.importance,
            consensus: self.consensus,
            prior: self.prior,
            actual: self.actual,
            unit: self.unit.unwrap_or_default(),
            issuer: self.issuer,
            instruments: self.instruments,
            size: self.size,
            known_on,
            print_id: self.print_id,
            series: self.series,
            source: self.source,
            status: self.status,
        })
    }
}

impl Entry {
    /// The entry as a trader sees it on `day` at `now`: the actual is hidden until its
    /// time, and an entry after `day` keeps only what was published before `day`.
    pub fn seen(&self, day: NaiveDate, now: SimTime) -> Entry {
        let mut e = self.clone();
        let released = self.date < day || (self.date == day && self.time.is_some_and(|t| t <= now));
        if !released {
            e.actual = None;
        }
        if self.date > day && self.known_on.is_none_or(|k| k >= day) {
            e.consensus = None;
            e.prior = None;
            e.instruments = None;
            e.size = None;
        }
        e
    }
}

impl MacroCalendar {
    /// Parses and validates `calendar.toml`.
    pub fn from_toml(text: &str) -> Result<Self, ScenarioError> {
        let raw: RawCalendar =
            toml::from_str(text).map_err(|e| ScenarioError::Calendar(e.to_string()))?;
        let mut entries = raw
            .entries
            .into_iter()
            .map(RawEntry::validate)
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen = BTreeSet::new();
        let mut prints = BTreeSet::new();
        for e in &entries {
            if !seen.insert((e.date, e.time, &e.country, &e.title)) {
                return Err(ScenarioError::Calendar(format!(
                    "{} {} `{}` appears twice",
                    e.date, e.country, e.title
                )));
            }
            if let Some(id) = &e.print_id
                && !prints.insert(id)
            {
                return Err(ScenarioError::Calendar(format!("print_id {id} twice")));
            }
        }
        entries.sort_by_key(|e| (e.date, e.time, Reverse(e.importance)));
        Ok(Self { entries })
    }

    /// Loads `<dir>/calendar.toml`; an absent file is an empty calendar.
    pub fn load(dir: &Path) -> Result<Self, ScenarioError> {
        let path = dir.join("calendar.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::from_toml(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ScenarioError::Io {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Entries of `day`.
    pub fn on(&self, day: NaiveDate) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.date == day)
    }

    /// Entries after `day`, to the Sunday of the following week.
    pub fn week_ahead(&self, day: NaiveDate) -> impl Iterator<Item = &Entry> {
        let end = monday(day) + Days::new(13);
        self.entries
            .iter()
            .filter(move |e| e.date > day && e.date <= end)
    }

    /// Entries of the same week before `day`.
    pub fn earlier_this_week(&self, day: NaiveDate) -> impl Iterator<Item = &Entry> {
        let start = monday(day);
        self.entries
            .iter()
            .filter(move |e| e.date >= start && e.date < day)
    }
}

/// Monday of the week of `d`.
fn monday(d: NaiveDate) -> NaiveDate {
    d - Days::new(u64::from(d.weekday().num_days_from_monday()))
}

/// `TUE 3 MAR`.
pub fn day_label(d: NaiveDate) -> String {
    d.format("%a %-d %b").to_string().to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }
    /// A valid entry; `extra` lines override or complete the defaults.
    fn toml_entry(date: &str, kind: &str, extra: &str) -> String {
        let has = |k: &str| extra.lines().any(|l| l.trim_start().starts_with(k));
        let mut out = format!("[[entries]]\ndate = \"{date}\"\nkind = \"{kind}\"\n");
        for (k, v) in [
            ("country", "\"EA\""),
            ("title", "\"Thing\""),
            ("importance", "2"),
            ("source", "\"https://example.org\""),
            ("status", "\"public\""),
        ] {
            if !has(k) {
                out += &format!("{k} = {v}\n");
            }
        }
        out + extra + "\n"
    }
    fn one(date: &str, kind: &str, extra: &str) -> Result<Entry, ScenarioError> {
        MacroCalendar::from_toml(&toml_entry(date, kind, extra)).map(|c| c.entries[0].clone())
    }

    #[test]
    fn parses_every_field() {
        let e = one(
            "2026-03-04",
            "data",
            "time = \"11:00\"\ncountry = \"IT\"\ntitle = \"CPI\"\nimportance = 3\nconsensus = 1.0\nprior = 1.1\nactual = 1.6\nunit = \"%\"\nknown_on = \"2026-02-23\"\nsource = \"rel 1\"\nstatus = \"press\"",
        )
        .unwrap();
        assert_eq!((e.date, e.time), (d("2026-03-04"), Some(t("11:00"))));
        assert_eq!((e.country.as_str(), e.title.as_str()), ("IT", "CPI"));
        assert_eq!((e.kind, e.importance), (EntryKind::Data, 3));
        assert!((e.consensus.unwrap() - 1.0).abs() < 1e-12);
        assert!((e.prior.unwrap() - 1.1).abs() < 1e-12);
        assert!((e.actual.unwrap() - 1.6).abs() < 1e-12);
        assert_eq!(e.unit, "%");
        assert_eq!(e.known_on, Some(d("2026-02-23")));
        assert_eq!((e.source.as_str(), e.status), ("rel 1", Status::Press));

        let a = one(
            "2026-03-04",
            "auction",
            "issuer = \"Finanzagentur\"\ninstruments = \"Bobl Apr-31\"\nsize = \"EUR 5bn\"",
        )
        .unwrap();
        assert_eq!(a.time, None);
        assert_eq!(a.issuer.as_deref(), Some("Finanzagentur"));
        assert_eq!(a.instruments.as_deref(), Some("Bobl Apr-31"));
        assert_eq!(a.size.as_deref(), Some("EUR 5bn"));
        for k in ["speech", "central_bank", "holiday", "other"] {
            one("2026-03-04", k, "").unwrap();
        }
    }

    #[test]
    fn validator_rejects() {
        for (kind, extra, why) in [
            ("data", "importance = 0", "importance"),
            ("data", "importance = 4", "importance"),
            ("data", "country = \"Euro\"", "country"),
            ("data", "country = \"ea\"", "country"),
            ("data", "title = \" \"", "title"),
            ("data", "source = \"\"", "source"),
            ("data", "time = \"25h\"", "time"),
            ("data", "time = \"24:00\"", "time"),
            ("data", "known_on = \"2026-03-05\"", "known_on"),
            ("data", "prior = nan", "finite"),
            ("data", "size = \"EUR 1bn\"", "auction"),
            ("auction", "prior = 1.0", "data"),
            ("speech", "consensus = 1.0", "data"),
            ("speech", "actual = 1.0", "data"),
            ("holiday", "instruments = \"x\"", "auction"),
            ("holiday", "issuer = \"x\"", "auction"),
            ("speech", "unit = \"%\"", "data"),
            ("speech", "print_id = \"P\"", "print_id"),
            ("data", "print_id = \"P\"\nprior = 1.0", "print_id"),
        ] {
            let err = one("2026-03-04", kind, extra).unwrap_err().to_string();
            assert!(err.contains(why), "{kind} / {extra}: `{err}`");
        }
        // Wrong vocabulary and unknown or missing fields are TOML errors.
        for (kind, extra) in [
            ("party", ""),
            ("data", "status = \"rumour\""),
            ("data", "colour = 1"),
        ] {
            assert!(one("2026-03-04", kind, extra).is_err(), "{kind} / {extra}");
        }
        assert!(one("2026-02-30", "data", "").is_err());
        let no_source = toml_entry("2026-03-04", "data", "").replace("source", "#");
        assert!(MacroCalendar::from_toml(&no_source).is_err());
    }

    #[test]
    fn rejects_duplicates() {
        let e = toml_entry("2026-03-04", "data", "");
        assert!(MacroCalendar::from_toml(&format!("{e}{e}")).is_err());
        let other = toml_entry("2026-03-05", "data", "");
        assert!(MacroCalendar::from_toml(&format!("{e}{other}")).is_ok());
        let p = |date| toml_entry(date, "data", "print_id = \"P\"");
        let twice = p("2026-03-04") + &p("2026-03-05");
        let err = MacroCalendar::from_toml(&twice).unwrap_err().to_string();
        assert!(err.contains("print_id"), "{err}");
    }

    #[test]
    fn actual_is_hidden_until_its_time() {
        let e = one("2026-03-03", "data", "time = \"11:00\"\nactual = 1.6").unwrap();
        let day = d("2026-03-03");
        assert!(e.seen(day, t("10:59:59")).actual.is_none());
        assert!(e.seen(day, t("11:00")).actual.is_some());
        assert!(e.seen(d("2026-03-04"), t("07:00")).actual.is_some());
        assert!(e.seen(d("2026-03-02"), t("18:00")).actual.is_none());
        // Without a time, nothing says it is out on the day itself.
        let u = one("2026-03-03", "data", "actual = 1.6").unwrap();
        assert!(u.seen(day, t("18:00")).actual.is_none());
        assert!(u.seen(d("2026-03-04"), t("07:00")).actual.is_some());
    }

    #[test]
    fn later_entries_show_only_what_was_published_before() {
        let day = d("2026-03-03");
        let at = |known: &str| {
            let k = if known.is_empty() {
                String::new()
            } else {
                format!("known_on = \"{known}\"\n")
            };
            let x = one(
                "2026-03-05",
                "data",
                &format!("{k}prior = 1.0\nconsensus = 1.1"),
            );
            let a = one(
                "2026-03-05",
                "auction",
                &format!("{k}issuer = \"AFT\"\ninstruments = \"OAT\"\nsize = \"EUR 1bn\""),
            );
            let (x, a) = (
                x.unwrap().seen(day, t("12:00")),
                a.unwrap().seen(day, t("12:00")),
            );
            assert_eq!(x.prior.is_some(), x.consensus.is_some());
            assert_eq!(a.instruments.is_some(), a.size.is_some());
            assert_eq!(x.prior.is_some(), a.size.is_some());
            assert_eq!(
                a.issuer.as_deref(),
                Some("AFT"),
                "who sells is not a detail"
            );
            a.size.is_some()
        };
        assert!(at("2026-03-02"));
        assert!(!at("2026-03-03"), "the scenario day is not before itself");
        assert!(!at("2026-03-04"));
        assert!(!at(""), "unknown publication day");
        // On the day and after, the details are out.
        let e = one("2026-03-03", "data", "prior = 1.0").unwrap();
        assert!(e.seen(day, t("07:00")).prior.is_some());
        assert!(e.seen(d("2026-03-06"), t("07:00")).prior.is_some());
    }

    #[test]
    fn selects_days_and_weeks() {
        // Tue 3 Mar 2026; Mon 2 to Sun 8 is its week, Sun 15 ends the next one.
        let dates = [
            "2026-03-16",
            "2026-03-15",
            "2026-03-09",
            "2026-03-04",
            "2026-03-03",
            "2026-03-02",
            "2026-03-01",
        ];
        let text: String = dates.iter().map(|x| toml_entry(x, "data", "")).collect();
        let c = MacroCalendar::from_toml(&text).unwrap();
        let days = |it: Vec<&Entry>| it.iter().map(|e| e.date.to_string()).collect::<Vec<_>>();
        let day = d("2026-03-03");
        assert_eq!(days(c.on(day).collect()), ["2026-03-03"]);
        assert_eq!(
            days(c.week_ahead(day).collect()),
            ["2026-03-04", "2026-03-09", "2026-03-15"]
        );
        assert_eq!(days(c.earlier_this_week(day).collect()), ["2026-03-02"]);
        let sunday = d("2026-03-08");
        assert_eq!(
            days(c.week_ahead(sunday).collect()),
            ["2026-03-09", "2026-03-15"]
        );
    }

    #[test]
    fn sorts_within_a_day_untimed_first() {
        let e = |title: &str, time: &str| {
            toml_entry(
                "2026-03-03",
                "data",
                &format!("title = \"{title}\"\n{time}"),
            )
        };
        let text = e("c", "time = \"11:00\"") + &e("b", "time = \"08:00\"") + &e("a", "");
        let c = MacroCalendar::from_toml(&text).unwrap();
        let titles: Vec<_> = c.entries().iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["a", "b", "c"]);
    }

    #[test]
    fn sorts_by_importance_at_the_same_time() {
        let e = |title: &str, n: u8| {
            let extra = format!("title = \"{title}\"\nimportance = {n}\ntime = \"11:00\"");
            toml_entry("2026-03-03", "data", &extra)
        };
        let c = MacroCalendar::from_toml(&(e("minor", 1) + &e("major", 3))).unwrap();
        assert_eq!(c.entries()[0].title, "major");
    }

    #[test]
    fn labels_days() {
        assert_eq!(day_label(d("2026-03-03")), "TUE 3 MAR");
        assert_eq!(day_label(d("2026-12-13")), "SUN 13 DEC");
    }

    #[test]
    fn absent_file_is_empty_and_the_shipped_one_is_valid() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
        assert_eq!(
            MacroCalendar::load(&root).unwrap(),
            MacroCalendar::default()
        );
        let dir = root.join("2026-03-03");
        let c = MacroCalendar::load(&dir).unwrap();
        assert!(!c.entries().is_empty());
        // Only the covered window, and prints that exist.
        let s = crate::Scenario::load(&dir).unwrap();
        for e in c.entries() {
            assert!(
                e.date >= d("2026-03-02") && e.date <= d("2026-03-13"),
                "{e:?}"
            );
            if let Some(id) = &e.print_id {
                let p = s.prints.iter().find(|p| p.print.id == *id).expect(id);
                assert_eq!((e.date, e.time), (s.date, Some(p.time)), "{id}");
            }
        }
    }
}
