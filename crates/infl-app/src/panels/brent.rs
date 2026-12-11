//! Brent panel: last price, change on the previous settlement, on the open and over
//! 30 minutes, and the intraday chart. Painter only, no plotting crate.

use std::collections::VecDeque;

use egui::accesskit::Role;
use egui::text::LayoutJob;
use egui::{
    Align2, Color32, FontId, Id, Mesh, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke,
    TextFormat, Ui, Vec2, WidgetInfo,
};
use infl_core::{DriverId, MacroPrint, PrintKind, SimTime};
use infl_market::{MarketParams, ReadAcross};

use super::Viewer;
use crate::prefs::{Palette, palette};
use crate::view::DeskView;

type Points = VecDeque<(SimTime, f64)>;

/// Oil momentum horizon: what the macro funds trade.
const MOMENTUM_MS: i64 = 30 * SimTime::MINUTE;
/// Price axis (right) and time axis (bottom), points.
const GUTTER: f32 = 44.0;
const AXIS: f32 = 16.0;
const MIN_CHART: Vec2 = Vec2::new(120.0, 90.0);
/// Widths for the changes, and for the window buttons, beside the price.
const WIDE: f32 = 480.0;
const MEDIUM: f32 = 265.0;
/// Pointer distance to a marker that shows its text, points.
const MARKER_GRAB: f32 = 6.0;

pub fn brent(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    show(
        ui,
        pane,
        &Brent {
            view: v.session.view(),
            now: v.session.sim().time(),
            prev_settle: v.session.scenario().prev_settle(DriverId::Brent),
        },
    );
}

/// What the panel draws.
struct Brent<'a> {
    view: &'a DeskView,
    now: SimTime,
    prev_settle: Option<f64>,
}

fn show(ui: &mut Ui, pane: Id, d: &Brent<'_>) {
    let pal = palette(ui);
    let (Some(last), Some(&(first, first_px))) = (d.view.last_brent(), d.view.brent.front()) else {
        ui.label("no Brent yet");
        return;
    };
    let open = d.view.brent_open.unwrap_or(first_px);
    let (low, high) = d.view.brent_range.unwrap_or((last, last));
    let reference = d.prev_settle.unwrap_or(open);

    // The window is UI state of this panel only.
    let id = pane.with("window");
    let mut window = ui.data(|m| m.get_temp::<Window>(id)).unwrap_or_default();

    // Three layouts by width: everything on one line, the changes under the price, and
    // the window buttons on a line of their own as well.
    let width = ui.available_width();
    // Too narrow for a row: the dock scrolls, nothing wraps.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{last:.2}"))
                .size(pal.size(28.0))
                .strong()
                .color(trend(&pal, last - reference)),
        )
        .on_hover_text("ICE Brent front month, USD/bbl");
        ui.vertical(|ui| {
            ui.label(RichText::new(format!("H {high:.2}")).color(pal.dim));
            ui.label(RichText::new(format!("L {low:.2}")).color(pal.dim));
        });
        if width >= pal.size(WIDE) {
            ui.vertical(|ui| changes(ui, d, last, open));
        }
        if width >= pal.size(MEDIUM) {
            window_buttons(ui, &mut window);
        }
    });
    if width < pal.size(WIDE) {
        changes(ui, d, last, open);
    }
    if width < pal.size(MEDIUM) {
        ui.horizontal(|ui| window_buttons(ui, &mut window));
    }
    ui.data_mut(|m| m.insert_temp(id, window));
    ui.add_space(2.0);

    let size = ui.available_size().max(MIN_CHART);
    chart(ui, d, window, first, size, reference);
}

fn changes(ui: &mut Ui, d: &Brent<'_>, last: f64, open: f64) {
    let pal = palette(ui);
    match d.prev_settle {
        Some(s) => row(ui, "settle", last, Some(s)),
        None => drop(ui.label(RichText::new("no prev settle: v open").color(pal.alert))),
    }
    row(ui, "open", last, Some(open));
    let now = d.view.brent.back().map_or(d.now, |p| p.0.max(d.now));
    let base = at_or_before(&d.view.brent, now.plus(-MOMENTUM_MS));
    row(ui, "30 min", last, base.map(|p| p.1));
}

fn window_buttons(ui: &mut Ui, window: &mut Window) {
    let pal = palette(ui);
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.spacing_mut().button_padding.x = 4.0;
    for (w, name) in [
        (Window::M30, "30m"),
        (Window::H2, "2h"),
        (Window::Day, "day"),
    ] {
        ui.selectable_value(window, w, RichText::new(name).size(pal.size(11.0)));
    }
}

/// One change row, aligned in monospace.
fn row(ui: &mut Ui, name: &str, last: f64, base: Option<f64>) {
    let pal = palette(ui);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut job = LayoutJob::default();
    let mut put = |text: String, colour| {
        job.append(&text, 0.0, TextFormat::simple(font.clone(), colour));
    };
    match base {
        Some(b) => {
            let (abs, pct) = change(last, b);
            let (abs, pct) = (hundredths(abs), hundredths(pct));
            put(format!("{name:<6}{b:>7.2}"), pal.dim);
            put(format!("{:>+7.2}{:>+7.2}%", abs, pct), trend(&pal, abs));
        }
        None => put(format!("{name:<6}{:>7}{:>7}{:>8}", "-", "-", "-"), pal.dim),
    }
    ui.label(job);
}

/// Rounded to what is shown, so that a tiny fall is not a minus zero.
fn hundredths(x: f64) -> f64 {
    (x * 100.0).round() / 100.0 + 0.0
}

fn trend(pal: &Palette, x: f64) -> Color32 {
    if hundredths(x) < 0.0 {
        pal.down
    } else {
        pal.up
    }
}

fn chart(ui: &mut Ui, d: &Brent<'_>, window: Window, first: SimTime, size: Vec2, reference: f64) {
    let pal = palette(ui);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(1.0, 4.0),
        rect.max - Vec2::new(pal.size(GUTTER), pal.size(AXIS)),
    );
    let points = &d.view.brent;
    let (Some(&(last_t, last)), Some((low, high))) = (points.back(), d.view.brent_range) else {
        return;
    };
    let now = d.now.max(last_t);
    let (start, end) = window.range(first, now);
    let line = thin(points, start, end, plot.width() as usize);
    // The whole-day view always shows the settlement; a zoom keeps its own scale.
    let (lo, hi) = price_range(
        line.iter()
            .map(|p| p.1)
            .chain([last])
            .chain(d.prev_settle.filter(|_| window == Window::Day)),
    );
    let scale = Scale {
        plot,
        start,
        end,
        lo,
        hi,
    };

    let hover = resp
        .hover_pos()
        .filter(|p| plot.x_range().contains(p.x))
        .and_then(|p| Some((p, nearest(points, scale.time(p.x))?)))
        .map(|(p, (t, v))| (p, t.max(start), v));
    resp.widget_info(|| {
        let label = match hover {
            Some((_, t, v)) => format!("Brent chart, {t} {v:.2}"),
            None => "Brent chart".to_string(),
        };
        WidgetInfo::labeled(Role::Canvas, true, label)
    });

    let p = ui.painter_at(rect);
    let font = pal.font(10.5);
    grid(&p, &scale, &font, last);
    let colour = trend(&pal, last - reference);
    let markers = markers(d.view, start, end);
    draw_markers(&p, &scale, &markers);
    levels(&p, &scale, &font, d.prev_settle, low, high);

    let line: Vec<Pos2> = line.iter().map(|&(t, v)| scale.pos(t, v)).collect();
    p.add(Shape::mesh(fill(&line, plot.bottom(), colour)));
    let end_dot = scale.pos(last_t, last);
    if line.len() > 1 {
        p.line(line, Stroke::new(1.5, colour));
    }
    p.circle_filled(end_dot, 2.5, colour);
    p.hline(
        end_dot.x..=plot.right(),
        end_dot.y,
        Stroke::new(1.0, colour.gamma_multiply(0.5)),
    );
    price_tag(&p, &scale, &font, last, colour);

    // The corner between the axes is free.
    ui.put(
        Rect::from_min_max(plot.right_bottom(), rect.max),
        egui::Label::new(RichText::new("synth.").size(pal.size(10.5)).color(pal.dim))
            .selectable(false),
    )
    .on_hover_text(
        "Simulated intraday path: the scenario's anchors joined by a seeded Brownian bridge, \
         not market data. Levels and sources: SOURCES.md of the scenario.",
    );

    if let Some((at, t, v)) = hover {
        crosshair(&p, &scale, &font, (t, v));
        let near: Vec<&str> = markers
            .iter()
            .filter(|m| (scale.x(m.t) - at.x).abs() <= MARKER_GRAB)
            .map(|m| m.text.as_str())
            .collect();
        if !near.is_empty() {
            note(&p, plot, &font, &near);
        }
    }
}

/// Time and price to screen, and back for the pointer.
#[derive(Clone, Copy)]
struct Scale {
    plot: Rect,
    start: SimTime,
    end: SimTime,
    lo: f64,
    hi: f64,
}

impl Scale {
    fn x(&self, t: SimTime) -> f32 {
        let span = ((self.end.0 - self.start.0) as f64).max(1.0);
        self.plot.left() + self.plot.width() * ((t.0 - self.start.0) as f64 / span) as f32
    }

    fn y(&self, v: f64) -> f32 {
        let span = (self.hi - self.lo).max(1e-9);
        self.plot.bottom() - self.plot.height() * ((v - self.lo) / span) as f32
    }

    fn pos(&self, t: SimTime, v: f64) -> Pos2 {
        Pos2::new(self.x(t), self.y(v))
    }

    fn time(&self, x: f32) -> SimTime {
        let f = f64::from((x - self.plot.left()) / self.plot.width().max(1.0));
        let span = (self.end.0 - self.start.0) as f64;
        self.start.plus((f * span).round() as i64)
    }
}

fn grid(p: &Painter, s: &Scale, font: &FontId, last: f64) {
    let pal = palette(p.ctx());
    let rows = (s.plot.height() / pal.size(28.0)).max(2.0) as usize;
    for v in price_ticks(s.lo, s.hi, rows) {
        let y = s.y(v);
        p.hline(s.plot.x_range(), y, Stroke::new(1.0, pal.grid));
        // The last price tag covers the labels next to it.
        if (y - s.y(last)).abs() > pal.size(13.0) {
            p.text(
                Pos2::new(s.plot.right() + 4.0, y),
                Align2::LEFT_CENTER,
                format!("{v:.2}"),
                font.clone(),
                pal.dim,
            );
        }
    }
    let columns = (s.plot.width() / pal.size(55.0)).max(1.0) as usize;
    for t in time_ticks(s.start, s.end, columns) {
        let x = s.x(t);
        p.vline(x, s.plot.y_range(), Stroke::new(1.0, pal.grid));
        // Keep the label inside the plot: the last tick may sit on the edge.
        let x = x.clamp(
            s.plot.left() + pal.size(16.0),
            s.plot.right().max(s.plot.left() + pal.size(16.0)),
        );
        p.text(
            Pos2::new(x, s.plot.bottom() + 3.0),
            Align2::CENTER_TOP,
            hhmm(t),
            font.clone(),
            pal.dim,
        );
    }
}

fn hhmm(t: SimTime) -> String {
    let m = t.0.div_euclid(SimTime::MINUTE);
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Previous settlement, day high and day low, where they are on the scale.
fn levels(p: &Painter, s: &Scale, font: &FontId, settle: Option<f64>, low: f64, high: f64) {
    let pal = palette(p.ctx());
    let levels = [
        (Some(high), "H", pal.faint, Align2::LEFT_BOTTOM),
        (Some(low), "L", pal.faint, Align2::LEFT_TOP),
        (settle, "settle", pal.alert, Align2::LEFT_BOTTOM),
    ];
    for (v, name, colour, align) in levels {
        let Some(v) = v.filter(|v| (s.lo..=s.hi).contains(v)) else {
            continue;
        };
        let y = s.y(v);
        let ends = [Pos2::new(s.plot.left(), y), Pos2::new(s.plot.right(), y)];
        p.extend(Shape::dashed_line(
            &ends,
            Stroke::new(1.0, colour.gamma_multiply(0.7)),
            4.0,
            4.0,
        ));
        p.text(
            Pos2::new(s.plot.left() + 8.0, y),
            align,
            name,
            font.clone(),
            colour,
        );
    }
}

/// Prints: an amber line with a diamond on the time axis. Headlines: a grey tick with
/// a triangle on top.
fn draw_markers(p: &Painter, s: &Scale, markers: &[Marker]) {
    let pal = palette(p.ctx());
    for m in markers {
        let x = s.x(m.t);
        match m.kind {
            MarkerKind::Print => {
                p.vline(
                    x,
                    s.plot.y_range(),
                    Stroke::new(1.0, pal.alert.gamma_multiply(0.6)),
                );
                let c = Pos2::new(x, s.plot.bottom());
                let diamond = vec![
                    c + Vec2::new(0.0, -5.0),
                    c + Vec2::new(4.0, 0.0),
                    c + Vec2::new(0.0, 5.0),
                    c + Vec2::new(-4.0, 0.0),
                ];
                p.add(Shape::convex_polygon(diamond, pal.alert, Stroke::NONE));
            }
            MarkerKind::Headline => {
                let top = Pos2::new(x, s.plot.top());
                p.vline(
                    x,
                    s.plot.y_range(),
                    Stroke::new(1.0, pal.text.gamma_multiply(0.15)),
                );
                let triangle = vec![
                    top + Vec2::new(-4.0, 0.0),
                    top + Vec2::new(4.0, 0.0),
                    top + Vec2::new(0.0, 7.0),
                ];
                p.add(Shape::convex_polygon(triangle, pal.text, Stroke::NONE));
            }
        }
    }
}

/// Area under the line, fading to the axis.
fn fill(line: &[Pos2], bottom: f32, colour: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    for (k, pt) in line.iter().enumerate() {
        mesh.colored_vertex(*pt, colour.gamma_multiply(0.28));
        mesh.colored_vertex(Pos2::new(pt.x, bottom), colour.gamma_multiply(0.02));
        if k > 0 {
            let i = 2 * k as u32;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i, i + 1);
        }
    }
    mesh
}

/// A price on the right axis.
fn price_tag(p: &Painter, s: &Scale, font: &FontId, v: f64, colour: Color32) {
    let pal = palette(p.ctx());
    let y = s.y(v).clamp(s.plot.top() + 4.0, s.plot.bottom());
    let tag = Rect::from_center_size(
        Pos2::new(s.plot.right() + pal.size(GUTTER) / 2.0 + 1.0, y),
        Vec2::new(pal.size(GUTTER) - 2.0, pal.size(15.0)),
    );
    p.rect_filled(tag, 2.0, colour);
    p.text(
        tag.center(),
        Align2::CENTER_CENTER,
        format!("{v:.2}"),
        font.clone(),
        pal.on_tag,
    );
}

fn crosshair(p: &Painter, s: &Scale, font: &FontId, (t, v): (SimTime, f64)) {
    let pal = palette(p.ctx());
    let at = s.pos(t, v);
    let hair = Stroke::new(1.0, pal.dim);
    p.vline(at.x, s.plot.y_range(), hair);
    p.hline(s.plot.x_range(), at.y, hair);
    p.circle_filled(at, 3.0, pal.strong);
    price_tag(p, s, font, v, pal.text);
    let half = pal.size(28.0);
    let x = at.x.clamp(
        s.plot.left() + half,
        s.plot.right().max(s.plot.left() + half),
    );
    let tag = Rect::from_center_size(
        Pos2::new(x, s.plot.bottom() + pal.size(AXIS) / 2.0 + 1.0),
        Vec2::new(2.0 * half, pal.size(AXIS) - 2.0),
    );
    p.rect_filled(tag, 2.0, pal.text);
    p.text(
        tag.center(),
        Align2::CENTER_CENTER,
        t.to_string(),
        font.clone(),
        pal.on_tag,
    );
}

/// Marker texts, one elided row each, at the bottom of the plot.
fn note(p: &Painter, plot: Rect, font: &FontId, texts: &[&str]) {
    let pal = palette(p.ctx());
    let mut at = Pos2::new(plot.left() + 6.0, plot.bottom() - 8.0);
    for text in texts.iter().rev() {
        let mut job = LayoutJob::simple(
            (*text).to_string(),
            font.clone(),
            pal.strong,
            (plot.width() - 12.0).max(40.0),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = p.layout_job(job);
        at.y -= galley.size().y;
        p.rect_filled(
            Rect::from_min_size(at, galley.size()).expand2(Vec2::new(3.0, 0.5)),
            0.0,
            pal.veil,
        );
        p.galley(at, galley, pal.strong);
    }
}

/// Time window of the chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Window {
    M30,
    H2,
    #[default]
    Day,
}

impl Window {
    /// Time axis at `now`, for a series that starts at `first`. A window longer than the
    /// history fills from the left; the day is at least half an hour wide.
    fn range(self, first: SimTime, now: SimTime) -> (SimTime, SimTime) {
        let len = match self {
            Window::M30 => 30 * SimTime::MINUTE,
            Window::H2 => 2 * SimTime::HOUR,
            Window::Day => return (first, now.max(first.plus(30 * SimTime::MINUTE))),
        };
        let start = first.max(now.plus(-len));
        (start, start.plus(len))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerKind {
    Print,
    Headline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Marker {
    t: SimTime,
    kind: MarkerKind,
    text: String,
}

/// Released prints and headlines in the window, in time order.
fn markers(view: &DeskView, start: SimTime, end: SimTime) -> Vec<Marker> {
    let prints = view.calendar.iter().filter(|c| c.released).map(|c| Marker {
        t: c.t,
        kind: MarkerKind::Print,
        text: print_text(&c.print),
    });
    let headlines = view.headlines.iter().map(|(t, text)| Marker {
        t: *t,
        kind: MarkerKind::Headline,
        text: text.clone(),
    });
    let mut out: Vec<Marker> = prints
        .chain(headlines)
        .filter(|m| (start..=end).contains(&m.t))
        .collect();
    out.sort_by_key(|m| m.t);
    out
}

/// A print's note: its figures, and for oil inventories (`macro` on) the jump it puts into Brent,
/// as the engine reads it (`infl_market::ReadAcross`).
fn print_text(p: &MacroPrint) -> String {
    let (a, c, id) = (p.actual, p.consensus, &p.id);
    match p.kind {
        PrintKind::EiaCrudeStocks => {
            let shock = ReadAcross::default().take(&MarketParams::default(), p);
            format!(
                "{a:+.1} v {c:+.1} mb exp: Brent {:+.2}%  {id}",
                shock.brent_pct()
            )
        }
        _ => format!("{a:.1} v {c:.1} exp  {id}"),
    }
}

/// Change on `base`: absolute and in percent.
fn change(last: f64, base: f64) -> (f64, f64) {
    let abs = last - base;
    (abs, 100.0 * abs / base)
}

/// The last point at or before `t`.
fn at_or_before(points: &Points, t: SimTime) -> Option<(SimTime, f64)> {
    let k = points.partition_point(|p| p.0 <= t);
    k.checked_sub(1).map(|k| points[k])
}

/// The point closest to `t` in time (the earlier one on a tie).
fn nearest(points: &Points, t: SimTime) -> Option<(SimTime, f64)> {
    let before = at_or_before(points, t);
    let after = points.get(points.partition_point(|p| p.0 <= t)).copied();
    match (before, after) {
        (Some(b), Some(a)) => Some(if t.0 - b.0.0 <= a.0.0 - t.0 { b } else { a }),
        (b, a) => b.or(a),
    }
}

/// The points in `start..=end`, at most the low and the high of each of `columns` time
/// buckets plus both ends. Buckets are fixed on the clock, so the shape does not shimmer
/// as the window rolls.
fn thin(points: &Points, start: SimTime, end: SimTime, columns: usize) -> Vec<(SimTime, f64)> {
    let a = points.partition_point(|p| p.0 < start);
    let b = points.partition_point(|p| p.0 <= end).max(a);
    let bucket = ((end.0 - start.0).max(1) as u64).div_ceil(columns.max(1) as u64) as i64;

    let mut keep: Vec<usize> = Vec::new();
    let mut k = a;
    while k < b {
        let slot = points[k].0.0.div_euclid(bucket);
        let (mut lo, mut hi) = (k, k);
        let mut j = k + 1;
        while j < b && points[j].0.0.div_euclid(bucket) == slot {
            if points[j].1 < points[lo].1 {
                lo = j;
            }
            if points[j].1 > points[hi].1 {
                hi = j;
            }
            j += 1;
        }
        keep.extend([lo.min(hi), lo.max(hi)]);
        k = j;
    }
    if a < b {
        keep.insert(0, a);
        keep.push(b - 1);
    }
    keep.dedup();
    keep.into_iter().map(|k| points[k]).collect()
}

/// Price axis: the values padded by 8 %, at least 0.20 wide.
fn price_range(values: impl IntoIterator<Item = f64>) -> (f64, f64) {
    let (lo, hi) = values
        .into_iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let pad = (0.08 * (hi - lo)).max(0.5 * (0.2 - (hi - lo)));
    (lo - pad, hi + pad)
}

/// Round prices (1, 2 or 5 times a power of ten, no finer than 0.01) in `lo..=hi`, at
/// most about `max` intervals.
fn price_ticks(lo: f64, hi: f64, max: usize) -> Vec<f64> {
    // Integer cents keep the labels exact.
    let (lo, hi) = (lo * 100.0, hi * 100.0);
    let Some(step) = (0..9)
        .flat_map(|k| [1, 2, 5].map(|m| m * 10_i64.pow(k)))
        .find(|s| (hi - lo) / *s as f64 <= max.max(1) as f64 + 1e-6)
    else {
        return Vec::new();
    };
    let first = (lo / step as f64 - 1e-6).ceil() as i64;
    let last = (hi / step as f64 + 1e-6).floor() as i64;
    (first..=last).map(|k| (k * step) as f64 / 100.0).collect()
}

/// Clock times (round steps from one minute to six hours) in `start..=end`, at most
/// about `max` intervals.
fn time_ticks(start: SimTime, end: SimTime, max: usize) -> Vec<SimTime> {
    const STEPS: [i64; 10] = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360];
    let span = end.0 - start.0;
    let Some(step) = STEPS
        .into_iter()
        .map(|m| m * SimTime::MINUTE)
        .find(|s| span <= s * max as i64)
    else {
        return Vec::new();
    };
    let first = start.0.div_euclid(step) + i64::from(start.0.rem_euclid(step) != 0);
    (first..=end.0.div_euclid(step))
        .map(|k| SimTime(k * step))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use infl_core::{DriverId, Event, EventRecord, Headline, MacroPrint, PrintKind};

    fn hm(h: i64, m: i64) -> SimTime {
        SimTime::from_hms(h, m, 0)
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[track_caller]
    fn all_near(got: &[f64], want: &[f64]) {
        assert!(
            got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(*a, *b)),
            "{got:?} != {want:?}"
        );
    }

    /// One point every 5 s from 07:00.
    fn series(values: impl IntoIterator<Item = f64>) -> Points {
        values
            .into_iter()
            .enumerate()
            .map(|(k, v)| (hm(7, 0).plus(k as i64 * 5_000), v))
            .collect()
    }

    fn view(points: &Points) -> DeskView {
        let mut v = DeskView::default();
        for (t, value) in points {
            v.apply(&EventRecord {
                seq: 0,
                t: *t,
                event: Event::DriverTick {
                    driver: DriverId::Brent,
                    value: *value,
                },
            });
        }
        v
    }

    fn print(id: &str) -> MacroPrint {
        MacroPrint {
            id: id.into(),
            kind: PrintKind::HicpFlashHeadline,
            actual: 1.9,
            consensus: 1.7,
            prior: 1.7,
        }
    }

    #[test]
    fn change_is_absolute_and_percent_of_the_base() {
        // 81.40 on 77.74: +3.66, 3.66 / 77.74 = 4.708 %.
        let (abs, pct) = change(81.40, 77.74);
        assert!(near(abs, 3.66) && (pct - 4.708).abs() < 1e-3, "{pct}");
        let (abs, pct) = change(75.0, 80.0);
        assert!(near(abs, -5.0) && near(pct, -6.25));
    }

    #[test]
    fn a_change_smaller_than_a_cent_has_no_minus_sign() {
        let h = harness(&series([80.0, 79.999]), None, SIZE);
        h.get_by_label("open    80.00  +0.00  +0.00%");
    }

    #[test]
    fn at_or_before_never_looks_ahead() {
        let p = series([1.0, 2.0, 3.0]);
        assert_eq!(at_or_before(&p, hm(6, 59)), None);
        assert!(near(at_or_before(&p, hm(7, 0)).unwrap().1, 1.0));
        assert!(near(at_or_before(&p, hm(7, 0).plus(9_999)).unwrap().1, 2.0));
        assert!(near(at_or_before(&p, hm(9, 0)).unwrap().1, 3.0));
    }

    #[test]
    fn nearest_picks_the_closest_point_in_time() {
        let p = series([1.0, 2.0, 3.0]);
        assert_eq!(nearest(&Points::new(), hm(7, 0)), None);
        assert!(near(nearest(&p, hm(6, 0)).unwrap().1, 1.0));
        assert!(near(nearest(&p, hm(7, 0).plus(2_000)).unwrap().1, 1.0));
        assert!(near(nearest(&p, hm(7, 0).plus(3_000)).unwrap().1, 2.0));
        assert!(near(nearest(&p, hm(8, 0)).unwrap().1, 3.0));
    }

    #[test]
    fn windows_fill_from_the_left_then_roll() {
        let first = hm(7, 0);
        assert_eq!(Window::M30.range(first, hm(7, 10)), (first, hm(7, 30)));
        assert_eq!(Window::M30.range(first, hm(9, 0)), (hm(8, 30), hm(9, 0)));
        assert_eq!(Window::H2.range(first, hm(9, 30)), (hm(7, 30), hm(9, 30)));
        assert_eq!(Window::Day.range(first, hm(7, 1)), (first, hm(7, 30)));
        assert_eq!(Window::Day.range(first, hm(15, 0)), (first, hm(15, 0)));
    }

    #[test]
    fn thinning_keeps_extremes_order_and_the_last_point() {
        // 8 280 points (07:00-18:30), one spike up and one down, on 250 columns.
        let mut values: Vec<f64> = (0..8_280).map(|k| 80.0 + f64::from(k % 7) * 0.01).collect();
        values[3_001] = 95.0;
        values[5_003] = 65.0;
        let p = series(values);
        let out = thin(&p, hm(7, 0), hm(18, 30), 250);
        assert!(out.len() <= 2 * 252 + 2, "{}", out.len());
        assert!(out.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(out.iter().any(|(_, v)| near(*v, 95.0)));
        assert!(out.iter().any(|(_, v)| near(*v, 65.0)));
        assert_eq!(out.last(), p.back());
        assert_eq!(out.first(), p.front());
    }

    #[test]
    fn thinning_respects_the_window_and_small_series() {
        let p = series([1.0, 2.0, 3.0, 4.0]);
        let out = thin(&p, hm(7, 0).plus(5_000), hm(7, 0).plus(10_000), 100);
        assert_eq!(out, vec![p[1], p[2]]);
        assert_eq!(thin(&p, hm(7, 0), hm(8, 0), 10_000), Vec::from(p.clone()));
        assert!(thin(&Points::new(), hm(7, 0), hm(8, 0), 100).is_empty());
        assert_eq!(thin(&series([5.0]), hm(7, 0), hm(8, 0), 100).len(), 1);
        assert!(
            !thin(&p, hm(7, 0), hm(7, 0), 0).is_empty(),
            "no division by 0"
        );
    }

    #[test]
    fn thinning_is_stable_while_the_window_rolls() {
        // Columns are fixed on the clock, so a 5 s roll keeps the interior points.
        let p = series((0..2_000).map(|k| 80.0 + (f64::from(k) * 0.37).sin()));
        let a = thin(&p, hm(8, 0), hm(8, 30), 60);
        let b = thin(&p, hm(8, 0).plus(5_000), hm(8, 30).plus(5_000), 60);
        let inner = |v: &[(SimTime, f64)]| -> Vec<(SimTime, f64)> {
            v.iter()
                .filter(|(t, _)| (hm(8, 2)..hm(8, 28)).contains(t))
                .copied()
                .collect()
        };
        assert!(inner(&a).len() > 50, "not vacuous");
        assert_eq!(inner(&a), inner(&b));
    }

    #[test]
    fn price_range_pads_and_never_collapses() {
        // Span 4.0, padded by 8 % on each side.
        let (lo, hi) = price_range([80.0, 84.0, 82.0]);
        assert!(near(lo, 79.68) && near(hi, 84.32), "{lo} {hi}");
        // A flat series gets 0.20 around it.
        let (lo, hi) = price_range([80.0]);
        assert!(near(lo, 79.9) && near(hi, 80.1), "{lo} {hi}");
    }

    #[test]
    fn price_ticks_are_round() {
        all_near(&price_ticks(78.3, 80.1, 5), &[78.5, 79.0, 79.5, 80.0]);
        all_near(&price_ticks(77.3, 84.4, 4), &[78.0, 80.0, 82.0, 84.0]);
        all_near(
            &price_ticks(79.9, 80.1, 4),
            &[79.9, 79.95, 80.0, 80.05, 80.1], // the edges count
        );
        // Never finer than the 0.01 price increment.
        all_near(&price_ticks(80.001, 80.019, 10), &[80.01]);
        assert!(price_ticks(80.0, 80.0, 5).len() <= 1);
        assert!(price_ticks(80.0, 79.0, 5).is_empty());
    }

    #[test]
    fn time_ticks_fall_on_the_clock() {
        assert_eq!(
            time_ticks(hm(7, 7), hm(7, 37), 4),
            [hm(7, 10), hm(7, 20), hm(7, 30)]
        );
        assert_eq!(
            time_ticks(hm(8, 10), hm(10, 10), 4),
            [hm(8, 30), hm(9, 0), hm(9, 30), hm(10, 0)]
        );
        assert_eq!(
            time_ticks(hm(7, 0), hm(18, 30), 4),
            [hm(9, 0), hm(12, 0), hm(15, 0), hm(18, 0)]
        );
        assert!(time_ticks(hm(8, 0), hm(7, 0), 4).is_empty());
        assert!(time_ticks(hm(7, 0), hm(8, 0), 0).is_empty());
    }

    #[test]
    fn markers_are_released_prints_and_headlines_in_the_window() {
        let mut v = DeskView::new([(hm(11, 0), print("FLASH")), (hm(14, 0), print("LATER"))]);
        let headline = |t, text: &str| EventRecord {
            seq: 0,
            t,
            event: Event::Headline(Headline {
                text: text.into(),
                tags: vec![],
            }),
        };
        v.apply(&headline(hm(7, 0), "old"));
        v.apply(&EventRecord {
            seq: 0,
            t: hm(11, 0),
            event: Event::MacroRelease(print("FLASH")),
        });
        v.apply(&headline(hm(11, 5), "oil up"));
        let got = markers(&v, hm(10, 0), hm(15, 0));
        let short: Vec<_> = got.iter().map(|m| (m.t, m.kind)).collect();
        assert_eq!(
            short,
            [
                (hm(11, 0), MarkerKind::Print),
                (hm(11, 5), MarkerKind::Headline)
            ],
            "unreleased and out-of-window ones are left out"
        );
        assert_eq!(got[0].text, "1.9 v 1.7 exp  FLASH");
        assert_eq!(got[1].text, "oil up");
        assert_eq!(markers(&v, hm(6, 0), hm(15, 0)).len(), 3);
    }

    #[test]
    fn an_oil_inventories_marker_tells_the_brent_jump() {
        // A 7.0 mb build against 1.0 expected: +6 mb over sd 3 = +2 sd, times -0.4 % per sd.
        let eia = MacroPrint {
            kind: PrintKind::EiaCrudeStocks,
            actual: 7.0,
            consensus: 1.0,
            ..print("EIA")
        };
        assert_eq!(print_text(&eia), "+7.0 v +1.0 mb exp: Brent -0.80%  EIA");
    }

    struct State {
        view: DeskView,
        prev_settle: Option<f64>,
    }

    fn harness(
        points: &Points,
        prev_settle: Option<f64>,
        size: [f32; 2],
    ) -> Harness<'static, State> {
        let state = State {
            view: view(points),
            prev_settle,
        };
        let now = points.back().map_or(hm(7, 0), |(t, _)| *t);
        let mut h = Harness::builder()
            .with_size(size)
            .with_accessibility_check(false)
            .build_ui_state(
                move |ui, s: &mut State| {
                    show(
                        ui,
                        Id::unique("brent under test"),
                        &Brent {
                            view: &s.view,
                            now,
                            prev_settle: s.prev_settle,
                        },
                    );
                },
                state,
            );
        crate::app::DeskApp::setup_style(&h.ctx);
        h.run_steps(2);
        h
    }

    const SIZE: [f32; 2] = [300.0, 320.0];

    #[test]
    fn panel_without_points_says_so() {
        harness(&Points::new(), Some(77.74), SIZE).get_by_label("no Brent yet");
    }

    #[test]
    fn panel_with_one_point() {
        let h = harness(&series([78.91]), Some(77.74), SIZE);
        h.get_by_label("78.91");
        // 78.91 - 77.74 = 1.17; 1.17 / 77.74 = 1.505 %.
        h.get_by_label("settle  77.74  +1.17  +1.51%");
        h.get_by_label("open    78.91  +0.00  +0.00%");
        h.get_by_label("30 min      -      -       -");
        h.get_by_label("Brent chart");
    }

    #[test]
    fn panel_with_a_day_of_points() {
        // 78.00 rising by 0.005 every 5 s: 81.60 after an hour (720 ticks).
        let p = series((0..=720).map(|k| 78.0 + 0.005 * f64::from(k)));
        let h = harness(&p, Some(80.0), SIZE);
        h.get_by_label("81.60");
        // 30 min before 08:00 the price was 79.80: +1.80, 1.80 / 79.80 = 2.256 %.
        h.get_by_label("settle  80.00  +1.60  +2.00%");
        h.get_by_label("open    78.00  +3.60  +4.62%");
        h.get_by_label("30 min  79.80  +1.80  +2.26%");
        h.get_by_label("H 81.60");
        h.get_by_label("L 78.00");
    }

    #[test]
    fn panel_without_a_settlement_says_the_change_is_on_the_open() {
        let h = harness(&series([78.0, 79.0]), None, SIZE);
        h.get_by_label("no prev settle: v open");
        assert!(h.query_by_label_contains("settle  ").is_none());
    }

    #[test]
    fn window_buttons_and_hover_crosshair() {
        let p = series((0..=720).map(|k| 78.0 + 0.005 * f64::from(k)));
        for size in [SIZE, [160.0, 140.0], [900.0, 700.0]] {
            let mut h = harness(&p, Some(77.74), size);
            for w in ["30m", "2h", "day"] {
                h.get_by_label(w).click();
                h.run_steps(2);
            }
            assert!(h.query_by_label("synth.").is_some());
        }
        // The middle of the chart: 07:30 on the day, 07:45 on the last half hour.
        let mut h = harness(&p, Some(77.74), SIZE);
        h.get_by_label("30m").click();
        h.run_steps(2);
        h.get_by_label("Brent chart").hover();
        h.run_steps(2);
        h.get_by_label_contains("Brent chart, 07:4");
        let mut h = harness(&p, Some(77.74), SIZE);
        h.get_by_label("Brent chart").hover();
        h.run_steps(2);
        assert!(h.query_by_label("Brent chart").is_none());
        let label = h
            .get_by_label_contains("Brent chart, 07:")
            .accesskit_node()
            .label()
            .unwrap();
        let (t, price) = label["Brent chart, ".len()..].split_once(' ').unwrap();
        let t: SimTime = t.parse().unwrap();
        let price: f64 = price.parse().unwrap();
        let (_, want) = nearest(&p, t).unwrap();
        assert!((price - want).abs() < 0.006, "{label}");
    }

    /// Renders a whole day with markers and the crosshair on the print, at three sizes,
    /// to `target/brent-panel-<width>.png`. Ignored by default: needs a GPU adapter.
    /// Run: `cargo test -p infl-app --lib render_brent -- --ignored`.
    #[test]
    #[ignore]
    fn render_brent() {
        let p = series((0..7_200).map(|k| {
            let k = f64::from(k);
            79.0 + 0.0005 * k + 0.6 * (k / 400.0).sin() + 0.04 * (k * 1.7).sin()
        }));
        for (size, window) in [
            ([160.0, 260.0], "2h"),
            ([280.0, 200.0], "day"),
            ([800.0, 420.0], "day"),
        ] {
            let mut h = harness(&p, Some(77.74), size);
            h.state_mut().view.calendar = DeskView::new([
                (hm(11, 0), print("EA_HICP_FLASH_2026_02")),
                (hm(11, 0), print("EA_HICP_FLASH_CORE_2026_02")),
            ])
            .calendar;
            for c in &mut h.state_mut().view.calendar {
                c.released = true;
            }
            h.state_mut().view.headlines = vec![
                (hm(7, 0), "oil extends gains".into()),
                (hm(15, 0), "Brent near session highs".into()),
            ];
            h.get_by_label(window).click();
            h.run_steps(2);
            let plot = h.get_by_label_contains("Brent chart").rect();
            // 11:00 on the day window (07:00 to 17:00).
            let x = plot.left() + 1.0 + 0.4 * (plot.width() - GUTTER - 1.0);
            h.hover_at(Pos2::new(x, plot.center().y));
            h.run_steps(2);
            let out = format!(
                "{}/../../target/brent-panel-{}.png",
                env!("CARGO_MANIFEST_DIR"),
                size[0]
            );
            h.render().expect("wgpu render").save(out).unwrap();
        }
    }
}
