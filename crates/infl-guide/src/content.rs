//! The player-facing text (French, `content/fr.toml`) and the glossary.
//!
//! Terms are written `[[Cover]]` or `[[Bid / Offer|bid]]` and must have a glossary entry;
//! `{bucket_limit}` and the like are filled from the limits and the programme of the day, so
//! that no figure in a lesson can differ from the code. Every step says what it rests on, see
//! [`Basis`].

use std::collections::BTreeMap;

use infl_core::SimTime;
use infl_risk::LimitsConfig;
use serde::Deserialize;

use crate::guide::Lesson;
use crate::step::front_threshold;
use crate::tips::Cue;
use crate::view::{Day, Target};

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
    "lesson.step",
    "lesson.next",
    "lesson.skip",
    "lesson.leave",
    "lesson.hint",
    "lesson.words",
    "look.screen",
    "look.risk",
    "look.rfqs",
    "look.orders",
    "look.glossary",
    "look.auction",
    "look.messages",
    "look.brokers",
    "look.debrief",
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
        let text = plain(&vars.fill(&s.text));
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
        plain(&vars.fill(&self.steps[key].hint))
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
    use crate::testkit::{at, day};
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

    fn keys() -> Vec<&'static str> {
        LESSONS
            .iter()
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

    fn vars() -> Vars {
        Vars::of(&LimitsConfig::default(), &day(), at(9, 0))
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
        let lessons: BTreeSet<&str> = LESSONS.iter().map(|l| l.id).collect();
        assert_eq!(titled, lessons);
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
            let text = vars()
                .fill(text)
                .replace("{rfq}", "12")
                .replace("{what}", "10y");
            for cmd in commands(&text) {
                let first = cmd.split_whitespace().next().unwrap();
                let known = runner.contains(&cmd)
                    || ["w", "until", "glossaire", "lecon"].contains(&first)
                    || cmd.parse::<Command>().is_ok();
                assert!(known, "{key}: `{cmd}`");
            }
        }
    }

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
            for cmd in commands(&text.replace("{rfq}", "12").replace("{what}", "10y")) {
                let first = cmd.split_whitespace().next().unwrap();
                let there = !TERMINAL.contains(&cmd)
                    && !["w", "until", "glossaire", "lecon", "help"].contains(&first);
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
                if word.chars().filter(char::is_ascii_uppercase).count() >= 2 {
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
