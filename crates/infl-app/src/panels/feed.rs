//! Feed panel: squawk text, in figures, under the state of the voice.

use egui::{Id, RichText, ScrollArea, Ui};

use super::{Viewer, toggle};
use crate::prefs::palette;
use crate::view::SquawkKind;
use crate::voice::Status;

pub fn squawk(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let status = v.session.voice_status();
    let colour = match status {
        Status::NoModel => pal.alert,
        _ => pal.dim,
    };
    ui.add(egui::Label::new(RichText::new(status.text()).color(colour)).truncate());
    ScrollArea::vertical()
        .id_salt("squawk")
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for l in &v.session.view().squawk {
                let c = match l.kind {
                    SquawkKind::Market => pal.text,
                    SquawkKind::Mine => pal.mine,
                    SquawkKind::Error => pal.bad,
                    SquawkKind::Info => pal.alert,
                };
                let text = format!("{}  {}", l.t, l.text);
                let Some(legs) = &l.legs else {
                    ui.label(RichText::new(text).color(c));
                    continue;
                };
                let id = pane.with(("legs", legs.trade_id));
                if toggle(ui, id, &text, c, None) {
                    let legs = format!("{:>10}  legs: {}", "", legs.text);
                    ui.label(RichText::new(legs).color(pal.dim));
                }
            }
        });
}
