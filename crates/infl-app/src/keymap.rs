//! Shortcuts. They drive the desk and prepare lines; none of them trades, but the two that
//! answer a broker's question, which have a few seconds to do it.
//!
//! The command bar is a text field that nearly always has the keyboard, so a binding is a
//! function key, or a letter or digit with Ctrl or Cmd that no text field uses.

use std::collections::BTreeMap;

use egui::{Context, Event, Key, KeyboardShortcut, Modifiers, Popup};
use infl_core::Command;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Accelerations a shortcut goes through.
const PACES: [u32; 6] = [1, 2, 5, 10, 30, 60];
/// Templates: a number above is not one that the desk gave.
const MAX_TEMPLATES: u32 = 1_000;
/// What a line to finish may start with.
const VERBS: [&str; 12] = [
    "q", "quote", "pass", "bid", "offer", "lift", "mine", "hit", "yours", "cxl", "int", "pull",
];
/// Letters that text fields use with Ctrl or Cmd: clipboard, undo, and the Emacs moves of macOS.
const EDITING: [Key; 15] = [
    Key::A,
    Key::B,
    Key::C,
    Key::E,
    Key::F,
    Key::H,
    Key::K,
    Key::N,
    Key::P,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
];

/// Version of the saved shortcuts: 1 came with the answers to brokers, 2 with the windows.
const VERSION: u32 = 2;
/// The keys that answer a broker.
const ANSWERS: [(Action, KeyboardShortcut); 2] = [
    (
        Action::Take,
        KeyboardShortcut::new(Modifiers::NONE, Key::F2),
    ),
    (
        Action::Leave,
        KeyboardShortcut::new(Modifiers::NONE, Key::F3),
    ),
];

const NEW_WINDOW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    Pause,
    Faster,
    Slower,
    Acknowledge,
    ClearBar,
    Settings,
    /// The nth workspace.
    Workspace(usize),
    /// Answers the broker's question that falls due first: deal, or spin.
    Take,
    /// The same: repeat, or private.
    Leave,
    /// Puts a template of the player in the command bar.
    Template(u32),
    /// Another OS window of the game.
    NewWindow,
}

impl Action {
    /// All but the templates.
    pub const ALL: [Action; 15] = [
        Action::Pause,
        Action::Faster,
        Action::Slower,
        Action::Acknowledge,
        Action::ClearBar,
        Action::Settings,
        Action::Workspace(0),
        Action::Workspace(1),
        Action::Workspace(2),
        Action::Workspace(3),
        Action::Workspace(4),
        Action::Workspace(5),
        Action::Take,
        Action::Leave,
        Action::NewWindow,
    ];
}

/// The next acceleration, up or down.
pub fn pace(now: u32, faster: bool) -> u32 {
    let next = if faster {
        PACES.into_iter().find(|p| *p > now)
    } else {
        PACES.into_iter().rev().find(|p| *p < now)
    };
    next.unwrap_or(now)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    bindings: BTreeMap<Action, KeyboardShortcut>,
    templates: BTreeMap<u32, String>,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut m = Self::empty();
        let cmd = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        let key = |k| KeyboardShortcut::new(Modifiers::NONE, k);
        m.bindings = [
            (Action::Pause, key(Key::F8)),
            (Action::Slower, key(Key::F7)),
            (Action::Faster, key(Key::F10)),
            (Action::Settings, cmd(Key::Comma)),
            (Action::Workspace(0), cmd(Key::Num1)),
            (Action::Workspace(1), cmd(Key::Num2)),
            (Action::Workspace(2), cmd(Key::Num3)),
        ]
        .into();
        m.bindings.extend(ANSWERS);
        m.bindings.insert(Action::NewWindow, NEW_WINDOW);
        m
    }
}

impl Keymap {
    pub fn empty() -> Self {
        Self {
            bindings: BTreeMap::new(),
            templates: BTreeMap::new(),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn templates(&self) -> &BTreeMap<u32, String> {
        &self.templates
    }

    /// Every action, the templates last.
    pub fn actions(&self) -> Vec<Action> {
        let templates = self.templates.keys().map(|n| Action::Template(*n));
        Action::ALL.into_iter().chain(templates).collect()
    }

    pub fn name(&self, a: Action) -> String {
        match a {
            Action::Pause => "Pause or resume".into(),
            Action::Faster => "Faster".into(),
            Action::Slower => "Slower".into(),
            Action::Acknowledge => "Acknowledge HoD".into(),
            Action::ClearBar => "Clear the command bar".into(),
            Action::Settings => "Settings".into(),
            Action::Take => "Broker: deal, or spin".into(),
            Action::Leave => "Broker: repeat, or private".into(),
            Action::NewWindow => "New window".into(),
            Action::Workspace(n) => format!("Workspace {}", n + 1),
            Action::Template(n) => self.templates.get(&n).cloned().unwrap_or_default(),
        }
    }

    pub fn shortcut(&self, a: Action) -> Option<KeyboardShortcut> {
        self.bindings.get(&a).copied()
    }

    /// Binds an action; refused if the keys type or edit text, or are another action's.
    pub fn bind(&mut self, a: Action, s: KeyboardShortcut) -> Result<(), String> {
        if s.logical_key == Key::Q && (s.modifiers.ctrl || s.modifiers.command) {
            return Err(format!("{} quits on some systems", text(s)));
        }
        if !is_free_of_typing(s) {
            return Err(format!(
                "{} is for typing: use F1 to F20, or a letter or digit with Ctrl or Cmd",
                text(s)
            ));
        }
        let other = self.bindings.iter().find(|(b, t)| **b != a && same(s, **t));
        if let Some((b, _)) = other {
            return Err(format!("{} is already `{}`", text(s), self.name(*b)));
        }
        self.bindings.insert(a, s);
        Ok(())
    }

    pub fn unbind(&mut self, a: Action) {
        self.bindings.remove(&a);
    }

    /// Adds a line to prepare: a command, or the start of one followed by a space.
    pub fn add_template(&mut self, line: &str) -> Result<u32, String> {
        let line = line.trim_start();
        let start = line.ends_with(' ')
            && line
                .split_whitespace()
                .next()
                .is_some_and(|w| VERBS.contains(&w));
        if !start && let Err(e) = line.parse::<Command>() {
            return Err(format!("not a command, nor the start of one: {}", e.0));
        }
        // The first one free, so that it is always in range.
        let n = (0..MAX_TEMPLATES).find(|n| !self.templates.contains_key(n));
        let n = n.ok_or("too many templates")?;
        self.templates.insert(n, line.into());
        Ok(n)
    }

    pub fn remove_template(&mut self, n: u32) {
        self.templates.remove(&n);
        self.unbind(Action::Template(n));
    }

    /// The actions whose keys were pressed, taken from the input. Held keys fire once.
    pub fn pressed(&self, ctx: &Context) -> Vec<Action> {
        self.read(ctx, |_| true)
    }

    /// The same, of `some` actions only: the keys of the others are left alone.
    pub fn pressed_of(&self, ctx: &Context, some: &[Action]) -> Vec<Action> {
        self.read(ctx, |a| some.contains(&a))
    }

    fn read(&self, ctx: &Context, wanted: impl Fn(Action) -> bool) -> Vec<Action> {
        // A menu or a list has the keyboard, but for the answers to a broker, who does not wait.
        let menu = Popup::is_any_open(ctx);
        let wanted = |a: Action| wanted(a) && (!menu || matches!(a, Action::Take | Action::Leave));
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } = e
                else {
                    return true;
                };
                let hit = self
                    .bindings
                    .iter()
                    .filter(|(a, _)| wanted(**a))
                    .find(|(_, s)| s.logical_key == *key && modifiers.matches_exact(s.modifiers));
                if let Some((a, _)) = hit
                    && !repeat
                {
                    out.push(*a);
                }
                hit.is_none()
            });
        });
        out
    }

    pub fn to_saved(&self) -> SavedKeys {
        let value = |a: &Action| serde_json::to_value(a).unwrap_or_default();
        SavedKeys {
            version: VERSION,
            bindings: self
                .bindings
                .iter()
                .map(|(a, s)| (value(a), text(*s)))
                .collect(),
            templates: self
                .templates
                .iter()
                .map(|(n, t)| (*n, t.clone()))
                .collect(),
        }
    }

    /// What can be used of what was saved, and what was dropped.
    pub fn from_saved(saved: SavedKeys) -> (Self, Vec<String>) {
        let mut m = Self::empty();
        let mut dropped = Vec::new();
        for (n, line) in saved.templates {
            if n >= MAX_TEMPLATES {
                dropped.push(format!("template `{line}`: no such number as {n}"));
                continue;
            }
            match m.add_template(&line) {
                // The bindings name it by its number.
                Ok(got) if got != n && !m.templates.contains_key(&n) => {
                    if let Some(line) = m.templates.remove(&got) {
                        m.templates.insert(n, line);
                    }
                }
                Ok(_) => {}
                Err(e) => dropped.push(format!("template `{line}`: {e}")),
            }
        }
        let version = saved.version;
        for (a, s) in saved.bindings {
            // A number out of range is no action either.
            let known = serde_json::from_value::<Action>(a.clone())
                .ok()
                .filter(|a| matches!(a, Action::Template(_)) || Action::ALL.contains(a));
            let Some(a) = known else {
                dropped.push(format!("shortcut of an unknown action {a}"));
                continue;
            };
            let gone = matches!(a, Action::Template(n) if !m.templates.contains_key(&n));
            let bound = match parse(&s) {
                Some(_) if gone => Err("no such template".into()),
                Some(s) => m.bind(a, s),
                None => Err(format!("`{s}` is not a key")),
            };
            if let Err(e) = bound {
                dropped.push(format!("shortcut of `{}`: {e}", m.name(a)));
            }
        }
        if version < 2 {
            let _ = m.bind(Action::NewWindow, NEW_WINDOW);
        }
        if version < 1 {
            // Saved before they came: their keys, unless the player gave them to something else.
            for (a, s) in ANSWERS {
                let _ = m.bind(a, s);
            }
        }
        (m, dropped)
    }
}

/// As they are stored.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedKeys {
    /// 0: none was written.
    #[serde(default)]
    version: u32,
    bindings: Vec<(Value, String)>,
    templates: Vec<(u32, String)>,
}

/// The keys pressed, for a binding: taken from the input with whatever they type.
pub fn capture(ctx: &Context) -> Option<KeyboardShortcut> {
    ctx.input_mut(|i| {
        let mut got = None;
        i.events.retain(|e| match e {
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                got.get_or_insert(KeyboardShortcut::new(plain(*modifiers), *key));
                false
            }
            Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => false,
            _ => true,
        });
        got
    })
}

/// Modifiers as a pattern: Cmd, or Ctrl, not what egui says of both on each system.
fn plain(m: Modifiers) -> Modifiers {
    let mut out = if m.mac_cmd || (m.command && !m.ctrl) {
        Modifiers::COMMAND
    } else if m.ctrl {
        Modifiers::CTRL
    } else {
        Modifiers::NONE
    };
    out.shift = m.shift;
    out.alt = m.alt;
    out
}

/// Ctrl and Cmd are one key on some systems: what is bound to one is not free on the other.
fn same(a: KeyboardShortcut, b: KeyboardShortcut) -> bool {
    let key = |s: KeyboardShortcut| {
        let m = s.modifiers;
        (s.logical_key, m.ctrl || m.command, m.shift, m.alt)
    };
    key(a) == key(b)
}

fn is_free_of_typing(s: KeyboardShortcut) -> bool {
    // Alt types on many keyboards, with Ctrl too; with F4 it closes the window.
    if s.modifiers.alt {
        return false;
    }
    let name = s.logical_key.name();
    let function = name.len() > 1
        && name
            .strip_prefix('F')
            .is_some_and(|n| n.parse::<u8>().is_ok());
    if function {
        return true;
    }
    let one = name.len() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric());
    let m = s.modifiers;
    // Cmd+0 is egui's zoom.
    (one || s.logical_key == Key::Comma)
        && (m.ctrl || m.command)
        && s.logical_key != Key::Num0
        // Ctrl+N is a move on macOS only; Cmd+N is nothing in a text field, and Cmd is Ctrl elsewhere.
        && (!EDITING.contains(&s.logical_key) || s == NEW_WINDOW)
}

/// A shortcut in words, as it is shown and stored.
pub fn text(s: KeyboardShortcut) -> String {
    let m = s.modifiers;
    let mut out = String::new();
    for (on, name) in [
        (m.command, "Cmd+"),
        (m.ctrl, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
    ] {
        if on {
            out += name;
        }
    }
    out + s.logical_key.name()
}

fn parse(text: &str) -> Option<KeyboardShortcut> {
    let mut m = Modifiers::NONE;
    let mut rest = text;
    while let Some((name, after)) = rest.split_once('+') {
        match name {
            "Cmd" => m.command = true,
            "Ctrl" => m.ctrl = true,
            "Alt" => m.alt = true,
            "Shift" => m.shift = true,
            _ => return None,
        }
        rest = after;
    }
    Some(KeyboardShortcut::new(m, Key::from_name(rest)?))
}
