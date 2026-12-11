//! What the desk remembers between two runs, in eframe's storage: never in the journal.
//!
//! Each part is a JSON text under its own key, so that one that cannot be read costs only
//! itself: its default takes its place, the player is told, and the text is kept aside.

use std::collections::BTreeMap;

use eframe::Storage;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::desks::SavedDesks;
use crate::keymap::{Keymap, SavedKeys};
use crate::layout::Layout;
use crate::panels::book::Notes;
use crate::prefs::Prefs;
use crate::session::SessionPrefs;
use crate::start::Choices;
use crate::tutor::TipPrefs;
use crate::voice::VoicePrefs;
use crate::workspace::SavedWorkspaces;
use infl_guide::Tutorial;
use infl_guide::maths::MathsPrefs;

/// Storage key of the live layout. Bump the version when its format changes shape.
pub const DOCK_KEY: &str = "infl-app/dock/v4";
pub const WORKSPACES_KEY: &str = "infl-app/workspaces/v1";
pub const PREFS_KEY: &str = "infl-app/prefs/v1";
pub const KEYS_KEY: &str = "infl-app/keys/v1";
pub const SESSION_KEY: &str = "infl-app/session/v1";
pub const TIPS_KEY: &str = "infl-app/tips/v1";
pub const NOTES_KEY: &str = "infl-app/notes/v1";
pub const MATHS_KEY: &str = "infl-app/maths/v1";
pub const DESKS_KEY: &str = "infl-app/desks/v1";
pub const GAME_KEY: &str = "infl-app/game/v1";
pub const VOICE_KEY: &str = "infl-app/voice/v1";
pub const TUTORIAL_KEY: &str = "infl-app/tutorial/v1";
/// Keys of the formats of before: still on disk, they mean that a layout is lost.
pub const OLD_DOCK_KEYS: [&str; 1] = ["infl-app/dock/v3"];

/// A text that could not be read, or not all of it, and its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside {
    key: &'static str,
    text: String,
}

impl Aside {
    fn of(storage: &dyn Storage, key: &'static str) -> Option<Self> {
        let text = storage.get_string(key)?;
        Some(Self { key, text })
    }

    /// Writes it next to its key, which is about to be overwritten. What is already there
    /// stays.
    pub(crate) fn keep(&self, storage: &mut dyn Storage) {
        let mut at = format!("{}/unreadable", self.key);
        let mut n = 1;
        while let Some(text) = storage.get_string(&at) {
            if text == self.text {
                return;
            }
            n += 1;
            at = format!("{}/unreadable/{n}", self.key);
        }
        storage.set_string(&at, self.text.clone());
    }
}

/// What was found in the storage.
#[derive(Default)]
pub struct Saved {
    /// `None`: the default workspace.
    pub layout: Option<Layout>,
    /// The default workspace is wanted as it came.
    pub(crate) factory: bool,
    pub workspaces: SavedWorkspaces,
    /// What they were read from.
    pub(crate) workspaces_text: Option<Aside>,
    pub prefs: Prefs,
    pub tips: TipPrefs,
    /// Scores of the exercises.
    pub maths: MathsPrefs,
    /// Of the sessions to come.
    pub session: SessionPrefs,
    /// Of the last game; `None`: there was none.
    pub choices: Option<Choices>,
    /// The other windows.
    pub desks: SavedDesks,
    pub keymap: Keymap,
    /// On the lines of the book.
    pub notes: Notes,
    pub voice: VoicePrefs,
    /// Where the player is in the tutorial.
    pub tutorial: Tutorial,
    /// What could not be restored, for the player.
    pub notices: Vec<String>,
    /// What [`crate::app::DeskApp::store`] must not lose.
    pub(crate) aside: Vec<Aside>,
}

impl Saved {
    pub fn load(storage: &dyn Storage) -> Self {
        let mut notices = Vec::new();
        let mut aside = Vec::new();
        let mut layout = None;
        match read::<Value>(storage, DOCK_KEY).map(|v| v.and_then(Layout::read)) {
            Some(Ok((l, dropped))) => {
                layout = Some(l);
                if !dropped.is_empty() {
                    notices.push(format!(
                        "no panel `{}` in this version: left out of the layout",
                        dropped.join("`, `")
                    ));
                    aside.extend(Aside::of(storage, DOCK_KEY));
                }
            }
            Some(Err(e)) => {
                notices.push(format!(
                    "saved layout unreadable ({e}): kept aside, default workspace"
                ));
                aside.extend(Aside::of(storage, DOCK_KEY));
            }
            None => {
                let old = |k: &&str| storage.get_string(k).is_some();
                if OLD_DOCK_KEYS.iter().any(old) {
                    notices.push("layout saved by an older version: default workspace".into());
                }
            }
        }
        let mut part = |key: &'static str, what: &str, e: String| {
            notices.push(format!(
                "saved {what} unreadable ({e}): kept aside, back to the default"
            ));
            aside.extend(Aside::of(storage, key));
        };
        let workspaces = read(storage, WORKSPACES_KEY)
            .unwrap_or_else(|| Ok(SavedWorkspaces::default()))
            .unwrap_or_else(|e| {
                part(WORKSPACES_KEY, "workspaces", e);
                SavedWorkspaces::default()
            });
        let prefs = read(storage, PREFS_KEY)
            .unwrap_or_else(|| Ok(Prefs::default()))
            .unwrap_or_else(|e| {
                part(PREFS_KEY, "appearance", e);
                Prefs::default()
            });
        let tips = read(storage, TIPS_KEY)
            .unwrap_or_else(|| Ok(TipPrefs::default()))
            .unwrap_or_else(|e| {
                part(TIPS_KEY, "settings of the tips", e);
                TipPrefs::default()
            });
        let maths = read(storage, MATHS_KEY)
            .unwrap_or_else(|| Ok(MathsPrefs::default()))
            .unwrap_or_else(|e| {
                part(MATHS_KEY, "scores of the exercises", e);
                MathsPrefs::default()
            });
        let session = read(storage, SESSION_KEY)
            .unwrap_or_else(|| Ok(SessionPrefs::default()))
            .unwrap_or_else(|e| {
                part(SESSION_KEY, "settings of the session", e);
                SessionPrefs::default()
            });
        let notes = read(storage, NOTES_KEY)
            .unwrap_or_else(|| Ok(Notes::default()))
            .unwrap_or_else(|e| {
                part(NOTES_KEY, "notes", e);
                Notes::default()
            });
        let values = read(storage, DESKS_KEY)
            .unwrap_or_else(|| Ok(Vec::new()))
            .unwrap_or_else(|e| {
                part(DESKS_KEY, "windows", e);
                Vec::new()
            });
        let choices = read(storage, GAME_KEY)
            .and_then(|r| r.map_err(|e| part(GAME_KEY, "choices of the game", e)).ok());
        let voice = read(storage, VOICE_KEY)
            .unwrap_or_else(|| Ok(VoicePrefs::default()))
            .unwrap_or_else(|e| {
                part(VOICE_KEY, "settings of the voice", e);
                VoicePrefs::default()
            });
        let tutorial = read(storage, TUTORIAL_KEY)
            .unwrap_or_else(|| Ok(Tutorial::default()))
            .unwrap_or_else(|e| {
                part(TUTORIAL_KEY, "place in the tutorial", e);
                Tutorial::default()
            });
        let (keymap, dropped) = match read::<SavedKeys>(storage, KEYS_KEY) {
            Some(Ok(k)) => Keymap::from_saved(k),
            Some(Err(e)) => {
                part(KEYS_KEY, "shortcuts", e);
                Default::default()
            }
            None => Default::default(),
        };
        let (desks, unread) = SavedDesks::read(values);
        if desks.lost {
            aside.extend(Aside::of(storage, DESKS_KEY));
        }
        notices.extend(unread);
        if !dropped.is_empty() {
            aside.extend(Aside::of(storage, KEYS_KEY));
        }
        notices.extend(dropped);
        Self {
            layout,
            factory: false,
            keymap,
            notes,
            workspaces,
            workspaces_text: Aside::of(storage, WORKSPACES_KEY),
            prefs: prefs.clamped(),
            tips,
            maths,
            session,
            choices,
            desks,
            voice,
            tutorial,
            notices,
            aside,
        }
    }

    /// Forgets the layout: the desk starts with the default one.
    pub fn reset_layout(&mut self) {
        self.layout = None;
        self.desks.list.clear();
        self.factory = true;
    }
}

/// A storage that is forgotten.
#[derive(Clone, Debug, Default)]
pub struct Memory(BTreeMap<String, String>);

impl Storage for Memory {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.into(), value);
    }
    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }
    fn flush(&mut self) {}
}

/// `None`: nothing under that key.
fn read<T: DeserializeOwned>(storage: &dyn Storage, key: &str) -> Option<Result<T, String>> {
    let text = storage.get_string(key)?;
    Some(serde_json::from_str(&text).map_err(|e| e.to_string()))
}

pub(crate) fn write<T: Serialize>(storage: &mut dyn Storage, key: &str, value: &T) {
    // Plain data: it always serialises.
    if let Ok(text) = serde_json::to_string(value) {
        storage.set_string(key, text);
    }
}
