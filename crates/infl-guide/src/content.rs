//! The player-facing text (French, `content/fr.toml`) and the glossary.
//!
//! Terms are written `[[Cover]]` or `[[Bid / Offer|bid]]` and must have a glossary entry;
//! `{bucket_limit}` and the like are filled from the limits and the programme of the day, so
//! that no figure in a lesson can differ from the code. Every step says what it rests on, see
//! [`Basis`].

use std::collections::BTreeMap;

use infl_core::{Bp8, Instrument, Side, SimTime, Tenor};
use infl_risk::LimitsConfig;
use serde::Deserialize;

use crate::guide::Lesson;
use crate::step::front_threshold;
use crate::tips::Cue;
use crate::view::{Day, DeskView, Target};

/// What a text rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// A market convention with its public source, shown.
    Convention,
    /// Of the simulator; quotes the sentence that documents it, and shows nothing in a lesson.
    Simulator,
    /// What to do; says nothing about the market.
    Method,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepText {
    pub basis: Basis,
    /// The sentence that documents it in the repository.
    #[serde(default)]
    pub quote: String,
    /// Other sentences it needs.
    #[serde(default)]
    pub also: Vec<String>,
    /// Public source of a convention.
    #[serde(default)]
    pub source: String,
    pub text: String,
    pub hint: String,
}

/// A tip: the situation as seen, what a market maker asks first, the trap, and why it holds.
/// What documents it in the repository (`quote`, `also`) is for the tests.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TipText {
    /// A few words, for a list.
    pub title: String,
    pub basis: Basis,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub also: Vec<String>,
    #[serde(default)]
    pub source: String,
    pub situation: String,
    pub reflex: String,
    pub trap: String,
    /// Why it holds on a desk.
    pub why: String,
    /// What the explanation rests on, shown.
    pub why_basis: Basis,
    /// The sentences that document it, for the tests.
    #[serde(default)]
    pub why_quote: Vec<String>,
    /// Public source of a convention.
    #[serde(default)]
    pub why_source: String,
}

/// A tip as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Whisper {
    pub title: String,
    pub situation: String,
    pub reflex: String,
    pub trap: String,
    /// Why it holds on a desk.
    pub why: String,
    /// What that rests on.
    pub grounds: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LessonText {
    pub title: String,
    pub about: String,
}

/// A glossary entry.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub term: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Headword in `CONTEXT.md`, empty for a term that is not there.
    #[serde(default)]
    pub context: String,
    pub text: String,
}

/// All the player-facing text.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Content {
    pub lessons: BTreeMap<String, LessonText>,
    pub steps: BTreeMap<String, StepText>,
    pub tips: BTreeMap<String, TipText>,
    pub glossary: Vec<Entry>,
    /// Lines of the goals.
    pub say: BTreeMap<String, String>,
    /// What the texts of the terminal become on the desk, see [`Content::for_desk`].
    desk: Vec<Swap>,
    /// Words of the panels and buttons of the desk: [`UI`].
    ui: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Swap {
    terminal: String,
    desk: String,
}

/// The keys of [`Content::ui`].
pub const UI: &[&str] = &[
    "card.title",
    "card.situation",
    "card.reflex",
    "card.trap",
    "card.ok",
    "card.never",
    "card.off",
    "card.why",
    "card.convention",
    "card.simulator",
    "card.method",
    "tip.off",
    "tip.never",
    "lesson.title",
    "lesson.none",
    "lesson.list",
    "lesson.begin",
    "lesson.again",
    "lesson.brokers",
    "lesson.macro",
    "lesson.macro_late",
    "lesson.step",
    "lesson.next",
    "lesson.skip",
    "lesson.leave",
    "lesson.hint",
    "lesson.words",
    "said.done",
    "said.already",
    "said.skipped",
    "said.blocked",
    "said.print",
    "said.end",
    "said.missing",
    "said.left",
    "blocked.stopped",
    "blocked.late",
    "blocked.nothing",
    "blocked.over",
    "blocked.off",
    "goals.title",
    "goals.points",
    "goals.well",
    "goals.try",
    "goals.score",
    "goals.later",
    "glossary.title",
    "glossary.find",
    "glossary.none",
    "settings.tab",
    "settings.show",
    "settings.all",
    "settings.serious",
    "settings.off",
    "settings.about",
    "settings.silenced",
    "settings.none",
    "settings.back",
    "maths.example",
    "maths.lessons",
    "maths.calculator",
    "maths.exercises",
    "maths.step",
    "maths.previous",
    "maths.next",
    "maths.first",
    "maths.second",
    "maths.calc_about",
    "maths.calc_none",
    "maths.bid",
    "maths.offer",
    "maths.no_side",
    "maths.buys",
    "maths.sells",
    "maths.at",
    "maths.answer",
    "maths.check",
    "maths.hint",
    "maths.solution",
    "maths.next_exercise",
    "maths.right",
    "maths.right_later",
    "maths.wrong",
    "maths.unreadable",
    "maths.hint_is",
    "maths.solution_is",
    "maths.score",
    "maths.mastered",
    "coach.course",
    "coach.lesson",
    "coach.chapters",
    "coach.option",
    "coach.try",
    "coach.skip_chapter",
    "coach.again",
    "coach.skip_all",
    "coach.sure",
    "coach.yes",
    "coach.no",
    "coach.open",
    "coach.where",
    "coach.where_panel",
    "coach.where_price",
    "coach.where_other",
    "coach.explore",
    "coach.busy",
    "coach.maths",
    "lesson.wait_rfq",
    "lesson.wait_price",
];

impl Content {
    /// The French text shipped with the crate.
    pub fn french() -> Self {
        toml::from_str(include_str!("../content/fr.toml")).expect("valid content, see the tests")
    }

    /// The same for the app, which has panels and buttons instead of the terminal's commands.
    pub fn for_desk() -> Self {
        let mut c = Self::french();
        let swaps = std::mem::take(&mut c.desk);
        let swap = |text: &mut String| {
            for s in &swaps {
                *text = text.replace(&s.terminal, &s.desk);
            }
        };
        for s in c.steps.values_mut() {
            swap(&mut s.text);
            swap(&mut s.hint);
        }
        for t in c.tips.values_mut() {
            swap(&mut t.situation);
            swap(&mut t.reflex);
            swap(&mut t.trap);
            swap(&mut t.why);
        }
        c
    }

    /// A word of the desk, one of [`UI`].
    pub fn ui(&self, key: &str) -> &str {
        &self.ui[key]
    }

    /// The entries where `query` appears, those named by it first; all for an empty one.
    pub fn search(&self, query: &str) -> Vec<&Entry> {
        let query = query.trim().to_lowercase();
        let named = |e: &Entry| {
            let mut names = std::iter::once(&e.term).chain(&e.aliases);
            names.any(|n| n.to_lowercase().contains(&query))
        };
        let (first, rest): (Vec<&Entry>, Vec<&Entry>) =
            self.glossary.iter().partition(|e| named(e));
        let told = rest
            .into_iter()
            .filter(|e| e.text.to_lowercase().contains(&query));
        first.into_iter().chain(told).collect()
    }

    pub fn lesson(&self, l: &Lesson) -> &LessonText {
        &self.lessons[l.id]
    }

    /// Text of a step as shown, with what it rests on.
    pub fn step_text(&self, key: &str, vars: &Vars) -> String {
        let s = &self.steps[key];
        let text = self.rfq_or_wait(plain(&vars.fill(&s.text)));
        match note(s.basis, &s.source) {
            note if note.is_empty() => text,
            note => format!("{text} ({note})"),
        }
    }

    /// A tip on its situation.
    pub fn tip(&self, cue: &Cue, vars: &Vars) -> Whisper {
        let mut vars = vars.clone();
        if let Some(id) = cue.rfq {
            vars.set("rfq", id.to_string());
        }
        match cue.target {
            Some(Target::Outright(instr)) => vars.set("what", instr.to_string()),
            Some(Target::Spread(spread)) => vars.set("what", spread.to_string()),
            None => {}
        }
        let t = &self.tips[cue.tip.id];
        let shown = |text: &str| plain(&vars.fill(text));
        Whisper {
            title: t.title.clone(),
            situation: shown(&t.situation),
            reflex: shown(&t.reflex),
            trap: shown(&t.trap),
            why: shown(&t.why),
            grounds: self.grounds(t),
        }
    }

    /// What the explanation of a tip rests on, as shown.
    fn grounds(&self, t: &TipText) -> String {
        let key = match t.why_basis {
            Basis::Convention => "card.convention",
            Basis::Simulator => "card.simulator",
            Basis::Method => "card.method",
        };
        self.ui(key).replace("{source}", &t.why_source)
    }

    pub fn hint(&self, key: &str, vars: &Vars) -> String {
        self.rfq_or_wait(plain(&vars.fill(&self.steps[key].hint)))
    }

    /// A text about the open RFQ when none is open: the wait for it instead. An example with a
    /// price of the screen when it has none: a word that it waits for one. Never a command for a
    /// ticket or a price that is not there.
    fn rfq_or_wait(&self, filled: String) -> String {
        if filled.contains("{open_rfq}") || filled.contains("{rfq_quote}") {
            return self.ui("lesson.wait_rfq").to_owned();
        }
        if !filled.contains("<prix>") {
            return filled;
        }
        let parts = filled.split('`').enumerate().map(|(n, part)| match n % 2 {
            1 if part.contains("<prix>") => self.ui("lesson.wait_price").to_owned(),
            1 => format!("`{part}`"),
            _ => part.to_owned(),
        });
        parts.collect()
    }

    /// A line of the goals.
    pub fn say(&self, key: &str, vars: &Vars) -> String {
        vars.fill(&self.say[key])
    }

    /// The entry of a term, by its name or an alias, whatever the case.
    pub fn lookup(&self, term: &str) -> Option<&Entry> {
        let term = term.trim().to_lowercase();
        self.glossary.iter().find(|e| {
            let mut names = std::iter::once(&e.term).chain(&e.aliases);
            names.any(|n| n.to_lowercase() == term)
        })
    }

    /// The entries a lesson uses, in order of appearance.
    pub fn lesson_terms(&self, l: &Lesson) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = Vec::new();
        for s in l.steps {
            for e in terms(&self.steps[s.text_key].text) {
                if let Some(e) = self.lookup(e).filter(|e| !out.contains(e)) {
                    out.push(e);
                }
            }
        }
        out
    }
}

/// What a text rests on, as shown: the public source of a convention, nothing for the rest.
fn note(basis: Basis, source: &str) -> String {
    match basis {
        Basis::Convention => format!("convention, source : {source}"),
        Basis::Simulator | Basis::Method => String::new(),
    }
}

/// The terms marked in `text`.
pub fn terms(text: &str) -> Vec<&str> {
    let marks = text.split("[[").skip(1);
    marks
        .filter_map(|m| m.split("]]").next()?.split('|').next())
        .collect()
}

/// `text` without the marks of its terms.
pub fn plain(text: &str) -> String {
    let mut parts = text.split("[[");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (mark, rest) = part.split_once("]]").unwrap_or((part, ""));
        out.push_str(mark.rsplit('|').next().unwrap_or(mark));
        out.push_str(rest);
    }
    out
}

/// What the placeholders of a text stand for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vars(BTreeMap<String, String>);

impl Vars {
    /// The limits and the programme of the day, from `now` on.
    pub fn of(limits: &LimitsConfig, day: &Day, now: SimTime) -> Self {
        let hm = |t: SimTime| t.to_string()[..5].to_owned();
        let times = |ts: Vec<SimTime>| match ts.len() {
            0 => "aucune".to_owned(),
            _ => ts.into_iter().map(hm).collect::<Vec<_>>().join(", "),
        };
        let mut v = Self::default();
        v.set("bucket_limit", amount(limits.bucket_dv01));
        v.set("total_limit", amount(limits.total_dv01));
        v.set("stop_loss", amount(limits.stop_loss));
        v.set("warn", amount(limits.warn_ratio * 100.0));
        v.set("front", amount(front_threshold()));
        v.set("prints", times(day.prints.clone()));
        let opens = day.auctions.iter().map(|(open, _)| *open).collect();
        v.set("auctions", times(opens));
        v.set(
            "next_print",
            times(day.next_print(now).into_iter().collect()),
        );
        let next = day.next_auction(now).map(|(open, _)| open);
        v.set("next_auction", times(next.into_iter().collect()));
        let plan = day.next_platform(now);
        let of = |p: Option<String>| p.unwrap_or_else(|| "aucune".into());
        v.set("invitation", of(plan.map(|p| hm(p.invites))));
        v.set("platform", of(plan.map(|p| p.id.to_string())));
        v.set("line", of(plan.map(|p| p.line.to_string())));
        v.set("open", hm(day.start));
        v.set("close", hm(day.end));
        v
    }

    /// Of the desk as it is: [`Vars::of`] and the prices of the ten years, for the examples of
    /// commands. `{bid10}` `{offer10}` are the touch, `{under10}` a bid an eighth under it,
    /// `{over10}` an offer an eighth over it, `{better10}` a bid an eighth over the best,
    /// `{wide_bid10}` `{wide_offer10}` a two-way a bp wider than the touch on each side.
    /// `{dv_ten}` is the DV01 of ten millions of 10y, EUR/bp, at the PV01 of the open.
    /// `{open_rfq}` is the first RFQ open to the player and `{rfq_quote}` the side of the screen
    /// it is quoted at: the offer when the client buys, the bid when it sells.
    /// `{to_ten}` is the command that brings the 10y position to the first trade's +10 mm,
    /// `{flatten}` the commands that close every line still open, the 10y first (`suite` when
    /// there is nothing to do).
    /// `{bid5s10s}` `{offer5s10s}` are the broker's 5s10s, the others' prices: the row the
    /// lessons point at; `{bidfr10y}` `{offerfr10y}` `{bidfrea10y}` `{offerfrea10y}` the FR
    /// lines' and `{bidDBRI33BE}` (and the like) the bond screens', the player's own included.
    pub fn on(day: &Day, v: &DeskView) -> Self {
        let mut vars = Self::of(&v.limits.cfg, day, v.t);
        let ten = Tenor::years(10).map(Instrument::HicpZc);
        let touch = ten.and_then(|i| v.touch.get(&i).copied());
        let px = |f: fn(Bp8, Bp8) -> i64| {
            touch.map_or("<prix>".into(), |(b, o)| Bp8(f(b, o)).to_string())
        };
        vars.set("bid10", px(|b, _| b.0));
        vars.set("offer10", px(|_, o| o.0));
        vars.set("under10", px(|b, _| b.0 - 1));
        vars.set("over10", px(|_, o| o.0 + 1));
        vars.set("better10", px(|b, _| b.0 + 1));
        vars.set("wide_bid10", px(|b, _| b.0 - 8));
        vars.set("wide_offer10", px(|_, o| o.0 + 8));
        let pv10 = Tenor::years(10).map_or(0.0, |t| v.book.pv01_table().get(t));
        vars.set("dv_ten", amount(10.0 * pv10));
        let close = |what: &str, held: i64| {
            let verb = if held > 0 { "hit" } else { "lift" };
            format!("{verb} {what} {}", held.abs())
        };
        let held = ten.map_or(0, |i| v.book.position(i));
        let to_ten = match held.cmp(&10) {
            std::cmp::Ordering::Equal => "suite".to_owned(),
            _ => close("10y", held - 10),
        };
        vars.set("to_ten", to_ten);
        let mut open = v.book.positions();
        open.sort_by_key(|(i, _)| Some(*i) != ten);
        let swaps = open.into_iter().map(|(i, mm)| close(&i.to_string(), mm));
        let bonds = v.bonds_held.values().filter(|(_, face)| *face != 0);
        let bonds = bonds.map(|(code, face)| close(code, *face));
        let all: Vec<String> = swaps.chain(bonds).map(|c| format!("`{c}`")).collect();
        let flatten = if all.is_empty() {
            "`suite`".to_owned()
        } else {
            all.join(", puis ")
        };
        vars.set("flatten", flatten);
        let spread = "5s10s".parse::<infl_core::SpreadId>().ok();
        let spread = spread.and_then(|s| v.spreads.get(&s).copied());
        let spread_px =
            |f: fn((Bp8, Bp8)) -> Bp8| spread.map_or("<prix>".into(), |t| f(t).to_string());
        vars.set("bid5s10s", spread_px(|(b, _)| b));
        vars.set("offer5s10s", spread_px(|(_, o)| o));
        let fly = "5s10s30s".parse::<infl_core::FlyId>().ok();
        let fly = fly.and_then(|f| v.flies.get(&f).copied());
        let fly_px = |f: fn((Bp8, Bp8)) -> Bp8| fly.map_or("<prix>".into(), |t| f(t).to_string());
        vars.set("bid5s10s30s", fly_px(|(b, _)| b));
        vars.set("offer5s10s30s", fly_px(|(_, o)| o));
        // The FR lines and the linker the linkers chapter trades: the rows it points at.
        let touch = |t: Option<(Bp8, Bp8)>, f: fn((Bp8, Bp8)) -> Bp8| {
            t.map_or("<prix>".into(), |t| f(t).to_string())
        };
        for line in ["fr10y", "frea10y"] {
            let t = line
                .parse::<Instrument>()
                .ok()
                .and_then(|i| v.fr.get(&i).copied());
            vars.set(&format!("bid{line}"), touch(t, |(b, _)| b));
            vars.set(&format!("offer{line}"), touch(t, |(_, o)| o));
        }
        for line in ["DBRI33", "DBRI33BE"] {
            let t = v.bonds.get(line).copied();
            vars.set(&format!("bid{line}"), touch(t, |(b, _)| b));
            vars.set(&format!("offer{line}"), touch(t, |(_, o)| o));
        }
        // Only an RFQ that is there, with a price to quote it at: else the texts say to wait.
        let rfq = v.rfqs.first().and_then(|r| {
            let (bid, offer) = v.touch.get(&r.instr)?;
            Some((r.id, if r.side == Side::Sell { *offer } else { *bid }))
        });
        if let Some((id, quote)) = rfq {
            vars.set("open_rfq", id.to_string());
            vars.set("rfq_quote", quote.to_string());
        }
        vars
    }

    /// A situation to fill texts with when they are checked: the ten years at 208.875 / 209.125,
    /// the RFQ 12 open on it, the platform 2 on the 10y.
    pub fn example() -> Self {
        let mut v = Self::default();
        for (name, value) in [
            ("bid10", "208.875"),
            ("offer10", "209.125"),
            ("under10", "208.750"),
            ("over10", "209.250"),
            ("better10", "209.000"),
            ("wide_bid10", "207.875"),
            ("wide_offer10", "210.250"),
            ("dv_ten", "9 200"),
            ("to_ten", "lift 10y 10"),
            ("flatten", "`hit 10y 10`"),
            ("open_rfq", "12"),
            ("rfq_quote", "209.125"),
            ("bid5s10s", "0.750"),
            ("offer5s10s", "2.875"),
            ("bid5s10s30s", "-4.000"),
            ("offer5s10s30s", "-3.000"),
            ("bidfr10y", "197.375"),
            ("offerfr10y", "198.750"),
            ("bidfrea10y", "-12.500"),
            ("offerfrea10y", "-12.125"),
            ("bidDBRI33", "99.000"),
            ("offerDBRI33", "97.000"),
            ("bidDBRI33BE", "173.500"),
            ("offerDBRI33BE", "175.250"),
            ("rfq", "12"),
            ("what", "10y"),
            ("platform", "2"),
            ("line", "10y"),
        ] {
            v.set(name, value);
        }
        v
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.0.insert(name.to_owned(), value.into());
    }

    pub fn fill(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (name, value) in &self.0 {
            out = out.replace(&format!("{{{name}}}"), value);
        }
        out
    }
}

/// A whole number in French: `150 000`.
pub fn amount(x: f64) -> String {
    let digits = format!("{:.0}", x.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    let sign = if x < 0.0 && digits != "0" { "-" } else { "" };
    format!("{sign}{out}")
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use infl_core::{Command, Instrument};
    use infl_risk::LimitsConfig;

    use super::*;
    use crate::lessons::LESSONS;
    use crate::testkit::{Desk, at, day, y};
    use crate::tips::TIPS;

    const CONTEXT: &str = include_str!("../../../CONTEXT.md");
    const ASSUMPTIONS: &str = include_str!("../../../reference/assumptions.md");
    const FORWARDS: &str = include_str!("../../infl-curves/src/forwards.rs");
    const PARAMS: &str = include_str!("../../infl-market/src/params.rs");
    const PLAN: &str = include_str!("../../../PLAN.md");
    const BROKERS: &str = include_str!("../../../reference/broker_protocol.md");
    const ZCIS: &str = include_str!("../../infl-pricing/src/zcis.rs");
    const SOURCES: &str = include_str!("../../../scenarios/2026-03-03/SOURCES.md");

    fn flat(text: &str) -> String {
        let words = text.replace("//!", " ").replace("///", " ");
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Every lesson: those of the guide, then those of the tutorial only.
    fn lessons() -> impl Iterator<Item = &'static Lesson> {
        LESSONS.iter().chain(crate::course::own_lessons())
    }

    fn keys() -> Vec<&'static str> {
        lessons()
            .flat_map(|l| l.steps.iter().map(|s| s.text_key))
            .collect()
    }

    /// Every player-facing text of the lessons and of the tips, with its key.
    fn texts(c: &Content) -> Vec<(&str, &str)> {
        let steps = c.steps.iter();
        let steps = steps.flat_map(|(key, s)| [(key.as_str(), &*s.text), (key, &*s.hint)]);
        let tips = c.tips.iter();
        let tips = tips.flat_map(|(key, t)| {
            let texts = [&t.title, &t.situation, &t.reflex, &t.trap, &t.why];
            texts.map(|text| (key.as_str(), text.as_str()))
        });
        steps.chain(tips).collect()
    }

    /// What every text rests on: key, basis, quotes, source.
    fn grounds(c: &Content) -> Vec<(&str, Basis, Vec<&str>, &str)> {
        fn quotes<'a>(quote: &'a str, also: &'a [String]) -> Vec<&'a str> {
            let all = std::iter::once(quote).chain(also.iter().map(String::as_str));
            all.filter(|q| !q.is_empty()).collect()
        }
        let steps = c.steps.iter();
        let steps = steps.map(|(k, s)| (&**k, s.basis, quotes(&s.quote, &s.also), &*s.source));
        let tips = c.tips.iter();
        let tips = tips.map(|(k, t)| (&**k, t.basis, quotes(&t.quote, &t.also), &*t.source));
        steps.chain(tips).collect()
    }

    #[test]
    fn the_examples_of_orders_are_priced_off_the_ten_years() {
        // The testkit's touch is 209 / 210 on every tenor.
        let desk = Desk::new();
        let v = Vars::on(&day(), &desk.view());
        let filled = v.fill("{under10} {bid10} {better10} {offer10} {over10}");
        assert_eq!(filled, "208.875 209.000 209.125 210.000 210.125");
        assert_eq!(v.fill("{wide_bid10}/{wide_offer10}"), "208.000/211.000");
        // The testkit's PV01 is 100 EUR/bp per mm and per year: 10y × 100 = 1 000 per mm, so
        // ten millions are worth 10 × 1 000 = 10 000 EUR/bp.
        assert_eq!(v.fill("{dv_ten}"), "10 000");
        // The broker's 5s10s, not what the outrights imply.
        let mut desk = desk;
        let five_ten = "5s10s".parse().unwrap();
        desk.spreads.insert(five_ten, (Bp8(4), Bp8(20)));
        let v = Vars::on(&day(), &desk.view());
        assert_eq!(v.fill("{bid5s10s}/{offer5s10s}"), "0.500/2.500");
    }

    /// The first trade wants the 10y line at +10 exactly: the hint gives the command that gets
    /// there from the position held, a lift when some is missing, a hit when there is too much.
    #[test]
    fn the_first_trade_hint_brings_the_10y_to_ten() {
        let c = Content::for_desk();
        let hint = |d: &Desk| c.hint("premiers.acheter", &Vars::on(&day(), &d.view()));
        let mut d = Desk::new();
        assert!(hint(&d).contains("`lift 10y 10`"), "{}", hint(&d));
        d.take(y(10), Side::Buy, 6);
        assert!(hint(&d).contains("`lift 10y 4`"), "{}", hint(&d));
        d.take(y(10), Side::Buy, 9);
        assert!(hint(&d).contains("`hit 10y 5`"), "{}", hint(&d));
    }

    /// Selling the 10y back leaves the player flat only if nothing else is held: the hint of the
    /// way out names every line still open and the command that closes it.
    #[test]
    fn the_way_out_hint_names_every_open_line() {
        let c = Content::for_desk();
        let hint = |d: &Desk| c.hint("premiers.sortir", &Vars::on(&day(), &d.view()));
        let mut d = Desk::new();
        d.take(y(10), Side::Buy, 10);
        assert!(hint(&d).contains("`hit 10y 10`"), "{}", hint(&d));
        d.take(y(5), Side::Buy, 10);
        d.take(y(2), Side::Sell, 3);
        let both = hint(&d);
        for part in ["`hit 10y 10`", "`hit 5y 10`", "`lift 2y 3`"] {
            assert!(both.contains(part), "{part}: {both}");
        }
        d.take(y(10), Side::Sell, 10);
        let rest = hint(&d);
        assert!(
            rest.contains("`hit 5y 10`") && !rest.contains("10y"),
            "{rest}"
        );
    }

    #[test]
    fn without_an_open_rfq_the_quote_step_says_to_wait() {
        let desk = Desk::new();
        let v = Vars::on(&day(), &desk.view());
        let c = Content::for_desk();
        let text = c.step_text("rfq.coter", &v) + " " + &c.hint("rfq.coter", &v);
        for no in ["q 12", "pass 12", "<prix>"] {
            assert!(!text.contains(no), "{text}");
        }
        assert!(text.contains(c.ui("lesson.wait_rfq")), "{text}");
    }

    #[test]
    fn without_a_price_on_the_screen_an_example_says_to_wait() {
        let mut desk = Desk::new();
        desk.touch.clear();
        let v = Vars::on(&day(), &desk.view());
        let c = Content::for_desk();
        let text = c.step_text("flash.revenir", &v) + " " + &c.hint("flash.revenir", &v);
        assert!(!text.contains("<prix>"), "{text}");
        assert!(text.contains(c.ui("lesson.wait_price")), "{text}");
        // Only the example waits: the lesson is still told.
        assert!(text.contains("Reviens dans le marché"), "{text}");
    }

    /// The limits and the day of the tests, on [`Vars::example`]'s market.
    fn vars() -> Vars {
        let mut v = Vars::of(&LimitsConfig::default(), &day(), at(9, 0));
        let example = Vars::example();
        for (name, value) in &example.0 {
            if !v.0.contains_key(name) {
                v.set(name, value.clone());
            }
        }
        v
    }

    /// What is between backticks in `text`.
    fn commands(text: &str) -> Vec<&str> {
        text.split('`').skip(1).step_by(2).collect()
    }

    /// `text` without what is between backticks.
    fn prose(text: &str) -> String {
        text.split('`').step_by(2).collect()
    }

    #[test]
    fn a_quarter_of_a_point_says_which_point() {
        // A quarter of a percentage point is 25 bp; the ticks the lessons mean are a quarter of a bp.
        for (key, s) in &Content::french().steps {
            for text in [&s.text, &s.hint] {
                for (at, _) in text.match_indices("quart de point") {
                    let rest = &text[at + "quart de point".len()..];
                    assert!(rest.starts_with(" de base"), "{key}: {text}");
                }
            }
        }
    }

    #[test]
    fn every_step_has_its_text_and_every_text_its_step() {
        let c = Content::french();
        let used: BTreeSet<&str> = keys().into_iter().collect();
        assert_eq!(used.len(), keys().len(), "a key used twice");
        let written: BTreeSet<&str> = c.steps.keys().map(String::as_str).collect();
        assert_eq!(used, written);
        for key in used {
            assert!(!c.steps[key].text.trim().is_empty(), "{key}");
            assert!(!c.steps[key].hint.trim().is_empty(), "{key}");
        }
        let titled: BTreeSet<&str> = c.lessons.keys().map(String::as_str).collect();
        let lessons: BTreeSet<&str> = lessons().map(|l| l.id).collect();
        assert_eq!(titled, lessons);
    }

    /// The lesson of spec §6, in its order, told on the desk without a command of the terminal.
    #[test]
    fn every_macro_step_has_its_text() {
        let c = Content::for_desk();
        let lesson = crate::lesson_named("macro").unwrap();
        assert_eq!(c.lesson(lesson).title, "Un chiffre macro et le marché");
        let ids: Vec<&str> = lesson.steps.iter().map(|s| s.id).collect();
        let spec = [
            "macro.carte",
            "macro.fil",
            "macro.couper",
            "macro.sortie",
            "macro.lire",
            "macro.read_across",
            "macro.debrief",
        ];
        assert_eq!(ids, spec);
        let couper = lesson.steps.iter().find(|s| s.id == "macro.couper");
        assert!(
            couper.is_some_and(|s| s.before_print && s.waits_for == crate::step::Waits::FlatFront)
        );
        for s in lesson.steps {
            for shown in [
                c.step_text(s.text_key, &vars()),
                c.hint(s.text_key, &vars()),
            ] {
                assert!(!shown.trim().is_empty(), "{}", s.id);
                assert!(!shown.contains(['{', '[']), "{shown}");
                assert!(
                    !shown.contains("until") && !shown.contains("`r`"),
                    "{shown}"
                );
            }
        }
    }

    /// A convention quotes its source as documented in the code or the scenario, a
    /// simplification quotes the document that states it: if either changes, this fails.
    #[test]
    fn every_statement_rests_on_something_written() {
        let conventions = flat(&[ZCIS, FORWARDS, SOURCES].join(" "));
        let simulator = flat(&[ASSUMPTIONS, CONTEXT, BROKERS, PLAN, PARAMS].join(" "));
        for (key, basis, quotes, source) in grounds(&Content::french()) {
            let (within, what) = match basis {
                Basis::Convention => (&conventions, "convention"),
                Basis::Simulator => (&simulator, "simplification"),
                Basis::Method => {
                    assert!(quotes.is_empty() && source.is_empty(), "{key}");
                    continue;
                }
            };
            assert!(!quotes.is_empty(), "{key}: a {what} with no quote");
            for quote in quotes {
                assert!(quote.len() >= 15, "{key}: {quote}");
                assert!(within.contains(&flat(quote)), "{key}: {quote}");
            }
            assert_eq!(basis == Basis::Convention, !source.is_empty(), "{key}");
            if basis == Basis::Convention {
                assert!(conventions.contains(source), "{key}: {source}");
            }
        }
    }

    #[test]
    fn the_player_is_told_what_a_statement_rests_on() {
        let c = Content::french();
        for (key, s) in &c.steps {
            let shown = c.step_text(key, &vars());
            for word in ["simplification", "simulateur)"] {
                assert!(!shown.contains(word), "{key}: {shown}");
            }
            match s.basis {
                Basis::Convention => assert!(shown.contains(&s.source), "{key}"),
                // Its words and nothing after them.
                _ => assert!(
                    !shown.ends_with(')') || s.text.trim().ends_with(')'),
                    "{key}"
                ),
            }
        }
    }

    #[test]
    fn no_figure_in_a_lesson_is_typed_by_hand() {
        for (key, text) in texts(&Content::french()) {
            for word in prose(text).split(|c: char| !c.is_alphanumeric()) {
                let digits = word.chars().any(|c| c.is_ascii_digit());
                let tenor = word.ends_with('y') || word.ends_with('s');
                assert!(!digits || tenor || word == "DV01", "{key}: `{word}`");
            }
        }
    }

    #[test]
    fn every_command_shown_is_one() {
        // Those of the terminal, not of the sim.
        let runner = [
            "s",
            "r",
            "rfqs",
            "orders",
            "end",
            "lecons",
            "suite",
            "passer",
            "objectifs",
            "arreter",
            "help",
        ];
        for (key, text) in texts(&Content::french()) {
            assert_eq!(text.matches('`').count() % 2, 0, "{key}");
            // As filled on a situation.
            let text = vars().fill(text);
            for cmd in commands(&text) {
                let first = cmd.split_whitespace().next().unwrap();
                let known = runner.contains(&cmd)
                    || DESK.contains(&cmd)
                    || ["w", "until", "glossaire", "lecon"].contains(&first)
                    || cmd.parse::<Command>().is_ok();
                assert!(known, "{key}: `{cmd}`");
            }
        }
    }

    /// Of the desk only, not of the market: `x10` and the like are paces.
    const DESK: [&str; 17] = [
        "pause", "go", "ack", "help", "mute", "unmute", "voice fr", "voice en", "debrief", "desk",
        "x1", "x10", "x60", "x5", "x20", "x30", "x2",
    ];

    /// Names of panels and states of the desk, written as the desk writes them.
    const DESK_WORDS: [&str; 22] = [
        "RUNS", "LIVE", "PAUSED", "BROKER", "GRID", "BLOTTER", "CHAT", "SPREADS", "FWD", "MATRIX",
        "AUCTIONS", "BROKERS", "BOOK", "ACTIVITY", "MACRO", "NEWS", "BRENT", "SHEETS", "BONDS",
        "MATHS", "GUIDE", "SQUAWK",
    ];

    /// Of the terminal only.
    const TERMINAL: [&str; 11] = [
        "s",
        "r",
        "rfqs",
        "orders",
        "end",
        "lecons",
        "suite",
        "passer",
        "objectifs",
        "arreter",
        "n",
    ];

    #[test]
    fn the_desk_is_told_no_command_of_the_terminal() {
        let c = Content::for_desk();
        for (key, text) in texts(&c) {
            assert!(!text.contains("Entrée"), "{key}: {text}");
            assert_eq!(text.matches('`').count() % 2, 0, "{key}");
            for cmd in commands(&Vars::example().fill(text)) {
                let first = cmd.split_whitespace().next().unwrap();
                let there = !TERMINAL.contains(&cmd)
                    && !["w", "until", "glossaire", "lecon"].contains(&first);
                assert!(there, "{key}: `{cmd}`");
            }
            for word in prose(text).split(|c: char| !c.is_alphanumeric()) {
                let digits = word.chars().any(|c| c.is_ascii_digit());
                let tenor = word.ends_with('y') || word.ends_with('s');
                assert!(!digits || tenor || word == "DV01", "{key}: `{word}`");
            }
        }
    }

    /// A text of the terminal that changed leaves its swap behind.
    #[test]
    fn every_swap_is_of_a_text() {
        let c = Content::french();
        for s in &c.desk {
            let used = texts(&c).iter().any(|(_, text)| text.contains(&s.terminal));
            assert!(used, "{}", s.terminal);
        }
    }

    #[test]
    fn the_desk_has_all_its_words_and_no_other() {
        let c = Content::for_desk();
        let written: BTreeSet<&str> = c.ui.keys().map(String::as_str).collect();
        assert_eq!(written, UI.iter().copied().collect());
        assert!(c.ui.values().all(|t| !t.trim().is_empty()));
    }

    #[test]
    fn the_glossary_is_searched_by_name_then_by_text() {
        let c = Content::for_desk();
        let terms = |q: &str| -> Vec<&str> { c.search(q).iter().map(|e| &*e.term).collect() };
        assert_eq!(terms("").len(), c.glossary.len());
        assert_eq!(terms("  COVER ")[0], "Cover");
        assert_eq!(terms("hod"), ["Head of desk"], "an alias");
        assert!(terms("zzz").is_empty());
        // Told in a text only.
        let gelés = terms("gelés");
        assert!(gelés.contains(&"Auction"), "{gelés:?}");
    }

    fn whisper(c: &Content, id: &str) -> Whisper {
        let cue = Cue {
            tip: crate::tips::tip_named(id).unwrap(),
            rfq: Some(12),
            target: Some(Target::Outright(
                "10y".parse().map(Instrument::HicpZc).unwrap(),
            )),
        };
        c.tip(&cue, &vars())
    }

    /// The player reads why, never what the repository says (decision of 2026-11-25).
    #[test]
    fn a_tip_says_why_it_holds_on_a_desk_and_quotes_no_document() {
        for c in [Content::french(), Content::for_desk()] {
            for (key, t) in &c.tips {
                let w = whisper(&c, key);
                assert_eq!(w.why, t.why, "{key}");
                let shown = [
                    &w.title,
                    &w.situation,
                    &w.reflex,
                    &w.trap,
                    &w.why,
                    &w.grounds,
                ];
                let shown = shown.map(String::as_str).join(" ");
                for quote in std::iter::once(&t.quote).chain(&t.also) {
                    assert!(quote.is_empty() || !shown.contains(quote.as_str()), "{key}");
                }
                for word in ["simplification", "document", "assumptions", "«"] {
                    assert!(!shown.contains(word), "{key}: {word}");
                }
                assert!(!w.why.contains("simulateur"), "{key}");
            }
        }
    }

    #[test]
    fn the_why_of_a_tip_is_one_or_two_sentences() {
        for (key, t) in &Content::french().tips {
            let ends = (prose(&t.why) + " ").matches(". ").count();
            assert!((1..=2).contains(&ends) && t.why.ends_with('.'), "{key}");
            assert!((60..=300).contains(&t.why.chars().count()), "{key}");
            assert!(
                ![&t.situation, &t.reflex, &t.trap].contains(&&t.why),
                "{key}"
            );
        }
    }

    /// The player is told what an explanation rests on: a convention and its public source, a
    /// figure of the simulator, or the opinion of the desk, never by the word simplification.
    #[test]
    fn an_explanation_says_what_it_rests_on() {
        let conventions = flat(&[ZCIS, FORWARDS, SOURCES].join(" "));
        let simulator = flat(&[ASSUMPTIONS, CONTEXT, BROKERS, PLAN, PARAMS].join(" "));
        let c = Content::for_desk();
        let mut seen = BTreeSet::new();
        for (key, t) in &c.tips {
            let w = whisper(&c, key);
            seen.insert(format!("{:?}", t.why_basis));
            let within = match t.why_basis {
                Basis::Convention => &conventions,
                _ => &simulator,
            };
            for quote in &t.why_quote {
                assert!(
                    quote.len() >= 15 && within.contains(&flat(quote)),
                    "{key}: {quote}"
                );
            }
            let quoted = !t.why_quote.is_empty();
            let sourced = !t.why_source.is_empty();
            match t.why_basis {
                Basis::Convention => {
                    assert!(quoted && conventions.contains(&t.why_source), "{key}");
                    assert!(
                        sourced && w.grounds.contains(&t.why_source),
                        "{key}: {}",
                        w.grounds
                    );
                }
                Basis::Simulator => assert!(quoted && !sourced, "{key}"),
                Basis::Method => assert!(!quoted && !sourced, "{key}"),
            }
            let label = match t.why_basis {
                Basis::Convention => "Convention",
                Basis::Simulator => "Chiffre du simulateur",
                Basis::Method => "Méthode",
            };
            assert!(w.grounds.starts_with(label), "{key}: {}", w.grounds);
            assert!(!w.grounds.contains("simplification"), "{key}");
        }
        assert_eq!(seen.len(), 3, "{seen:?}");
        let isda = whisper(&c, "rfq.courte").grounds;
        assert!(isda.contains("ISDA 2008 Inflation Derivatives Definitions"));
    }

    #[test]
    fn every_tip_has_its_text_and_every_text_its_tip() {
        let c = Content::french();
        let written: BTreeSet<&str> = c.tips.keys().map(String::as_str).collect();
        let used: BTreeSet<&str> = TIPS.iter().map(|t| t.id).collect();
        assert_eq!(used, written);
    }

    /// A tip that comes to a long and to a short alike tells neither what to trade, or both.
    #[test]
    fn a_tip_suits_a_long_and_a_short() {
        for (key, t) in &Content::french().tips {
            let text = [&*t.situation, &*t.reflex, &*t.trap, &*t.why]
                .join(" ")
                .to_lowercase();
            let says = |words: &[&str]| {
                let mut all = text.split(|c: char| !c.is_alphabetic());
                all.any(|w| words.contains(&w))
            };
            let long = says(&["vends", "vendre", "sell", "yours", "hit"]);
            let short = says(&["achète", "acheter", "buy", "mine", "lift"]);
            assert_eq!(long, short, "{key}");
            // The side of the position the sentence is for.
            assert_eq!(says(&["long"]), says(&["court"]), "{key}");
        }
    }

    /// The tip comes up to two minutes before the print, the dealers leave in the last one.
    #[test]
    fn the_dealers_are_not_said_gone_before_they_are() {
        let t = &Content::french().tips["chiffre.ordres"];
        assert!(
            t.situation.contains("dans la dernière minute"),
            "{}",
            t.situation
        );
    }

    /// Two to four short sentences in all, one of them a situation, a reflex and a trap each.
    #[test]
    fn a_tip_is_short() {
        for (key, t) in &Content::french().tips {
            let ends = |text: &str| {
                let text = prose(text) + " ";
                [". ", "? ", "! "]
                    .map(|e| text.matches(e).count())
                    .iter()
                    .sum::<usize>()
            };
            let parts = [&t.situation, &t.reflex, &t.trap].map(|p| ends(p));
            assert!(parts.iter().all(|n| *n >= 1), "{key}: {parts:?}");
            assert!(parts.iter().sum::<usize>() <= 4, "{key}: {parts:?}");
            assert!((4..=40).contains(&t.title.chars().count()), "{key}");
            let length = [&t.situation, &t.reflex, &t.trap].map(|p| p.chars().count());
            assert!(length.iter().sum::<usize>() <= 480, "{key}: {length:?}");
        }
    }

    #[test]
    fn every_placeholder_is_filled() {
        let c = Content::french();
        for key in keys() {
            for shown in [c.step_text(key, &vars()), c.hint(key, &vars())] {
                assert!(!shown.contains(['{', '}', '[', ']']), "{key}: {shown}");
            }
        }
    }

    #[test]
    fn figures_are_those_of_the_limits_and_of_the_day() {
        let v = vars();
        assert_eq!(v.fill("{bucket_limit}"), "150 000");
        assert_eq!(v.fill("{total_limit}"), "300 000");
        assert_eq!(v.fill("{stop_loss}"), "500 000");
        assert_eq!(v.fill("{warn}"), "80");
        assert_eq!(v.fill("{front}"), "15 000");
        assert_eq!(v.fill("{prints}"), "11:00");
        assert_eq!(v.fill("{auctions}"), "08:45, 14:00");
        assert_eq!(v.fill("{close}"), "18:30");
        assert_eq!(v.fill("{next_print}"), "11:00");
        assert_eq!(v.fill("{next_auction}"), "14:00");
        assert_eq!(v.fill("{platform} {line} {invitation}"), "2 10y 13:55");
        let tight = LimitsConfig {
            bucket_dv01: 20_000.0,
            ..LimitsConfig::default()
        };
        let mut none = day();
        none.prints.clear();
        let v = Vars::of(&tight, &none, at(15, 0));
        assert_eq!(v.fill("{bucket_limit}"), "20 000");
        assert_eq!(v.fill("{prints}"), "aucune");
        assert_eq!(v.fill("{next_auction}"), "aucune");
        assert_eq!(v.fill("{platform}"), "aucune");
    }

    #[test]
    fn every_term_used_has_an_entry() {
        let c = Content::french();
        for (key, text) in texts(&c) {
            for term in terms(text) {
                assert!(c.lookup(term).is_some(), "{key}: no entry for `{term}`");
            }
            // Acronyms too, marked or not.
            for word in prose(text).split(|c: char| !c.is_alphanumeric()) {
                let upper = word.chars().filter(char::is_ascii_uppercase).count();
                if upper >= 2 && !DESK_WORDS.contains(&word) {
                    assert!(c.lookup(word).is_some(), "{key}: no entry for `{word}`");
                }
            }
        }
        for l in LESSONS {
            assert!(!c.lesson_terms(l).is_empty(), "{}: no term", l.id);
        }
    }

    #[test]
    fn the_glossary_covers_the_context_and_nothing_stale() {
        let c = Content::french();
        let headwords: BTreeSet<&str> = CONTEXT
            .lines()
            .filter_map(|l| l.strip_prefix("**")?.strip_suffix("**:"))
            .collect();
        assert!(headwords.len() > 40, "{headwords:?}");
        let given: BTreeSet<&str> = c
            .glossary
            .iter()
            .map(|e| e.context.as_str())
            .filter(|h| !h.is_empty())
            .collect();
        assert_eq!(given, headwords);
        for e in &c.glossary {
            assert!(!e.text.trim().is_empty(), "{}", e.term);
            assert!(!e.text.contains(['[', '{']), "{}", e.term);
        }
    }

    #[test]
    fn a_term_is_found_by_its_name_or_an_alias_whatever_the_case() {
        let c = Content::french();
        assert_eq!(c.lookup("COVER").unwrap().term, "Cover");
        assert_eq!(c.lookup("hod").unwrap().context, "Head of desk (HoD)");
        assert!(c.lookup("xyz").is_none());
        let mut names = BTreeMap::new();
        for e in &c.glossary {
            for n in std::iter::once(&e.term).chain(&e.aliases) {
                let before = names.insert(n.to_lowercase(), &e.term);
                assert_eq!(before, None, "`{n}` names two entries");
            }
        }
    }

    #[test]
    fn markup_gives_the_words_and_the_terms() {
        let text = "Le [[Bid / Offer|bid]] d'un [[Dealer]].";
        assert_eq!(plain(text), "Le bid d'un Dealer.");
        assert_eq!(terms(text), ["Bid / Offer", "Dealer"]);
    }

    /// Glossary names that are everyday French, whatever else the desk means by them.
    const EVERYDAY: [&str; 7] = [
        "Ligne", "Fenêtre", "Ferme", "Banque", "Partie", "Pente", "Courbure",
    ];

    /// The glossary words a step of the course uses before the course teaches them, as
    /// `key: word`. Taught: marked `[[...]]` in this step, earlier in its chapter, or in an
    /// earlier chapter no player misses: a core one, or the basics, which only a player who
    /// knows them skips. An option teaches only itself.
    fn untaught(c: &Content) -> Vec<String> {
        use crate::course::{COURSE, Feature, Kind};
        let everyday = |n: &str| EVERYDAY.iter().any(|w| w.eq_ignore_ascii_case(n));
        let names: Vec<(String, &str)> = c
            .glossary
            .iter()
            .flat_map(|e| {
                let names = std::iter::once(&e.term).chain(&e.aliases);
                names.map(|n| (n.to_lowercase(), e.term.as_str()))
            })
            .filter(|(n, _)| !everyday(n))
            .collect();
        let mut known = BTreeSet::new();
        let mut out = Vec::new();
        for chapter in COURSE {
            let mut here = known.clone();
            for s in chapter.lesson.steps {
                let step = &c.steps[s.text_key];
                let both = vars().fill(&format!("{} {}", step.text, step.hint));
                let marked = terms(&both).into_iter().filter_map(|t| c.lookup(t));
                here.extend(marked.map(|e| e.term.as_str()));
                // A marked word is linked to its entry: only the others are read.
                let parts = prose(&both);
                let mut parts = parts.split("[[");
                let first = parts.next().unwrap_or_default().to_owned();
                let rest = parts.filter_map(|p| p.split_once("]]").map(|(_, r)| r));
                let words = rest.fold(first, |all, r| all + " " + r).to_lowercase();
                for (name, term) in &names {
                    if !here.contains(term) && has_word(&words, name) {
                        out.push(format!("{}: {name}", s.text_key));
                    }
                }
            }
            if matches!(chapter.kind, Kind::Core | Kind::Explore(Feature::Basics)) {
                known = here;
            }
        }
        out
    }

    /// `word` stands alone in `text`: no letter, digit or hyphen on either side.
    fn has_word(text: &str, word: &str) -> bool {
        let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '-');
        text.match_indices(word).any(|(at, _)| {
            alone(text[..at].chars().next_back()) && alone(text[at + word.len()..].chars().next())
        })
    }

    /// A beginner meets each desk word with its explanation first: the course marks it, which
    /// links its glossary entry, before any step relies on it.
    #[test]
    fn a_desk_word_is_taught_before_it_is_used() {
        let c = Content::for_desk();
        for w in EVERYDAY {
            assert!(c.lookup(w).is_some(), "`{w}` is no glossary name");
        }
        assert_eq!(untaught(&c), Vec::<String>::new());
    }

    #[test]
    fn a_word_used_before_it_is_taught_is_caught() {
        let plant = |key: &str, text: &str| {
            let mut c = Content::for_desk();
            c.steps.get_mut(key).unwrap().text.push_str(text);
            untaught(&c)
        };
        assert_eq!(
            plant("bureau.runs", " Gagne le cover."),
            ["bureau.runs: cover"]
        );
        // Marked, it is taught there.
        assert!(plant("bureau.runs", " Gagne le [[Cover]].").is_empty());
        // The basics count for what follows; an option does not.
        assert!(plant("bureau.runs", " Ton DV01 bouge.").is_empty());
        let after_option = plant("flash.quoi", " Une fly ?");
        assert_eq!(after_option, ["flash.quoi: fly"]);
        // Not in the course: the word is no glossary name.
        assert!(plant("bureau.runs", " Un mot banal.").is_empty());
    }

    /// Words `CONTEXT.md` asks to avoid and that have no other use in these texts.
    #[test]
    fn the_avoided_words_are_avoided() {
        let c = Content::french();
        let avoided = [
            "customer",
            "counterparty",
            "handle",
            "pinging",
            "fishing",
            "combo",
            "paid",
            "given",
            "synthetic",
            "utilisation",
        ];
        let texts = texts(&c).into_iter().map(|(_, text)| text);
        for text in texts.chain(c.glossary.iter().map(|e| e.text.as_str())) {
            for word in text.to_lowercase().split(|c: char| !c.is_alphabetic()) {
                assert!(!avoided.contains(&word), "`{word}` in: {text}");
            }
        }
    }
}
