//! Menus of the status line.

use egui::Ui;
use infl_guide::{Menu, Spot};

use crate::app::DeskApp;
use crate::marks::{Rank, mark};
use crate::panels::{Ask, PaneKind};

impl DeskApp {
    pub(crate) fn menus(&mut self, ui: &mut Ui) {
        let mut open = None;
        let mut attach = false;
        let mut asked = None;
        let mut window = false;
        let used = self.dock.find_active_focused();
        let used = used.map(|(_, p)| (p.id, p.kind.name()));
        let panels = ui.menu_button("Panels", |ui| {
            for kind in PaneKind::all() {
                if menu_item(ui, kind.name(), &format!("open {}", kind.name())) {
                    open = Some(kind);
                }
            }
            if let Some((id, name)) = &used {
                ui.separator();
                for (verb, ask) in [
                    ("Duplicate", Ask::Duplicate(*id)),
                    ("Detach", Ask::Detach(*id)),
                ] {
                    let text = format!("{verb} {name}");
                    if menu_item(ui, &text, &text) {
                        asked = Some(ask);
                    }
                }
            }
            ui.separator();
            window = menu_item(ui, "new window", "new window");
            let any = !self.windows.list().is_empty();
            let all = egui::Button::new("attach all windows");
            if ui.add_enabled(any, all).clicked() {
                attach = true;
                ui.close();
            }
        });
        mark(
            ui,
            Spot::Menu(Menu::Panels),
            Rank::First,
            panels.response.rect,
        );
        if let Some(ask) = asked {
            self.ask(ask);
        }
        if attach {
            self.attach_all();
        }
        if window {
            self.new_window();
        }
        let mut to = None;
        let current = self.workspace();
        let workspace = ui.menu_button(format!("Workspace: {current}"), |ui| {
            for name in self.workspaces.names() {
                if menu_item(ui, &name, &format!("switch to {name}")) {
                    to = Some(name);
                }
            }
        });
        mark(
            ui,
            Spot::Menu(Menu::Workspace),
            Rank::First,
            workspace.response.rect,
        );
        if let Some(name) = to
            && name != current
        {
            self.switch_workspace(&name);
        }
        let settings = ui.selectable_label(self.settings.open, "Settings");
        mark(ui, Spot::Menu(Menu::Settings), Rank::First, settings.rect);
        if settings.clicked() {
            self.settings.open = !self.settings.open;
        }
        if let Some(kind) = open {
            self.open(kind);
        }
    }
}

/// An entry that closes its menu.
pub(crate) fn menu_item(ui: &mut Ui, text: &str, label: &str) -> bool {
    let clicked = labelled_button(ui, text, label);
    if clicked {
        ui.close();
    }
    clicked
}

/// A choice that leaves its menu open. Returns whether it changed.
pub(crate) fn menu_check(ui: &mut Ui, on: &mut bool, text: &str, label: &str) -> bool {
    let r = ui.checkbox(on, text);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(label));
    r.clicked()
}

/// A button called `label` when its text does not say it all.
pub(crate) fn labelled_button(ui: &mut Ui, text: &str, label: &str) -> bool {
    let r = ui.button(text);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(label));
    r.clicked()
}
