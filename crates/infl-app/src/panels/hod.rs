//! Head-of-desk chat.

use egui::{Id, RichText, ScrollArea, Ui};

use super::{Viewer, held};
use crate::prefs::palette;

pub fn hod(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let mut ack = false;
    let view = v.session.view();
    if view.unacked_hod() > 0 {
        // Another button with each message: one that comes under a press was not read.
        let id = pane.with(("ack", view.hod.len()));
        ack = held(ui, id, |ui| ui.button("ack (or type `ack`)").clicked());
    }
    ScrollArea::vertical()
        .id_salt("hod")
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for m in &v.session.view().hod {
                let t = RichText::new(format!("{}  {}", m.t, m.text));
                ui.label(if m.acked {
                    t.color(pal.dim)
                } else {
                    t.color(pal.alert).strong()
                });
            }
        });
    if ack {
        let _ = v.session.submit("ack");
    }
}
