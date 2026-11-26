//! What the player has got right, by theme, kept with the settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Theme;

/// Right answers in a row, without help, that master a theme.
pub const MASTERED: u32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Score {
    /// Exercises answered.
    pub seen: u32,
    pub right: u32,
    /// Right without help in a row, now.
    pub run: u32,
    /// For good, once reached.
    pub mastered: bool,
}

/// The scores, by the id of the theme: one this version does not know stays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MathsPrefs {
    /// Of the exercises' numbers.
    pub seed: u64,
    pub themes: BTreeMap<String, Score>,
}

impl Default for MathsPrefs {
    fn default() -> Self {
        Self {
            seed: 1,
            themes: BTreeMap::new(),
        }
    }
}

impl MathsPrefs {
    pub fn score(&self, theme: Theme) -> Score {
        self.themes.get(theme.id()).copied().unwrap_or_default()
    }

    pub fn mastered(&self, theme: Theme) -> bool {
        self.score(theme).mastered
    }

    /// Counts an exercise answered; `helped`: a hint was shown.
    pub fn record(&mut self, theme: Theme, right: bool, helped: bool) {
        let s = self.themes.entry(theme.id().to_owned()).or_default();
        s.seen += 1;
        if !right {
            s.run = 0;
            return;
        }
        s.right += 1;
        if !helped {
            s.run += 1;
            s.mastered |= s.run >= MASTERED;
        }
    }
}
