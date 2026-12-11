//! Mathematics of the curve: lessons with the live market's numbers, a calculator, exercises
//! drawn from a seed and checked by the machine, and a score for each theme.
//!
//! Pure: the numbers come in through [`Numbers`], and nothing here writes an event.

mod calc;
mod exercise;
mod linkers;
mod numbers;
mod score;

use std::collections::BTreeMap;

use serde::Deserialize;

pub use calc::{Implied, calculate};
pub use exercise::{Answer, Exercise};
pub use numbers::Numbers;
pub use score::{MASTERED, MathsPrefs, Score};

/// What a lesson and its exercises are about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Theme {
    /// Real and nominal yields, the breakeven.
    Real,
    /// HICPxT and the French CPI.
    Index,
    /// The indexation lag and the reference index.
    Lag,
    Zc,
    Seasonality,
    /// Flash, final, late print, revision.
    Release,
    Dv01,
    Spread,
    Sides,
    Fly,
    Forward,
    Implied,
    Legging,
    Carry,
    /// The euro-area sovereign linkers.
    Issuers,
    /// The index ratio of a linker.
    Bonds,
    /// The deflation floor.
    Floor,
    /// What a quoted real yield is, and its duration.
    RealYield,
    /// A breakeven is not a forecast.
    Forecast,
    /// Nominal bonds, linkers, rate swaps and inflation swaps.
    Square,
    /// Breakeven and iota.
    Breakeven,
    /// A zero-coupon swap against a coupon bond.
    ZeroPar,
    /// The beta of a linker to its comparator.
    Beta,
    /// A swap hedged with a linker and a nominal.
    Hedge,
    /// The carry of a linker.
    LinkerCarry,
    /// Fly of breakevens.
    Bfly,
}

impl Theme {
    /// In the order to learn them: the book's parts, then the desk's tools.
    pub const ALL: [Theme; 26] = [
        Theme::Real,
        Theme::Index,
        Theme::Lag,
        Theme::Zc,
        Theme::Seasonality,
        Theme::Release,
        Theme::Issuers,
        Theme::Bonds,
        Theme::Floor,
        Theme::RealYield,
        Theme::Forecast,
        Theme::Square,
        Theme::Breakeven,
        Theme::ZeroPar,
        Theme::Beta,
        Theme::Hedge,
        Theme::LinkerCarry,
        Theme::Dv01,
        Theme::Spread,
        Theme::Sides,
        Theme::Fly,
        Theme::Forward,
        Theme::Implied,
        Theme::Legging,
        Theme::Carry,
        Theme::Bfly,
    ];

    /// The key of its part in [`MathsText::parts`]: `a` the index, `b` the bonds, `c` swaps and
    /// bonds (Deacon et al.), `d` the desk's tools.
    pub fn part(self) -> &'static str {
        match self {
            Theme::Real
            | Theme::Index
            | Theme::Lag
            | Theme::Zc
            | Theme::Seasonality
            | Theme::Release => "a",
            Theme::Issuers | Theme::Bonds | Theme::Floor | Theme::RealYield | Theme::Forecast => {
                "b"
            }
            Theme::Square
            | Theme::Breakeven
            | Theme::ZeroPar
            | Theme::Beta
            | Theme::Hedge
            | Theme::LinkerCarry => "c",
            Theme::Dv01
            | Theme::Spread
            | Theme::Sides
            | Theme::Fly
            | Theme::Forward
            | Theme::Implied
            | Theme::Legging
            | Theme::Carry
            | Theme::Bfly => "d",
        }
    }

    /// The key of its text and of its score.
    pub fn id(self) -> &'static str {
        match self {
            Theme::Real => "real",
            Theme::Index => "index",
            Theme::Lag => "lag",
            Theme::Seasonality => "seasonality",
            Theme::Release => "release",
            Theme::Zc => "zc",
            Theme::Dv01 => "dv01",
            Theme::Spread => "spread",
            Theme::Sides => "sides",
            Theme::Fly => "fly",
            Theme::Forward => "forward",
            Theme::Implied => "implied",
            Theme::Legging => "legging",
            Theme::Carry => "carry",
            Theme::Issuers => "issuers",
            Theme::Bonds => "bonds",
            Theme::Floor => "floor",
            Theme::RealYield => "real-yield",
            Theme::Forecast => "forecast",
            Theme::Square => "square",
            Theme::Breakeven => "breakeven",
            Theme::ZeroPar => "zero-par",
            Theme::Beta => "beta",
            Theme::Hedge => "hedge",
            Theme::LinkerCarry => "linker-carry",
            Theme::Bfly => "bfly",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MathsLesson {
    /// In a list of exercises.
    pub short: String,
    pub title: String,
    pub about: String,
    /// In order.
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    question: String,
    hint: String,
    solution: String,
}

/// All the text of the lessons and exercises.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MathsText {
    /// Title of each part, by [`Theme::part`].
    pub parts: BTreeMap<String, String>,
    pub lessons: BTreeMap<String, MathsLesson>,
    exercises: BTreeMap<String, Template>,
}

impl MathsText {
    /// The French text shipped with the crate.
    pub fn french() -> Self {
        toml::from_str(include_str!("../../content/maths.toml"))
            .expect("valid content, see the tests")
    }

    pub fn lesson(&self, theme: Theme) -> &MathsLesson {
        &self.lessons[theme.id()]
    }

    /// The steps of a lesson with the numbers of `n`.
    pub fn lesson_steps(&self, theme: Theme, n: &Numbers) -> Vec<String> {
        let vars = n.vars();
        let fill = |text: &String| fill(text, &vars);
        self.lesson(theme).steps.iter().map(fill).collect()
    }

    fn template(&self, key: &str) -> &Template {
        &self.exercises[key]
    }
}

/// `text` with every `{name}` of `vars` replaced.
fn fill(text: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = text.to_owned();
    for (name, value) in vars {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// A level in bp, three decimals.
fn bp(x: f64) -> String {
    format!("{x:.3}")
}
