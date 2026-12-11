//! The eframe application: the panels of the desk, between the status line and the command bar.
//!
//! Wall time enters only here, as egui's frame time (`InputState::time`), and is
//! handed to the pacer as elapsed seconds; the sim itself never sees it.

use egui::{Rect, Ui};
use egui_dock::{DockArea, DockState, Style, TabPath};
use infl_core::{Instrument, Tenor};
use infl_guide::{Cue, Look, Target, Tutorial};

use crate::brokers::Question;
use crate::coach::Coach;
use crate::command_bar::{CommandBar, Routed, route};
use crate::debrief::DebriefView;
use crate::desks::Desks;
use crate::keymap::Keymap;
use crate::layout::{self, Layout, MAX_DEPTH, MAX_PANES, Preset};
use crate::panels::auction::AuctionPopup;
use crate::panels::blotter::Tab;
use crate::panels::book::{BookView, Notes};
use crate::panels::platforms::PlatformPopups;
use crate::panels::{Ask, Pane, PaneKind, REPAINT, Ticks, Viewer, Wanted};
use crate::prefs::Prefs;
use crate::question::QuestionLine;
use crate::session::{Session, SessionPrefs};
use crate::settings::Settings;
use crate::start::Choices;
use crate::store::{self, Aside, Saved};
use crate::talk::Talk;
use crate::tip::{Answer, TipCard};
use crate::tutor::{Show, TipPrefs};
use crate::typing::Typing;
use crate::voice::VoicePrefs;
use crate::windows::Windows;
use crate::workspace::Workspaces;
use infl_guide::maths::MathsPrefs;

/// Id of the command bar's text field.
pub const COMMAND_BAR_ID: &str = "command_bar";

/// What the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Desk,
    Debrief,
}

pub struct DeskApp {
    pub session: Session,
    pub bar: CommandBar,
    pub dock: DockState<Pane>,
    /// Panels in their own OS windows.
    pub windows: Windows,
    pub workspaces: Workspaces,
    pub prefs: Prefs,
    /// Which tips are wanted.
    pub tips: TipPrefs,
    /// Scores of the exercises of the mathematics of the curve.
    pub maths: MathsPrefs,
    /// What the sessions to come start with.
    pub next_session: SessionPrefs,
    pub keymap: Keymap,
    /// The player's notes on the lines of the book.
    pub notes: Notes,
    pub voice_prefs: VoicePrefs,
    /// Push to talk.
    pub talk: Talk,
    /// What was found in the storage and could not be read.
    aside: Vec<Aside>,
    /// What the windows are dressed with.
    applied: Option<Prefs>,
    pub(crate) settings: Settings,
    pub(crate) typing: Typing,
    pub screen: Screen,
    /// Built on first use, then kept: the session is over, it cannot change.
    pub debrief: Option<DebriefView>,
    pub(crate) auction: AuctionPopup,
    pub(crate) platforms: PlatformPopups,
    /// The tip pop-up.
    pub tip: TipCard,
    /// What the brokers wait for, this frame.
    pub(crate) questions: Vec<Question>,
    pub(crate) question_line: QuestionLine,
    /// What a key that answers would answer, and since when.
    pub(crate) key_arming: crate::question::KeyArming,
    /// Parts of the window a tip may not cover.
    pub(crate) clear: Vec<Rect>,
    ticks: Ticks,
    pub(crate) last_time: Option<f64>,
    /// The command bar held focus at the end of the last frame. Checked instead of
    /// the live focus because egui drops focus on Escape before our code runs.
    pub(crate) bar_focused: bool,
    /// Of the start screen, kept for the next game.
    pub(crate) choices: Option<Choices>,
    /// The other OS windows.
    pub desks: Desks,
    /// Which window is being drawn, 0 the main one, and which has the keyboard, or had it last.
    pub(crate) window: u32,
    pub focus: u32,
    /// The layer the main window's dock is drawn in.
    dock_layer: egui::LayerId,
    /// The player wants another game.
    pub new_game: bool,
    /// Where the player is in the tutorial, remembered.
    pub tutorial: Tutorial,
    pub coach: Coach,
}

impl DeskApp {
    /// `dock`: a layout, or `None` for the default one.
    pub fn new(session: Session, dock: Option<DockState<Pane>>) -> Self {
        let ten = ten_years(&session);
        let default = Preset::MarketMaking.layout(ten);
        let (built, windows) = default.build();
        Self {
            session,
            bar: CommandBar::default(),
            dock: dock.unwrap_or(built),
            windows,
            workspaces: Workspaces::new(ten),
            prefs: Prefs::default(),
            tips: TipPrefs::default(),
            maths: MathsPrefs::default(),
            next_session: SessionPrefs::default(),
            keymap: Keymap::default(),
            notes: Notes::default(),
            voice_prefs: VoicePrefs::default(),
            talk: Talk::default(),
            aside: Vec::new(),
            applied: None,
            settings: Settings::default(),
            typing: Typing::default(),
            screen: Screen::Desk,
            debrief: None,
            auction: AuctionPopup::default(),
            platforms: PlatformPopups::default(),
            tip: TipCard::default(),
            questions: Vec::new(),
            question_line: QuestionLine::default(),
            key_arming: Default::default(),
            clear: Vec::new(),
            ticks: Ticks::default(),
            last_time: None,
            bar_focused: false,
            choices: None,
            desks: Desks::default(),
            window: 0,
            focus: 0,
            dock_layer: egui::LayerId::background(),
            new_game: false,
            tutorial: Tutorial::default(),
            coach: Coach::default(),
        }
    }

    /// The desk as the player left it.
    pub fn restored(session: Session, saved: Saved) -> Self {
        let mut app = Self::new(session, None);
        app.prefs = saved.prefs;
        app.tips = saved.tips;
        app.maths = saved.maths;
        app.next_session = saved.session;
        app.choices = saved.choices;
        app.desks = Desks::restore(saved.desks);
        app.keymap = saved.keymap;
        app.notes = saved.notes;
        app.voice_prefs = saved.voice;
        app.tutorial = saved.tutorial;
        let mut notices = saved.notices;
        app.aside = saved.aside;
        let workspaces = app
            .workspaces
            .restore(saved.workspaces, saved.layout.as_ref());
        notices.extend(workspaces.notices);
        if workspaces.lost {
            app.aside.extend(saved.workspaces_text);
        }
        let layout = match saved.layout {
            Some(layout) => layout,
            // Not the current workspace: it may be the trouble.
            None => app.workspaces.start(),
        };
        app.arrange(layout);
        if saved.factory {
            app.reset_workspace();
        }
        if !notices.is_empty() {
            app.bar.message = Some((notices.join("; "), true));
        }
        app
    }

    /// Plays the tutorial from chapter `at`.
    pub fn start_course(&mut self, at: usize) {
        self.session.with_tutor(|t, v| t.start_course(at, v));
        if let Some(p) = self.session.tutor().progress() {
            self.tutorial = self.tutorial.then(p);
        }
    }

    /// Writes what [`Saved::load`] reads.
    pub fn store(&self, storage: &mut dyn eframe::Storage) {
        for a in &self.aside {
            a.keep(storage);
        }
        store::write(storage, store::DOCK_KEY, &self.layout());
        let workspaces = self.workspaces.to_saved();
        store::write(storage, store::KEYS_KEY, &self.keymap.to_saved());
        store::write(storage, store::PREFS_KEY, &self.prefs);
        store::write(storage, store::TIPS_KEY, &self.tips);
        store::write(storage, store::MATHS_KEY, &self.maths);
        store::write(storage, store::SESSION_KEY, &self.next_session);
        store::write(storage, store::NOTES_KEY, &self.notes);
        if let Some(choices) = &self.choices {
            store::write(storage, store::GAME_KEY, choices);
        }
        store::write(storage, store::WORKSPACES_KEY, &workspaces);
        store::write(storage, store::DESKS_KEY, &self.desks.to_saved());
        store::write(storage, store::VOICE_KEY, &self.voice_prefs);
        store::write(storage, store::TUTORIAL_KEY, &self.tutorial);
    }

    pub fn layout(&self) -> Layout {
        Layout::of(&self.dock, &self.windows)
    }

    /// Puts a repaired layout on the screen.
    pub fn arrange(&mut self, layout: Layout) {
        (self.dock, self.windows) = layout.build();
        self.renumber();
    }

    // ---------- workspaces ----------

    pub fn switch_workspace(&mut self, name: &str) {
        if self.window != 0 {
            self.show_workspace(name, false);
            return;
        }
        match self.workspaces.switch(name, &self.layout()) {
            Ok(layout) => self.arrange(layout),
            Err(e) => self.bar.message = Some((e, true)),
        }
    }

    pub fn save_workspace_as(&mut self, name: &str) -> Result<(), String> {
        let layout = self.layout();
        self.workspaces.save_as(name, &layout)
    }

    pub fn reset_workspace(&mut self) {
        let layout = self.workspaces.reset();
        self.arrange(layout);
    }

    // ---------- panels ----------

    /// Opens a panel in front of the last used one. Returns its id; `None`: there are too many.
    pub fn open(&mut self, kind: PaneKind) -> Option<u32> {
        let docked = self.dock.iter_all_tabs().map(|(_, p)| p.id);
        let detached = self.windows.list().iter().map(|w| w.pane.id);
        let others = self.desks.ids();
        let ids: Vec<u32> = docked.chain(detached).chain(others).collect();
        if ids.len() >= MAX_PANES {
            let text = format!("{MAX_PANES} panels are open: close one first");
            self.bar.message = Some((text, true));
            return None;
        }
        let id = ids.iter().max().map_or(1, |n| n + 1);
        self.put(Pane::new(kind, id));
        Some(id)
    }

    /// Docks a panel.
    fn put(&mut self, pane: Pane) {
        let focused = self.dock.focused_leaf();
        match focused.filter(|leaf| self.dock.leaf(*leaf).is_ok()) {
            Some(_) => self.dock.push_to_focused_leaf(pane),
            None => self.dock.push_to_first_leaf(pane),
        }
    }

    /// Moves a docked panel to its own OS window.
    pub fn detach(&mut self, id: u32) {
        let Some(path) = self.find(id) else {
            return;
        };
        let size = self.dock.leaf(path.node_path()).map(|l| l.viewport.size());
        if let Some(pane) = self.dock.remove_tab(path) {
            let known = |s: &egui::Vec2| s.is_finite() && s.x > 0.0 && s.y > 0.0;
            self.windows.add(pane, size.ok().filter(known));
        }
    }

    /// Docks the panel of an OS window again.
    pub fn attach(&mut self, id: u32) {
        if let Some(pane) = self.windows.take(id) {
            self.put(pane);
        }
    }

    pub fn attach_all(&mut self) {
        let ids: Vec<u32> = self.windows.list().iter().map(|w| w.pane.id).collect();
        for id in ids {
            self.attach(id);
        }
    }

    fn find(&self, id: u32) -> Option<TabPath> {
        self.dock.find_tab_from(|p| p.id == id)
    }

    /// Opens a copy of a panel in the dock, in front, beside it if it is docked.
    pub fn duplicate(&mut self, id: u32) -> Option<u32> {
        if let Some(pane) = self.windows.pane_mut(id) {
            let kind = pane.kind.clone();
            return self.open(kind);
        }
        let path = self.find(id)?;
        self.dock.set_focused_node_and_surface(path.node_path());
        let kind = self.dock.leaf(path.node_path()).ok()?.tabs[path.tab.0]
            .kind
            .clone();
        self.open(kind)
    }

    /// Closes a panel, the last one included.
    pub fn close(&mut self, id: u32) {
        if let Some(path) = self.find(id) {
            self.dock.remove_tab(path);
        }
        self.windows.take(id);
    }

    // ---------- frame ----------

    /// The default appearance, for a window without a desk (the debrief of a saved journal).
    pub fn setup_style(ctx: &egui::Context) {
        Prefs::default().apply(ctx);
    }

    /// One frame.
    pub fn show(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        let dt = self.last_time.map_or(0.0, |t| (now - t).max(0.0));
        self.last_time = Some(now);
        self.typing.start_frame(ui.ctx().viewport_id());
        if self.applied.as_ref() != Some(&self.prefs) {
            self.prefs = self.prefs.clone().clamped();
            self.prefs.apply(ui.ctx());
            self.applied = Some(self.prefs.clone());
        }
        self.session.with_tutor(|t, _| t.set_prefs(&self.tips));
        self.clear.clear();
        self.talk(ui.ctx(), now);
        self.shortcuts(ui.ctx());
        self.hold();
        self.session.tick(dt);
        self.ticks.update(&self.session, now);
        self.questions = self.question_line.follow(&self.session, now);
        let target = self.key_target(&self.questions);
        self.key_arming.follow(target, now);

        egui::Panel::top("status").show(ui, |ui| self.status(ui));
        egui::Panel::bottom("command").show(ui, |ui| self.command_bar(ui));
        self.coach_strip(ui);
        self.show_questions(ui, now);
        let central = egui::CentralPanel::default().show(ui, |ui| {
            if self.screen == Screen::Debrief
                && let Some(view) = &mut self.debrief
            {
                view.show(ui, dt);
                return;
            }
            self.panels(ui, now);
        });
        let ctx = ui.ctx().clone();
        self.show_windows(&ctx, now);
        if ctx.input(|i| i.viewport().focused) == Some(true) {
            self.focus = 0;
        }
        self.show_desks(&ctx, now);
        let area = central.response.rect;
        self.show_settings(&ctx, area);
        self.auction
            .show(&ctx, area, &mut self.session, &mut self.bar, now);
        let (bar, typing) = (&mut self.bar, &mut self.typing);
        self.platforms
            .show(&ctx, area, &self.session, bar, typing, now);
        if self.focus == 0 {
            self.show_tip(&ctx, area);
        }
        self.show_talk(&ctx, area);
        self.coach_overlay(&ctx);
        if let Some(p) = self.session.tutor().progress() {
            self.tutorial = self.tutorial.then(p);
        }
        // A flash pulses even paused.
        let flashing = self
            .session
            .sim()
            .auction()
            .is_some_and(|a| a.lines.iter().any(|l| l.flashing))
            || self
                .session
                .sim()
                .platforms()
                .iter()
                .flat_map(|p| p.window.iter().flatten())
                .any(|r| r.flashing);
        if flashing || !self.session.pacer().paused() && !self.session.is_over() {
            ui.ctx().request_repaint_after(REPAINT);
        }
    }

    /// The dock.
    pub(crate) fn panels(&mut self, ui: &mut Ui, now: f64) {
        if self.dock.iter_all_tabs().next().is_none() {
            ui.centered_and_justified(|ui| ui.label("no panel is open: see the Panels menu"));
            return;
        }
        let style = Style::from_egui(ui.style());
        // A tab may be dropped: the dock as it was.
        let dropping = ui.input(|i| i.pointer.any_released());
        let before = dropping.then(|| self.dock.clone());
        let mut viewer = Viewer {
            session: &mut self.session,
            bar: &mut self.bar,
            ticks: &self.ticks,
            keymap: &self.keymap,
            questions: &self.questions,
            question_line: &self.question_line,
            typing: &mut self.typing,
            notes: &mut self.notes,
            maths: &mut self.maths,
            now,
            clear: Vec::new(),
            wanted: Wanted::default(),
        };
        if self.window == 0 {
            self.dock_layer = ui.layer_id();
        }
        let mut area = DockArea::new(&mut self.dock);
        if self.window != 0 {
            area = area.id(egui::Id::unique(("dock", self.window)));
        }
        area.style(style)
            .show_add_buttons(false)
            .show_leaf_close_all_buttons(false)
            .show_leaf_collapse_buttons(false)
            .show_inside(ui, &mut viewer);
        let wanted = viewer.wanted;
        self.clear = viewer.clear;
        if let Some(before) = before.filter(|_| layout::too_deep(&self.dock)) {
            self.dock = before;
            let text = format!("no more than {MAX_DEPTH} splits on top of each other");
            self.bar.message = Some((text, true));
        }
        self.serve(wanted);
    }

    /// The panels in their own OS windows.
    fn show_windows(&mut self, ctx: &egui::Context, now: f64) {
        let mut viewer = Viewer {
            session: &mut self.session,
            bar: &mut self.bar,
            ticks: &self.ticks,
            keymap: &self.keymap,
            questions: &self.questions,
            question_line: &self.question_line,
            typing: &mut self.typing,
            notes: &mut self.notes,
            maths: &mut self.maths,
            now,
            // The other OS windows have no tip.
            clear: Vec::new(),
            wanted: Wanted::default(),
        };
        let back = self.windows.show(ctx, &mut viewer);
        let wanted = viewer.wanted;
        self.serve(wanted);
        for pane in back {
            self.put(pane);
        }
    }

    /// Does what the panels asked for while they were drawn.
    fn serve(&mut self, wanted: Wanted) {
        if let Some(line) = wanted.idb {
            self.open_idb(line);
        }
        if let Some(look) = wanted.look {
            self.look_at(look);
        }
        for ask in wanted.asks {
            self.ask(ask);
        }
        for line in self.bar.sent() {
            self.run(&line);
        }
        for a in wanted.actions {
            self.act(a);
        }
        if let Some(line) = wanted.book {
            self.open_book(line);
        }
        if wanted.maths {
            self.open_maths();
        }
    }

    /// Puts the lessons of mathematics in front: where they are, or in a new panel.
    pub fn open_maths(&mut self) {
        let is_maths = |p: &Pane| matches!(p.kind, PaneKind::Maths);
        match self.dock.find_tab_from(is_maths) {
            // The tab was just found.
            Some(path) => drop(self.dock.set_active_tab(path)),
            None => drop(self.open(PaneKind::Maths)),
        }
    }

    /// Opens a line of the book: where the book is, or in a new panel.
    pub fn open_book(&mut self, line: String) {
        let is_book = |p: &Pane| matches!(p.kind, PaneKind::Book(_));
        if let Some(path) = self.dock.find_tab_from(is_book) {
            if let Ok(leaf) = self.dock.leaf_mut(path.node_path())
                && let PaneKind::Book(view) = &mut leaf.tabs[path.tab.0].kind
            {
                view.open_line(line);
            }
            // The tab was just found.
            let _ = self.dock.set_active_tab(path);
            return;
        }
        let detached = self.windows.list().iter().find(|w| is_book(&w.pane));
        let detached = detached.map(|w| w.pane.id);
        if let Some(id) = detached
            && let Some(pane) = self.windows.pane_mut(id)
            && let PaneKind::Book(view) = &mut pane.kind
        {
            view.open_line(line);
            return;
        }
        let mut view = BookView::default();
        view.open_line(line);
        self.open(PaneKind::Book(view));
    }

    pub(crate) fn ask(&mut self, ask: Ask) {
        match ask {
            Ask::Duplicate(id) => drop(self.duplicate(id)),
            Ask::Detach(id) => self.detach(id),
        }
    }

    /// Puts the head of desk's chat in front: where it is, or a new one.
    pub fn show_hod(&mut self, ctx: &egui::Context) {
        self.screen = Screen::Desk;
        self.session.with_tutor(|t, _| t.read_messages());
        let is_hod = |p: &Pane| p.kind == PaneKind::Hod;
        if let Some(path) = self.dock.find_tab_from(is_hod) {
            // The tab was just found.
            let _ = self.dock.set_active_tab(path);
        } else if let Some(w) = self.windows.list().iter().find(|w| is_hod(&w.pane)) {
            ctx.send_viewport_cmd_to(w.id(), egui::ViewportCommand::Focus);
        } else {
            self.open(PaneKind::Hod);
        }
    }

    // ---------- brokers ----------

    /// The line of the brokers' questions, above the command bar: always there, so that nothing
    /// moves when one comes.
    pub(crate) fn show_questions(&mut self, ui: &mut Ui, now: f64) {
        if !self.session.prefs().brokers || self.session.is_over() {
            return;
        }
        let mut send = None;
        egui::Panel::bottom(egui::Id::unique(("questions", self.window))).show(ui, |ui| {
            let (all, s) = (&self.questions, &self.session);
            send = self.question_line.show(ui, all, s, &self.keymap, now);
        });
        if let Some(line) = send {
            self.run(&line);
        }
    }

    // ---------- tutor ----------

    /// Puts what a lesson asks to look at in front: where it is, or a new panel.
    pub(crate) fn look_at(&mut self, look: Look) {
        // The view itself, on its tab: the panels that stand in for it are only pointed at.
        let mut shown = true;
        if let Some(mut kind) = panels_of(look, None).into_iter().next() {
            let tab = tab_of(look);
            if let (PaneKind::Blotter(view), Some(tab)) = (&mut kind, tab) {
                view.show_tab(tab);
            }
            let name = kind.name();
            match self.dock.find_tab_from(|p| p.kind.name() == name) {
                Some(path) => {
                    if let (Some(tab), Ok(leaf)) = (tab, self.dock.leaf_mut(path.node_path()))
                        && let PaneKind::Blotter(view) = &mut leaf.tabs[path.tab.0].kind
                    {
                        view.show_tab(tab);
                    }
                    // The tab was just found.
                    let _ = self.dock.set_active_tab(path);
                }
                // Not opened, too many panels: the bar says so, and nothing was looked at.
                None => shown = self.open(kind).is_some(),
            }
        }
        if shown {
            self.session.with_tutor(|t, v| t.looked(look, v));
        }
    }

    /// Parts of the dock a tip may not cover, as last drawn.
    pub fn kept_clear(&self) -> &[Rect] {
        &self.clear
    }

    /// The tip pop-up.
    pub(crate) fn show_tip(&mut self, ctx: &egui::Context, area: Rect) {
        // The tutorial says enough.
        let coached = self.session.tutor().course().is_some();
        let wanted = self.screen == Screen::Desk && self.tips.show != Show::Off && !coached;
        if !wanted || !self.tip.poll(&mut self.session) {
            self.tip.hide();
            return;
        }
        let now = self.last_time.unwrap_or(0.0);
        if self.tip.expired(&self.session, now) {
            self.session.with_tutor(|t, _| t.dismiss());
            self.tip.hide();
            return;
        }
        let panel = self.tip.cue().and_then(|c| self.panel_of(c));
        let mut clear = std::mem::take(&mut self.clear);
        if self.window == 0 {
            clear.extend(self.auction.rect());
            clear.extend(self.platforms.rects().iter().map(|(r, _)| *r));
            clear.extend(self.settings.rect);
        }
        let answer = self.tip.show(ctx, area, panel, &clear, &self.session);
        self.clear = clear;
        let Some(answer) = answer else { return };
        let id = self.tip.tip();
        match answer {
            Answer::GotIt => {}
            Answer::Never => {
                self.tips.silenced.extend(id.map(str::to_owned));
                let text = self.session.tutor().ui("tip.never");
                self.bar.message = Some((text, false));
            }
            Answer::AllOff => {
                self.tips.show = Show::Off;
                let text = self.session.tutor().ui("tip.off");
                self.bar.message = Some((text, false));
            }
        }
        self.session.with_tutor(|t, _| t.dismiss());
        self.tip.hide();
    }

    /// Where the panel a tip is about is in the main window, if it is in sight.
    fn panel_of(&self, cue: &Cue) -> Option<Rect> {
        self.front_of(cue.tip.look, cue.target)
    }

    /// Where a panel that shows `look` is in front in the main window, if one is in sight.
    pub(crate) fn front_of(&self, look: Look, target: Option<Target>) -> Option<Rect> {
        if let Some((rect, _)) = self.floating(look) {
            return Some(rect);
        }
        panels_of(look, target)
            .into_iter()
            .find_map(|kind| {
                let leaves = self.dock.main_surface().iter().filter_map(|n| n.get_leaf());
                let mut front = leaves.filter(|l| {
                    let tab = l.tabs.get(l.active.0);
                    tab.is_some_and(|p| p.kind.name() == kind.name() && on_tab(&p.kind, look))
                });
                Some(front.next()?.rect)
            })
            .filter(|r| r.is_positive() && r.is_finite())
    }

    /// The window of the auction, or of a platform, that shows the auction view in the main
    /// window, and its layer.
    fn floating(&self, look: Look) -> Option<(Rect, egui::LayerId)> {
        if look != Look::Auction || self.window != 0 {
            return None;
        }
        let auction = self.auction.rect().zip(self.auction.layer());
        auction.or(self.platforms.rects().first().copied())
    }

    /// The layer `spot` is drawn in, where [`Self::spot_rect`] finds it: the auction's window,
    /// the dock of the main window for a panel, else the layer of its mark.
    pub(crate) fn spot_layer(
        &self,
        ctx: &egui::Context,
        spot: infl_guide::Spot,
    ) -> Option<egui::LayerId> {
        match spot {
            infl_guide::Spot::View(look) => match self.floating(look) {
                Some((_, layer)) => Some(layer),
                None => Some(self.dock_layer),
            },
            _ => crate::marks::layer(ctx, spot),
        }
    }

    /// Shows `line` on an IDB panel, in front of those it shares its place with: the first
    /// docked one, else a detached one, else a new one.
    fn open_idb(&mut self, line: usize) {
        let kind = PaneKind::Idb { pillar: line };
        let is_idb = |p: &Pane| matches!(p.kind, PaneKind::Idb { .. });
        if let Some(path) = self.dock.find_tab_from(is_idb) {
            if let Ok(leaf) = self.dock.leaf_mut(path.node_path()) {
                leaf.tabs[path.tab.0].kind = kind;
            }
            // The tab was just found.
            let _ = self.dock.set_active_tab(path);
            return;
        }
        let detached = self.windows.list().iter().find(|w| is_idb(&w.pane));
        match detached.map(|w| w.pane.id) {
            Some(id) => {
                if let Some(pane) = self.windows.pane_mut(id) {
                    pane.kind = kind;
                }
            }
            None => drop(self.open(kind)),
        }
    }

    /// Does what a line says, and tells how it went. Returns whether it was accepted.
    pub(crate) fn run(&mut self, line: &str) -> bool {
        let done = self.submit(line);
        let ok = done.is_ok();
        self.bar.message = match done {
            Ok(m) if m.is_empty() => None,
            Ok(m) => Some((format!("{line}: {m}"), false)),
            Err(e) => Some((format!("{line}: {e}"), true)),
        };
        if let Some(left) = self.session.take_warning() {
            // Accepted, but not all of it: to be seen, not typed again.
            self.bar.message = Some((left, true));
        }
        ok
    }

    /// Handles one line of the command bar.
    fn submit(&mut self, line: &str) -> Result<String, String> {
        let routed = route(line)?;
        let did = crate::coach::did_of(&routed);
        let done = match routed {
            Routed::Debrief => self.open_debrief().map(|()| "back with `desk`".into()),
            Routed::Desk => {
                self.screen = Screen::Desk;
                Ok(String::new())
            }
            routed => self.session.apply(routed),
        };
        if let (Ok(_), Some(did)) = (&done, did) {
            self.session.with_tutor(|t, v| t.did(did, v));
        }
        done
    }

    /// Ends the session and tells where its journal is.
    pub fn finish(&mut self) {
        if let Some((path, hash)) = self.session.finish() {
            println!("journal {} (hash {hash:016x})", path.display());
            println!("replay: infl-cli replay {}", path.display());
        }
    }

    pub(crate) fn open_debrief(&mut self) -> Result<(), String> {
        if self.debrief.is_none() {
            self.debrief = Some(DebriefView::of_session(&self.session)?);
        }
        self.screen = Screen::Debrief;
        Ok(())
    }
}

impl eframe::App for DeskApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.store(storage);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.finish();
    }
}

/// The 10y line of an IDB panel.
fn ten_years(session: &Session) -> usize {
    Tenor::years(10)
        .and_then(|t| session.sim().pillar_of(Instrument::HicpZc(t)))
        .unwrap_or(0)
}

/// The panels that show what a tip or a lesson is about, the best one first.
pub(crate) fn panels_of(look: Look, target: Option<Target>) -> Vec<PaneKind> {
    use PaneKind as K;
    let idb = || K::Idb { pillar: 0 };
    match (look, target) {
        (Look::Screen, Some(Target::Spread(_))) => vec![K::Spreads, K::Runs, K::grid()],
        (Look::Auction, _) => vec![K::Auctions, K::Runs, K::grid(), idb(), K::Spreads],
        (Look::Screen, _) => vec![K::Runs, K::grid(), idb(), K::Spreads],
        (Look::Risk, _) => vec![K::Risk],
        (Look::Rfqs | Look::Orders | Look::Trades, _) => vec![K::blotter()],
        (Look::Messages, _) => vec![K::Hod],
        (Look::Glossary, _) => vec![K::Guide],
        (Look::Brokers, _) => vec![K::brokers()],
        (Look::Debrief, _) => vec![],
        (Look::Idb, _) => vec![idb()],
        (Look::Grid, _) => vec![K::grid()],
        (Look::Pnl, _) => vec![K::Pnl],
        (Look::Squawk, _) => vec![K::Squawk],
        (Look::Activity, _) => vec![K::activity()],
        (Look::Macro, _) => vec![K::Macro],
        (Look::Brent, _) => vec![K::Brent],
        (Look::Spreads, _) => vec![K::Spreads],
        (Look::Book, _) => vec![K::book()],
        (Look::Maths, _) => vec![K::Maths],
        (Look::News, _) => vec![K::news()],
        (Look::Matrix, _) => vec![K::matrix()],
        (Look::Sheets, _) => vec![K::sheet()],
        (Look::Bonds, _) => vec![K::Bonds],
        (Look::Seasonality, _) => vec![K::Seasonality],
    }
}

/// A blotter shows a list of it only on its tab.
fn on_tab(kind: &PaneKind, look: Look) -> bool {
    match (kind, tab_of(look)) {
        (PaneKind::Blotter(view), Some(tab)) => view.tab == tab,
        _ => true,
    }
}

/// The tab of the blotter that shows it.
fn tab_of(look: Look) -> Option<Tab> {
    match look {
        Look::Rfqs => Some(Tab::Rfqs),
        Look::Orders => Some(Tab::Orders),
        Look::Trades => Some(Tab::Trades),
        _ => None,
    }
}
