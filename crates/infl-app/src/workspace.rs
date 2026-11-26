//! Named workspaces: layouts to switch between. They know nothing of the session.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::layout::{Layout, Preset};

/// Characters of a name.
const MAX_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq)]
struct Workspace {
    name: String,
    /// What it resets to.
    saved: Layout,
    /// As it was left, if it was since.
    live: Option<Layout>,
    built_in: bool,
}

/// The built-in ones first, never empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspaces {
    list: Vec<Workspace>,
    current: usize,
    /// Those that this version cannot read, as they were stored: written back.
    unreadable: Vec<Value>,
}

/// What became of the saved ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    /// What could not be read, or changed its name.
    pub notices: Vec<String>,
    /// Something that could not be read is not written back.
    pub lost: bool,
}

impl Workspaces {
    /// The built-in ones. `ten`: the 10y line of an IDB panel.
    pub fn new(ten: usize) -> Self {
        let built_in = |p: Preset| Workspace {
            name: p.name().into(),
            saved: p.layout(ten),
            live: None,
            built_in: true,
        };
        Self {
            list: Preset::ALL.into_iter().map(built_in).collect(),
            current: 0,
            unreadable: Vec::new(),
        }
    }

    pub fn names(&self) -> Vec<String> {
        self.list.iter().map(|w| w.name.clone()).collect()
    }

    /// Those a shortcut goes to by number: without the tutorial's, which came after it was
    /// given to the player's own.
    pub fn numbered(&self) -> Vec<String> {
        let tutorial = |w: &&Workspace| !(w.built_in && w.name == Preset::Tutorial.name());
        let list = self.list.iter().filter(tutorial);
        list.map(|w| w.name.clone()).collect()
    }

    pub fn current(&self) -> &str {
        &self.list[self.current].name
    }

    pub fn is_built_in(&self) -> bool {
        self.list[self.current].built_in
    }

    /// The name if it can be given, to the `keep`th one when renaming.
    fn free_name(&self, name: &str, keep: Option<usize>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a workspace needs a name".into());
        }
        if name.chars().count() > MAX_NAME {
            return Err(format!("this name is too long ({MAX_NAME} at most)"));
        }
        let same = |w: &Workspace| w.name.to_lowercase() == name.to_lowercase();
        match self.list.iter().position(same) {
            Some(n) if Some(n) != keep => Err(format!(
                "there is already a workspace `{}`",
                self.list[n].name
            )),
            _ => Ok(name.into()),
        }
    }

    fn mine(&mut self) -> Result<&mut Workspace, String> {
        let w = &mut self.list[self.current];
        if w.built_in {
            return Err(format!(
                "`{}` is built in: save it under another name",
                w.name
            ));
        }
        Ok(w)
    }

    /// Makes a workspace of `layout`, and goes to it.
    pub fn save_as(&mut self, name: &str, layout: &Layout) -> Result<(), String> {
        let name = self.free_name(name, None)?;
        self.list.push(Workspace {
            name,
            saved: layout.clone(),
            live: None,
            built_in: false,
        });
        self.current = self.list.len() - 1;
        Ok(())
    }

    /// Saves `layout` as the current one.
    pub fn save(&mut self, layout: &Layout) -> Result<(), String> {
        let w = self.mine()?;
        w.saved = layout.clone();
        w.live = None;
        Ok(())
    }

    pub fn rename(&mut self, name: &str) -> Result<(), String> {
        self.mine()?;
        let name = self.free_name(name, Some(self.current))?;
        self.list[self.current].name = name;
        Ok(())
    }

    /// Deletes the current one. Returns the layout of the first one, now current.
    pub fn delete(&mut self) -> Result<Layout, String> {
        self.mine()?;
        self.list.remove(self.current);
        self.current = 0;
        Ok(self.shown())
    }

    /// Leaves the current one as `layout` and goes to `name`. Returns its layout.
    pub fn switch(&mut self, name: &str, layout: &Layout) -> Result<Layout, String> {
        let to = self.list.iter().position(|w| w.name == name);
        let to = to.ok_or_else(|| format!("no workspace `{name}`"))?;
        self.list[self.current].live = Some(layout.clone());
        self.current = to;
        Ok(self.shown())
    }

    /// One of them as it was left, or as it was saved.
    pub fn layout_of(&self, name: &str, as_saved: bool) -> Option<Layout> {
        let w = self.list.iter().find(|w| w.name == name)?;
        let live = w.live.as_ref().filter(|_| !as_saved);
        Some(live.unwrap_or(&w.saved).clone())
    }

    /// The current one as it was saved, or as it came.
    pub fn reset(&mut self) -> Layout {
        let w = &mut self.list[self.current];
        w.live = None;
        w.saved.clone()
    }

    /// Goes to the first one, as it was left.
    pub fn start(&mut self) -> Layout {
        self.current = 0;
        self.shown()
    }

    fn shown(&self) -> Layout {
        let w = &self.list[self.current];
        w.live.as_ref().unwrap_or(&w.saved).clone()
    }

    pub fn to_saved(&self) -> SavedWorkspaces {
        let value = |l: &Layout| serde_json::to_value(l).unwrap_or_default();
        let entry = |w: &Workspace| {
            let entry = SavedWorkspace {
                name: w.name.clone(),
                saved: (!w.built_in).then(|| value(&w.saved)),
                live: w.live.as_ref().map(value),
            };
            // Plain data: it always serialises.
            serde_json::to_value(entry).unwrap_or_default()
        };
        let list = self.list.iter().map(entry);
        SavedWorkspaces {
            current: self.current().into(),
            list: list.chain(self.unreadable.iter().cloned()).collect(),
        }
    }

    /// Adds what was saved. `screen`: the layout on it, which stays that of the current one
    /// though the latter cannot be read.
    pub fn restore(&mut self, saved: SavedWorkspaces, screen: Option<&Layout>) -> Restored {
        let mut out = Restored::default();
        let mut current = None;
        let mut orphan = false;
        for entry in saved.list {
            let name = entry["name"].as_str().unwrap_or("?").to_string();
            // The player's own goes before a built-in one that took its name.
            let was_current =
                name == saved.current && current.is_none_or(|at: usize| self.list[at].built_in);
            match self.add(&entry, &mut out) {
                Ok(Some(at)) if was_current => current = Some(at),
                Ok(Some(_)) => {}
                Ok(None) => orphan |= was_current,
                Err(e) => {
                    orphan |= was_current;
                    let notice = format!("workspace `{name}` unreadable ({e}): kept as it is");
                    out.notices.push(notice);
                    self.unreadable.push(entry);
                }
            }
        }
        if current.is_none()
            && orphan
            && let Some(layout) = screen
        {
            let name = self.near_name(&saved.current);
            current = Some(self.push(name, layout.clone(), None));
        }
        self.current = current.unwrap_or(0);
        out
    }

    /// Adds a saved one. Returns its index, `None` if there is nothing to add; `Err`: it cannot
    /// be read.
    fn add(&mut self, entry: &Value, out: &mut Restored) -> Result<Option<usize>, String> {
        let w = SavedWorkspace::deserialize(entry).map_err(|e| e.to_string())?;
        let known = self
            .list
            .iter()
            .position(|k| k.built_in && k.name == w.name);
        let saved = match w.saved {
            Some(v) => {
                let (layout, dropped) = Layout::read(v)?;
                out.tell_dropped(&w.name, &dropped);
                Some(layout)
            }
            // Built in, in a later version.
            None if known.is_none() && w.live.is_none() => return Ok(None),
            None if known.is_none() => return Err("not in this version".into()),
            None => None,
        };
        let live = w.live.map(Layout::read).transpose();
        let live = live.unwrap_or_else(|e| {
            let notice = format!("workspace `{}` as it was left unreadable ({e})", w.name);
            out.notices.push(notice);
            out.lost = true;
            None
        });
        let live = live.map(|(layout, dropped)| {
            out.tell_dropped(&w.name, &dropped);
            layout
        });
        let at = match (saved, known) {
            (Some(saved), _) => {
                let name = self.near_name(&w.name);
                if name != w.name {
                    let notice = format!("workspace `{}` is now `{name}`: name taken", w.name);
                    out.notices.push(notice);
                }
                self.push(name, saved, live)
            }
            (None, known) => {
                let known = known.unwrap_or(0);
                self.list[known].live = live;
                known
            }
        };
        Ok(Some(at))
    }

    fn push(&mut self, name: String, saved: Layout, live: Option<Layout>) -> usize {
        self.list.push(Workspace {
            name,
            saved,
            live,
            built_in: false,
        });
        self.list.len() - 1
    }

    /// The name, or the nearest one that is free.
    fn near_name(&self, name: &str) -> String {
        let name = match name.trim() {
            "" => "unnamed",
            n => n,
        };
        let mut near: String = name.chars().take(MAX_NAME).collect();
        let mut n = 1;
        while self.free_name(&near, None).is_err() {
            n += 1;
            let end = format!(" ({n})");
            let start = name.chars().take(MAX_NAME - end.len());
            near = start.collect::<String>().trim_end().to_string() + &end;
        }
        near
    }
}

impl Restored {
    fn tell_dropped(&mut self, name: &str, dropped: &[String]) {
        if !dropped.is_empty() {
            self.notices.push(format!(
                "no panel `{}` in this version: left out of workspace `{name}`",
                dropped.join("`, `")
            ));
            self.lost = true;
        }
    }
}

/// As they are stored. They are kept apart, so that one that cannot be read costs only itself.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedWorkspaces {
    current: String,
    list: Vec<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedWorkspace {
    name: String,
    /// None: built in.
    saved: Option<Value>,
    live: Option<Value>,
}
