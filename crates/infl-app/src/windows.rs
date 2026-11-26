//! Panels detached in their own OS windows: which, where, and how they come back.
//!
//! [`Windows`] knows nothing of egui's contexts, so that who is where can be tested without a
//! window; [`Windows::show`] draws them.

use std::collections::BTreeMap;

use egui::{Context, Pos2, Rect, ScrollArea, Vec2, ViewportBuilder, ViewportClass};
use egui::{ViewportCommand, ViewportId};
use serde::{Deserialize, Serialize};

use crate::keymap::Action;
use crate::panels::{Pane, Viewer};

/// Inner size of a window, points.
const SIZE: [f32; 2] = [520.0, 380.0];
pub const MIN_SIZE: [f32; 2] = [200.0, 120.0];
pub const MAX_SIZE: [f32; 2] = [8_000.0, 8_000.0];
/// No virtual screen goes further, points.
const FAR: f32 = 100_000.0;
/// Frames a window may be on no screen before it is brought back: it takes a few to be placed.
const LOST_FRAMES: u32 = 60;
/// Frames after which a window is where the system puts it.
const SETTLED_FRAMES: u32 = 4;
/// Put further than this from where it was asked to be, points: that place is gone. A menu bar
/// moves a window by less.
const PUSHED: f32 = 150.0;
/// Where it is brought back, from the corner of the main window.
const BESIDE: Vec2 = Vec2::new(60.0, 60.0);

/// A panel in its own OS window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detached {
    pub pane: Pane,
    /// Outer top left corner on the virtual screen, points.
    pub pos: Option<[f32; 2]>,
    /// Inner size, points.
    pub size: [f32; 2],
}

impl Detached {
    pub fn new(pane: Pane) -> Self {
        Self {
            pane,
            pos: None,
            size: SIZE,
        }
    }

    /// Values in range.
    pub fn repaired(self) -> Self {
        let (pos, size) = in_range(self.pos, self.size);
        Self { pos, size, ..self }
    }

    pub(crate) fn id(&self) -> ViewportId {
        ViewportId::from_hash_of(("pane", self.pane.id))
    }
}

fn in_range(pos: Option<[f32; 2]>, size: [f32; 2]) -> (Option<[f32; 2]>, [f32; 2]) {
    let mut sized = MIN_SIZE;
    for k in 0..2 {
        if size[k].is_finite() {
            sized[k] = size[k].clamp(MIN_SIZE[k], MAX_SIZE[k]);
        }
    }
    let pos = pos.filter(|p| p.iter().all(|x| x.is_finite() && x.abs() <= FAR));
    (pos, sized)
}

/// What the window system says of one of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub outer: Option<Rect>,
    pub inner: Option<Rect>,
    /// It is on a screen that exists.
    pub on_screen: bool,
    pub minimized: bool,
    /// The player closed it.
    pub close: bool,
}

impl Seen {
    pub(crate) fn of(ctx: &Context) -> Self {
        ctx.input(|i| {
            let v = i.viewport();
            Self {
                outer: v.outer_rect,
                inner: v.inner_rect,
                on_screen: v.monitor_size.is_some(),
                minimized: v.minimized.unwrap_or(false),
                close: v.close_requested(),
            }
        })
    }
}

/// What is not saved of a window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Live {
    /// Where it opened. The builder keeps it: a new value would move the window.
    opened: Option<(Option<[f32; 2]>, [f32; 2])>,
    /// Frames in a row on no screen.
    lost: u32,
    /// Frames seen somewhere.
    frames: u32,
    /// The system put it elsewhere than asked.
    pushed: bool,
    rescued: bool,
}

impl Live {
    /// Where a window that the system says is `seen` is, from where it was.
    fn seen(
        &mut self,
        seen: &Seen,
        (mut pos, mut size): (Option<[f32; 2]>, [f32; 2]),
    ) -> (Option<[f32; 2]>, [f32; 2]) {
        if !seen.minimized {
            if let Some(r) = seen.outer {
                pos = Some(r.min.into());
            }
            if let Some(r) = seen.inner {
                size = r.size().into();
            }
        }
        let lost = !seen.on_screen && !seen.minimized && seen.outer.is_some();
        self.lost = if lost { self.lost + 1 } else { 0 };
        if let Some(at) = seen.outer.filter(|_| !seen.minimized) {
            self.frames = self.frames.saturating_add(1);
            if let Some((Some(asked), _)) = self.opened
                && self.frames == SETTLED_FRAMES
            {
                self.pushed = at.min.distance(asked.into()) > PUSHED;
            }
        }
        in_range(pos, size)
    }

    fn rescue(&mut self, main: Option<Pos2>) -> Option<Pos2> {
        if self.rescued || !self.pushed && self.lost < LOST_FRAMES {
            return None;
        }
        self.rescued = true;
        Some(main.unwrap_or_default() + BESIDE)
    }
}

/// Where a window of any kind is, and whether it must be brought back on a screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pos: Option<[f32; 2]>,
    size: [f32; 2],
    live: Live,
}

impl Place {
    /// In range.
    pub fn new(pos: Option<[f32; 2]>, size: [f32; 2]) -> Self {
        let (pos, size) = in_range(pos, size);
        let live = Live::default();
        Self { pos, size, live }
    }

    pub fn get(&self) -> (Option<[f32; 2]>, [f32; 2]) {
        (self.pos, self.size)
    }

    /// The window opens: where and how big. The same at every call.
    pub fn open(&mut self) -> (Option<[f32; 2]>, [f32; 2]) {
        *self.live.opened.get_or_insert((self.pos, self.size))
    }

    /// Follows it.
    pub fn seen(&mut self, seen: &Seen) {
        (self.pos, self.size) = self.live.seen(seen, (self.pos, self.size));
    }

    /// Where to put it, its screen gone: beside the main window, once.
    pub fn rescue(&mut self, main: Option<Pos2>) -> Option<Pos2> {
        self.live.rescue(main)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Windows {
    list: Vec<Detached>,
    live: BTreeMap<u32, Live>,
}

impl Windows {
    pub fn new(list: Vec<Detached>) -> Self {
        Self {
            list,
            live: BTreeMap::new(),
        }
    }

    pub fn list(&self) -> &[Detached] {
        &self.list
    }

    pub fn pane_mut(&mut self, id: u32) -> Option<&mut Pane> {
        self.list
            .iter_mut()
            .map(|w| &mut w.pane)
            .find(|p| p.id == id)
    }

    /// Opens a window for `pane`, `size` big if given.
    pub fn add(&mut self, pane: Pane, size: Option<Vec2>) {
        let mut w = Detached::new(pane);
        if let Some(size) = size {
            w.size = size.into();
        }
        self.list.push(w.repaired());
    }

    /// Closes a window and gives its panel back.
    pub fn take(&mut self, id: u32) -> Option<Pane> {
        let at = self.list.iter().position(|w| w.pane.id == id)?;
        self.live.remove(&id);
        Some(self.list.remove(at).pane)
    }

    /// Follows a window. Returns its panel if the player closed it: it goes back to the dock.
    pub fn seen(&mut self, id: u32, seen: &Seen) -> Option<Pane> {
        if seen.close {
            return self.take(id);
        }
        let w = self.list.iter_mut().find(|w| w.pane.id == id)?;
        let live = self.live.entry(id).or_default();
        (w.pos, w.size) = live.seen(seen, (w.pos, w.size));
        None
    }

    /// A window opens: where and how big. The same at every call.
    pub fn open(&mut self, id: u32) -> Option<(Option<[f32; 2]>, [f32; 2])> {
        let w = self.list.iter().find(|w| w.pane.id == id)?;
        let live = self.live.entry(id).or_default();
        Some(*live.opened.get_or_insert((w.pos, w.size)))
    }

    /// Where to put a window whose screen is gone, beside the main one, once.
    pub fn rescue(&mut self, id: u32, main: Option<Pos2>) -> Option<Pos2> {
        self.live.get_mut(&id)?.rescue(main)
    }

    /// Draws every window. Returns the panels to dock again.
    pub fn show(&mut self, ctx: &Context, viewer: &mut Viewer<'_>) -> Vec<Pane> {
        let main = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min);
        let mut back = Vec::new();
        for n in 0..self.list.len() {
            let id = self.list[n].pane.id;
            let Some((pos, size)) = self.open(id) else {
                continue;
            };
            let w = &mut self.list[n];
            let title = w.pane.title(viewer.session);
            let mut builder = ViewportBuilder::default()
                .with_title(&title)
                .with_min_inner_size(MIN_SIZE)
                .with_inner_size(size);
            if let Some(pos) = pos {
                builder = builder.with_position(pos);
            }
            let filled = viewer.bar.fills();
            let mut attach = false;
            let seen = ctx.show_viewport_immediate(w.id(), builder, |ui, class| {
                // Embedded, the main window has read the keys.
                if class != ViewportClass::EmbeddedWindow && !ui.text_edit_focused() {
                    let actions = viewer.keymap.pressed(ui.ctx());
                    viewer.wanted.actions.extend(actions);
                }
                let mut contents = |ui: &mut egui::Ui| {
                    attach |= crate::menu::labelled_button(
                        ui,
                        "attach",
                        &format!("attach {}", w.pane.kind.name()),
                    );
                    ScrollArea::both()
                        .id_salt("window")
                        .auto_shrink(false)
                        .show(ui, |ui| viewer.show(ui, &mut w.pane));
                };
                if class == ViewportClass::EmbeddedWindow {
                    contents(ui);
                    None
                } else {
                    egui::CentralPanel::default().show(ui, contents);
                    Some(Seen::of(ui.ctx()))
                }
            });
            let template = |a: &Action| matches!(a, Action::Template(_));
            let template = viewer.wanted.actions.iter().any(template);
            if viewer.bar.fills() != filled || template {
                // The line it prepared is in the main window.
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
            }
            let mut seen = seen.unwrap_or_default();
            seen.close |= attach;
            back.push((self.list[n].pane.id, self.list[n].id(), seen));
        }
        back.into_iter()
            .filter_map(|(id, viewport, seen)| {
                let pane = self.seen(id, &seen);
                if let Some(to) = self.rescue(id, main) {
                    ctx.send_viewport_cmd_to(viewport, ViewportCommand::OuterPosition(to));
                }
                pane
            })
            .collect()
    }
}
