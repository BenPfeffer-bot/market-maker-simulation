//! The generated wire (header flag `macro`): templated FR/EN
//! items from the day's prints, the game's Brent and risk-off score, and the calendar, so that the
//! news panel never goes quiet.
//!
//! [`generate`] is a pure function of the day, the calendar, the seed and the language. It reruns
//! the seeded driver path of [`ReplaySource`], so nothing is journaled: a replay recomputes the
//! same wire. Items move nothing (what moves is the print or the driver they describe), and each
//! cites only what is out at its time: a preview states the consensus and the prior, never the
//! actual; a driver item, the value at its minute.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

use infl_core::{DriverId, PrintKind, SimTime, YearMonth, rng::stream_seed};
use infl_market::{MarketDataSource, MarketInput, MarketParams, ReadAcross};
use infl_scenario::calendar::{EntryKind, MacroCalendar, Status, day_label};
use infl_scenario::news::{Category, MAX_TEXT, NewsItem};
use infl_scenario::{Scenario, ScheduledPrint};
use serde::{Deserialize, Serialize};

use crate::{ReplayParams, ReplaySource};

/// The language of the generated items. `news.toml` items stay as written (English).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    En,
    Fr,
}

/// The slots each trigger may use. A template of `wire.toml` is `<trigger>.<n>`.
pub const TRIGGERS: &[(&str, &[&str])] = &[
    ("preview", &["label", "month", "consensus", "prior", "mins"]),
    ("preview_event", &["label", "consensus", "prior", "mins"]),
    (
        "result",
        &["label", "month", "actual", "consensus", "prior"],
    ),
    ("result_event", &["label", "actual", "consensus", "prior"]),
    (
        "result_ea",
        &[
            "label",
            "month",
            "actual",
            "consensus",
            "core",
            "core_consensus",
        ],
    ),
    (
        "read_across_up",
        &[
            "label",
            "actual",
            "consensus",
            "ea",
            "shift",
            "ea_consensus",
        ],
    ),
    (
        "read_across_down",
        &[
            "label",
            "actual",
            "consensus",
            "ea",
            "shift",
            "ea_consensus",
        ],
    ),
    ("read_across_flat", &["label", "actual", "consensus", "ea"]),
    ("brent_round_up", &["level"]),
    ("brent_round_down", &["level"]),
    ("brent_jump", &["pct", "level"]),
    ("brent_drop", &["pct", "level"]),
    ("brent_high", &["level"]),
    ("brent_low", &["level"]),
    ("brent_level", &["level", "change"]),
    ("risk_up", &["move", "level"]),
    ("risk_down", &["move", "level"]),
    ("auction", &["country", "title", "time", "details"]),
    ("week_ahead", &["list"]),
];

/// Previews, minutes before a print.
const PREVIEWS_MIN: [i64; 2] = [60, 15];
/// Auction reminders, minutes before the close of bids.
const AUCTION_MIN: i64 = 30;
/// At most one Brent item per this many minutes.
const BRENT_GAP_MIN: i64 = 20;
/// With no item for this many minutes, a Brent level item.
const QUIET_MIN: i64 = 25;
/// Moves are measured over this many minutes.
const MOVE_WINDOW_MIN: i64 = 30;
/// A Brent move this large (percent) over the window makes an item.
const BRENT_MOVE_PCT: f64 = 1.5;
/// A session high or low is announced once Brent is this far (percent) past the last one
/// announced, and not in the first half hour.
const BRENT_EXTREME_PCT: f64 = 0.1;
/// A risk-off move this large (z) over the window makes an item, at most one per window.
const RISK_MOVE_Z: f64 = 0.5;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub id: String,
    pub en: String,
    pub fr: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub en: String,
    pub fr: String,
}

/// `content/wire.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Templates {
    pub templates: Vec<Template>,
    /// By `PrintKind::name`.
    pub labels: BTreeMap<String, Label>,
}

impl Templates {
    /// The templates shipped with the crate; `every_template_has_fr_and_en_under_220_chars` checks
    /// them.
    pub fn shipped() -> Self {
        toml::from_str(include_str!("../content/wire.toml")).expect("content/wire.toml parses")
    }

    fn of(&self, trigger: &str) -> Vec<&Template> {
        let ours = |t: &&Template| t.id.split('.').next() == Some(trigger);
        self.templates.iter().filter(ours).collect()
    }

    fn label(&self, kind: PrintKind, lang: Lang) -> &str {
        let l = &self.labels[kind.name()];
        match lang {
            Lang::En => &l.en,
            Lang::Fr => &l.fr,
        }
    }
}

/// The generated wire of `day` (the scenario with its macro prints, `Inputs::day`), in time order.
/// Callers generate it only with `macro` on.
pub fn generate(day: &Scenario, calendar: &MacroCalendar, seed: u64, lang: Lang) -> Vec<NewsItem> {
    compose(day, calendar, &paths(day, seed), seed, lang)
}

/// The driver paths the session sees: (time, value) of the Brent and the risk-off score.
#[derive(Clone, Debug, Default, PartialEq)]
struct Paths {
    brent: Vec<(SimTime, f64)>,
    risk: Vec<(SimTime, f64)>,
}

fn paths(day: &Scenario, seed: u64) -> Paths {
    let mut src = ReplaySource::new(day, seed, ReplayParams::for_scenario(day));
    let mut out = Paths::default();
    while let Some((t, input)) = src.pop() {
        match input {
            MarketInput::Driver {
                driver: DriverId::Brent,
                value,
            } => out.brent.push((t, value)),
            MarketInput::Driver {
                driver: DriverId::RiskOff,
                value,
            } => out.risk.push((t, value)),
            _ => {}
        }
    }
    out
}

/// What a filler of items needs.
struct Writer<'a> {
    seed: u64,
    lang: Lang,
    tpl: &'a Templates,
    items: Vec<NewsItem>,
}

impl Writer<'_> {
    /// An item of `trigger`, its variant picked by (seed, `key`), slots filled.
    fn push(
        &mut self,
        time: SimTime,
        category: Category,
        importance: u8,
        trigger: &str,
        key: &str,
        slots: &[(&str, String)],
    ) {
        let variants = self.tpl.of(trigger);
        let pick = stream_seed(self.seed, &format!("wire/{key}")) % variants.len() as u64;
        let t = variants[pick as usize];
        let mut text = match self.lang {
            Lang::En => t.en.clone(),
            Lang::Fr => t.fr.clone(),
        };
        for (name, value) in slots {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        self.items.push(NewsItem {
            time,
            category,
            importance,
            text: shorten(&capitalised(&text)),
            status: Status::Synthetic,
            page: None,
            tenors: Vec::new(),
        });
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// At most [`MAX_TEXT`] characters, cut with an ellipsis.
fn shorten(s: &str) -> String {
    if s.chars().count() <= MAX_TEXT {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(MAX_TEXT - 1).collect();
    out.push('…');
    out
}

fn compose(
    day: &Scenario,
    calendar: &MacroCalendar,
    paths: &Paths,
    seed: u64,
    lang: Lang,
) -> Vec<NewsItem> {
    let tpl = Templates::shipped();
    let mut w = Writer {
        seed,
        lang,
        tpl: &tpl,
        items: Vec::new(),
    };
    prints(&mut w, &day.prints);
    calendar_items(&mut w, day, calendar);
    w.items.sort_by_key(|i| i.time);
    drivers(&mut w, day, paths);
    w.items.sort_by_key(|i| i.time);
    w.items
}

/// The category of a print's items.
fn category(kind: PrintKind) -> Category {
    match kind {
        PrintKind::EcbRate | PrintKind::EcbSpeech => Category::CentralBanks,
        PrintKind::EiaCrudeStocks => Category::Energy,
        _ => Category::Inflation,
    }
}

/// Whether a kind's figure refers to a month (not an ECB decision or speech, or EIA stocks).
fn monthly(kind: PrintKind) -> bool {
    !matches!(
        kind,
        PrintKind::EcbRate | PrintKind::EcbSpeech | PrintKind::EiaCrudeStocks
    )
}

/// `x` with `decimals`, a decimal comma in French; `signed` puts a + on a positive number.
fn number(x: f64, decimals: usize, signed: bool, lang: Lang) -> String {
    let s = if signed {
        format!("{x:+.decimals$}")
    } else {
        format!("{x:.decimals$}")
    };
    let s = s.replace('-', "−");
    match lang {
        Lang::En => s,
        Lang::Fr => s.replace('.', ","),
    }
}

fn percent(x: f64, decimals: usize, signed: bool, lang: Lang) -> String {
    let n = number(x, decimals, signed, lang);
    match lang {
        Lang::En => format!("{n}%"),
        Lang::Fr => format!("{n} %"),
    }
}

/// A figure of `kind` in its unit.
fn figure(kind: PrintKind, x: f64, lang: Lang) -> String {
    let d = kind.decimals() as usize;
    match (kind, lang) {
        (PrintKind::PmiCompositeFlash, _) => number(x, d, false, lang),
        (PrintKind::EcbRate, Lang::En) => format!("{} bp", number(x, d, true, lang)),
        (PrintKind::EcbRate, Lang::Fr) => format!("{} pb", number(x, d, true, lang)),
        (PrintKind::EcbSpeech, _) => {
            let words = match lang {
                Lang::En => ["dovish", "neutral", "hawkish"],
                Lang::Fr => ["accommodant", "neutre", "ferme"],
            };
            words[(x.round().clamp(-1.0, 1.0) + 1.0) as usize].to_owned()
        }
        (PrintKind::EiaCrudeStocks, Lang::En) => format!("{} mb", number(x, d, true, lang)),
        (PrintKind::EiaCrudeStocks, Lang::Fr) => format!("{} Mb", number(x, d, true, lang)),
        _ => percent(x, d, false, lang),
    }
}

/// A difference of pp, unsigned.
fn points(x: f64, lang: Lang) -> String {
    let n = number(x.abs(), 1, false, lang);
    match lang {
        Lang::En => format!("{n} pp"),
        Lang::Fr => format!("{n} pt"),
    }
}

fn month(m: YearMonth, lang: Lang) -> String {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const FR: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    let i = (m.month() - 1) as usize;
    match lang {
        Lang::En => EN[i].into(),
        Lang::Fr => FR[i].into(),
    }
}

fn dollars(x: f64, decimals: usize, lang: Lang) -> String {
    let n = number(x, decimals, false, lang);
    match lang {
        Lang::En => format!("${n}"),
        Lang::Fr => format!("{n} $"),
    }
}

/// `THU 5 MAR`, `jeu. 5 mars`.
fn weekday(d: NaiveDate, lang: Lang) -> String {
    const DAYS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
    const MONTHS: [&str; 12] = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ];
    match lang {
        Lang::En => day_label(d),
        Lang::Fr => {
            let wd = DAYS[d.weekday().num_days_from_monday() as usize];
            format!("{wd} {} {}", d.day(), MONTHS[d.month0() as usize])
        }
    }
}

fn clock(t: SimTime) -> String {
    t.to_string()[..5].to_owned()
}

/// Previews at T−60 and T−15, the result at T, and after a national flash its read-across to the
/// EA flash still to come that day. An EA core flash in the same second and month as the headline
/// rides in the headline's items.
fn prints(w: &mut Writer<'_>, prints: &[ScheduledPrint]) {
    let params = MarketParams::default();
    let mut read = ReadAcross::default();
    let core_of = |p: &ScheduledPrint| {
        prints.iter().find(|c| {
            p.print.kind == PrintKind::HicpFlashHeadline
                && c.print.kind == PrintKind::HicpFlashCore
                && (c.time, c.reference_month) == (p.time, p.reference_month)
        })
    };
    let rides = |c: &ScheduledPrint| {
        c.print.kind == PrintKind::HicpFlashCore
            && prints.iter().any(|p| core_of(p).is_some_and(|x| x == c))
    };
    for p in prints {
        read.take(&params, &p.print);
        if rides(p) {
            continue;
        }
        let (lang, kind) = (w.lang, p.print.kind);
        let label = w.tpl.label(kind, lang).to_owned();
        let fig = |x| figure(kind, x, lang);
        let (cat, imp) = (category(kind), p.importance);
        let mut slots = vec![
            ("label", label.clone()),
            ("month", month(p.reference_month, lang)),
            ("consensus", fig(p.print.consensus)),
            ("prior", fig(p.print.prior)),
        ];
        let (preview, result) = if monthly(kind) {
            ("preview", "result")
        } else {
            ("preview_event", "result_event")
        };
        for mins in PREVIEWS_MIN {
            let key = format!("{preview}/{mins}/{}", p.print.id);
            let mut s = slots.clone();
            s.push(("mins", mins.to_string()));
            let imp = if mins > 15 {
                imp.saturating_sub(1).max(1)
            } else {
                imp
            };
            w.push(
                p.time.plus(-mins * SimTime::MINUTE),
                cat,
                imp,
                preview,
                &key,
                &s,
            );
        }
        slots.push(("actual", fig(p.print.actual)));
        let key = format!("{result}/{}", p.print.id);
        match core_of(p) {
            Some(c) => {
                slots.push(("core", fig(c.print.actual)));
                slots.push(("core_consensus", fig(c.print.consensus)));
                w.push(p.time, cat, imp, "result_ea", &key, &slots);
            }
            None => w.push(p.time, cat, imp, result, &key, &slots),
        }
        if !kind.reads_across() {
            continue;
        }
        let Some(ea) = prints.iter().find(|e| {
            e.print.kind == PrintKind::HicpFlashHeadline
                && e.reference_month == p.reference_month
                && e.time > p.time
        }) else {
            continue;
        };
        let shift = read.headline_pp;
        let ea_label = w.tpl.label(PrintKind::HicpFlashHeadline, lang).to_owned();
        let ea_fig = |x| figure(PrintKind::HicpFlashHeadline, x, lang);
        let mut s = vec![
            ("label", label),
            ("actual", fig(p.print.actual)),
            ("consensus", fig(p.print.consensus)),
            ("ea", ea_label),
            ("shift", points(shift, lang)),
            ("ea_consensus", ea_fig(ea.print.consensus)),
        ];
        let trigger = match shift {
            x if x >= 0.05 => "read_across_up",
            x if x <= -0.05 => "read_across_down",
            _ => {
                s.truncate(4);
                "read_across_flat"
            }
        };
        let key = format!("read_across/{}", p.print.id);
        w.push(p.time, cat, imp, trigger, &key, &s);
    }
}

/// Auction reminders at T−30 (lines and sizes as published, never a result) and the week ahead at
/// the open, both as known on the day.
fn calendar_items(w: &mut Writer<'_>, day: &Scenario, calendar: &MacroCalendar) {
    let lang = w.lang;
    for e in calendar.on(day.date) {
        let (EntryKind::Auction, Some(t)) = (e.kind, e.time) else {
            continue;
        };
        let at = t.plus(-AUCTION_MIN * SimTime::MINUTE);
        let e = e.seen(day.date, at);
        let details: Vec<&str> = [&e.instruments, &e.size]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let details = if details.is_empty() {
            String::new()
        } else {
            format!(", {}", details.join(", "))
        };
        let slots = [
            ("country", e.country.clone()),
            ("title", e.title.clone()),
            ("time", clock(t)),
            ("details", details),
        ];
        let key = format!("auction/{}/{}", e.country, e.title);
        w.push(at, Category::Supply, 1, "auction", &key, &slots);
    }
    // In date order, as many as fit.
    let ahead = calendar.week_ahead(day.date).filter(|e| e.importance >= 2);
    let mut list: Vec<String> = Vec::new();
    for e in ahead {
        let item = format!("{} {} {}", weekday(e.date, lang), e.country, e.title);
        let longer = list.iter().map(|s| s.chars().count() + 2).sum::<usize>();
        if longer + item.chars().count() > MAX_TEXT - 40 {
            break;
        }
        list.push(item);
    }
    if !list.is_empty() {
        let slots = [("list", list.join(", "))];
        let open = day.session_start;
        w.push(
            open,
            Category::Colour,
            1,
            "week_ahead",
            "week_ahead",
            &slots,
        );
    }
}

/// A Brent item to write: trigger, importance, slots.
type Pick = (&'static str, u8, Vec<(&'static str, String)>);

/// The value of `path` at `t`: the last tick at or before it.
fn at(path: &[(SimTime, f64)], t: SimTime) -> Option<f64> {
    let n = path.partition_point(|(u, _)| *u <= t);
    n.checked_sub(1).map(|i| path[i].1)
}

/// The Brent and risk-off items, minute by minute over the session: a risk-off move; then, at most
/// one per [`BRENT_GAP_MIN`], a Brent move, a session high or low, a round dollar crossed, or,
/// after [`QUIET_MIN`] without any item, its level.
fn drivers(w: &mut Writer<'_>, day: &Scenario, paths: &Paths) {
    let lang = w.lang;
    let min = SimTime::MINUTE;
    let fixed: Vec<SimTime> = w.items.iter().map(|i| i.time).collect();
    let settle = day
        .prev_settle(DriverId::Brent)
        .or(paths.brent.first().map(|p| p.1));
    let (open, end) = (day.session_start, day.session_end);
    let (mut high, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    // Ticks folded into the extremes so far: the chart shows those between minutes too.
    let mut seen = paths.brent.partition_point(|(u, _)| *u < open);
    // The last high and low announced: a steady climb makes a new high every minute.
    let (mut told_high, mut told_low): (Option<f64>, Option<f64>) = (None, None);
    // The last round dollar crossing announced, the dollar seen at the last minute, and the last
    // crossing seen since an announcement, each (trigger, dollar crossed): told from what was
    // seen, against what was announced.
    let mut told_round: Option<(&str, i64)> = None;
    let mut seen_whole: Option<i64> = None;
    let mut crossed: Option<(&str, i64)> = None;
    let mut last_brent: Option<SimTime> = None;
    let mut last_move: Option<SimTime> = None;
    let mut last_risk: Option<SimTime> = None;
    let mut last_item: Option<SimTime> = None;
    let mut t = open;
    while t <= end {
        let fixed_last = fixed.iter().copied().filter(|f| *f <= t).max();
        last_item = last_item.max(fixed_last);
        let since = |last: Option<SimTime>, mins: i64| last.is_none_or(|l| t.0 - l.0 >= mins * min);
        let back = t.plus(-MOVE_WINDOW_MIN * min);

        if let (Some(z), Some(z0)) = (at(&paths.risk, t), at(&paths.risk, back))
            && (z - z0).abs() >= RISK_MOVE_Z
            && since(last_risk, MOVE_WINDOW_MIN)
            && paths.risk.first().is_some_and(|f| f.0 <= back)
        {
            let trigger = if z > z0 { "risk_up" } else { "risk_down" };
            let slots = [
                (
                    "move",
                    format!("{} z", number((z - z0).abs(), 1, false, lang)),
                ),
                ("level", number(z, 1, true, lang)),
            ];
            let key = format!("risk/{}", t.0);
            w.push(t, Category::Colour, 1, trigger, &key, &slots);
            (last_risk, last_item) = (Some(t), Some(t));
        }

        // Up to the tick before the one read at `t`, which is the candidate itself.
        let upto = paths
            .brent
            .partition_point(|(u, _)| *u <= t)
            .saturating_sub(1);
        for (_, x) in &paths.brent[seen.min(upto)..upto] {
            (high, low) = (high.max(*x), low.min(*x));
        }
        seen = seen.max(upto);
        let Some(b) = at(&paths.brent, t) else {
            t = t.plus(min);
            continue;
        };
        let level = |d| ("level", dollars(b, d, lang));
        let mut pick: Option<Pick> = None;
        if let Some(b0) = at(&paths.brent, back)
            && paths.brent.first().is_some_and(|f| f.0 <= back)
            && last_move.is_none_or(|m| m <= back)
        {
            let pct = 100.0 * (b / b0 - 1.0);
            if pct.abs() >= BRENT_MOVE_PCT {
                let trigger = if pct > 0.0 {
                    "brent_jump"
                } else {
                    "brent_drop"
                };
                let slots = vec![("pct", percent(pct.abs(), 1, false, lang)), level(2)];
                pick = Some((trigger, 2, slots));
            }
        }
        let settled = t.0 - open.0 >= MOVE_WINDOW_MIN * min;
        let past = |x: f64| x * BRENT_EXTREME_PCT / 100.0;
        let beyond_high = told_high.is_none_or(|h| b > h + past(h));
        let beyond_low = told_low.is_none_or(|l| b < l - past(l));
        if pick.is_none() && settled && b > high && beyond_high {
            pick = Some(("brent_high", 2, vec![level(2)]));
        } else if pick.is_none() && settled && b < low && beyond_low {
            pick = Some(("brent_low", 2, vec![level(2)]));
        }
        let whole = b.floor() as i64;
        if let Some(prev) = seen_whole
            && whole != prev
        {
            crossed = Some(match whole > prev {
                true => ("brent_round_up", whole),
                false => ("brent_round_down", whole + 1),
            });
        }
        seen_whole = Some(whole);
        if pick.is_none()
            && crossed != told_round
            && let Some((trigger, mark)) = crossed
        {
            pick = Some((trigger, 1, vec![("level", dollars(mark as f64, 0, lang))]));
        }
        if pick.is_none()
            && since(last_item, QUIET_MIN)
            && let Some(s) = settle
        {
            let change = ("change", percent(100.0 * (b / s - 1.0), 1, true, lang));
            pick = Some(("brent_level", 1, vec![level(2), change]));
        }
        if let Some((trigger, imp, slots)) = pick
            && since(last_brent, BRENT_GAP_MIN)
        {
            let key = format!("brent/{}", t.0);
            w.push(t, Category::Energy, imp, trigger, &key, &slots);
            (last_brent, last_item) = (Some(t), Some(t));
            if matches!(trigger, "brent_jump" | "brent_drop") {
                last_move = Some(t);
            }
            // A round number crossed is not announced again until another is.
            match trigger {
                "brent_round_up" | "brent_round_down" => (told_round, crossed) = (crossed, None),
                "brent_high" => told_high = Some(b),
                "brent_low" => told_low = Some(b),
                _ => {}
            }
        }
        // A high or low counts whether it was announced or not.
        high = high.max(b);
        low = low.min(b);
        t = t.plus(min);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::MacroPrint;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios/2026-03-03")
    }

    fn shipped() -> (Scenario, MacroCalendar) {
        let s = Scenario::load(&dir()).unwrap();
        let c = MacroCalendar::load(&dir()).unwrap();
        (s, c)
    }

    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }

    /// The shipped day with prints of every family: national flashes ahead of the EA flash
    /// (read-across), a PPI, an ECB speech and decision, EIA stocks.
    fn busy() -> (Scenario, MacroCalendar) {
        let (mut s, c) = shipped();
        let month = s.prints[0].reference_month;
        let add = |id: &str, at: &str, kind, actual, consensus, prior, importance| ScheduledPrint {
            time: t(at),
            reference_month: month,
            source: "test".into(),
            print: MacroPrint {
                id: id.into(),
                kind,
                actual,
                consensus,
                prior,
            },
            importance,
            status: infl_scenario::macro_prints::Status::Synthetic,
        };
        s.prints.extend([
            add("de", "08:00", PrintKind::DeHicpFlash, 2.3, 2.1, 2.0, 2),
            add("es", "09:00", PrintKind::EsHicpFlash, 2.4, 2.4, 2.5, 2),
            add("ppi", "11:00", PrintKind::EaPpi, 0.4, 0.2, 0.1, 1),
            add("speech", "13:00", PrintKind::EcbSpeech, 1.0, 0.0, 0.0, 1),
            add("ecb", "14:15", PrintKind::EcbRate, 0.0, -25.0, 0.0, 3),
            add("eia", "16:30", PrintKind::EiaCrudeStocks, 3.1, -1.0, 2.0, 2),
        ]);
        s.prints
            .sort_by_key(|p| (p.time, !p.print.kind.reads_across()));
        (s, c)
    }

    #[test]
    fn the_wire_is_the_same_for_the_same_seed() {
        let (s, c) = busy();
        for lang in [Lang::En, Lang::Fr] {
            let a = generate(&s, &c, 7, lang);
            assert_eq!(a, generate(&s, &c, 7, lang));
            assert_ne!(a, generate(&s, &c, 8, lang), "Brent differs by seed");
        }
        // The two languages say the same things at the same times.
        let times = |l| {
            generate(&s, &c, 7, l)
                .iter()
                .map(|i| i.time)
                .collect::<Vec<_>>()
        };
        assert_eq!(times(Lang::En), times(Lang::Fr));
    }

    /// Each item cites only what is out at its time: the same wire with every print after a cut
    /// given another actual, and every driver tick after it moved, is the same up to the cut.
    #[test]
    fn no_wire_item_cites_what_is_not_out_yet() {
        let (day, c) = busy();
        let paths = paths(&day, 7);
        for cut in [
            "07:59:59", "08:00", "10:59:59", "11:00", "13:30", "16:29", "18:00",
        ] {
            let cut = t(cut);
            let mut other = day.clone();
            for p in other.prints.iter_mut().filter(|p| p.time > cut) {
                p.print.actual += 0.7;
            }
            let moved = |path: &[(SimTime, f64)]| -> Vec<(SimTime, f64)> {
                let f = |(u, v): &(SimTime, f64)| (*u, if *u > cut { v * 1.07 } else { *v });
                path.iter().map(f).collect()
            };
            let other_paths = Paths {
                brent: moved(&paths.brent),
                risk: moved(&paths.risk),
            };
            for lang in [Lang::En, Lang::Fr] {
                let upto = |items: Vec<NewsItem>| -> Vec<NewsItem> {
                    items.into_iter().filter(|i| i.time <= cut).collect()
                };
                let a = upto(compose(&day, &c, &paths, 7, lang));
                let b = upto(compose(&other, &c, &other_paths, 7, lang));
                assert!(!a.is_empty());
                assert_eq!(a, b, "{cut} {lang:?}");
            }
        }
        // A preview of the EA flash states the consensus and never the actual; the result does.
        let wire = compose(&day, &c, &paths, 7, Lang::En);
        let at = |hms: &str| -> Vec<&str> {
            let ours = |i: &&NewsItem| i.time == t(hms) && i.text.contains("EA HICP flash");
            wire.iter().filter(ours).map(|i| i.text.as_str()).collect()
        };
        let (early, late) = (at("10:00"), at("10:45"));
        assert!(early.len() == 1 && late.len() == 1, "{early:?} {late:?}");
        for text in early.iter().chain(&late) {
            assert!(text.contains("1.7%") && !text.contains("1.9%"), "{text}");
            assert!(!text.contains("2.4%"), "{text}");
        }
        assert!(
            at("11:00")
                .iter()
                .any(|i| i.contains("1.9%") && i.contains("2.4%"))
        );
    }

    #[test]
    fn the_wire_has_no_gap_over_30_minutes() {
        let (s, c) = shipped();
        for seed in [1, 2, 3, s.default_seed] {
            for lang in [Lang::En, Lang::Fr] {
                let wire = generate(&s, &c, seed, lang);
                let mut times: Vec<SimTime> = wire
                    .iter()
                    .map(|i| i.time)
                    .filter(|x| (t("07:00")..=t("18:30")).contains(x))
                    .collect();
                times.insert(0, t("07:00"));
                times.push(t("18:30"));
                for w in times.windows(2) {
                    let gap = w[1].0 - w[0].0;
                    assert!(
                        gap <= 30 * SimTime::MINUTE,
                        "seed {seed}: {} → {}",
                        w[0],
                        w[1]
                    );
                }
            }
        }
    }

    #[test]
    fn every_template_has_fr_and_en_under_220_chars() {
        let tpl = Templates::shipped();
        let slots_of = |s: &str| -> BTreeSet<String> {
            s.split('{')
                .skip(1)
                .filter_map(|r| r.split_once('}').map(|(n, _)| n.to_owned()))
                .collect()
        };
        let mut ids = BTreeSet::new();
        for t in &tpl.templates {
            assert!(ids.insert(&t.id), "{} twice", t.id);
            let trigger = t.id.split('.').next().unwrap();
            let Some((_, allowed)) = TRIGGERS.iter().find(|(n, _)| *n == trigger) else {
                panic!("{}: no such trigger", t.id);
            };
            for text in [&t.en, &t.fr] {
                assert!(!text.trim().is_empty(), "{}", t.id);
                assert!(text.chars().count() <= MAX_TEXT, "{}", t.id);
                assert!(!text.chars().any(char::is_control), "{}", t.id);
                for s in slots_of(text) {
                    assert!(allowed.contains(&s.as_str()), "{}: {{{s}}}", t.id);
                }
            }
            assert_eq!(slots_of(&t.en), slots_of(&t.fr), "{}", t.id);
        }
        for (trigger, _) in TRIGGERS {
            assert!(!tpl.of(trigger).is_empty(), "{trigger} has no template");
        }
        for kind in PrintKind::all() {
            let l = &tpl.labels[kind.name()];
            assert!(!l.en.is_empty() && !l.fr.is_empty(), "{kind:?}");
        }
        // Filled, on a busy day, in both languages: within the limit, and every slot filled.
        let (s, c) = busy();
        for lang in [Lang::En, Lang::Fr] {
            for i in generate(&s, &c, 7, lang) {
                assert!(i.text.chars().count() <= MAX_TEXT, "{}", i.text);
                assert!(!i.text.contains('{') && !i.text.contains('}'), "{}", i.text);
                assert_eq!((i.status, &i.page), (Status::Synthetic, &None));
            }
        }
    }

    #[test]
    fn a_busy_day_has_every_kind_of_item() {
        let (s, c) = busy();
        let en = generate(&s, &c, 7, Lang::En);
        let fr = generate(&s, &c, 7, Lang::Fr);
        let has = |w: &[NewsItem], at: &str, word: &str| {
            w.iter().any(|i| i.time == t(at) && i.text.contains(word))
        };
        // German flash 2.3 vs 2.1: the EA flash is seen β_DE·0.2 = 0.374·0.2 = 0.07 pp, so 0.1 pp,
        // above its 1.7% consensus, 1.8%. The Spanish flash in line adds nothing (still 0.1 pp).
        let up = |at: &str| {
            en.iter().any(|i| {
                let x = &i.text;
                i.time == t(at)
                    && x.contains("0.1 pp")
                    && (x.contains("above") || x.contains("lifts"))
            })
        };
        assert!(up("08:00") && up("09:00"), "{en:#?}");
        assert!(has(&en, "08:00", "1.7%"));
        assert!(has(&fr, "08:00", "0,1 pt"));
        assert!(has(&en, "13:00", "hawkish") && has(&fr, "13:00", "ferme"));
        assert!(has(&en, "14:15", "−25 bp") && has(&fr, "14:15", "−25 pb"));
        assert!(has(&en, "16:30", "+3.1 mb"));
        // Auctions 30 min ahead: NL at 10:00, ES at 10:30.
        let nl = ["NL New 10y DSL (DDA)", "10:00", "DSL Jul-36, EUR 6-7bn"];
        assert!(nl.iter().all(|w| has(&en, "09:30", w)));
        assert!(has(&en, "10:00", "ES Letras 6m, 12m"));
        assert!(has(&en, "07:00", "Week ahead") && has(&fr, "07:00", "semaine à venir"));
        assert!(en.iter().any(|i| i.category == Category::Energy));
        assert!(fr.iter().all(|i| !i.text.contains("Brent at")));
    }

    #[test]
    fn figures_are_written_the_way_each_language_writes_them() {
        assert_eq!(figure(PrintKind::HicpFlashHeadline, 1.9, Lang::En), "1.9%");
        assert_eq!(figure(PrintKind::HicpFlashHeadline, 1.9, Lang::Fr), "1,9 %");
        assert_eq!(figure(PrintKind::EaPpi, -0.3, Lang::Fr), "−0,3 %");
        assert_eq!(figure(PrintKind::EcbSpeech, -1.0, Lang::En), "dovish");
        assert_eq!(dollars(81.4, 2, Lang::En), "$81.40");
        assert_eq!(dollars(82.0, 0, Lang::Fr), "82 $");
        assert_eq!(percent(1.25, 1, true, Lang::En), "+1.2%");
        assert_eq!(capitalised("prix à la production"), "Prix à la production");
        let long = "a".repeat(MAX_TEXT + 5);
        assert_eq!(shorten(&long).chars().count(), MAX_TEXT);
    }

    #[test]
    fn a_session_high_counts_the_ticks_between_minutes() {
        // Brent 80.00 every minute, but a tick at 81.00 at open + 40:30 (the chart shows it),
        // then 80.50 from open + 72 (a level item at open + 50, so the 20 min gap is past): under
        // 1.5 % in 30 min and no round dollar crossed at a minute. 80.50 is no session high: the
        // wire must not call it one.
        let (s, _) = shipped();
        let tpl = Templates::shipped();
        let mut w = Writer {
            seed: 1,
            lang: Lang::En,
            tpl: &tpl,
            items: Vec::new(),
        };
        let (open, end) = (s.session_start, s.session_end);
        let n = (end.0 - open.0) / SimTime::MINUTE;
        let mut brent: Vec<(SimTime, f64)> = (0..=n)
            .map(|k| {
                (
                    open.plus(k * SimTime::MINUTE),
                    if k < 72 { 80.0 } else { 80.5 },
                )
            })
            .collect();
        let spike = open.plus(40 * SimTime::MINUTE + 30 * SimTime::SECOND);
        let k = brent.partition_point(|(t, _)| *t < spike);
        brent.insert(k, (spike, 81.0));
        let paths = Paths {
            brent,
            risk: Vec::new(),
        };
        drivers(&mut w, &s, &paths);
        let high = w
            .items
            .iter()
            .filter(|i| i.text.contains("session high") || i.text.contains("high of the day"));
        let high: Vec<_> = high.map(|i| (i.time, i.text.clone())).collect();
        assert!(high.is_empty(), "{high:#?}");
        // A new high on a tick between minutes, still the level at the next one, is told there.
        let mut paths = paths;
        // (Level items at open + 75 and + 100: the gap is past at + 121.)
        let late = open.plus(120 * SimTime::MINUTE + 30 * SimTime::SECOND);
        paths
            .brent
            .retain(|(t, _)| *t <= open.plus(120 * SimTime::MINUTE));
        paths.brent.push((late, 81.2));
        w.items.clear();
        drivers(&mut w, &s, &paths);
        let told = w.items.iter().find(|i| {
            i.text.contains("$81.20")
                && (i.text.contains("session high") || i.text.contains("high of the day"))
        });
        assert!(
            told.is_some_and(|i| i.time == open.plus(121 * SimTime::MINUTE)),
            "{:#?}",
            w.items
        );
    }

    #[test]
    fn a_round_dollar_is_told_from_the_last_level_seen() {
        // Brent 78.80, then 81.20 from open + 40, then 80.40 from open + 50. A level item at open
        // + 25 holds the wire to + 45, where the jump takes the minute; free again at + 65 (20 min
        // gap), the last round dollar crossed is 81, downward. Not 80 upward, as from the 78 the
        // wire last announced.
        let (s, _) = shipped();
        let tpl = Templates::shipped();
        let mut w = Writer {
            seed: 1,
            lang: Lang::En,
            tpl: &tpl,
            items: Vec::new(),
        };
        let (open, end) = (s.session_start, s.session_end);
        let n = (end.0 - open.0) / SimTime::MINUTE;
        let level = |k: i64| match k {
            ..40 => 78.8,
            40..50 => 81.2,
            _ => 80.4,
        };
        let brent = (0..=n)
            .map(|k| (open.plus(k * SimTime::MINUTE), level(k)))
            .collect();
        let paths = Paths {
            brent,
            risk: Vec::new(),
        };
        drivers(&mut w, &s, &paths);
        let told: Vec<_> = w.items.iter().map(|i| (i.time, i.text.as_str())).collect();
        let up = |t: &str| t.contains("$80") && (t.contains("through") || t.contains("above"));
        let down = |t: &str| t.contains("$81") && (t.contains("below") || t.contains("gives up"));
        assert!(!told.iter().any(|(_, t)| up(t)), "{told:#?}");
        let at = open.plus(65 * SimTime::MINUTE);
        assert!(told.iter().any(|(u, t)| *u == at && down(t)), "{told:#?}");
    }

    #[test]
    fn a_round_dollar_is_told_against_the_one_announced() {
        // Brent 78.80, 81.20 from open + 40, 78.80 again from + 50. The jump is told at + 45 (a
        // level item at + 25 holds the wire to then); free again at + 65, the last crossing seen
        // is 79, downward, never announced: told, although the price is back in the 78 dollar
        // the wire started in.
        let (s, _) = shipped();
        let tpl = Templates::shipped();
        let mut w = Writer {
            seed: 1,
            lang: Lang::En,
            tpl: &tpl,
            items: Vec::new(),
        };
        let (open, end) = (s.session_start, s.session_end);
        let n = (end.0 - open.0) / SimTime::MINUTE;
        let level = |k: i64| if (40..50).contains(&k) { 81.2 } else { 78.8 };
        let brent = (0..=n)
            .map(|k| (open.plus(k * SimTime::MINUTE), level(k)))
            .collect();
        let paths = Paths {
            brent,
            risk: Vec::new(),
        };
        drivers(&mut w, &s, &paths);
        let told: Vec<_> = w.items.iter().map(|i| (i.time, i.text.as_str())).collect();
        let down = |t: &str| t.contains("$79") && (t.contains("below") || t.contains("gives up"));
        let at = open.plus(65 * SimTime::MINUTE);
        assert!(told.iter().any(|(u, t)| *u == at && down(t)), "{told:#?}");
    }

    #[test]
    fn a_steady_slide_tells_session_lows_and_a_steady_climb_highs() {
        // Brent a cent a minute from 80.00, down then up: under 1.5 % in 30 min and no round
        // dollar until 79/81 is crossed, so the first item past the settling half hour is a new
        // low (high), then one per 20 min while each is 0.1 % beyond the last told.
        let (s, _) = shipped();
        let tpl = Templates::shipped();
        for (sign, word) in [(-1.0, "low"), (1.0, "high")] {
            let mut w = Writer {
                seed: 1,
                lang: Lang::En,
                tpl: &tpl,
                items: Vec::new(),
            };
            let (open, end) = (s.session_start, s.session_end);
            let n = (end.0 - open.0) / SimTime::MINUTE;
            let brent = (0..=n)
                .map(|k| {
                    (
                        open.plus(k * SimTime::MINUTE),
                        80.0 + sign * 0.01 * k as f64,
                    )
                })
                .collect();
            let paths = Paths {
                brent,
                risk: Vec::new(),
            };
            drivers(&mut w, &s, &paths);
            let (a, b) = (format!("session {word}"), format!("{word} of the day"));
            let told = w.items.iter();
            let told = told.filter(|i| i.text.contains(&a) || i.text.contains(&b));
            let told = told.count();
            assert!(told >= 2, "{word}: {:#?}", w.items);
        }
    }
}
