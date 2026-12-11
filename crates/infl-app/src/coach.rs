//! The coach: the lesson being played in a strip right above the command bar (the step, its
//! button, the list of the chapters), and over the desk a dim with a hole, an outline and a
//! short arrow on what the step points at.
//!
//! Like the tutor, it gives no command and writes no event. The pause it puts on while a text
//! is read is the pacer's, which the journal never sees.

use egui::{
    Color32, Context, Id, Order, Painter, Pos2, Rect, RichText, Shape, Stroke, StrokeKind, Ui,
    pos2, vec2,
};
use std::sync::LazyLock;

use infl_guide::maths::{MathsText, Theme};
use infl_guide::{COURSE, Did, Kind, Look, Spot, Step, Waits};

use crate::app::{DeskApp, panels_of};
use crate::command_bar::Routed;
use crate::marks::{self, Rank};
use crate::panels::{PaneKind, held};
use crate::prefs::palette;
use crate::session::Session;
use crate::tutor::Place;

/// The titles of the maths lessons a step links to.
static MATHS: LazyLock<MathsText> = LazyLock::new(MathsText::french);

/// How much of the veil dims what the step does not point at.
const DIM: f32 = 0.7;

/// What the coach remembers from one frame to the next.
#[derive(Default)]
pub struct Coach {
    /// The list of the chapters is unfolded.
    pub list: bool,
    /// The player asked to skip the whole tutorial: it is confirmed or not.
    pub sure: bool,
    /// The strip, as last drawn; none when there is none.
    pub strip: Option<Rect>,
    /// What was pointed at last frame, if anything was, and the layer it is drawn in.
    pub pointed: Option<(Spot, Rect)>,
    pub pointed_layer: Option<egui::LayerId>,
    /// The button of the strip that does the step, as last drawn: [`Spot::Action`].
    pub action: Option<Rect>,
    /// The step had something to point at and none of it was in sight.
    pub missing: Option<Spot>,
    /// Frames in a row the step has pointed at nothing in sight, and its id.
    lost: (&'static str, u32),
    /// The reading step or the offer the coach paused the market for.
    held: Option<&'static str>,
}

/// What the strip shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    Step(&'static Step),
    /// A chapter of the tutorial waits to be tried, skipped, or begun again.
    Offer(usize),
}

impl Shown {
    fn key(self) -> &'static str {
        match self {
            Shown::Step(s) => s.id,
            Shown::Offer(i) => COURSE[i].lesson.id,
        }
    }

    /// Read, not done: the market waits.
    fn read(self) -> bool {
        match self {
            Shown::Step(s) => s.waits_for == Waits::Read,
            Shown::Offer(_) => true,
        }
    }
}

/// What the strip shows for this session, if anything.
pub fn shown(s: &Session) -> Option<Shown> {
    let tutor = s.tutor();
    if let Some(Place::Offered(i)) = tutor.course() {
        return Some(Shown::Offer(i));
    }
    tutor.guide().step().map(Shown::Step)
}

/// The steps that show a panel. Exhaustive, so that a new panel does not compile before the
/// tutorial shows it.
pub fn shown_by(kind: &PaneKind) -> &'static [&'static str] {
    match kind {
        PaneKind::Runs => &["bureau.runs"],
        PaneKind::Idb { .. } => &["bureau.idb", "bureau.profondeur"],
        PaneKind::Grid(_) => &["bureau.grille"],
        PaneKind::Blotter(_) => &["bureau.blotter", "ordres.voir", "ordres.trades"],
        PaneKind::Risk => &["risque.voir", "risque.limites"],
        PaneKind::Pnl => &["outils.pnl"],
        PaneKind::Squawk => &["bureau.squawk"],
        PaneKind::Activity(_) => &["outils.activite"],
        PaneKind::Hod => &["bureau.chef"],
        PaneKind::Macro => &["outils.macro"],
        PaneKind::Brent => &["outils.brent"],
        PaneKind::Spreads => &["spreads.panneau"],
        PaneKind::Guide => &["outils.guide"],
        PaneKind::Brokers(_) => &["couleur.panneau"],
        PaneKind::Book(_) => &["outils.livre"],
        PaneKind::Maths => &["outils.maths"],
        PaneKind::Auctions => &["encheres.panneau"],
        PaneKind::News(_) => &["outils.news"],
        PaneKind::Matrix(_) => &["spreads.matrice"],
        PaneKind::Sheet(_) => &["outils.fiches"],
        PaneKind::Bonds => &["outils.bonds"],
        PaneKind::Seasonality => &["outils.saison"],
    }
}

/// What the desk did, of a line it accepted, that a step may wait for.
pub fn did_of(r: &Routed) -> Option<Did> {
    match r {
        Routed::Pause => Some(Did::Pause),
        Routed::Resume => Some(Did::Resume),
        Routed::Accel(_) => Some(Did::Accel),
        Routed::Ack => Some(Did::Ack),
        Routed::Help => Some(Did::Help),
        Routed::Mute(_) => Some(Did::Mute),
        Routed::Voice(_) => Some(Did::Voice),
        Routed::Debrief => Some(Did::Debrief),
        Routed::Desk => Some(Did::Desk),
        Routed::Trade(_) | Routed::Empty => None,
    }
}

/// The steps that teach a line of the command bar. Exhaustive through [`did_of`] and
/// [`infl_guide::course::teaches`].
pub fn taught_by(r: &Routed) -> &'static [&'static str] {
    match (r, did_of(r)) {
        (Routed::Trade(c), _) => infl_guide::course::teaches(c),
        (_, Some(d)) => infl_guide::course::teaches_did(d),
        (Routed::Empty, None) => &["bureau.commande"],
        (_, None) => unreachable!("every line but a trade and an empty one is done by the desk"),
    }
}

/// The view a step opens with the strip's button.
fn opens(step: &Step) -> Option<Look> {
    match step.waits_for {
        Waits::Look(look) => Some(look),
        _ => None,
    }
}

/// The name of the panel of a view, as its tab says it.
fn panel_name(look: Look) -> &'static str {
    panels_of(look, None).first().map_or("", PaneKind::name)
}

/// The view a step points at that is not in sight, to be put in front.
fn hidden(missing: Option<Spot>) -> Option<Look> {
    match missing {
        Some(Spot::View(look)) if look != Look::Auction => Some(look),
        Some(Spot::Flies | Spot::Spread) => Some(Look::Spreads),
        Some(Spot::FrLine) => Some(Look::Screen),
        Some(Spot::Linker) => Some(Look::Bonds),
        Some(Spot::Rfq | Spot::RfqResult) => Some(Look::Rfqs),
        _ => None,
    }
}

enum Pressed {
    Next,
    Open(Look),
    /// The maths lesson of the step.
    Maths(Theme),
    SkipStep,
    Leave,
    Try,
    SkipChapter,
    SkipAll,
    Sure(bool),
}

impl DeskApp {
    /// Pauses the market while a text is read, and lets it go once it is.
    pub(crate) fn hold(&mut self) {
        if self.session.tutor().course().is_none() {
            return;
        }
        let now = shown(&self.session).filter(|s| s.read()).map(Shown::key);
        if now == self.coach.held {
            return;
        }
        let paused = self.session.pacer().paused();
        if self.coach.held.take().is_some() && paused {
            let _ = self.session.apply(Routed::Resume);
        }
        if now.is_some() && !self.session.pacer().paused() && !self.session.is_over() {
            let _ = self.session.apply(Routed::Pause);
            self.coach.held = now;
        }
    }

    /// The strip, docked just above the command bar.
    pub(crate) fn coach_strip(&mut self, ui: &mut Ui) {
        let Some(shown) = shown(&self.session) else {
            self.coach.strip = None;
            self.coach.action = None;
            self.coach.sure = false;
            // Nothing pointed at, nothing scrolled to.
            marks::want(ui.ctx(), &[]);
            return;
        };
        let spots = match shown {
            Shown::Step(s) => s.spots,
            Shown::Offer(_) => &[],
        };
        marks::want(ui.ctx(), spots);
        let fill = ui.visuals().window_fill;
        let frame = |top, bottom| {
            egui::Frame::new().fill(fill).inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top,
                bottom,
            })
        };
        // Two panels: the buttons right above the command bar, the text above them. A panel is
        // sized on the frame before, so a text that grows moves only the text, never a button
        // under the pointer.
        let chapter = match self.session.tutor().course() {
            Some(Place::Offered(i) | Place::Playing(i)) => Some(i),
            _ => None,
        };
        let buttons = egui::Panel::bottom("coach buttons")
            .resizable(false)
            .show_separator_line(false)
            .frame(frame(2, 6))
            .show(ui, |ui| self.strip_buttons(ui, shown, chapter));
        let text = egui::Panel::bottom("coach strip")
            .resizable(false)
            .show_separator_line(false)
            .frame(frame(6, 2))
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                self.strip_text(ui, shown, chapter);
            });
        let strip = text.response.rect.union(buttons.response.rect);
        let stroke = Stroke::new(1.0, palette(ui.ctx()).alert);
        ui.painter()
            .rect_stroke(strip, 0.0, stroke, StrokeKind::Inside);
        self.coach.strip = Some(strip);
        let Some(p) = buttons.inner else { return };
        let course = self.session.tutor().course().is_some();
        match p {
            Pressed::Next => self.session.with_tutor(|t, v| t.read(v)),
            Pressed::Open(look) => self.look_at(look),
            Pressed::Maths(theme) => {
                crate::panels::maths::open_at(ui.ctx(), theme);
                self.look_at(Look::Maths);
            }
            Pressed::SkipStep => self.session.with_tutor(|t, v| t.skip(v)),
            Pressed::Leave => self.session.with_tutor(|t, _| t.leave()),
            Pressed::Try => self.session.with_tutor(|t, v| t.try_chapter(v)),
            Pressed::SkipChapter => self.session.with_tutor(|t, v| t.skip_chapter(v)),
            Pressed::SkipAll => self.coach.sure = true,
            Pressed::Sure(false) => self.coach.sure = false,
            Pressed::Sure(true) if course => {
                self.coach.sure = false;
                self.session.with_tutor(|t, _| t.skip_course());
                self.tutorial = infl_guide::Tutorial::Skipped;
                if self.session.pacer().paused() && self.coach.held.take().is_some() {
                    let _ = self.session.apply(Routed::Resume);
                }
            }
            Pressed::Sure(true) => self.coach.sure = false,
        }
    }

    fn strip_text(&mut self, ui: &mut Ui, shown: Shown, chapter: Option<usize>) {
        let pal = palette(ui);
        let tutor = self.session.tutor();
        let word = |key: &str| tutor.ui(key);
        let lesson = match shown {
            Shown::Offer(i) => COURSE[i].lesson,
            Shown::Step(_) => match tutor.guide().lesson() {
                Some(l) => l,
                None => return,
            },
        };
        let title = &tutor.content().lesson(lesson).title;
        let head = match chapter {
            Some(i) => word("coach.course")
                .replace("{chapter}", &(i + 1).to_string())
                .replace("{chapters}", &COURSE.len().to_string()),
            None => word("coach.lesson"),
        };
        let count = match shown {
            Shown::Step(step) => {
                let at = lesson.steps.iter().position(|s| s.id == step.id);
                word("lesson.step")
                    .replace("{n}", &(at.unwrap_or(0) + 1).to_string())
                    .replace("{total}", &lesson.steps.len().to_string())
            }
            Shown::Offer(i) if COURSE[i].kind == Kind::Core => String::new(),
            Shown::Offer(_) => word("coach.option"),
        };
        let header = format!("{head} · {title} · {count}");
        ui.label(RichText::new(header).color(pal.alert).strong());
        let body = self.session.with_tutor(|t, v| {
            let vars = t.vars(v);
            match shown {
                Shown::Step(s) => {
                    let text = t.content().step_text(s.text_key, &vars);
                    let hint = t.hinted().then(|| t.content().hint(s.text_key, &vars));
                    // Said once: the wait for an RFQ stands for both.
                    let hint = hint.filter(|h| *h != text);
                    let hint = hint.map(|h| format!("{} {h}", t.ui("lesson.hint")));
                    (text, hint)
                }
                Shown::Offer(i) => {
                    let about = t.content().lesson(COURSE[i].lesson).about.clone();
                    let more = (COURSE[i].kind != Kind::Core).then(|| t.ui("coach.explore"));
                    (about, more)
                }
            }
        });
        ui.label(RichText::new(body.0).size(pal.size(16.0)).color(pal.strong));
        if let Some(hint) = body.1 {
            ui.label(RichText::new(hint).color(pal.mine));
        }
        if let Some(spot) = self.coach.missing {
            let tutor = self.session.tutor();
            let place = match spot {
                Spot::View(look) => tutor
                    .ui("coach.where_panel")
                    .replace("{panel}", panel_name(look)),
                Spot::Price { .. } => tutor.ui("coach.where_price"),
                _ => tutor.ui("coach.where_other"),
            };
            let text = tutor.ui("coach.where").replace("{where}", &place);
            ui.label(RichText::new(text).color(pal.alert));
        }
        if self.coach.list && chapter.is_some() {
            self.chapter_list(ui, shown);
        }
    }

    fn strip_buttons(
        &mut self,
        ui: &mut Ui,
        shown: Shown,
        chapter: Option<usize>,
    ) -> Option<Pressed> {
        let pal = palette(ui);
        let tutor = self.session.tutor();
        let word = |key: &str| tutor.ui(key);
        let mut pressed = None;
        let mut action = None;
        // Of this step: a press on the one before does not answer this one.
        let id = Id::unique(("coach", shown.key()));
        let mut button = |ui: &mut Ui, key: &str, text: &str| {
            let r = held(ui, id.with(key), |ui| ui.button(text));
            if key == "action" {
                marks::mark(ui, Spot::Action, Rank::First, r.rect);
                action = Some(r.rect);
            }
            r.clicked()
        };
        ui.horizontal_wrapped(|ui| {
            if self.coach.sure {
                ui.label(RichText::new(word("coach.sure")).color(pal.alert));
                if button(ui, "yes", &word("coach.yes")) {
                    pressed = Some(Pressed::Sure(true));
                }
                if button(ui, "no", &word("coach.no")) {
                    pressed = Some(Pressed::Sure(false));
                }
                return;
            }
            match shown {
                Shown::Step(step) => {
                    // What the step points at first, if it is not in sight.
                    let hidden = hidden(self.coach.missing);
                    if let Some(look) = hidden {
                        let text = word("coach.open").replace("{panel}", panel_name(look));
                        if button(ui, "action", &text) {
                            pressed = Some(Pressed::Open(look));
                        }
                    }
                    // The step's own button; the one that brings the view is pointed at first.
                    let key = if hidden.is_some() { "own" } else { "action" };
                    let action = match (step.waits_for, opens(step)) {
                        (Waits::Read, _) => Some((word("lesson.next"), Pressed::Next)),
                        (_, Some(look)) if hidden != Some(look) => {
                            let text = word("coach.open").replace("{panel}", panel_name(look));
                            Some((text, Pressed::Open(look)))
                        }
                        _ => None,
                    };
                    if let Some((text, p)) = action
                        && button(ui, key, &text)
                    {
                        pressed = Some(p);
                    }
                    if let Some(theme) = step.maths {
                        let title = &MATHS.lesson(theme).title;
                        let text = word("coach.maths").replace("{lesson}", title);
                        if button(ui, "maths", &text) {
                            pressed = Some(Pressed::Maths(theme));
                        }
                    }
                    if button(ui, "skip", &word("lesson.skip")) {
                        pressed = Some(Pressed::SkipStep);
                    }
                }
                Shown::Offer(i) => {
                    let core = COURSE[i].kind == Kind::Core;
                    let key = if core { "coach.again" } else { "coach.try" };
                    if button(ui, "action", &word(key)) {
                        pressed = Some(Pressed::Try);
                    }
                    if !core && button(ui, "skip", &word("coach.skip_chapter")) {
                        pressed = Some(Pressed::SkipChapter);
                    }
                }
            }
            if chapter.is_none() {
                if button(ui, "leave", &word("lesson.leave")) {
                    pressed = Some(Pressed::Leave);
                }
                return;
            }
            if button(ui, "all", &word("coach.skip_all")) {
                pressed = Some(Pressed::SkipAll);
            }
            let list = egui::Button::selectable(self.coach.list, word("coach.chapters"));
            if held(ui, id.with("list"), |ui| ui.add(list)).clicked() {
                self.coach.list = !self.coach.list;
            }
        });
        self.coach.action = action;
        pressed
    }

    /// Variant C: every chapter, and the steps of the one played.
    fn chapter_list(&self, ui: &mut Ui, shown: Shown) {
        let pal = palette(ui);
        let tutor = self.session.tutor();
        let at = match tutor.course() {
            Some(Place::Offered(i) | Place::Playing(i)) => i,
            _ => COURSE.len(),
        };
        let max = (ui.ctx().content_rect().height() * 0.3).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("coach chapters")
            .max_height(max)
            .show(ui, |ui| {
                for (i, c) in COURSE.iter().enumerate() {
                    let mark = match i.cmp(&at) {
                        std::cmp::Ordering::Less => "x",
                        std::cmp::Ordering::Equal => ">",
                        std::cmp::Ordering::Greater => " ",
                    };
                    let option = match c.kind {
                        Kind::Core => String::new(),
                        Kind::Explore(_) => format!(" ({})", tutor.ui("coach.option")),
                    };
                    let title = &tutor.content().lesson(c.lesson).title;
                    let colour = if i == at { pal.alert } else { pal.dim };
                    let text = format!("{mark} {}. {title}{option}", i + 1);
                    ui.label(RichText::new(text).color(colour));
                    if i != at {
                        continue;
                    }
                    let current = match shown {
                        Shown::Step(s) => c.lesson.steps.iter().position(|x| x.id == s.id),
                        Shown::Offer(_) => None,
                    };
                    for (k, s) in c.lesson.steps.iter().enumerate() {
                        let mark = match current.map(|n| k.cmp(&n)) {
                            Some(std::cmp::Ordering::Less) => "x",
                            Some(std::cmp::Ordering::Equal) => ">",
                            _ => " ",
                        };
                        let text = format!(
                            "      {mark} {}",
                            first_words(s, &tutor.content().steps[s.text_key].text)
                        );
                        ui.label(RichText::new(text).color(pal.dim));
                    }
                }
            });
    }

    /// Where a spot is in the main window this frame.
    pub fn spot_rect(&self, ctx: &Context, spot: Spot) -> Option<Rect> {
        match spot {
            Spot::View(look) => self.front_of(look, None),
            _ => marks::find(ctx, spot),
        }
        .filter(|r| r.is_positive() && r.is_finite() && ctx.content_rect().intersects(*r))
    }

    /// The dim, the outline and the arrow, over everything of the main window.
    pub(crate) fn coach_overlay(&mut self, ctx: &Context) {
        self.coach.pointed = None;
        self.coach.pointed_layer = None;
        self.coach.missing = None;
        let Some(Shown::Step(step)) = shown(&self.session) else {
            return;
        };
        if step.spots.is_empty() {
            return;
        }
        let found = step
            .spots
            .iter()
            .find_map(|s| Some((*s, self.spot_rect(ctx, *s)?)));
        // The view of what the step points at first is not in sight: what stands in for it,
        // the bar say, does not bring it back.
        let first = step.spots[0];
        let closed = hidden(Some(first)).is_some_and(|look| {
            found.is_none_or(|(s, _)| s != first) && self.spot_rect(ctx, Spot::View(look)).is_none()
        });
        // Out of sight for a frame is a layout that settles. For two, the player is told, and
        // shown the button that brings it if there is one, which is pointed at first.
        let lost = match self.coach.lost {
            _ if found.is_some() && !closed => 0,
            (id, n) if id == step.id => n.saturating_add(1),
            _ => 1,
        };
        self.coach.lost = (step.id, lost);
        let missing = (lost >= 2).then_some(first);
        self.coach.missing = missing;
        let open = hidden(missing).and(self.spot_rect(ctx, Spot::Action));
        let found = open.map(|r| (Spot::Action, r)).or(found);
        let Some((spot, target)) = found else {
            return;
        };
        self.coach.pointed = Some((spot, target));
        self.coach.pointed_layer = self.spot_layer(ctx, spot);
        let screen = ctx.content_rect();
        let strip = self.coach.strip.unwrap_or(Rect::NOTHING);
        let p = ctx.layer_painter(egui::LayerId::new(
            Order::Tooltip,
            Id::unique("coach overlay"),
        ));
        let pal = palette(ctx);
        let hole = target.expand(4.0);
        dim(&p, screen, &[hole, strip], pal.veil.gamma_multiply(DIM));
        p.rect_stroke(hole, 6.0, Stroke::new(3.0, pal.alert), StrokeKind::Outside);
        // A short stub, from where there is room: below the target, else above, else beside;
        // never across the strip, unless it points into it.
        let c = hole.center();
        let stubs = [
            pos2(c.x, hole.bottom() + 60.0),
            pos2(c.x, hole.top() - 60.0),
            pos2(hole.left() - 70.0, c.y),
            pos2(hole.right() + 70.0, c.y),
        ];
        let room = |from: &Pos2| {
            let path = Rect::from_two_pos(*from, c).expand(4.0);
            screen.shrink(10.0).contains(*from)
                && (strip.contains_rect(hole) || !path.intersects(strip))
        };
        if let Some(from) = stubs.into_iter().find(room) {
            arrow(&p, from, hole, pal.alert);
        }
    }
}

/// The first words of a step, for the list.
fn first_words(_: &Step, text: &str) -> String {
    let plain = infl_guide::content::plain(text);
    let words: Vec<&str> = plain.split_whitespace().take(8).collect();
    format!("{}…", words.join(" "))
}

/// Dims `screen` around `holes`: in bands split at every edge of a hole.
fn dim(p: &Painter, screen: Rect, holes: &[Rect], colour: Color32) {
    let holes: Vec<Rect> = holes
        .iter()
        .filter(|h| h.is_positive())
        .map(|h| h.intersect(screen))
        .collect();
    let mut ys = vec![screen.top(), screen.bottom()];
    ys.extend(holes.iter().flat_map(|h| [h.top(), h.bottom()]));
    ys.sort_by(f32::total_cmp);
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        if y1 <= y0 {
            continue;
        }
        let mut xs: Vec<(f32, f32)> = holes
            .iter()
            .filter(|h| h.top() <= y0 && h.bottom() >= y1)
            .map(|h| (h.left(), h.right()))
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut x = screen.left();
        for (l, r) in xs {
            if l > x {
                p.rect_filled(Rect::from_min_max(pos2(x, y0), pos2(l, y1)), 0.0, colour);
            }
            x = x.max(r);
        }
        if x < screen.right() {
            let band = Rect::from_min_max(pos2(x, y0), pos2(screen.right(), y1));
            p.rect_filled(band, 0.0, colour);
        }
    }
}

fn arrow(p: &Painter, from: Pos2, t: Rect, colour: Color32) {
    let to = t.clamp(from);
    let dir = (to - from).normalized();
    if !dir.x.is_finite() || (to - from).length() < 12.0 {
        return;
    }
    let tip = to - dir * 3.0;
    let head = 18.0;
    let base = tip - dir * head;
    let n = vec2(-dir.y, dir.x) * head * 0.55;
    p.line_segment([from, base], Stroke::new(4.0, colour));
    p.add(Shape::convex_polygon(
        vec![tip, base + n, base - n],
        colour,
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_guide::course::step_named;

    #[test]
    fn every_panel_and_every_line_is_taught_by_steps_of_the_course() {
        for kind in PaneKind::all() {
            assert!(!shown_by(&kind).is_empty(), "{}", kind.name());
            for id in shown_by(&kind) {
                assert!(step_named(id).is_some(), "{}: {id}", kind.name());
            }
        }
        let lines = [
            "pause",
            "go",
            "x10",
            "ack",
            "help",
            "mute",
            "voice en",
            "debrief",
            "desk",
            "",
            "lift 10y 25",
        ];
        for line in lines {
            let r = crate::command_bar::route(line).unwrap();
            assert!(!taught_by(&r).is_empty(), "{line}");
            for id in taught_by(&r) {
                assert!(step_named(id).is_some(), "{line}: {id}");
            }
        }
    }

    #[test]
    fn a_step_that_shows_a_panel_opens_it_or_points_at_it() {
        for kind in PaneKind::all() {
            let shows = shown_by(&kind).iter().any(|id| {
                let (_, s) = step_named(id).unwrap();
                let points = s.spots.iter().any(|spot| match spot {
                    Spot::View(look) => panels_of(*look, None)
                        .first()
                        .is_some_and(|k| k.name() == kind.name()),
                    _ => false,
                });
                let opens = opens(s).is_some_and(|look| panel_name(look) == kind.name());
                points || opens
            });
            assert!(shows, "{}", kind.name());
        }
    }
}
