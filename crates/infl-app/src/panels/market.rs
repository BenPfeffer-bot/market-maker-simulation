//! Market panels: runs and curve, IDB depth.

use crate::marks::{self, Rank};
use egui::{
    Align2, Color32, Grid, Id, Label, Pos2, Rect, RichText, Role, ScrollArea, Sense, Shape, Stroke,
    Ui, Vec2, WidgetInfo,
};
use infl_guide::Spot;

use infl_core::{Bp8, DEFAULT_CLIP_MM, DEFAULT_FLY_MM, Instrument, Party, Side, spread_px_text};
use infl_sim::debrief::Product;
use infl_venue::Order;

use super::{Viewer, held, idb_line, product_px, pulsing, px};
use crate::lines::{self, Line};
use crate::prefs::{Palette, palette};
use crate::session::Session;
use crate::view::tape_word;

const PER_BP: f64 = Bp8::PER_BP as f64;

/// Columns of the runs: header and width in characters.
const RUN_COLUMNS: [(&str, usize); 9] = [
    ("", 4),
    ("size", 4),
    ("bid", 7),
    ("MID", 8),
    ("offer", 7),
    ("size", 4),
    ("chg bp", 6),
    ("pos", 5),
    // When quotes make the market.
    ("COMPOSITE", 9),
];

/// Tenors labelled first on the curve (years).
const BENCHMARKS: [u32; 4] = [2, 5, 10, 30];

/// Row height of the dense tables, points.
pub(super) const ROW: f32 = 14.0;

const CURVE_MIN_HEIGHT: f32 = 120.0;
const CURVE_MAX_HEIGHT: f32 = 320.0;

/// Top of one outright's IDB book, and its opening mid (ticks).
#[derive(Clone, Copy, Debug)]
pub(super) struct Quote {
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
    pub open: Option<f64>,
}

impl Quote {
    /// Nothing on screen.
    pub const NONE: Quote = Quote {
        bid: None,
        offer: None,
        open: None,
    };

    /// Of HICPxT pillar `pillar`.
    pub fn of(s: &Session, pillar: usize) -> Self {
        Self::of_line(s, pillar, Instrument::HicpZc(s.sim().pillars()[pillar]))
    }

    /// Of swap line `k` of [`lines::swap_lines`].
    pub fn of_line(s: &Session, k: usize, instr: Instrument) -> Self {
        let [bid, offer] = lines::top(s, &Line::Swap(instr));
        Self {
            bid,
            offer,
            open: s.open_mid(k),
        }
    }

    pub fn bid_ticks(&self) -> Option<f64> {
        self.bid.map(|(p, _)| p.0 as f64)
    }

    pub fn offer_ticks(&self) -> Option<f64> {
        self.offer.map(|(p, _)| p.0 as f64)
    }

    /// Mid in ticks (may be a half tick); needs both sides.
    pub fn mid_ticks(&self) -> Option<f64> {
        Some((self.bid_ticks()? + self.offer_ticks()?) / 2.0)
    }

    /// Change of the mid on the open, bp.
    pub fn change_bp(&self) -> Option<f64> {
        Some((self.mid_ticks()? - self.open?) / PER_BP)
    }

    /// Bid size, bid, mid, offer, offer size, change; dashes for what is not there.
    fn cells(&self) -> [String; 6] {
        let size = |q: Option<(Bp8, i64)>| dash(q.map(|(_, n)| n.to_string()));
        [
            size(self.bid),
            px(self.bid.map(|(p, _)| p)),
            dash(self.mid_ticks().map(|m| {
                // Half an eighth, 0.0625 bp, is exact in four decimals.
                format!("{:.4}", m / PER_BP)
            })),
            px(self.offer.map(|(p, _)| p)),
            size(self.offer),
            dash(self.change_bp().map(change_text)),
        ]
    }
}

pub(super) fn dash(text: Option<String>) -> String {
    text.unwrap_or_else(|| "-".into())
}

/// A change in bp, signed, two decimals; no sign once it rounds to zero.
pub(super) fn change_text(x: f64) -> String {
    let r = (x * 100.0).round();
    if r.abs() < 0.5 {
        "0.00".into()
    } else {
        format!("{:+.2}", r / 100.0)
    }
}

pub(super) fn change_colour(pal: &Palette, x: Option<f64>) -> Color32 {
    match x {
        Some(x) if x >= 0.005 => pal.up,
        Some(x) if x <= -0.005 => pal.down,
        _ => pal.dim,
    }
}

pub fn runs(ui: &mut Ui, v: &mut Viewer<'_>) {
    let pal = palette(ui);
    let pillars = v.session.sim().pillars();
    let swaps = lines::swap_lines(v.session);
    let quotes: Vec<Quote> = swaps
        .iter()
        .enumerate()
        .map(|(k, i)| Quote::of_line(v.session, k, *i))
        .collect();
    let rows: Vec<(usize, Instrument)> = swaps.into_iter().enumerate().collect();
    let (hicp, fr) = rows.split_at(pillars.len());
    let view = ui.available_size();
    let mut typed = None;
    ScrollArea::both().id_salt("runs").show(ui, |ui| {
        let top = ui.cursor().top();
        ui.label(RichText::new("HICPxT ZC, IDB, bp (sizes EUR mm)").color(pal.dim));
        typed = runs_grid(ui, v, "runs", hicp, &quotes);
        if !fr.is_empty() {
            ui.separator();
            let title = "FRCPIxT ZC and FR–EA spread (FR less EA), IDB, bp";
            ui.label(RichText::new(title).color(pal.dim));
            let fr_typed = runs_grid(ui, v, "runs fr", fr, &quotes);
            typed = typed.take().or(fr_typed);
        }
        ui.separator();
        let used = ui.cursor().top() - top;
        let height = (view.y - used - 8.0).clamp(CURVE_MIN_HEIGHT, CURVE_MAX_HEIGHT);
        let years: Vec<u32> = pillars.iter().map(|t| t.n_years()).collect();
        let curve_quotes = &quotes[..pillars.len()];
        curve(
            ui,
            &years,
            curve_quotes,
            Vec2::new(view.x.max(260.0), height),
        );
    });
    if let Some(line) = typed {
        v.bar.set(line);
    }
}

/// The grid of the runs of `rows` (swap lines by their place in `quotes`); the line a click on
/// a price prepares, as the broker grid does.
fn runs_grid(
    ui: &mut Ui,
    v: &Viewer<'_>,
    id: &str,
    rows: &[(usize, Instrument)],
    quotes: &[Quote],
) -> Option<String> {
    let mut clicked = None;
    let pal = palette(ui);
    let sim = v.session.sim();
    let auction = sim.auction();
    let flashing = |instr: Instrument| {
        auction
            .iter()
            .flat_map(|a| &a.lines)
            .any(|l| l.instr == instr && l.flashing)
    };
    let composite = sim.composite_bp();
    let order: &[usize] = match composite {
        Some(_) => &[0, 7, 1, 2, 3, 4, 5, 6, 8],
        None => &[0, 7, 1, 2, 3, 4, 5, 6],
    };
    Grid::new(id)
        .striped(true)
        .num_columns(order.len())
        .min_col_width(0.0)
        .min_row_height(ROW)
        .spacing([8.0, pal.gap])
        .show(ui, |ui| {
            // The position beside the tenor: it is never out of a narrow panel.
            for &k in order {
                let (h, w) = RUN_COLUMNS[k];
                ui.label(RichText::new(format!("{h:>w$}")).color(pal.dim));
            }
            ui.end_row();
            for &(i, instr) in rows {
                let q = &quotes[i];
                let tenor = instr;
                let book = lines::swap_book(v.session, instr);
                let mine = book.is_some_and(|b| !v.session.own_orders(b).is_empty());
                let name = format!("{tenor}{}", if mine { "*" } else { "" });
                let name = RichText::new(format!("{name:<w$}", w = RUN_COLUMNS[0].1)).strong();
                let name = ui.label(name).rect;
                let mut row = name;
                let pos = sim.player_book().position(instr);
                let (text, colour) = if pos == 0 {
                    ("·".to_string(), pal.dim)
                } else {
                    (format!("{pos:+}"), pal.mine)
                };
                let w = RUN_COLUMNS[7].1;
                ui.label(RichText::new(format!("{text:>w$}")).color(colour));
                let cells = q.cells();
                for (c, (text, (_, w))) in cells.iter().zip(&RUN_COLUMNS[1..]).enumerate() {
                    let t = RichText::new(format!("{text:>w$}", w = *w));
                    // Bid and offer flash on change; the mid stands out.
                    let t = match c {
                        1 | 3 => {
                            let (colour, flash) =
                                v.ticks.style(&pal, i, usize::from(c == 3), v.now);
                            let t = t.color(colour);
                            if flash {
                                t.background_color(colour.gamma_multiply(0.25))
                            } else {
                                t
                            }
                        }
                        2 => {
                            let t = t.strong().color(pal.strong);
                            if flashing(instr) {
                                pulsing(&pal, t, v.now)
                            } else {
                                t
                            }
                        }
                        5 => t.color(change_colour(&pal, q.change_bp())),
                        _ => t,
                    };
                    let side = match c {
                        1 => Some(Side::Buy),
                        3 => Some(Side::Sell),
                        _ => None,
                    };
                    // A price takes what is shown there: the bid is hit, the offer lifted.
                    let top = match side {
                        Some(Side::Buy) => q.bid.map(|(_, mm)| ("hit", mm)),
                        Some(Side::Sell) => q.offer.map(|(_, mm)| ("lift", mm)),
                        None => None,
                    };
                    let r = match top {
                        Some((verb, mm)) => {
                            let line = format!("{verb} {tenor} {mm}");
                            let label = Label::new(t).selectable(false).sense(Sense::click());
                            let r = ui.add(label).on_hover_text(format!("click: {line}"));
                            r.widget_info(|| {
                                let text = format!("{tenor} {verb} {}", text.trim());
                                WidgetInfo::labeled(Role::Button, true, text)
                            });
                            if r.clicked() {
                                clicked = Some(line);
                            }
                            r.rect
                        }
                        None => ui.label(t).rect,
                    };
                    row = row.union(r);
                    if let (Some(side), Instrument::HicpZc(t)) = (side, instr) {
                        let spot = Spot::Price {
                            years: t.n_years(),
                            side,
                        };
                        // The whole row from its tenor, so that the price keeps its name.
                        marks::reveal(ui, spot, Rank::First, r, r.union(name));
                    }
                }
                if instr.to_string() == "fr10y" {
                    // The FR line the tutorial trades: what is in sight of its row, once its name
                    // is; a narrow panel shows the prices by scrolling sideways.
                    marks::reveal(ui, Spot::FrLine, Rank::First, in_sight(ui, name, row), name);
                }
                if let (Some(c), Some(i)) = (composite, sim.pillar_of(instr)) {
                    let w = RUN_COLUMNS[8].1;
                    let text = format!("{:>w$.3}", c[i]);
                    let r = ui.label(RichText::new(text).color(pal.strong));
                    r.widget_info(|| {
                        let text = format!("{tenor} COMPOSITE {:.3}", c[i]);
                        WidgetInfo::labeled(Role::Label, true, text)
                    });
                }
                ui.end_row();
            }
        });
    clicked
}

/// What is in sight of `row` once its `name` is wholly; nothing before.
pub(super) fn in_sight(ui: &Ui, name: Rect, row: Rect) -> Rect {
    if ui.clip_rect().contains_rect(name) {
        row.intersect(ui.clip_rect())
    } else {
        Rect::NOTHING
    }
}

/// Multiples of a 1-2-5 step inside `lo..=hi`, at most about `n` intervals.
fn round_ticks(lo: f64, hi: f64, n: u32) -> Vec<f64> {
    let span = hi - lo;
    if n == 0 || !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    let raw = span / f64::from(n);
    let unit = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * unit)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(10.0 * unit);
    let first = (lo / step - 1e-9).ceil() as i64;
    let last = (hi / step + 1e-9).floor() as i64;
    (first..=last).map(|k| k as f64 * step).collect()
}

/// Indices of the tenors to label, in order: the benchmarks, then whatever leaves at
/// least `gap` between two labels.
fn label_pick(years: &[u32], xs: &[f32], gap: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..years.len()).collect();
    order.sort_by_key(|i| !BENCHMARKS.contains(&years[*i]));
    let mut shown: Vec<usize> = Vec::new();
    for i in order {
        if shown.iter().all(|k| (xs[*k] - xs[i]).abs() >= gap) {
            shown.push(i);
        }
    }
    shown.sort_unstable();
    shown
}

/// Runs of consecutive present values.
fn segments<T: Copy>(values: &[Option<T>]) -> Vec<Vec<T>> {
    values
        .split(|v| v.is_none())
        .map(|s| s.iter().copied().flatten().collect::<Vec<T>>())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The mid and the opening mid of an outright, bp.
fn curve_bp(q: &Quote) -> (Option<f64>, Option<f64>) {
    let bp = |ticks: f64| ticks / PER_BP;
    (q.mid_ticks().map(bp), q.open.map(bp))
}

/// A label of the axis, with the decimals that a scale of `step` needs.
fn axis_text(bp: f64, step: f64) -> String {
    let decimals = (-step.log10() - 1e-9).ceil().max(0.0) as usize;
    format!("{bp:.decimals$}")
}

/// Current mids over the opening curve, bp against tenor (linear in years).
fn curve(ui: &mut Ui, years: &[u32], quotes: &[Quote], size: Vec2) {
    let pal = palette(ui);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "curve chart"));
    let p = ui.painter_at(rect);
    let font = pal.font(11.0);
    let (now, open): (Vec<_>, Vec<_>) = quotes.iter().map(curve_bp).unzip();

    p.text(
        rect.left_top(),
        Align2::LEFT_TOP,
        "mid, bp",
        font.clone(),
        pal.strong,
    );
    p.text(
        rect.left_top() + Vec2::new(pal.size(60.0), 0.0),
        Align2::LEFT_TOP,
        "open",
        font.clone(),
        pal.dim,
    );
    let (lo, hi) = now
        .iter()
        .chain(&open)
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(*x), hi.max(*x))
        });
    let (Some(first), Some(last)) = (years.first(), years.last()) else {
        return;
    };
    if lo > hi {
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "no mids",
            font,
            pal.dim,
        );
        return;
    }
    // Air above and below; a flat curve still gets a scale.
    let pad = ((hi - lo) * 0.08).max(0.5);
    let (lo, hi) = (lo - pad, hi + pad);
    // Room for the axis labels.
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(pal.size(40.0), pal.size(18.0)),
        rect.max - Vec2::new(pal.size(14.0), pal.size(18.0)),
    );
    let span = f64::from(last - first).max(1.0);
    let x = |yrs: u32| plot.left() + plot.width() * (f64::from(yrs - first) / span) as f32;
    let y = |bp: f64| plot.bottom() - plot.height() * ((bp - lo) / (hi - lo)) as f32;
    let grid = Stroke::new(1.0, pal.grid);

    let rows = (plot.height() / pal.size(16.0)).max(1.0) as u32;
    let ticks = round_ticks(lo, hi, rows);
    let step = ticks.windows(2).map(|w| w[1] - w[0]).next().unwrap_or(1.0);
    for t in ticks {
        p.hline(plot.x_range(), y(t), grid);
        p.text(
            Pos2::new(plot.left() - 4.0, y(t)),
            Align2::RIGHT_CENTER,
            axis_text(t, step),
            font.clone(),
            pal.dim,
        );
    }
    let xs: Vec<f32> = years.iter().map(|n| x(*n)).collect();
    for i in label_pick(years, &xs, pal.size(26.0)) {
        p.vline(xs[i], plot.y_range(), grid);
        p.text(
            Pos2::new(xs[i], rect.bottom() - 2.0),
            Align2::CENTER_BOTTOM,
            format!("{}y", years[i]),
            font.clone(),
            pal.dim,
        );
    }

    let points = |values: &[Option<f64>]| -> Vec<Option<Pos2>> {
        xs.iter()
            .zip(values)
            .map(|(x, v)| v.map(|v| Pos2::new(*x, y(v))))
            .collect()
    };
    for line in segments(&points(&open)) {
        p.add(Shape::dashed_line(
            &line,
            Stroke::new(1.0, pal.dim),
            4.0,
            3.0,
        ));
    }
    for line in segments(&points(&now)) {
        for at in &line {
            p.circle_filled(*at, 2.5, pal.strong);
        }
        p.line(line, Stroke::new(1.5, pal.strong));
    }
}

pub fn idb(ui: &mut Ui, v: &mut Viewer<'_>, index: &mut usize, pane: Id) {
    // Small panels scroll as a whole: the buttons and the tape stay reachable.
    ScrollArea::both()
        .id_salt("idb")
        .auto_shrink(false)
        .show(ui, |ui| idb_contents(ui, v, index, pane));
}

fn idb_contents(ui: &mut Ui, v: &mut Viewer<'_>, index: &mut usize, pane: Id) {
    let pal = palette(ui);
    let sim = v.session.sim();
    let n = lines::swap_lines(v.session).len() + sim.spreads().len() + sim.flies().len();
    *index = (*index).min(n.saturating_sub(1));
    let Some(line) = idb_line(v.session, *index) else {
        ui.label("no instruments");
        return;
    };
    egui::ComboBox::from_id_salt("idb_pillar")
        .selected_text(line.to_string())
        .show_ui(ui, |ui| {
            for i in 0..n {
                if let Some(l) = idb_line(v.session, i) {
                    ui.selectable_value(index, i, l.to_string());
                }
            }
        });
    let book = match line {
        Product::Outright(i) => lines::swap_book(v.session, i),
        Product::Spread(s) => sim.spread_book(s),
        Product::Fly(f) => sim.fly_book(f),
    };
    let Some(book) = book else {
        return;
    };
    let mine = v.session.own_orders(book);
    let levels = [Side::Buy, Side::Sell].map(|side| v.session.levels(book, side));
    depth(ui, line, &levels, &mine);
    let mut typed = None;
    if let Product::Spread(_) | Product::Fly(_) = line {
        let spread = line;
        ui.horizontal(|ui| {
            for (side, verb) in [(Side::Buy, "bid"), (Side::Sell, "offer")] {
                let clip = match line {
                    Product::Fly(_) => DEFAULT_FLY_MM,
                    _ => DEFAULT_CLIP_MM,
                };
                let hint = format!("joins the best of the others, {clip}mm: change it, then Enter");
                let text = format!("post {verb}");
                let id = pane.with((&text, spread.to_string()));
                let button = held(ui, id, |ui| ui.button(text)).on_hover_text(hint);
                if button.clicked() {
                    // Without a price to join, the size waits for it too.
                    let rest = book
                        .best_against(side, Party::Player)
                        .map(|px| format!("{} {clip}", spread_px_text(px)))
                        .unwrap_or_default();
                    typed = Some(format!("{verb} {spread} {rest}"));
                }
            }
        });
    }
    ui.separator();
    if !mine.is_empty() {
        ui.label(RichText::new("your orders").color(pal.dim));
        for o in &mine {
            let px = product_px(line, o.px);
            let text = format!("#{} {} {px} {}", o.id, o.side, o.size_mm);
            let text = RichText::new(text).color(pal.mine);
            if !matches!(line, Product::Spread(_) | Product::Fly(_)) {
                let order = ui.label(text);
                v.clear.push(order.rect.intersect(ui.clip_rect()));
                continue;
            }
            let label = Label::new(text).selectable(false).sense(Sense::click());
            let order = held(ui, pane.with(("order", o.id)), |ui| ui.add(label));
            v.clear.push(order.rect.intersect(ui.clip_rect()));
            if order.on_hover_text("click: cancel it").clicked() {
                typed = Some(format!("cxl {}", o.id));
            }
        }
        ui.separator();
    }
    ui.label(RichText::new("last trades").color(pal.dim));
    for t in v
        .session
        .view()
        .tape
        .iter()
        .rev()
        .filter(|t| t.what == line)
        .take(12)
    {
        let verb = tape_word(t.aggressor_side);
        let c = if t.mine {
            pal.mine
        } else if t.aggressor_side == Side::Buy {
            pal.up
        } else {
            pal.down
        };
        let px = product_px(line, t.px);
        ui.label(RichText::new(format!("{}  {verb} {px} {}", t.t, t.size_mm)).color(c));
    }
    if let Some(line) = typed {
        v.bar.set(line);
    }
}

/// Five levels of a book, bids then offers, the player's in their colour.
fn depth(ui: &mut Ui, line: Product, [bids, asks]: &[Vec<(Bp8, i64)>; 2], mine: &[Order]) {
    let pal = palette(ui);
    let is_mine = |side: Side, p: Bp8| mine.iter().any(|o| o.side == side && o.px == p);
    Grid::new("depth")
        .num_columns(4)
        .min_col_width(24.0)
        .spacing([6.0, 3.0])
        .striped(true)
        .show(ui, |ui| {
            for h in ["size", "bid", "offer", "size"] {
                ui.label(RichText::new(h).color(pal.dim));
            }
            ui.end_row();
            for k in 0..5 {
                let cell = |ui: &mut Ui, lvl: Option<&(Bp8, i64)>, side: Side, price: bool| {
                    let Some((p, s)) = lvl else {
                        ui.label("");
                        return;
                    };
                    let c = if is_mine(side, *p) {
                        pal.mine
                    } else {
                        pal.text
                    };
                    let txt = if price {
                        product_px(line, *p)
                    } else {
                        s.to_string()
                    };
                    let r = ui.label(RichText::new(txt).color(c)).rect;
                    if let (0, true, Product::Outright(Instrument::HicpZc(t))) = (k, price, line) {
                        let spot = Spot::Price {
                            years: t.n_years(),
                            side,
                        };
                        marks::mark(ui, spot, Rank::Else, r);
                    }
                };
                cell(ui, bids.get(k), Side::Buy, false);
                cell(ui, bids.get(k), Side::Buy, true);
                cell(ui, asks.get(k), Side::Sell, true);
                cell(ui, asks.get(k), Side::Sell, false);
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(bid: Option<i64>, offer: Option<i64>, open: Option<f64>) -> Quote {
        Quote {
            bid: bid.map(|p| (Bp8(p), 25)),
            offer: offer.map(|p| (Bp8(p), 50)),
            open,
        }
    }

    // Bid 1670 ticks / 8 = 208.75 bp, offer 1672 / 8 = 209: mid 1671 / 8 = 208.875. Open 1667:
    // +4 ticks = +0.50 bp.
    #[test]
    fn run_cells_of_a_two_way() {
        let q = quote(Some(1670), Some(1672), Some(1667.0));
        assert_eq!(
            q.cells(),
            ["25", "208.750", "208.8750", "209.000", "50", "+0.50"].map(String::from)
        );
    }

    // A half-tick mid is shown exactly: 1958.5 / 8 = 244.8125 bp, 1773.5 / 8 = 221.6875,
    // -0.5 / 8 = -0.0625. Zero has no sign, whichever side it comes from.
    #[test]
    fn half_tick_mids_are_exact() {
        let mid = |bid, offer| quote(Some(bid), Some(offer), None).cells()[2].clone();
        assert_eq!(mid(1958, 1959), "244.8125");
        assert_eq!(mid(1773, 1774), "221.6875");
        assert_eq!(mid(-1, 0), "-0.0625");
        assert_eq!(mid(-9, -8), "-1.0625");
        assert_eq!(mid(-1, 1), "0.0000");
    }

    // The widest cells of a run fit their columns, headers included.
    #[test]
    fn run_columns_hold_their_prices() {
        let cells = quote(Some(1958), Some(1959), Some(1950.0)).cells();
        for (text, (h, w)) in cells.iter().zip(&RUN_COLUMNS[1..]) {
            assert!(text.len() <= *w && h.len() <= *w, "{text} {h}");
        }
    }

    // The curve in bp: 1670.5 ticks / 8 = 208.8125.
    #[test]
    fn the_curve_is_in_bp() {
        let q = quote(Some(1670), Some(1671), Some(1672.0));
        let (now, open) = curve_bp(&q);
        assert!((now.unwrap() - 208.8125).abs() < 1e-9);
        assert!((open.unwrap() - 209.0).abs() < 1e-9);
        assert_eq!(curve_bp(&Quote::NONE), (None, None));
    }

    // A scale finer than a bp shows its decimals; the others are whole bp.
    #[test]
    fn the_curve_axis_has_the_decimals_of_its_step() {
        assert_eq!(axis_text(210.0, 10.0), "210");
        assert_eq!(axis_text(-5.0, 5.0), "-5");
        assert_eq!(axis_text(0.0, 5.0), "0");
        assert_eq!(axis_text(209.5, 0.5), "209.5");
        assert_eq!(axis_text(209.25, 0.05), "209.25");
    }

    // One-sided: the side that is there shows, the rest is dashes, no invented mid.
    #[test]
    fn run_cells_of_a_one_sided_book() {
        let q = quote(Some(1670), None, Some(1667.0));
        assert_eq!(
            q.cells(),
            ["25", "208.750", "-", "-", "-", "-"].map(String::from)
        );
        let q = quote(None, Some(1672), Some(1667.0));
        assert_eq!(
            q.cells(),
            ["-", "-", "-", "209.000", "50", "-"].map(String::from)
        );
    }

    #[test]
    fn run_cells_of_an_empty_book_and_without_an_open() {
        assert_eq!(quote(None, None, Some(1667.0)).cells(), ["-"; 6]);
        assert_eq!(quote(Some(1670), Some(1672), None).cells()[5], "-");
    }

    // A change that rounds to zero has no sign.
    #[test]
    fn change_text_signs() {
        assert_eq!(change_text(0.5), "+0.50");
        assert_eq!(change_text(-1.25), "-1.25");
        assert_eq!(change_text(-0.001), "0.00");
        assert_eq!(change_text(0.0), "0.00");
    }

    #[test]
    fn round_ticks_cover_the_range_on_round_steps() {
        let close = |got: Vec<f64>, want: &[f64]| {
            assert_eq!(got.len(), want.len(), "{got:?}");
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 1e-9, "{got:?}");
            }
        };
        // Range 0.38, four intervals at most: the first 1-2-5 step >= 0.095 is 0.1.
        close(round_ticks(2.07, 2.45, 4), &[2.1, 2.2, 2.3, 2.4]);
        close(round_ticks(-0.1, 0.1, 4), &[-0.1, -0.05, 0.0, 0.05, 0.1]);
        // In bp: range 38, the first step >= 9.5 is 10.
        close(round_ticks(207.0, 245.0, 4), &[210.0, 220.0, 230.0, 240.0]);
        // A flat range has nothing to divide.
        assert!(round_ticks(2.0, 2.0, 4).is_empty());
    }

    // Labels keep the benchmarks first, then whatever fits without touching.
    #[test]
    fn tenor_labels_do_not_overlap() {
        let years = [1, 2, 3, 4, 5, 7, 10, 12, 15, 20, 25, 30];
        let xs: Vec<f32> = years.iter().map(|y| *y as f32 * 10.0).collect();
        let shown: Vec<u32> = label_pick(&years, &xs, 25.0)
            .into_iter()
            .map(|i| years[i])
            .collect();
        assert_eq!(shown, [2, 5, 10, 15, 20, 25, 30]);
        // Plenty of room: all of them.
        assert_eq!(label_pick(&years, &xs, 5.0).len(), years.len());
    }

    // A tenor without a mid breaks the line: nothing is drawn across it.
    #[test]
    fn a_missing_mid_breaks_the_curve() {
        let v = [Some(1), Some(2), None, Some(4), None, None, Some(7)];
        assert_eq!(segments(&v), vec![vec![1, 2], vec![4], vec![7]]);
        assert!(segments::<i32>(&[None, None]).is_empty());
    }
}
