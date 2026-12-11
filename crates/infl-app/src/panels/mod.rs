//! Docked panels (PLAN.md §6). Panels read the [`Session`] and may only touch the
//! command bar (e.g. clicking an RFQ pre-fills `q <id> `); they never mutate the sim.

pub mod activity;
pub(crate) mod auction;
pub mod blotter;
pub mod bonds;
pub mod book;
mod brent;
mod brokers;
mod columns;
mod feed;
pub mod grid;
mod guide;
mod hod;
mod link;
mod macro_;
mod market;
pub(crate) mod maths;
pub mod matrix;
pub mod news;
mod pane;
pub(crate) mod platforms;
mod pnl;
pub mod risk;
pub mod saison;
pub mod sheet;
mod spreads;

use egui::{
    Color32, Id, Label, Pos2, Rect, RichText, Role, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo,
};
use infl_core::Bp8;

use crate::prefs::Palette;
use crate::session::Session;

pub use crate::price::{product_px, spread_px};

pub use brokers::BrokersView;
pub use pane::{Ask, Pane, PaneKind, Viewer, Wanted, idb_line};

/// How long a changed price stays highlighted, wall seconds.
pub const FLASH_S: f64 = 1.2;
/// Period of the pulse of an auction's flashing mids, wall seconds.
const PULSE_S: f64 = 1.0;
/// Repaint period while something moves on its own.
pub const REPAINT: std::time::Duration = std::time::Duration::from_millis(33);

/// Best bid/offer memory per line of [`crate::lines::lines`], for red/green ticks and the
/// flash on change.
#[derive(Default)]
pub struct Ticks {
    last: Vec<[Option<Bp8>; 2]>,
    /// (wall time of last change, direction +1/-1) per side.
    changed: Vec<[(f64, i8); 2]>,
}

impl Ticks {
    pub fn update(&mut self, s: &Session, now: f64) {
        let lines = crate::lines::lines(s);
        let n = lines.len();
        self.last.resize(n, [None, None]);
        self.changed.resize(n, [(f64::NEG_INFINITY, 0); 2]);
        for (i, line) in lines.iter().enumerate() {
            let top = crate::lines::top(s, line);
            for k in 0..2 {
                let px = top[k].map(|(p, _)| p);
                let old = self.last[i][k];
                if px != old {
                    if let (Some(a), Some(b)) = (old, px) {
                        self.changed[i][k] = (now, if b > a { 1 } else { -1 });
                    }
                    self.last[i][k] = px;
                }
            }
        }
    }

    /// Text colour and whether to flash, for line `i`, side index `k` (0 bid, 1 offer).
    pub fn style(&self, pal: &Palette, i: usize, k: usize, now: f64) -> (Color32, bool) {
        let Some(&(at, dir)) = self.changed.get(i).map(|c| &c[k]) else {
            return (pal.text, false);
        };
        let colour = match dir {
            1 => pal.up,
            -1 => pal.down,
            _ => pal.text,
        };
        (colour, now - at < FLASH_S)
    }
}

/// A mid with interest in the auction: it pulses on wall time `now`, underlined so that
/// colour is not the only cue. The phase is common to all, so it tells nothing more.
pub fn pulsing(pal: &Palette, text: RichText, now: f64) -> RichText {
    let level = 0.5 - 0.5 * (now * std::f64::consts::TAU / PULSE_S).cos();
    text.underline()
        .background_color(pal.alert.gamma_multiply(0.1 + 0.5 * level as f32))
}

/// Optional outright price in bp, or a dash.
pub fn px(p: Option<Bp8>) -> String {
    p.map(|p| p.to_string()).unwrap_or_else(|| "-".into())
}

/// Draws what can be pressed as `id`, wherever it is. egui names a widget by its place: in a
/// list whose rows move, a press would start on one row and end on another.
pub fn held<R>(ui: &mut Ui, id: Id, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().scope_id(id), add).inner
}

/// A line that opens and closes what is under it: `text`, then `[+ legs]`; `+` alone without a
/// text. `label` is what it
/// is called when its text does not say it. Returns whether it is open.
pub fn toggle(ui: &mut Ui, id: Id, text: &str, colour: Color32, label: Option<&str>) -> bool {
    let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let (mark, hint) = if open {
        ("-", "click: hide the legs")
    } else {
        ("+", "click: show the legs")
    };
    // After the text, so that lines start in one column.
    let shown = if text.is_empty() {
        mark.to_string()
    } else {
        format!("{text}  [{mark} legs]")
    };
    let shown = RichText::new(shown).color(colour);
    let line = Label::new(shown).selectable(false).sense(Sense::click());
    let r = held(ui, id.with("toggle"), |ui| ui.add(line)).on_hover_text(hint);
    if let Some(l) = label {
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, l));
    }
    if r.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open
}

/// EUR amount in thousands, signed: `+184k`.
pub fn eur_k(x: f64) -> String {
    format!("{:+.0}k", x / 1000.0)
}

/// A minimal line sparkline, thinned to about one point per pixel column. Returns the
/// area it covers.
pub fn sparkline<I>(ui: &mut Ui, values: I, size: Vec2, colour: Color32) -> Rect
where
    I: ExactSizeIterator<Item = f64> + Clone,
{
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let n = values.len();
    if n < 2 {
        return rect;
    }
    let (lo, hi) = values
        .clone()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let span = (hi - lo).max(1e-9);
    let stride = (n / (rect.width() as usize).max(1)).max(1);
    let last = (n - 1) as f32;
    let pts: Vec<Pos2> = values
        .enumerate()
        .filter(|(i, _)| i % stride == 0 || *i == n - 1)
        .map(|(i, v)| {
            Pos2::new(
                rect.left() + rect.width() * i as f32 / last,
                rect.bottom() - rect.height() * ((v - lo) / span) as f32,
            )
        })
        .collect();
    ui.painter().line(pts, Stroke::new(1.5, colour));
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    // 17 eighths = 2.125 bp, -170 = -21.25, -1 = -0.125, 0 has no minus.
    #[test]
    fn spread_prices_are_signed_decimal_bp() {
        for (eighths, text) in [
            (17, "+2.125"),
            (-170, "-21.250"),
            (-1, "-0.125"),
            (0, "+0.000"),
            (8, "+1.000"),
        ] {
            assert_eq!(spread_px(Bp8(eighths)), text);
        }
    }
}
