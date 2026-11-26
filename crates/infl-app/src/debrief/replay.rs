//! Replay tab: the day again, with the player's trades and the prints.

use egui::{
    Align2, Color32, Pos2, Rect, RichText, Role, Sense, Shape, Slider, Stroke, Ui, Vec2, WidgetInfo,
};
use infl_core::{Event, Instrument, Side, SimTime};
use infl_risk::TradeRole;

use super::{DebriefView, MAX_SPEED, text};
use crate::panels::{eur_k, sparkline};
use crate::prefs::palette;

pub(super) fn show(ui: &mut Ui, v: &mut DebriefView) {
    let pal = palette(ui);
    let pillars = v.debrief.recording.timeline.pillars.clone();
    if pillars.is_empty() {
        ui.label("no instruments");
        return;
    }
    v.pillar = v.pillar.min(pillars.len() - 1);
    controls(ui, v, &pillars);
    let Some(s) = v.debrief.recording.timeline.at(v.cursor.time()) else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(v.cursor.time().to_string())
                .size(pal.size(20.0))
                .strong(),
        );
        ui.label(format!(
            "{} mid {:.4} bp",
            pillars[v.pillar], s.mid_bp[v.pillar]
        ));
        ui.label(RichText::new(format!("position {:+} mm", s.positions[v.pillar])).color(pal.mine));
        ui.label(
            RichText::new(format!("PnL {} EUR", text::eur(s.pnl)))
                .strong()
                .color(super::tables::colour(&pal, s.pnl)),
        );
    });
    ui.label(
        RichText::new(
            "triangles: your trades (up = bought, down = sold)   \
             diamonds: auction fills, hollow: legs of packages (green = bought, red = sold)   \
             lines: prints   click or drag: move   space: play/pause",
        )
        .color(pal.dim),
    );
    let height = (ui.available_height() - 110.0).max(120.0);
    chart(ui, v, height);
    pnl_strip(ui, v);
}

fn controls(ui: &mut Ui, v: &mut DebriefView, pillars: &[infl_core::Tenor]) {
    ui.horizontal_wrapped(|ui| {
        let label = if v.cursor.playing() { "pause" } else { "play" };
        if ui.button(label).clicked() {
            v.cursor.toggle();
        }
        let mut speed = v.cursor.speed();
        ui.add(
            Slider::new(&mut speed, 1..=MAX_SPEED)
                .logarithmic(true)
                .show_value(false),
        );
        v.cursor.set_speed(speed);
        ui.label(RichText::new(format!("×{speed}")).strong());
        ui.separator();
        for (i, t) in pillars.iter().enumerate() {
            ui.selectable_value(&mut v.pillar, i, t.to_string());
        }
    });
}

/// Horizontal position of a time in `rect`, and back.
#[derive(Clone, Copy)]
struct TimeAxis {
    rect: Rect,
    start: SimTime,
    span: f64,
}

impl TimeAxis {
    fn new(rect: Rect, start: SimTime, end: SimTime) -> Self {
        Self {
            rect,
            start,
            span: ((end.0 - start.0) as f64).max(1.0),
        }
    }

    fn x(&self, t: SimTime) -> f32 {
        self.rect.left() + self.rect.width() * ((t.0 - self.start.0) as f64 / self.span) as f32
    }

    fn time(&self, x: f32) -> SimTime {
        let f = f64::from((x - self.rect.left()) / self.rect.width().max(1.0));
        self.start.plus((f * self.span).round() as i64)
    }
}

fn chart(ui: &mut Ui, v: &mut DebriefView, height: f32) {
    let pal = palette(ui);
    let size = Vec2::new(ui.available_width().max(100.0), height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    resp.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "replay chart"));
    // Room for the hours at the bottom and the prints' names at the top.
    let plot = Rect::from_x_y_ranges(rect.x_range(), rect.top() + 18.0..=rect.bottom() - 18.0);
    let axis = TimeAxis::new(plot, v.cursor.start(), v.cursor.end());
    if let Some(p) = resp.interact_pointer_pos() {
        v.cursor.scrub(axis.time(p.x));
    }
    let now = v.cursor.time();
    let rec = &v.debrief.recording;
    let samples = &rec.timeline.samples;
    let instr = Instrument::HicpZc(rec.timeline.pillars[v.pillar]);
    let trades = || {
        v.debrief
            .trades
            .iter()
            .map(|r| &r.trade)
            .filter(|t| t.instr == instr)
    };

    let (lo, hi) = samples
        .iter()
        .map(|s| s.mid_bp[v.pillar])
        .chain(trades().map(|t| t.px.as_bp()))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        });
    let span = (hi - lo).max(1e-9);
    let y = |bp: f64| plot.bottom() - plot.height() * ((bp - lo) / span) as f32;
    let p = ui.painter_at(rect);
    let font = pal.font(12.0);

    let mut hour = (axis.start.0 / SimTime::HOUR + 1) * SimTime::HOUR;
    while hour <= rec.end_t.0 {
        let t = SimTime(hour);
        p.vline(axis.x(t), plot.y_range(), Stroke::new(1.0, pal.grid));
        p.text(
            Pos2::new(axis.x(t), rect.bottom()),
            Align2::CENTER_BOTTOM,
            format!("{:02}:00", hour / SimTime::HOUR),
            font.clone(),
            pal.dim,
        );
        hour += SimTime::HOUR;
    }

    // Prints of one time share a line; their names stack.
    let mut last: Option<(SimTime, f32)> = None;
    for r in &rec.events {
        let Event::MacroRelease(print) = &r.event else {
            continue;
        };
        let row = match last {
            Some((t, row)) if t == r.t => row + 14.0,
            _ => {
                p.vline(axis.x(r.t), plot.y_range(), Stroke::new(1.0, pal.alert));
                0.0
            }
        };
        last = Some((r.t, row));
        p.text(
            Pos2::new(axis.x(r.t) + 4.0, rect.top() + row),
            Align2::LEFT_TOP,
            format!("{} {}", print.id, print.actual),
            font.clone(),
            pal.alert,
        );
    }

    // The day in grey, what has been replayed in white; about one point per pixel.
    let stride = (samples.len() / (plot.width() as usize).max(1)).max(1);
    let line = |until: SimTime| -> Vec<Pos2> {
        let seen = &samples[..samples.partition_point(|s| s.t <= until)];
        seen.iter()
            .enumerate()
            .filter(|(k, _)| k % stride == 0 || k + 1 == seen.len())
            .map(|(_, s)| Pos2::new(axis.x(s.t), y(s.mid_bp[v.pillar])))
            .collect()
    };
    p.line(line(rec.end_t), Stroke::new(1.0, pal.faint));
    p.line(line(now), Stroke::new(1.5, pal.text));

    for t in trades() {
        let c = match t.side {
            Side::Buy => pal.up,
            Side::Sell => pal.down,
        };
        let c = if t.t <= now { c } else { c.gamma_multiply(0.3) };
        let at = Pos2::new(axis.x(t.t), y(t.px.as_bp()));
        let (fill, stroke) = if hollow(t.role) {
            (Color32::TRANSPARENT, Stroke::new(1.5, c))
        } else {
            (c, Stroke::NONE)
        };
        let outline = mark(at, t.side, t.role);
        p.add(Shape::convex_polygon(outline, fill, stroke));
    }
    p.vline(axis.x(now), plot.y_range(), Stroke::new(1.5, pal.mine));
    for (bp, align) in [(hi, Align2::RIGHT_TOP), (lo, Align2::RIGHT_BOTTOM)] {
        p.text(
            Pos2::new(plot.right(), y(bp)),
            align,
            format!("{bp:.2}"),
            font.clone(),
            pal.dim,
        );
    }
}

/// Only the outline of the mark is drawn.
fn hollow(role: TradeRole) -> bool {
    matches!(role, TradeRole::SpreadAggressive | TradeRole::SpreadPassive)
}

/// Outline of the mark of a trade at `at`: a triangle pointing at the price, from below for a
/// buy and from above for a sell; a diamond on the price for an auction fill
/// or a leg of a package.
fn mark(at: Pos2, side: Side, role: TradeRole) -> Vec<Pos2> {
    if role == TradeRole::Auction || hollow(role) {
        return [(0.0, -6.0), (6.0, 0.0), (0.0, 6.0), (-6.0, 0.0)]
            .map(|(dx, dy)| at + Vec2::new(dx, dy))
            .to_vec();
    }
    let base = 10.0 * side.sign() as f32;
    vec![at, at + Vec2::new(-5.0, base), at + Vec2::new(5.0, base)]
}

fn pnl_strip(ui: &mut Ui, v: &DebriefView) {
    let pal = palette(ui);
    let samples = &v.debrief.recording.timeline.samples;
    let (lo, hi) = samples.iter().fold((0.0f64, 0.0f64), |(lo, hi), s| {
        (lo.min(s.pnl), hi.max(s.pnl))
    });
    ui.label(
        RichText::new(format!("PnL over the day, {} to {}", eur_k(lo), eur_k(hi))).color(pal.dim),
    );
    let size = Vec2::new(ui.available_width().max(100.0), 60.0);
    let rect = sparkline(ui, samples.iter().map(|s| s.pnl), size, pal.text);
    let axis = TimeAxis::new(rect, v.cursor.start(), v.cursor.end());
    ui.painter().vline(
        axis.x(v.cursor.time()),
        rect.y_range(),
        Stroke::new(1.5, pal.mine),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // Where a trade is drawn: buys below their price, sells above, auction fills on it.
    #[test]
    fn auction_fills_have_their_own_mark() {
        let at = Pos2::new(50.0, 80.0);
        let extent = |side, role| {
            let m = mark(at, side, role);
            let ys = m.iter().map(|p| p.y);
            let (lo, hi) = (
                ys.clone().fold(f32::INFINITY, f32::min),
                ys.fold(f32::NEG_INFINITY, f32::max),
            );
            (m.len(), lo.round() as i32, hi.round() as i32)
        };
        for role in [
            TradeRole::Rfq,
            TradeRole::IdbAggressive,
            TradeRole::IdbPassive,
        ] {
            assert_eq!(extent(Side::Buy, role), (3, 80, 90));
            assert_eq!(extent(Side::Sell, role), (3, 70, 80));
        }
        for side in [Side::Buy, Side::Sell] {
            assert_eq!(extent(side, TradeRole::Auction), (4, 74, 86));
            // The legs of packages too, hollow: their price is not one of their tenor's screen.
            for role in [TradeRole::SpreadAggressive, TradeRole::SpreadPassive] {
                assert_eq!(extent(side, role), (4, 74, 86));
                assert!(hollow(role));
            }
        }
        assert!(!hollow(TradeRole::Auction) && !hollow(TradeRole::IdbPassive));
    }

    #[test]
    fn the_time_axis_goes_both_ways() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(200.0, 10.0));
        let (a, b) = (SimTime::from_hms(8, 0, 0), SimTime::from_hms(10, 0, 0));
        let axis = TimeAxis::new(rect, a, b);
        for (t, x) in [(a, 100.0), (SimTime::from_hms(9, 0, 0), 200.0), (b, 300.0)] {
            assert!((axis.x(t) - x).abs() < 1e-3, "{}", axis.x(t));
            assert_eq!(axis.time(x), t);
        }
        // An empty session does not divide by zero.
        assert!(TimeAxis::new(rect, a, a).x(a).is_finite());
    }
}
