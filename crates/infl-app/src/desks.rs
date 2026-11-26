//! Other OS windows of the same game: each has its own panels, status line and command bar, or
//! neither of the two. They are drawn by the methods of the main window, what is their own being
//! swapped with what is its own.

use std::mem::swap;

use egui::{Context, Id, Ui, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};
use egui_dock::DockState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app::DeskApp;
use crate::command_bar::CommandBar;
use crate::layout::Layout;
use crate::menu::menu_item;
use crate::panels::Pane;
use crate::typing::Typing;
use crate::windows::{Place, Seen, Windows};

const SIZE: [f32; 2] = [1_100.0, 700.0];

/// As one of them is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDesk {
    pub layout: Value,
    /// The workspace it came from.
    pub workspace: String,
    /// With a status line and a command bar.
    pub bars: bool,
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
}

/// What was saved, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedDesks {
    pub(crate) list: Vec<(SavedDesk, Layout)>,
    /// Those that this version cannot read, as they were stored: written back.
    pub(crate) unreadable: Vec<Value>,
    /// The text is to be kept: not all of it is written back.
    pub(crate) lost: bool,
}

impl SavedDesks {
    /// What can be read of them, and what could not, for the player.
    pub fn read(values: Vec<Value>) -> (Self, Vec<String>) {
        let mut out = Self::default();
        let mut notices = Vec::new();
        for v in values {
            let read = serde_json::from_value::<SavedDesk>(v.clone())
                .map_err(|e| e.to_string())
                .and_then(|d| Ok((Layout::read(d.layout.clone())?, d)));
            match read {
                Ok(((layout, dropped), d)) => {
                    if !dropped.is_empty() {
                        out.lost = true;
                        notices.push(format!(
                            "no panel `{}` in this version: left out of a window",
                            dropped.join("`, `")
                        ));
                    }
                    out.list.push((d, layout));
                }
                Err(e) => {
                    notices.push(format!("a saved window is unreadable ({e}): kept aside"));
                    out.unreadable.push(v);
                }
            }
        }
        (out, notices)
    }
}

/// One of them.
pub struct Desk {
    /// Its own among the open ones; the main window is 0.
    pub id: u32,
    pub workspace: String,
    /// With a status line and a command bar.
    pub bars: bool,
    pub place: Place,
    pub dock: DockState<Pane>,
    pub bar: CommandBar,
    typing: Typing,
    clear: Vec<egui::Rect>,
    bar_focused: bool,
}

impl Desk {
    fn new(id: u32, workspace: &str, layout: &Layout) -> Self {
        Self {
            id,
            workspace: workspace.into(),
            bars: true,
            place: Place::new(None, SIZE),
            dock: layout.build().0,
            bar: CommandBar::default(),
            typing: Typing::default(),
            clear: Vec::new(),
            bar_focused: false,
        }
    }

    pub fn viewport(&self) -> ViewportId {
        ViewportId::from_hash_of(("desk window", self.id))
    }

    /// Its panels, as they are saved.
    pub fn layout(&self) -> Layout {
        Layout::of(&self.dock, &Windows::default())
    }

    fn to_saved(&self) -> SavedDesk {
        let (pos, size) = self.place.get();
        SavedDesk {
            // Plain data: it always serialises.
            layout: serde_json::to_value(self.layout()).unwrap_or_default(),
            workspace: self.workspace.clone(),
            bars: self.bars,
            pos,
            size,
        }
    }
}

/// All of them.
#[derive(Default)]
pub struct Desks {
    list: Vec<Desk>,
    unreadable: Vec<Value>,
}

impl Desks {
    pub fn list(&self) -> &[Desk] {
        &self.list
    }

    pub fn list_mut(&mut self) -> &mut [Desk] {
        &mut self.list
    }

    pub(crate) fn restore(saved: SavedDesks) -> Self {
        let list = (1..).zip(saved.list).map(|(id, (d, layout))| Desk {
            bars: d.bars,
            place: Place::new(d.pos, d.size),
            ..Desk::new(id, &d.workspace, &layout)
        });
        Self {
            list: list.collect(),
            unreadable: saved.unreadable,
        }
    }

    pub(crate) fn to_saved(&self) -> Vec<Value> {
        let open = self.list.iter().map(Desk::to_saved);
        let open = open.map(|d| serde_json::to_value(d).unwrap_or_default());
        open.chain(self.unreadable.iter().cloned()).collect()
    }

    /// The ids of their panels.
    pub(crate) fn ids(&self) -> impl Iterator<Item = u32> {
        let tabs = self.list.iter().flat_map(|d| d.dock.iter_all_tabs());
        tabs.map(|(_, p)| p.id)
    }

    /// Gives a new id to the panels whose id is one of `taken` or of a window before.
    pub(crate) fn renumber(&mut self, taken: impl Iterator<Item = u32>) {
        let mut seen: std::collections::BTreeSet<u32> = taken.collect();
        // Above all of them: an id that is kept is not given.
        let mut next = seen.iter().copied().chain(self.ids()).max().unwrap_or(0);
        for d in &mut self.list {
            for (_, p) in d.dock.iter_all_tabs_mut() {
                if !seen.insert(p.id) {
                    next += 1;
                    p.id = next;
                    seen.insert(next);
                }
            }
        }
    }
}

impl DeskApp {
    /// Opens another window, with the first workspace that no window shows.
    pub fn new_window(&mut self) {
        let shown: Vec<&str> = self.desks.list.iter().map(|d| &*d.workspace).collect();
        let free =
            |n: &&String| n.as_str() != self.workspaces.current() && !shown.contains(&n.as_str());
        let names = self.workspaces.names();
        let name = names.iter().find(free).unwrap_or(&names[0]).clone();
        let Some(layout) = self.workspaces.layout_of(&name, false) else {
            return;
        };
        let id = self.desks.list.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        self.desks.list.push(Desk::new(id, &name, &layout));
        self.renumber();
    }

    /// After panels came from a saved layout: every panel of every window has its own id.
    pub(crate) fn renumber(&mut self) {
        let docked = self.dock.iter_all_tabs().map(|(_, p)| p.id);
        let detached = self.windows.list().iter().map(|w| w.pane.id);
        let taken: Vec<u32> = docked.chain(detached).collect();
        self.desks.renumber(taken.into_iter());
    }

    /// The name of the workspace of the window being drawn.
    pub(crate) fn workspace(&self) -> String {
        let here = self.desks.list.iter().find(|d| d.id == self.window);
        here.map_or(self.workspaces.current(), |d| &d.workspace)
            .to_owned()
    }

    /// Shows a workspace in the window being drawn, not the main one: a copy of it, which then
    /// lives there.
    pub(crate) fn show_workspace(&mut self, name: &str, as_saved: bool) {
        let Some(layout) = self.workspaces.layout_of(name, as_saved) else {
            return;
        };
        self.dock = layout.build().0;
        // The main window's panels are in the list meanwhile.
        let here = self.window;
        let mut taken: Vec<u32> = self.desks.ids().collect();
        taken.extend(self.windows.list().iter().map(|w| w.pane.id));
        let mut next = taken.iter().copied().max().unwrap_or(0);
        for (_, p) in self.dock.iter_all_tabs_mut() {
            next = next.max(p.id) + 1;
            p.id = next;
        }
        if let Some(d) = self.desks.list.iter_mut().find(|d| d.id == here) {
            d.workspace = name.into();
        }
    }

    /// Puts what is the `k`th window's own in the place of the main one's, or back.
    fn swap_desk(&mut self, k: usize, own_bar: bool) {
        let d = &mut self.desks.list[k];
        swap(&mut self.dock, &mut d.dock);
        swap(&mut self.typing, &mut d.typing);
        swap(&mut self.clear, &mut d.clear);
        if own_bar {
            swap(&mut self.bar, &mut d.bar);
            swap(&mut self.bar_focused, &mut d.bar_focused);
        }
    }

    /// Draws the other windows.
    pub(crate) fn show_desks(&mut self, ctx: &Context, now: f64) {
        let main = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        let mut k = 0;
        while k < self.desks.list.len() {
            let d = &mut self.desks.list[k];
            let (id, viewport, own_bar) = (d.id, d.viewport(), d.bars);
            let (pos, size) = d.place.open();
            let title = format!("infl desk - {} ({})", d.workspace, id + 1);
            let mut builder = ViewportBuilder::default()
                .with_title(title)
                .with_inner_size(size);
            if let Some(pos) = pos {
                builder = builder.with_position(pos);
            }
            self.window = id;
            self.swap_desk(k, own_bar);
            let filled = self.bar.fills();
            let settings = self.settings.open;
            let mut close = false;
            let seen = ctx.show_viewport_immediate(viewport, builder, |ui, class| {
                let embedded = class == ViewportClass::EmbeddedWindow;
                close |= self.desk_window(ui, k, embedded, now);
                (!embedded).then(|| (Seen::of(ui.ctx()), ui.ctx().input(|i| i.viewport().focused)))
            });
            let filled = self.bar.fills() != filled;
            self.swap_desk(k, own_bar);
            self.window = 0;
            let settings = self.settings.open && !settings;
            if filled && !own_bar || settings {
                // The line it prepared, or the settings, are in the main window.
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            }
            if let Some((seen, focused)) = seen {
                close |= seen.close;
                if focused == Some(true) {
                    self.focus = id;
                }
                let place = &mut self.desks.list[k].place;
                place.seen(&seen);
                if let Some(to) = place.rescue(main) {
                    ctx.send_viewport_cmd_to(viewport, ViewportCommand::OuterPosition(to));
                }
            }
            if close {
                self.desks.list.remove(k);
                if self.focus == id {
                    self.focus = 0;
                }
            } else {
                k += 1;
            }
        }
    }

    /// One of them. Returns whether it is to be closed.
    fn desk_window(&mut self, ui: &mut Ui, k: usize, embedded: bool, now: f64) -> bool {
        let ctx = ui.ctx().clone();
        let salt = self.window;
        self.typing.start_frame(ctx.viewport_id());
        self.clear.clear();
        let mut close = false;
        // Embedded, the main window has read the keys and has the question line and the bar.
        if !embedded {
            self.shortcuts(&ctx);
        }
        let bars = self.desks.list[k].bars;
        egui::Panel::top(Id::unique(("desk status", salt))).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| close |= self.window_menu(ui, k));
            if bars {
                self.status(ui);
            }
        });
        if !embedded {
            if bars {
                let id = Id::unique(("desk command", salt));
                egui::Panel::bottom(id).show(ui, |ui| self.command_bar(ui));
            }
            self.show_questions(ui, now);
        }
        let central = egui::CentralPanel::default().show(ui, |ui| self.panels(ui, now));
        if !embedded && self.focus == salt {
            self.show_tip(&ctx, central.response.rect);
        }
        close
    }

    /// The menu of a window that is not the main one. Returns whether to close it.
    fn window_menu(&mut self, ui: &mut Ui, k: usize) -> bool {
        let mut close = false;
        let mut reset = false;
        let n = self.window + 1;
        let text = format!("Window {n}: {}", self.workspace());
        let mut to = None;
        ui.menu_button(text, |ui| {
            let bars = &mut self.desks.list[k].bars;
            let text = "status line and command bar";
            crate::menu::menu_check(ui, bars, text, &format!("bars of window {n}"));
            ui.separator();
            for name in self.workspaces.names() {
                if menu_item(ui, &name, &format!("show {name} in window {n}")) {
                    to = Some(name);
                }
            }
            ui.separator();
            reset = menu_item(ui, "reset", &format!("reset window {n}"));
            close = menu_item(ui, "close", &format!("close window {n}"));
        });
        if let Some(name) = to {
            self.show_workspace(&name, false);
        }
        if reset {
            self.show_workspace(&self.workspace(), true);
        }
        close
    }
}
