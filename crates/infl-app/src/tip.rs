//! The tip pop-up: a small card beside the panel its tip is about.
//!
//! It is placed where it covers nothing that must stay in sight, or not drawn at all. Its
//! buttons cannot have the keyboard, which is the command bar's.

use egui::{
    Area, Button, Color32, Context, Frame, Id, Margin, Order, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, Ui, Vec2,
};
use infl_core::SimTime;
use infl_guide::Cue;
use infl_guide::content::Whisper;

use crate::panels::held;
use crate::prefs::palette;
use crate::session::Session;

/// Widths tried, in points at the normal font size, the best one first.
const WIDTHS: [f32; 3] = [400.0, 620.0, 290.0];
/// Between the card and what it must not cover.
const MARGIN: f32 = 6.0;
/// A tip leaves by itself after this long in the market and, if later, in sight of the player.
pub const LIFE_MS: i64 = 3 * SimTime::MINUTE;
pub const LIFE_S: f64 = 20.0;
/// The part of the height it may take.
const TALL: f32 = 0.9;

/// Where a card of `size` goes: in `area`, off all of `clear`, as near to `panel` as can be,
/// over it as little as can be. Without a panel, towards the bottom right corner. `None`: there
/// is no room.
pub fn place(size: Vec2, panel: Option<Rect>, area: Rect, clear: &[Rect]) -> Option<Pos2> {
    let room = area.shrink(MARGIN);
    // The corners that matter: against the room, the panel, or something to keep clear of.
    let mut xs = vec![room.left(), room.right() - size.x];
    let mut ys = vec![room.top(), room.bottom() - size.y];
    for r in clear.iter().chain(&panel) {
        xs.extend([
            r.right() + MARGIN,
            r.left() - MARGIN - size.x,
            r.left(),
            r.right() - size.x,
        ]);
        ys.extend([
            r.bottom() + MARGIN,
            r.top() - MARGIN - size.y,
            r.top(),
            r.bottom() - size.y,
        ]);
    }
    let mut best: Option<([f32; 3], Pos2)> = None;
    for x in xs {
        for y in &ys {
            let at = Pos2::new(x, *y);
            let card = Rect::from_min_size(at, size);
            if !fits(card, area, clear) {
                continue;
            }
            let corner = card.right_bottom().distance(room.right_bottom());
            let cost = match panel {
                // Beside it, a margin away at most, is as good as touching it.
                Some(p) => {
                    let gap = (gap(p, card) - MARGIN - 0.5).max(0.0);
                    let over = p.intersect(card);
                    let over = if over.is_positive() { over.area() } else { 0.0 };
                    [gap, over, corner]
                }
                None => [0.0, 0.0, corner],
            };
            if best.is_none_or(|(b, _)| cost < b) {
                best = Some((cost, at));
            }
        }
    }
    best.map(|(_, at)| at)
}

/// Whether a card may be there.
pub fn fits(card: Rect, area: Rect, clear: &[Rect]) -> bool {
    area.expand(0.5).contains_rect(card) && clear.iter().all(|r| !overlap(card, *r))
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.intersect(b).is_positive()
}

/// Between two rectangles.
fn gap(a: Rect, b: Rect) -> f32 {
    let x = (b.left() - a.right()).max(a.left() - b.right()).max(0.0);
    let y = (b.top() - a.bottom()).max(a.top() - b.bottom()).max(0.0);
    x.max(y)
}

/// What the player answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    GotIt,
    Never,
    AllOff,
}

/// What the card remembers between frames.
#[derive(Default)]
pub struct TipCard {
    /// The tip that is up: what it said when it came, and when.
    up: Option<(Cue, Whisper, SimTime)>,
    why: bool,
    /// Sizes of the content by width tried, and what they were measured for.
    sizes: [Option<Vec2>; WIDTHS.len()],
    measured: Option<Measured>,
    /// The width in use.
    width: usize,
    /// Where it is drawn, this frame.
    rect: Option<Rect>,
    /// What it was placed for.
    beside: Option<Rect>,
    /// How long it was in sight, wall seconds, and the last frame it was.
    seen_s: f64,
    last: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
struct Measured {
    tip: &'static str,
    why: bool,
    scale: f32,
    area: Vec2,
}

impl TipCard {
    /// Where it is, if it is in sight.
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// The tip it shows or would show.
    pub fn tip(&self) -> Option<&'static str> {
        self.up.as_ref().map(|(c, _, _)| c.tip.id)
    }

    pub fn cue(&self) -> Option<&Cue> {
        self.up.as_ref().map(|(c, _, _)| c)
    }

    /// Asks the tutor; returns whether a tip is to be shown. Its text stays as it came: what it
    /// says of the day does not change under the eyes of the player.
    pub fn poll(&mut self, session: &mut Session) -> bool {
        let now = session.with_tutor(|t, v| {
            let cue = t.tip(v)?;
            let same = self.up.as_ref().is_some_and(|(c, _, _)| *c == cue);
            let fresh = (!same).then(|| (t.content().tip(&cue, &t.vars(v)), v.t));
            Some((cue, fresh))
        });
        let Some((cue, fresh)) = now else {
            // Hidden for now, the same text if it comes back; or gone.
            if session.tutor().up() != self.tip() {
                self.up = None;
            }
            return false;
        };
        if let Some((whisper, t)) = fresh {
            self.up = Some((cue, whisper, t));
            self.why = false;
            (self.seen_s, self.last) = (0.0, None);
        }
        true
    }

    /// Not in sight.
    pub fn hide(&mut self) {
        self.rect = None;
    }

    /// Whether it has been there long enough, in the market and in sight; `now`: wall seconds.
    pub fn expired(&mut self, session: &Session, now: f64) -> bool {
        let Some((_, _, t)) = &self.up else {
            return false;
        };
        if self.rect.is_some() {
            if let Some(last) = self.last {
                self.seen_s += (now - last).max(0.0);
            }
            self.last = Some(now);
        } else {
            self.last = None;
        }
        session.sim().time().0 - t.0 >= LIFE_MS && self.seen_s >= LIFE_S
    }

    /// Draws it. `panel`: what it is about, if it is in sight; `clear`: what it may not cover.
    pub fn show(
        &mut self,
        ctx: &Context,
        area: Rect,
        panel: Option<Rect>,
        clear: &[Rect],
        session: &Session,
    ) -> Option<Answer> {
        let (cue, whisper, t) = self.up.clone()?;
        let scale = palette(ctx).scale;
        let key = Measured {
            tip: cue.tip.id,
            why: self.why,
            scale,
            area: area.size(),
        };
        if self.measured != Some(key) {
            self.measured = Some(key);
            self.sizes = [None; WIDTHS.len()];
            self.width = 0;
            self.rect = None;
        }
        let tall = TALL * (area.height() - 2.0 * MARGIN);
        let wide = (WIDTHS[self.width] * scale).min(area.width() - 4.0 * MARGIN);
        let Some(size) = self.sizes[self.width] else {
            // Out of sight, to know how big it is.
            let mut size = Vec2::ZERO;
            Area::new(Id::unique("tip measure"))
                .fixed_pos(area.left_top())
                .constrain(false)
                .interactable(false)
                .fade_in(false)
                .show(ctx, |ui| {
                    ui.set_invisible();
                    let frame = frame(ui).show(ui, |ui| {
                        self.content(ui, &cue, &whisper, t, session, wide, tall)
                    });
                    size = frame.response.rect.size();
                });
            self.sizes[self.width] = Some(size);
            self.rect = None;
            ctx.request_repaint();
            return None;
        };
        // It stays where it is as long as it can.
        let here = self.rect.filter(|r| {
            let moved = self.beside != panel;
            r.size() == size && !moved && fits(*r, area, clear)
        });
        let at = here
            .map(|r| r.min)
            .or_else(|| place(size, panel, area, clear));
        let Some(at) = at else {
            // Another shape, next frame.
            self.width = (self.width + 1) % WIDTHS.len();
            self.rect = None;
            if self.sizes[self.width].is_none() {
                ctx.request_repaint();
            }
            return None;
        };
        self.beside = panel;
        self.rect = Some(Rect::from_min_size(at, size));
        let shown = Area::new(Id::unique("tip"))
            .order(Order::Middle)
            .fixed_pos(at)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                frame(ui)
                    .show(ui, |ui| {
                        self.content(ui, &cue, &whisper, t, session, wide, tall)
                    })
                    .inner
            });
        // A new font is in force a frame after the size it was measured with.
        let drawn = shown.response.rect.size();
        if (drawn - size).abs().max_elem() > 0.5 {
            self.sizes = [None; WIDTHS.len()];
            self.rect = None;
            ctx.request_repaint();
        }
        if shown.inner == Some(Click::Why) {
            self.why = !self.why;
        }
        match shown.inner {
            Some(Click::Answer(a)) => Some(a),
            _ => None,
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn content(
        &self,
        ui: &mut Ui,
        cue: &Cue,
        w: &Whisper,
        t: SimTime,
        session: &Session,
        wide: f32,
        tall: f32,
    ) -> Option<Click> {
        let pal = palette(ui);
        let tutor = session.tutor();
        let word = |key: &str| tutor.ui(key);
        ui.set_width(wide);
        // Not the room that egui remembers of the card before this one.
        ui.set_max_height(tall);
        // The buttons below it, always in sight.
        let line = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Button));
        let buttons = 4.0 * (line + 8.0);
        ScrollArea::vertical()
            .id_salt(("tip", cue.tip.id))
            .max_height((tall - buttons).max(line))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let title = format!("{} : {}", word("card.title"), w.title);
                    ui.label(RichText::new(title).strong().color(pal.strong));
                    let about = cue.rfq.map(|id| format!(" RFQ {id}")).unwrap_or_default();
                    ui.label(RichText::new(format!("{t}{about}")).color(pal.dim));
                });
                part(
                    ui,
                    &word("card.situation"),
                    &w.situation,
                    pal.mine,
                    pal.text,
                );
                part(ui, &word("card.reflex"), &w.reflex, pal.up, pal.strong);
                part(ui, &word("card.trap"), &w.trap, pal.bad, pal.text);
                if self.why {
                    why(ui, w);
                }
            });
        let mut clicked = None;
        ui.horizontal_wrapped(|ui| {
            for (key, click) in [
                ("card.ok", Click::Answer(Answer::GotIt)),
                ("card.why", Click::Why),
                ("card.never", Click::Answer(Answer::Never)),
                ("card.off", Click::Answer(Answer::AllOff)),
            ] {
                // Of this tip: a press on the one before does not answer this one.
                let id = Id::unique(("tip", cue.tip.id, t.0, key));
                // No FOCUSABLE: the keyboard is the command bar's.
                let button = Button::new(word(key)).sense(Sense::CLICK);
                if held(ui, id, |ui| ui.add(button).clicked()) {
                    clicked = Some(click);
                }
            }
        });
        clicked
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Click {
    Answer(Answer),
    Why,
}

fn frame(ui: &Ui) -> Frame {
    let pal = palette(ui);
    // No shadow: it would fall on the command bar.
    Frame::window(ui.style())
        .shadow(egui::Shadow::NONE)
        .stroke(Stroke::new(2.0, pal.alert))
}

/// One of the three parts: a bar, its name, its text.
fn part(ui: &mut Ui, name: &str, text: &str, bar: Color32, colour: Color32) {
    ui.add_space(3.0);
    let shown = Frame::new()
        .inner_margin(Margin {
            left: 9,
            ..Margin::ZERO
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(name).strong().color(bar));
            ui.label(RichText::new(text).color(colour));
        });
    let r = shown.response.rect;
    let stroke = Stroke::new(3.0, bar);
    ui.painter().vline(r.left() + 2.0, r.y_range(), stroke);
}

/// Why it holds on a desk.
fn why(ui: &mut Ui, w: &Whisper) {
    let pal = palette(ui);
    ui.separator();
    ui.label(RichText::new(&w.why).color(pal.text));
    ui.label(RichText::new(&w.grounds).color(pal.dim));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    const AREA: Rect = Rect {
        min: Pos2::new(0.0, 30.0),
        max: Pos2::new(1000.0, 700.0),
    };

    fn card(panel: Option<Rect>, clear: &[Rect]) -> Option<Rect> {
        let size = Vec2::new(300.0, 200.0);
        place(size, panel, AREA, clear).map(|at| Rect::from_min_size(at, size))
    }

    #[test]
    fn it_goes_beside_its_panel_and_not_over_it() {
        for panel in [
            rect(0.0, 30.0, 400.0, 670.0),
            rect(600.0, 30.0, 400.0, 670.0),
            rect(300.0, 30.0, 400.0, 300.0),
            rect(0.0, 400.0, 1000.0, 300.0),
        ] {
            let c = card(Some(panel), &[]).unwrap();
            assert!(!overlap(c, panel), "{c:?} over {panel:?}");
            assert!(gap(panel, c) <= MARGIN + 1.0, "{c:?} far from {panel:?}");
        }
    }

    #[test]
    fn over_a_panel_that_takes_everything_it_goes_to_a_corner() {
        let c = card(Some(AREA), &[]).unwrap();
        assert!(
            c.right_bottom().distance(AREA.right_bottom()) < 20.0,
            "{c:?}"
        );
        assert_eq!(card(None, &[]), Some(c), "as without a panel");
    }

    #[test]
    fn it_covers_nothing_to_keep_clear_of() {
        let panel = rect(0.0, 30.0, 400.0, 670.0);
        let clear = [
            rect(410.0, 100.0, 580.0, 300.0),
            rect(405.0, 650.0, 100.0, 20.0),
        ];
        let c = card(Some(panel), &clear).unwrap();
        assert!(fits(c, AREA, &clear), "{c:?}");
        // Without room beside its panel, over it.
        let clear = [rect(400.0, 30.0, 600.0, 670.0)];
        let c = card(Some(panel), &clear).unwrap();
        assert!(panel.contains_rect(c), "{c:?}");
    }

    #[test]
    fn without_room_there_is_no_card() {
        assert_eq!(card(None, &[AREA]), None);
        assert_eq!(card(None, &[rect(250.0, 30.0, 500.0, 670.0)]), None);
        let size = Vec2::new(300.0, 900.0);
        assert_eq!(place(size, None, AREA, &[]), None);
    }
}
