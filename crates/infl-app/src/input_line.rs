//! The command line at the bottom of the main window.

use crate::marks::{Rank, mark};
use egui::{Align2, Event, Id, Key, Modifiers, Rect, RichText, TextEdit, TextStyle, Ui};
use infl_guide::Spot;

use crate::app::{COMMAND_BAR_ID, DeskApp};
use crate::autofill::{self, Completion};
use crate::prefs::palette;

impl DeskApp {
    /// The examples shown in the empty bar, priced off the screen: a line typed as shown is a
    /// sensible one.
    pub fn bar_hint(&mut self) -> String {
        self.session.with_tutor(|t, v| {
            let rfq = match v.rfqs.is_empty() {
                true => "",
                false => "q {open_rfq} {rfq_quote} · ",
            };
            let line =
                format!("{rfq}10y {{under10}}/{{over10}} 25 · lift 10y 25 · pause · x10 · help");
            t.vars(v).fill(&line)
        })
    }

    pub(crate) fn command_bar(&mut self, ui: &mut Ui) {
        let pal = palette(ui);
        // Keys handled before the text field sees them, only while it has focus, so
        // other widgets (e.g. the IDB pillar combo) keep their keyboard.
        let bar_id = match self.window {
            0 => Id::unique(COMMAND_BAR_ID),
            n => Id::unique((COMMAND_BAR_ID, n)),
        };
        // Escape closed the list of the line as it was: any change to it opens it again.
        if self.bar.closed.as_deref() != Some(self.bar.input.as_str()) {
            self.bar.closed = None;
        }
        let popup = egui::Popup::is_any_open(ui.ctx());
        let elsewhere = popup || self.typing_elsewhere();
        let focused = self.bar_focused && !elsewhere;
        // Completion, only with the text cursor at the end of what is typed.
        let at_end = egui::text_edit::TextEditState::load(ui.ctx(), bar_id)
            .and_then(|s| s.cursor.char_range())
            .is_none_or(|r| {
                let end = egui::text::CharIndex(self.bar.input.chars().count());
                r.is_empty() && r.primary.index == end
            });
        let listed = focused
            && at_end
            && !self.bar.input.is_empty()
            && self.bar.closed.as_deref() != Some(self.bar.input.as_str());
        let cands = match listed {
            true => autofill::complete(&self.bar.input, &self.session.autofill()),
            false => Vec::new(),
        };
        if self.bar.pick.0 != self.bar.input {
            self.bar.pick = (self.bar.input.clone(), 0);
        }
        let mut pick = self.bar.pick.1.min(cands.len().saturating_sub(1));
        let (toggle, up, down, esc, accept) = ui.input_mut(|i| {
            if !focused {
                return (false, false, false, false, false);
            }
            let toggle = self.bar.input.is_empty() && i.consume_key(Modifiers::NONE, Key::Space);
            if toggle {
                i.events
                    .retain(|e| !matches!(e, Event::Text(t) if t == " "));
            }
            let accept = !cands.is_empty()
                && (i.consume_key(Modifiers::NONE, Key::Tab)
                    || i.consume_key(Modifiers::NONE, Key::ArrowRight));
            (
                toggle,
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Escape),
                accept,
            )
        });
        if toggle {
            self.toggle_pause();
        }
        // With the list open, the arrows move in it and Escape closes it; else history and
        // clearing the line.
        match (cands.is_empty(), up, down, esc) {
            (false, true, _, _) => pick = pick.saturating_sub(1),
            (false, _, true, _) => pick = (pick + 1).min(cands.len() - 1),
            (false, _, _, true) => self.bar.closed = Some(self.bar.input.clone()),
            (true, true, _, _) => self.bar.older(),
            (true, _, true, _) => self.bar.newer(),
            (true, _, _, true) => self.bar.input.clear(),
            _ => {}
        }
        self.bar.pick.1 = pick;
        let mut accepted = accept.then_some(pick);
        let cands = match self.bar.closed.as_deref() == Some(self.bar.input.as_str()) {
            true => Vec::new(),
            false => cands,
        };
        let hint = self.bar_hint();
        ui.horizontal(|ui| {
            ui.label(RichText::new(">").strong());
            let out = TextEdit::singleline(&mut self.bar.input)
                .id(bar_id)
                .font(TextStyle::Monospace)
                .desired_width((ui.available_width() - 420.0 * pal.scale).max(360.0))
                .hint_text(hint)
                .show(ui);
            let resp = out.response;
            if resp.changed() {
                // The list was made from the line before this frame's keys.
                ui.ctx().request_repaint();
            }
            // The rest of the picked proposal, dim after what is typed.
            if let Some(rest) = cands
                .get(pick)
                .and_then(|c| c.insert.strip_prefix(self.bar.input.as_str()))
            {
                let at = out.galley_pos + egui::vec2(out.galley.rect.width(), 0.0);
                let font = TextStyle::Monospace.resolve(ui.style());
                ui.painter_at(resp.rect)
                    .text(at, Align2::LEFT_TOP, rest, font, pal.dim);
            }
            if !cands.is_empty() {
                accepted = accepted.or(completion_list(ui, bar_id, resp.rect, &cands, pick));
            }
            ui.ctx()
                .accesskit_node_builder(resp.id, |node| node.set_label("command bar"));
            mark(ui, Spot::CommandBar, Rank::First, resp.rect);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                let line = self.bar.take();
                if !self.run(&line) {
                    // Keep the line so it can be fixed.
                    self.bar.set(line);
                }
            }
            if let Some(c) = accepted.and_then(|k| cands.get(k)) {
                self.bar.set(c.insert.clone());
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

/// Rows of the completion list at most: it fits above the line at 900×600.
const LISTED: usize = 8;

/// The proposals above the line, the picked one highlighted; the one clicked, if any.
fn completion_list(
    ui: &Ui,
    bar_id: Id,
    line: Rect,
    cands: &[Completion],
    pick: usize,
) -> Option<usize> {
    let pal = palette(ui);
    let first = (pick + 1).saturating_sub(LISTED);
    let mut clicked = None;
    egui::Area::new(bar_id.with("autofill"))
        .order(egui::Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(line.left_top() - egui::vec2(0.0, 2.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                egui::Grid::new(bar_id.with("autofill rows"))
                    .spacing([16.0 * pal.scale, 2.0])
                    .show(ui, |ui| {
                        for (k, c) in cands.iter().enumerate().skip(first).take(LISTED) {
                            let label = RichText::new(&c.label).monospace();
                            let r = ui.selectable_label(k == pick, label);
                            ui.ctx().accesskit_node_builder(r.id, |n| {
                                n.set_label(format!("completion {}", c.label));
                            });
                            if r.clicked() {
                                clicked = Some(k);
                            }
                            let detail = c.detail.as_deref().unwrap_or_default();
                            ui.label(RichText::new(detail).color(pal.dim));
                            ui.end_row();
                        }
                    });
                if cands.len() > LISTED {
                    let more = format!("{} of {}", pick + 1, cands.len());
                    ui.label(RichText::new(more).small().color(pal.dim));
                }
            });
        });
    clicked
}
