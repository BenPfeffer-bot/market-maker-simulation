//! Markout tab: what each flow was worth to the dealer, horizon by horizon.

use egui::{
    Align, Align2, Color32, Layout, Rect, RichText, Role, ScrollArea, Sense, Stroke, Ui, WidgetInfo,
};
use infl_risk::HORIZONS;
use infl_sim::debrief::{Debrief, Markouts};

use super::tables::{behind, colour};
use super::{DebriefView, Names, Source, Unit, text};
use crate::prefs::{Palette, palette};
use crate::price::product_px;

/// Vertical extent of one bar, as fractions of the chart height from the top.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    top: f64,
    bottom: f64,
}

/// One bar per horizon from the zero line, scaled so that the largest fills its side.
/// `None` where the markout is undefined: a gap, not a zero. The second value is the
/// position of the zero line.
fn bars(values: &Markouts) -> ([Option<Bar>; 5], f64) {
    let (lo, hi) = values
        .iter()
        .flatten()
        .fold((0.0f64, 0.0f64), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let span = hi - lo;
    if span <= 0.0 {
        let flat = Bar {
            top: 0.5,
            bottom: 0.5,
        };
        return (values.map(|v| v.map(|_| flat)), 0.5);
    }
    let y = |v: f64| (hi - v) / span;
    let bar = |v: f64| Bar {
        top: y(v.max(0.0)),
        bottom: y(v.min(0.0)),
    };
    (values.map(|v| v.map(bar)), y(0.0))
}

fn tag(informed: bool) -> &'static str {
    if informed { "  INFORMED" } else { "" }
}

fn trade_row(d: &Debrief, n: usize) -> (String, bool) {
    let row = &d.lines[n];
    let l = &row.line;
    let (who, informed) = behind(d, row);
    let text = format!(
        "#{} {} {} {} {} @ {}  {who}{}",
        n + 1,
        l.t,
        l.side,
        l.size_mm,
        l.what,
        product_px(l.what, l.px),
        tag(informed)
    );
    (text, informed)
}

fn flow_row(d: &Debrief, n: usize, names: &Names) -> (String, bool) {
    let f = &d.flows[n].flow;
    let text = format!(
        "{} {} {} {}  {}{}",
        f.t,
        names.of(f.agent),
        f.archetype,
        text::order(f),
        names.tell(&text::outcome(&f.outcome)),
        tag(f.informed)
    );
    (text, f.informed)
}

pub(super) fn show(ui: &mut Ui, v: &mut DebriefView) {
    let pal = palette(ui);
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut v.source, Source::MyTrades, "my trades");
        ui.selectable_value(&mut v.source, Source::AllFlows, "all flows");
        ui.separator();
        ui.selectable_value(&mut v.unit, Unit::Bp, "bp");
        ui.selectable_value(&mut v.unit, Unit::Eur, "EUR");
        ui.separator();
        ui.label(
            RichText::new(
                "where the mid went after the flow, dealer side: + = good for the dealer",
            )
            .color(pal.dim),
        );
    });
    let d = &v.debrief;
    // Rows to choose from, and the chosen one.
    let (rows, chosen): (Vec<usize>, Option<usize>) = match v.source {
        Source::MyTrades => ((0..d.lines.len()).collect(), Some(v.trade)),
        Source::AllFlows => (
            (0..d.flows.len())
                .filter(|n| d.flows[*n].markouts_bp.iter().any(Option::is_some))
                .collect(),
            v.flow,
        ),
    };
    let what = match v.source {
        Source::MyTrades => "trades",
        Source::AllFlows => "flows that traded",
    };
    if rows.is_empty() {
        ui.label(RichText::new(format!("no {what}")).color(pal.dim));
        return;
    }
    let packages = d.counts().packages;
    let count = match v.source {
        Source::MyTrades if packages > 0 => {
            let (trades, n) = (rows.len() - packages, packages);
            let (s, p) = (text::plural(trades), text::plural(n));
            format!("{trades} trade{s}, {n} package{p} (the spread's mid against its price)")
        }
        _ => format!("{} {what}", rows.len()),
    };
    ui.label(RichText::new(count).color(pal.dim));
    let mut chosen = chosen.filter(|n| rows.contains(n)).unwrap_or(rows[0]);
    let label = |n: usize| match v.source {
        Source::MyTrades => trade_row(d, n),
        Source::AllFlows => flow_row(d, n, &v.names),
    };
    ui.horizontal_top(|ui| {
        let height = ui.available_height();
        let size = egui::vec2(ui.available_width() * 0.45, height);
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
            ScrollArea::both()
                .id_salt(what)
                .auto_shrink(false)
                .show(ui, |ui| {
                    for n in &rows {
                        let (text, informed) = label(*n);
                        let mut text = RichText::new(text);
                        if informed {
                            text = text.color(pal.alert);
                        }
                        if ui.selectable_label(*n == chosen, text).clicked() {
                            chosen = *n;
                        }
                    }
                });
        });
        ui.vertical(|ui| {
            ui.label(RichText::new(label(chosen).0).strong());
            let values = match (v.source, v.unit) {
                (Source::MyTrades, Unit::Bp) => &d.lines[chosen].markouts_bp,
                (Source::MyTrades, Unit::Eur) => &d.lines[chosen].markouts_eur,
                (Source::AllFlows, Unit::Bp) => &d.flows[chosen].markouts_bp,
                (Source::AllFlows, Unit::Eur) => &d.flows[chosen].markouts_eur,
            };
            chart(ui, values, v.unit);
        });
    });
    match v.source {
        Source::MyTrades => v.trade = chosen,
        Source::AllFlows => v.flow = Some(chosen),
    }
}

fn chart(ui: &mut Ui, values: &Markouts, unit: Unit) {
    let pal = palette(ui);
    let size = egui::vec2(
        ui.available_width().max(100.0),
        ui.available_height().clamp(120.0, 420.0),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "markout chart"));
    let p = ui.painter();
    let font = pal.font(13.0);
    // Room for the values above and below the bars, and for the horizons at the bottom.
    let plot = Rect::from_x_y_ranges(
        rect.x_range(),
        rect.top() + pal.size(20.0)..=rect.bottom() - pal.size(44.0),
    );
    let (bars, zero) = bars(values);
    let y = |f: f64| plot.top() + plot.height() * f as f32;
    let step = plot.width() / HORIZONS.len() as f32;
    for (k, h) in HORIZONS.iter().enumerate() {
        let x = plot.left() + step * (k as f32 + 0.5);
        p.text(
            egui::pos2(x, rect.bottom() - 2.0),
            Align2::CENTER_BOTTOM,
            h.label(),
            font.clone(),
            pal.dim,
        );
        // Undefined (past the end of the session): nothing drawn, unlike a zero.
        let (Some(bar), Some(v)) = (bars[k], values[k]) else {
            continue;
        };
        let half = (step * 0.3).min(40.0);
        let r = Rect::from_x_y_ranges(x - half..=x + half, y(bar.top)..=y(bar.bottom));
        p.rect_filled(r, 0.0, value_colour(&pal, v, unit));
        let text = match unit {
            Unit::Bp => format!("{v:+.2}"),
            Unit::Eur => text::eur(v),
        };
        let (at, align) = if v < 0.0 {
            (r.center_bottom() + egui::vec2(0.0, 3.0), Align2::CENTER_TOP)
        } else {
            (r.center_top() - egui::vec2(0.0, 3.0), Align2::CENTER_BOTTOM)
        };
        p.text(at, align, text, font.clone(), value_colour(&pal, v, unit));
    }
    p.hline(plot.x_range(), y(zero), Stroke::new(1.0, pal.dim));
}

fn value_colour(pal: &Palette, v: f64, unit: Unit) -> Color32 {
    match unit {
        // A bp value is small: grey only what rounds to zero at the precision shown.
        Unit::Bp => colour(pal, v * 100.0),
        Unit::Eur => colour(pal, v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn check(values: Markouts, want: [Option<(f64, f64)>; 5], zero: f64) {
        let (got, z) = bars(&values);
        assert!(near(z, zero), "zero line {z}");
        for (g, w) in got.iter().zip(want) {
            match (g, w) {
                (None, None) => {}
                (Some(g), Some((top, bottom))) => {
                    assert!(near(g.top, top) && near(g.bottom, bottom), "{g:?} vs {w:?}");
                }
                _ => panic!("{g:?} vs {w:?}"),
            }
        }
    }

    #[test]
    fn undefined_horizons_are_gaps_and_zero_is_a_flat_bar() {
        // Range -1..3: zero three quarters of the way down.
        check(
            [Some(3.0), Some(-1.0), None, Some(0.0), None],
            [
                Some((0.0, 0.75)),
                Some((0.75, 1.0)),
                None,
                Some((0.75, 0.75)),
                None,
            ],
            0.75,
        );
    }

    #[test]
    fn one_sided_values_keep_the_zero_line_on_the_edge() {
        check(
            [Some(2.0), Some(1.0), None, None, None],
            [Some((0.0, 1.0)), Some((0.5, 1.0)), None, None, None],
            1.0,
        );
        check(
            [Some(-2.0), None, None, None, Some(-1.0)],
            [Some((0.0, 1.0)), None, None, None, Some((0.0, 0.5))],
            0.0,
        );
    }

    #[test]
    fn all_zero_or_empty_does_not_divide_by_zero() {
        check([Some(0.0); 5], [Some((0.5, 0.5)); 5], 0.5);
        check([None; 5], [None; 5], 0.5);
    }
}
