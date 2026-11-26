//! The command line at the bottom of the main window.

use egui::{Event, Id, Key, Modifiers, RichText, TextEdit, TextStyle, Ui};

use crate::app::{COMMAND_BAR_ID, DeskApp};
use crate::prefs::palette;

impl DeskApp {
    pub(crate) fn command_bar(&mut self, ui: &mut Ui) {
        let pal = palette(ui);
        // Keys handled before the text field sees them, only while it has focus, so
        // other widgets (e.g. the IDB pillar combo) keep their keyboard.
        let bar_id = match self.window {
            0 => Id::unique(COMMAND_BAR_ID),
            n => Id::unique((COMMAND_BAR_ID, n)),
        };
        let popup = egui::Popup::is_any_open(ui.ctx());
        let elsewhere = popup || self.typing_elsewhere();
        let focused = self.bar_focused && !elsewhere;
        let (toggle, up, down, esc) = ui.input_mut(|i| {
            if !focused {
                return (false, false, false, false);
            }
            let toggle = self.bar.input.is_empty() && i.consume_key(Modifiers::NONE, Key::Space);
            if toggle {
                i.events
                    .retain(|e| !matches!(e, Event::Text(t) if t == " "));
            }
            (
                toggle,
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if toggle {
            self.toggle_pause();
        }
        if up {
            self.bar.older();
        }
        if down {
            self.bar.newer();
        }
        if esc {
            self.bar.input.clear();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(">").strong());
            let resp = ui.add(
                TextEdit::singleline(&mut self.bar.input)
                    .id(bar_id)
                    .font(TextStyle::Monospace)
                    .desired_width((ui.available_width() - 420.0 * pal.scale).max(360.0))
                    .hint_text(
                        "q 12 244.875 · 10y 244.875/245.125 25 · lift 10y 25 · pause · x10 · help",
                    ),
            );
            ui.ctx()
                .accesskit_node_builder(resp.id, |node| node.set_label("command bar"));
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let line = self.bar.take();
                if !self.run(&line) {
                    // Keep the line so it can be fixed.
                    self.bar.set(line);
                }
            }
            if std::mem::take(&mut self.bar.cursor_to_end)
                && let Some(mut st) = egui::text_edit::TextEditState::load(ui.ctx(), resp.id)
            {
                let end = egui::text::CCursor::new(self.bar.input.chars().count());
                st.cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(end)));
                st.store(ui.ctx(), resp.id);
            }
            // Always focused (the desk is driven from the keyboard), except while a
            // popup is open or an auction size is being typed.
            if !elsewhere {
                resp.request_focus();
            }
            self.bar_focused = !elsewhere;
            if let Some((m, err)) = &self.bar.message {
                let m = RichText::new(m).color(if *err { pal.bad } else { pal.dim });
                ui.add(egui::Label::new(m).truncate());
            }
        });
    }
}
