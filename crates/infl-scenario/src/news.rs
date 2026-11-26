//! News wire of a scenario: short paraphrases of public pages, and synthetic market colour.
//!
//! Optional `news.toml` next to `scenario.toml`. Display only, like the macro calendar: it is
//! not an event source, it is not part of [`Scenario`](crate::Scenario), and neither the sim
//! nor the agents read it. Times are local to the scenario, on its own day.
//!
//! ```toml
//! [[items]]
//! time = "11:00"                    # when the page was public
//! time_status = "stated"            # stated (by the page or its feed) or inferred
//! category = "inflation"            # inflation central_banks energy supply politics colour
//! importance = 3                    # 1 to 3
//! text = "..."                      # ours, never a sentence of the page
//! publisher = "Eurostat"
//! url = "https://..."
//! status = "public"                 # public (the author itself), press, synthetic
//! tenors = ["1y", "2y"]             # optional: the tenors it speaks to
//! ```
//!
//! Colour is synthetic and only colour is: it has no publisher, address or time status.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::path::Path;

use infl_core::{SimTime, Tenor};
use serde::{Deserialize, Serialize};

use crate::ScenarioError;
use crate::calendar::Status;
use crate::link::web_url;

/// Longest text, in characters: an item is a line or two, not an article.
pub const MAX_TEXT: usize = 220;

/// What an item is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Inflation,
    CentralBanks,
    Energy,
    /// Government debt: auctions, syndications, funding plans.
    Supply,
    Politics,
    /// Synthetic market colour.
    Colour,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Self::Inflation,
        Self::CentralBanks,
        Self::Energy,
        Self::Supply,
        Self::Politics,
        Self::Colour,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Inflation => "inflation",
            Self::CentralBanks => "central banks",
            Self::Energy => "energy",
            Self::Supply => "supply",
            Self::Politics => "politics",
            Self::Colour => "colour",
        }
    }
}

/// How the time of an item is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeStatus {
    /// By the page, its metadata or the publisher's release protocol.
    Stated,
    Inferred,
}

/// Where a real item comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub publisher: String,
    /// Accepted by [`web_url`].
    pub url: String,
    pub time_status: TimeStatus,
}

/// One item of the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewsItem {
    pub time: SimTime,
    pub category: Category,
    /// 1 (minor) to 3 (market mover).
    pub importance: u8,
    pub text: String,
    pub status: Status,
    /// `None`: synthetic.
    pub page: Option<Page>,
    pub tenors: Vec<Tenor>,
}

impl NewsItem {
    /// Whether every word of `query` is in the text, the publisher, the category or the
    /// tenors. An empty query matches.
    pub fn matches(&self, query: &str) -> bool {
        let publisher = self.page.as_ref().map_or("synthetic", |p| &p.publisher);
        let mut hay = format!("{} {publisher} {}", self.text, self.category.name());
        for t in &self.tenors {
            hay += &format!(" {t}");
        }
        let hay = hay.to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|w| hay.contains(w))
    }
}

/// The items of a scenario, in time order (the most important first at the same time).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewsWire {
    items: Vec<NewsItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWire {
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItem {
    time: String,
    time_status: Option<TimeStatus>,
    category: Category,
    importance: u8,
    text: String,
    publisher: Option<String>,
    url: Option<String>,
    status: Status,
    #[serde(default)]
    tenors: Vec<String>,
}

impl RawItem {
    fn validate(self, end: SimTime) -> Result<NewsItem, ScenarioError> {
        let name = format!("{} `{}`", self.time, self.text);
        let bad = |why: &str| Err(ScenarioError::News(format!("{name}: {why}")));
        let time = match self.time.parse::<SimTime>() {
            Ok(t) if t.0 >= 0 && t <= end => t,
            Ok(_) => return bad("outside the day, which ends with the session"),
            Err(_) => return bad("bad time"),
        };
        if self.text.trim().is_empty() || self.text.chars().count() > MAX_TEXT {
            return bad("text must have 1 to 220 characters");
        }
        if self.text.chars().any(char::is_control) {
            return bad("text must be one line");
        }
        if !(1..=3).contains(&self.importance) {
            return bad("importance must be 1 to 3");
        }
        let synthetic = self.status == Status::Synthetic;
        if synthetic != (self.category == Category::Colour) {
            return bad("colour is synthetic, and only colour");
        }
        let page = match (self.publisher, self.url, self.time_status) {
            (None, None, None) if synthetic => None,
            _ if synthetic => return bad("a synthetic item has no page"),
            (Some(publisher), Some(url), Some(time_status)) => {
                if publisher.trim().is_empty() {
                    return bad("empty publisher");
                }
                if web_url(&url).is_none() {
                    return bad("url must be a plain http(s) address");
                }
                Some(Page {
                    publisher,
                    url,
                    time_status,
                })
            }
            _ => return bad("publisher, url and time_status are required"),
        };
        let mut tenors = Vec::new();
        for t in &self.tenors {
            match t.parse::<Tenor>() {
                Ok(t) => tenors.push(t),
                Err(_) => return bad("bad tenor"),
            }
        }
        if tenors.windows(2).any(|w| w[0] >= w[1]) {
            return bad("tenors must increase");
        }
        Ok(NewsItem {
            time,
            category: self.category,
            importance: self.importance,
            text: self.text,
            status: self.status,
            page,
            tenors,
        })
    }
}

impl NewsWire {
    /// Parses and validates `news.toml` of a session that ends at `end`.
    pub fn from_toml(text: &str, end: SimTime) -> Result<Self, ScenarioError> {
        let raw: RawWire = toml::from_str(text).map_err(|e| ScenarioError::News(e.to_string()))?;
        let mut items = raw
            .items
            .into_iter()
            .map(|i| i.validate(end))
            .collect::<Result<Vec<_>, _>>()?;
        let mut seen = BTreeSet::new();
        for i in &items {
            if !seen.insert(&i.text) {
                return Err(ScenarioError::News(format!("`{}` appears twice", i.text)));
            }
        }
        items.sort_by_key(|i| (i.time, Reverse(i.importance)));
        Ok(Self { items })
    }

    /// Loads `<dir>/news.toml`; an absent file is an empty wire.
    pub fn load(dir: &Path, end: SimTime) -> Result<Self, ScenarioError> {
        let path = dir.join("news.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::from_toml(&text, end),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ScenarioError::Io {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    /// What is public at `now`, oldest first. The only way to read the wire: nothing comes
    /// out before its time.
    pub fn seen(&self, now: SimTime) -> &[NewsItem] {
        let n = self.items.partition_point(|i| i.time <= now);
        &self.items[..n]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }
    const END: &str = "18:30";

    /// A valid item; `extra` lines override or complete the defaults.
    fn item(extra: &str) -> String {
        let has = |k: &str| {
            extra
                .lines()
                .any(|l| l.split('=').next().is_some_and(|n| n.trim() == k))
        };
        let mut out = String::from("[[items]]\n");
        for (k, v) in [
            ("time", "\"11:00\""),
            ("time_status", "\"stated\""),
            ("category", "\"inflation\""),
            ("importance", "2"),
            ("text", "\"A thing\""),
            ("publisher", "\"Eurostat\""),
            ("url", "\"https://example.org/a\""),
            ("status", "\"public\""),
        ] {
            if !has(k) {
                out += &format!("{k} = {v}\n");
            }
        }
        // A line `key =` removes the default.
        for l in extra.lines().filter(|l| !l.trim().ends_with('=')) {
            out += &format!("{}\n", l.trim());
        }
        out
    }
    const COLOUR: &str =
        "category = \"colour\"\nstatus = \"synthetic\"\npublisher =\nurl =\ntime_status =";

    fn wire(items: &[String]) -> Result<NewsWire, ScenarioError> {
        NewsWire::from_toml(&items.concat(), t(END))
    }

    #[test]
    fn items_are_seen_at_their_time_and_not_before() {
        let w = wire(&[
            item("time = \"11:00:30\"\ntext = \"late\""),
            item("time = \"07:15\"\ntext = \"early\""),
            item("time = \"11:00:30\"\ntext = \"big\"\nimportance = 3"),
            item("time = \"02:30\"\ntext = \"night\""),
        ])
        .unwrap();
        let seen =
            |at: &str| -> Vec<&str> { w.seen(t(at)).iter().map(|i| i.text.as_str()).collect() };
        assert_eq!(seen("02:29:59"), Vec::<&str>::new());
        assert_eq!(seen("07:00"), ["night"]);
        assert_eq!(seen("11:00:29"), ["night", "early"]);
        assert_eq!(seen("11:00:30"), ["night", "early", "big", "late"]);
    }

    #[test]
    fn golden_item() {
        let w = wire(&[item(
            "tenors = [\"1y\", \"2y\"]\ntime_status = \"inferred\"",
        )])
        .unwrap();
        let i = &w.seen(t(END))[0];
        assert_eq!(
            (i.time, i.category, i.importance),
            (t("11:00"), Category::Inflation, 2)
        );
        assert_eq!(i.status, Status::Public);
        let page = i.page.as_ref().unwrap();
        assert_eq!(page.publisher, "Eurostat");
        assert_eq!(page.time_status, TimeStatus::Inferred);
        assert_eq!(
            i.tenors,
            [Tenor::years(1).unwrap(), Tenor::years(2).unwrap()]
        );

        let w = wire(&[item(COLOUR)]).unwrap();
        assert_eq!(w.seen(t(END))[0].page, None);
    }

    #[test]
    fn search_takes_every_word_in_any_order_and_case() {
        let w = wire(&[item("text = \"Core rose to 2.4%\"\ntenors = [\"10y\"]")]).unwrap();
        let i = &w.seen(t(END))[0];
        for q in [
            "",
            "core",
            "ROSE core",
            "eurostat",
            "inflation 10y",
            " 2.4% ",
        ] {
            assert!(i.matches(q), "{q}");
        }
        for q in ["energy", "core fell", "5y"] {
            assert!(!i.matches(q), "{q}");
        }
        let w = wire(&[item(COLOUR)]).unwrap();
        assert!(w.seen(t(END))[0].matches("synthetic colour"));
    }

    #[test]
    fn bad_items_are_refused() {
        for (extra, why) in [
            ("time = \"18:30:01\"", "outside the day"),
            ("time = \"-01:00\"", "time"),
            ("time = \"noon\"", "bad time"),
            ("text = \" \"", "characters"),
            ("text = \"two\\nlines\"", "one line"),
            ("importance = 4", "importance"),
            ("importance = 0", "importance"),
            ("url = \"file:///etc/passwd\"", "http"),
            ("url = \"Eurostat release\"", "http"),
            ("publisher = \"\"", "publisher"),
            ("publisher =", "required"),
            ("url =", "required"),
            ("time_status =", "required"),
            ("category = \"colour\"", "colour is synthetic"),
            ("status = \"synthetic\"", "colour is synthetic"),
            ("category = \"colour\"\nstatus = \"synthetic\"", "no page"),
            ("tenors = [\"ten\"]", "tenor"),
            ("tenors = [\"2y\", \"1y\"]", "increase"),
            ("who = \"me\"", "unknown field"),
            ("category = \"sport\"", "unknown variant"),
        ] {
            let e = wire(&[item(extra)]).unwrap_err().to_string();
            assert!(e.contains(why), "{extra}: {e}");
        }
        let long = format!("text = \"{}\"", "a".repeat(MAX_TEXT + 1));
        assert!(wire(&[item(&long)]).is_err());
        let twice = wire(&[item(""), item("time = \"12:00\"")]).unwrap_err();
        assert!(twice.to_string().contains("twice"));
    }

    #[test]
    fn an_absent_file_is_an_empty_wire() {
        let dir = std::env::temp_dir().join("infl-no-news-here");
        assert_eq!(NewsWire::load(&dir, t(END)).unwrap(), NewsWire::default());
    }

    /// The wire of the day: at least 45 real items in the session, each with its page, nothing
    /// after the close, colour marked, and nothing before its time.
    #[test]
    fn the_wire_of_the_day() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03");
        let wire = NewsWire::load(&dir, t(END)).unwrap();
        let all = wire.seen(t(END));
        let real: Vec<&NewsItem> = all.iter().filter(|i| i.page.is_some()).collect();
        let in_session = real.iter().filter(|i| i.time >= t("07:00")).count();
        assert!(in_session >= 45, "{in_session}");
        assert!(all.iter().all(|i| i.time <= t(END)));
        for i in all {
            assert_eq!(
                i.page.is_none(),
                i.category == Category::Colour,
                "{}",
                i.text
            );
        }
        for c in Category::ALL {
            assert!(all.iter().any(|i| i.category == c), "{c:?}");
        }
        // Figures of the flash, an hour, a second and nothing before they are out.
        let speaks = |at: &str| {
            let figure = |i: &&NewsItem| i.text.contains("1.9%") || i.text.contains("2.4%");
            wire.seen(t(at)).iter().filter(figure).count()
        };
        assert_eq!((speaks("10:00"), speaks("10:59:59")), (0, 0));
        assert_eq!(speaks("11:00:06"), 2);
        for s in (0..=24 * 60).map(|m| SimTime(m * SimTime::MINUTE)) {
            assert!(wire.seen(s).iter().all(|i| i.time <= s));
        }
    }
}
