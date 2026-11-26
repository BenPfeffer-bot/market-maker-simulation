//! Table columns: as wide as their content, unless the player dragged them.

use std::collections::BTreeMap;

use egui::{CursorIcon, Id, Rect, Role, Sense, Stroke, Ui, WidgetInfo};

use crate::prefs::palette;

/// The widths the player chose, by column, in characters. Saved with the layout.
pub type Widths = BTreeMap<String, f32>;

/// Characters: narrower could not be grabbed.
const MIN: f32 = 2.0;
const MAX: f32 = 80.0;
/// Around the text of a cell, points.
pub const PAD: f32 = 8.0;
/// What is grabbed to resize, points.
const GRAB: f32 = 6.0;

/// The width of column `name` in characters; `content`: the longest of its texts.
pub fn chars(widths: &Widths, name: &str, content: usize) -> f32 {
    match widths.get(name) {
        Some(w) if w.is_finite() => w.clamp(MIN, MAX),
        _ => (content as f32).max(MIN),
    }
}

/// Points of a character of a table.
pub fn char_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    ui.fonts_mut(|f| f.glyph_width(&font, '0'))
}

/// The longest of `texts`, in characters.
pub fn longest<'a>(texts: impl IntoIterator<Item = &'a str>) -> usize {
    let lengths = texts.into_iter().map(|t| t.chars().count());
    lengths.max().unwrap_or(0)
}

/// The right edge of a header cell, to drag: a double click gives the column its content's
/// width back. `now`: its width in characters.
pub fn resize(ui: &mut Ui, id: Id, widths: &mut Widths, name: &str, now: f32) {
    let cell = ui.max_rect();
    let x = cell.right();
    let grab = Rect::from_x_y_ranges(x - GRAB..=x, cell.y_range());
    let r = ui.interact(grab, id.with(("resize", name)), Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, format!("resize {name}")));
    let pal = palette(ui);
    let colour = if r.hovered() || r.dragged() {
        pal.dim
    } else {
        pal.grid
    };
    ui.painter()
        .vline(x - 1.0, cell.y_range(), Stroke::new(1.0, colour));
    if r.hovered() || r.dragged() {
        ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    if r.double_clicked() {
        widths.remove(name);
    } else if r.dragged() {
        // From where it was when it was grabbed: what is past an end is not lost.
        let from = ui
            .ctx()
            .input(|i| Some((i.pointer.press_origin()?.x, i.pointer.interact_pos()?.x)));
        let start_id = id.with(("start", name));
        let start = ui.data(|d| d.get_temp::<f32>(start_id)).unwrap_or(now);
        ui.data_mut(|d| d.insert_temp(start_id, start));
        if let Some((from, to)) = from {
            let w = start + (to - from) / char_width(ui).max(1.0);
            widths.insert(name.into(), w.clamp(MIN, MAX));
        }
    }
    if r.drag_stopped() {
        ui.data_mut(|d| d.remove::<f32>(id.with(("start", name))));
    }
}
