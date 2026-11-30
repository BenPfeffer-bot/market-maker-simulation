//! The settings window: workspaces, appearance, shortcuts, tips, the next session.

use egui::{Align2, Context, Grid, Id, Rect, RichText, TextEdit, Ui, Vec2, Window};

use crate::app::DeskApp;
use crate::keymap::{Action, text};
use crate::menu::labelled_button;
use crate::panels::held;
use crate::prefs::palette;
use crate::tutor::Show;
use crate::typing::Typing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Workspaces,
    Appearance,
    Shortcuts,
    Tips,
    Session,
    Voice,
}

/// What the window remembers between frames.
#[derive(Default)]
pub struct Settings {
    pub open: bool,
    tab: Tab,
    /// Name being typed for a workspace.
    name: String,
    /// Line being typed for a template.
    template: String,
    /// The action whose new keys are awaited.
    pub(crate) capturing: Option<Action>,
    /// Where the window is, if it is open.
    pub(crate) rect: Option<Rect>,
}

/// At the normal font size, points.
const SIZE: Vec2 = Vec2::new(600.0, 500.0);
/// Kept clear around it.
const MARGIN: f32 = 8.0;

impl DeskApp {
    /// Draws the window over `area`, if it is open.
    pub(crate) fn show_settings(&mut self, ctx: &Context, area: Rect) {
        self.settings.rect = None;
        if !self.settings.open {
            // Closed from the status line while keys were awaited.
            self.settings.capturing = None;
            return;
        }
        let room = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(60.0));
        let mut open = true;
        let shown = Window::new("SETTINGS")
            .id(Id::unique("settings"))
            .open(&mut open)
            .collapsible(false)
            .scroll([true, true])
            .default_size((palette(ctx).scale * SIZE).min(room))
            .max_size(room)
            .pivot(Align2::LEFT_TOP)
            .default_pos(area.left_top() + Vec2::splat(MARGIN))
            .constrain_to(area)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings.tab, Tab::Workspaces, "WORKSPACES");
                    ui.selectable_value(&mut self.settings.tab, Tab::Appearance, "APPEARANCE");
                    ui.selectable_value(&mut self.settings.tab, Tab::Shortcuts, "SHORTCUTS");
                    let tips = self.session.tutor().ui("settings.tab");
                    ui.selectable_value(&mut self.settings.tab, Tab::Tips, tips);
                    ui.selectable_value(&mut self.settings.tab, Tab::Session, "SESSION");
                    ui.selectable_value(&mut self.settings.tab, Tab::Voice, "VOICE");
                });
                ui.separator();
                match self.settings.tab {
                    Tab::Workspaces => self.workspace_settings(ui),
                    Tab::Appearance => self.prefs.show(ui),
                    Tab::Shortcuts => self.shortcut_settings(ui),
                    Tab::Tips => self.tip_settings(ui),
                    Tab::Session => self.session_settings(ui),
                    Tab::Voice => self.voice_settings(ui),
                }
            });
        self.settings.rect = shown.map(|w| w.response.rect);
        self.settings.open &= open;
        if !self.settings.open || self.settings.tab != Tab::Shortcuts {
            self.settings.capturing = None;
        }
    }

    fn workspace_settings(&mut self, ui: &mut Ui) {
        let built_in = self.workspaces.is_built_in();
        let kind = if built_in { " (built in)" } else { "" };
        ui.label(format!("current: {}{kind}", self.workspaces.current()));
        ui.horizontal(|ui| {
            ui.label("name");
            text_field(
                ui,
                &mut self.typing,
                &mut self.settings.name,
                "workspace name",
            );
            let name = self.settings.name.clone();
            let mut done = None;
            if ui.button("save as").clicked() {
                done = Some(self.save_workspace_as(&name));
            }
            if ui
                .add_enabled(!built_in, egui::Button::new("rename"))
                .clicked()
            {
                done = Some(self.workspaces.rename(&name));
            }
            match done {
                Some(Ok(())) => self.settings.name.clear(),
                Some(Err(e)) => self.bar.message = Some((e, true)),
                None => {}
            }
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!built_in, egui::Button::new("save"))
                .clicked()
            {
                let layout = self.layout();
                self.tell(|s| s.workspaces.save(&layout));
            }
            if ui.button("reset").clicked() {
                self.reset_workspace();
            }
            if ui
                .add_enabled(!built_in, egui::Button::new("delete"))
                .clicked()
            {
                self.tell(|s| {
                    let layout = s.workspaces.delete()?;
                    s.arrange(layout);
                    Ok(())
                });
            }
        });
        ui.label("reset: as last saved, or as it came.");
    }

    fn shortcut_settings(&mut self, ui: &mut Ui) {
        let pal = palette(ui);
        if ui.button("default shortcuts").clicked() {
            self.keymap.reset();
        }
        Grid::new("shortcuts").num_columns(4).show(ui, |ui| {
            for a in self.keymap.actions() {
                let name = self.keymap.name(a);
                ui.label(&name);
                let keys = match self.keymap.shortcut(a) {
                    _ if self.settings.capturing == Some(a) => {
                        RichText::new("press a key (Escape: none)").color(pal.alert)
                    }
                    Some(s) => RichText::new(text(s)).strong(),
                    None => RichText::new("-").color(pal.dim),
                };
                ui.label(keys);
                if labelled_button(ui, "change", &format!("change {name}")) {
                    self.settings.capturing = Some(a);
                }
                ui.horizontal(|ui| {
                    let bound = self.keymap.shortcut(a).is_some();
                    if bound && labelled_button(ui, "unbind", &format!("unbind {name}")) {
                        self.keymap.unbind(a);
                    }
                    if let Action::Template(n) = a
                        && labelled_button(ui, "remove", &format!("remove {name}"))
                    {
                        self.keymap.remove_template(n);
                    }
                });
                ui.end_row();
            }
        });
        ui.separator();
        ui.label("A template is put in the command bar; Enter sends it.");
        ui.horizontal(|ui| {
            let Settings { template, .. } = &mut self.settings;
            text_field(ui, &mut self.typing, template, "new template");
            if ui.button("add template").clicked() {
                let line = self.settings.template.clone();
                match self.keymap.add_template(&line) {
                    Ok(_) => self.settings.template.clear(),
                    Err(e) => self.bar.message = Some((e, true)),
                }
            }
        });
    }

    fn session_settings(&mut self, ui: &mut Ui) {
        let on = |on: bool| if on { "with" } else { "without" };
        let text = "prices given to brokers (show, check, repeat, spin)";
        ui.checkbox(&mut self.next_session.brokers, text);
        let now = self.session.prefs().brokers;
        ui.label(format!("this session is {} them", on(now)));
        if self.next_session.brokers != now {
            let next = on(self.next_session.brokers);
            ui.label(format!("the next one will be {next} them"));
        }
        ui.separator();
        let s = &self.session;
        if let Some(who) = s.who() {
            ui.label(who);
        }
        let dealers = (1..).map(infl_core::Party::Dealer);
        let others = dealers.map_while(|d| Some(s.sim().bank(d)?.name.as_str()));
        let others: Vec<&str> = others.collect();
        if !others.is_empty() {
            ui.label(format!("against {}", others.join(", ")));
        }
        let bank = s.sim().bank(infl_core::Party::Player).is_some();
        let policies = egui::Checkbox::new(&mut self.next_session.policies, crate::start::POLICIES);
        ui.add_enabled(bank, policies)
            .on_hover_text(crate::start::POLICIES_HOVER)
            .on_disabled_hover_text("only when you trade for a bank: choose one at a new game");
        let now = self.session.prefs().policies;
        ui.label(format!("this session is {} trader policies", on(now)));
        if self.next_session.policies != now {
            let next = on(self.next_session.policies);
            ui.label(format!("the next session will be {next} trader policies"));
        }
        let s = &self.session;
        let (from, to) = (s.scenario().session_start, s.scenario().session_end);
        ui.label(format!("from {from} to {to}, seed {}", s.seed()));
        ui.label("Another game: `new game`, after the close.");
        let text = "auction platforms and a board of axes, instead of the four auctions";
        ui.checkbox(&mut self.next_session.platforms, text);
        let now = self.session.prefs().platforms;
        if self.next_session.platforms != now {
            let next = on(self.next_session.platforms);
            ui.label(format!("the next session will be {next} platforms"));
        }
        let text = "quote-driven market (experimental)";
        ui.checkbox(&mut self.next_session.quotes, text);
        let now = self.session.prefs().quotes;
        ui.label(format!("this session is {} it", on(now)));
        if self.next_session.quotes != now {
            let next = on(self.next_session.quotes);
            ui.label(format!("the next session will be {next} it"));
        }
    }

    fn tip_settings(&mut self, ui: &mut Ui) {
        let tutor = self.session.tutor();
        ui.horizontal_wrapped(|ui| {
            ui.label(tutor.ui("settings.show"));
            for (show, key) in [
                (Show::All, "settings.all"),
                (Show::Serious, "settings.serious"),
                (Show::Off, "settings.off"),
            ] {
                ui.selectable_value(&mut self.tips.show, show, tutor.ui(key));
            }
        });
        ui.label(tutor.ui("settings.about"));
        ui.separator();
        if self.tips.silenced.is_empty() {
            ui.label(tutor.ui("settings.none"));
            return;
        }
        ui.label(tutor.ui("settings.silenced"));
        let mut back = None;
        for id in &self.tips.silenced {
            let title = tutor.title(id);
            let word = tutor.ui("settings.back");
            ui.horizontal_wrapped(|ui| {
                let label = format!("{word} {title}");
                let key = Id::unique(("tip back", id));
                if held(ui, key, |ui| labelled_button(ui, &word, &label)) {
                    back = Some(id.clone());
                }
                ui.label(title);
            });
        }
        if let Some(id) = back {
            self.tips.silenced.remove(&id);
        }
    }

    /// Does something, and says why not.
    fn tell(&mut self, f: impl FnOnce(&mut Self) -> Result<(), String>) {
        if let Err(e) = f(self) {
            self.bar.message = Some((e, true));
        }
    }
}

/// A field that takes the keyboard from the command bar while it is typed in.
fn text_field(ui: &mut Ui, typing: &mut Typing, value: &mut String, label: &str) {
    let field = TextEdit::singleline(value).desired_width(180.0);
    let r = ui.add(field.id(Id::unique(("settings field", label))));
    typing.track(&r);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(label));
}
