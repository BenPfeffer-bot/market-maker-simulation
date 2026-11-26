//! Activity log panel.

use egui::{Id, Label, RichText, TextEdit, Ui};
use egui_extras::{Column as Width, TableBuilder};
use infl_core::Party;
use serde::{Deserialize, Serialize};

use super::Viewer;
use crate::activity::{Activity, Kind, Line};
use crate::menu::menu_check;
use crate::prefs::palette;

/// What a log shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityView {
    pub hidden: Vec<Kind>,
    /// Words that a line must all have.
    pub search: String,
}

/// The lines to show with their texts, the oldest first.
pub fn arrange<'a>(
    activity: &'a Activity,
    view: &ActivityView,
    label: impl Fn(Party) -> String,
) -> Vec<(&'a Line, String)> {
    let words: Vec<String> = view
        .search
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    activity
        .lines()
        .filter(|l| !view.hidden.contains(&l.kind))
        .map(|l| (l, l.full_text(&label)))
        .filter(|(l, text)| {
            let text = format!("{} {} {text}", l.t, l.kind.word()).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .collect()
}

pub fn activity(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut ActivityView, pane: Id) {
    let pal = palette(ui);
    ui.horizontal_wrapped(|ui| {
        for k in Kind::ALL {
            let mut on = !view.hidden.contains(&k);
            if menu_check(ui, &mut on, k.word(), &format!("show {}", k.word())) {
                view.hidden.retain(|h| *h != k);
                if !on {
                    view.hidden.push(k);
                }
            }
        }
        let field = TextEdit::singleline(&mut view.search)
            .id(pane.with("search"))
            .hint_text("search")
            .desired_width(120.0 * pal.scale);
        let r = ui.add(field);
        v.typing.track(&r);
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_label("search"));
    });
    let sim = v.session.sim();
    let label = |p| sim.client_label(p);
    let lines = arrange(&v.session.view().activity, view, label);
    if lines.is_empty() {
        ui.label(RichText::new("nothing matches").color(pal.dim));
        return;
    }
    let height = ui.text_style_height(&egui::TextStyle::Monospace) + pal.gap;
    TableBuilder::new(ui)
        .id_salt(pane.with("activity"))
        .striped(true)
        .auto_shrink(false)
        .max_scroll_height(f32::INFINITY)
        .min_scrolled_height(0.0)
        .stick_to_bottom(true)
        .column(Width::remainder().clip(true))
        .body(|body| {
            body.rows(height, lines.len(), |mut row| {
                let (l, text) = &lines[row.index()];
                let colour = match l.kind {
                    _ if l.mine => pal.mine,
                    Kind::Print | Kind::Hod => pal.alert,
                    Kind::Command => pal.bad,
                    _ => pal.text,
                };
                let text = format!("{}  {:<7}  {text}", l.t, l.kind.word());
                row.col(|ui| {
                    let text = RichText::new(text).color(colour);
                    ui.add(Label::new(text).truncate());
                });
            });
        });
}
