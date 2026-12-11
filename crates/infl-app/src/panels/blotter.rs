//! Blotter: the RFQs sent to the player, their orders, their trades. Sorted by column, filtered.
//!
//! The rows are plain texts with what they sort by ([`Row`]), so that sorting and filtering are
//! tested without a window.

use std::cmp::Ordering;

use egui::{
    Align, Id, Label, Layout, Rect, Response, RichText, Role, ScrollArea, Sense, TextEdit, Ui,
    WidgetInfo,
};
use egui_extras::{Column as Width, TableBuilder, TableRow};
use infl_core::{Side, SimTime};
use infl_guide::{Look, Spot};
use infl_risk::TradeRole;
use infl_sim::debrief::{TradeLine, trade_lines};
use serde::{Deserialize, Serialize};

use super::columns::{PAD, Widths, char_width, chars, longest, resize};
use super::{Viewer, held, product_px, spread_px, toggle};
use crate::marks::{self, Rank};
use crate::menu::{labelled_button, menu_item};
use crate::prefs::{Palette, palette};
use crate::session::Session;
use crate::view::{BondFill, RfqRow, RfqStatus};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Rfqs,
    Orders,
    Trades,
}

impl Tab {
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Tab::Rfqs => &[
                "#", "time", "client", "wants", "what", "size", "left", "you", "result", "cover",
            ],
            Tab::Orders => &["#", "what", "side", "price", "size"],
            Tab::Trades => &["time", "you", "price", "how"],
        }
    }

    /// Numbers are right aligned.
    fn is_number(self, column: usize) -> bool {
        matches!(
            self.columns().get(column),
            Some(&("#" | "time" | "size" | "left" | "you" | "cover" | "price"))
        ) && (self, column) != (Tab::Trades, 1)
    }

    /// Characters that its figures take: it does not move with each of them.
    fn floor(self, column: usize) -> usize {
        match self.columns().get(column) {
            Some(&("you" | "cover" | "price")) => 7,
            Some(&("left" | "size")) => 4,
            _ => 0,
        }
    }

    /// Of a column, among the widths of every tab.
    fn width_name(self, column: &str) -> String {
        match self {
            Tab::Rfqs => column.into(),
            Tab::Orders => format!("order {column}"),
            Tab::Trades => format!("trade {column}"),
        }
    }

    fn empty(self) -> &'static str {
        match self {
            Tab::Rfqs => "no RFQs",
            Tab::Orders => "no orders",
            Tab::Trades => "no trades",
        }
    }
}

/// What a blotter shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlotterView {
    pub tab: Tab,
    /// Column, descending; `None`: the newest first.
    pub sort: Option<(usize, bool)>,
    /// Words that a row must all have.
    pub filter: String,
    pub side: Option<Side>,
    pub instrument: Option<String>,
    pub widths: Widths,
}

impl BlotterView {
    fn filtered(&self) -> bool {
        !self.filter.trim().is_empty() || self.side.is_some() || self.instrument.is_some()
    }

    pub(crate) fn show_tab(&mut self, tab: Tab) {
        // Its columns are its own.
        self.tab = tab;
        self.sort = None;
    }

    /// Up, down, then as it comes.
    fn sort_by(&mut self, column: usize) {
        self.sort = match self.sort {
            Some((c, false)) if c == column => Some((c, true)),
            Some((c, true)) if c == column => None,
            _ => Some((column, false)),
        };
    }
}

/// What a cell sorts by.
#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    None,
    Number(f64),
    Text(String),
}

impl Key {
    fn compare(&self, other: &Key) -> Ordering {
        match (self, other) {
            (Key::Number(a), Key::Number(b)) => a.total_cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            (Key::None, Key::None) => Ordering::Equal,
            // What is not there comes first, then numbers.
            (Key::None, _) | (Key::Number(_), Key::Text(_)) => Ordering::Less,
            _ => Ordering::Greater,
        }
    }
}

/// How a cell stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Dim,
    Up,
    Down,
    Mine,
    Alert,
    Bad,
}

impl Tone {
    fn colour(self, pal: &Palette) -> egui::Color32 {
        match self {
            Tone::Plain => pal.text,
            Tone::Dim => pal.dim,
            Tone::Up => pal.up,
            Tone::Down => pal.down,
            Tone::Mine => pal.mine,
            Tone::Alert => pal.alert,
            Tone::Bad => pal.bad,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    pub key: Key,
    pub tone: Tone,
}

impl Cell {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            key: Key::Text(text.clone()),
            text,
            tone: Tone::Plain,
        }
    }

    fn number(text: impl Into<String>, key: f64) -> Self {
        Self {
            text: text.into(),
            key: Key::Number(key),
            tone: Tone::Plain,
        }
    }

    fn blank() -> Self {
        Self {
            text: String::new(),
            key: Key::None,
            tone: Tone::Plain,
        }
    }

    fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Of the RFQ or the order; the rank of a trade.
    pub id: u64,
    /// The client's for an RFQ, else the player's.
    pub side: Side,
    pub instrument: String,
    pub cells: Vec<Cell>,
    /// Something can still be done with it.
    pub open: bool,
}

fn time(t: SimTime) -> Cell {
    Cell::number(t.to_string(), t.0 as f64)
}

/// The oldest first.
pub fn rfq_rows(s: &Session) -> Vec<Row> {
    let now = s.sim().time();
    let rows = s.view().rfqs.values();
    rows.map(|r| rfq_row(r, s.sim().client_label(r.client), now))
        .collect()
}

fn rfq_row(r: &RfqRow, client: String, now: SimTime) -> Row {
    let open = r.status == RfqStatus::Open;
    let left = r.seconds_left(now);
    // The client's side: client BUYS inflation = you sell.
    let (wants, wanted) = match r.client_side {
        Side::Buy => ("BUYS", Tone::Up),
        Side::Sell => ("SELLS", Tone::Down),
    };
    let left = if open {
        let tone = if left <= 5 { Tone::Bad } else { Tone::Alert };
        let text = format!("{}:{:02}", left / 60, left % 60);
        Cell::number(text, left as f64).tone(tone)
    } else {
        Cell::blank()
    };
    let you = match r.my_quote {
        Some(p) => Cell::number(p.to_string(), p.0 as f64),
        None => Cell::blank(),
    };
    let (result, tone) = match &r.status {
        RfqStatus::Open => ("open", Tone::Alert),
        RfqStatus::Passed => ("passed", Tone::Dim),
        RfqStatus::Won { .. } => ("DONE", Tone::Mine),
        RfqStatus::DoneAway => ("done away", Tone::Dim),
        RfqStatus::NoTrade => ("no trade", Tone::Dim),
        RfqStatus::Cancelled => ("cancelled", Tone::Dim),
    };
    let cover = match &r.status {
        // The trade is at the player's own price.
        RfqStatus::Won { cover: Some(c), .. } => Cell::number(c.to_string(), c.0 as f64),
        RfqStatus::Won { .. } => Cell::text("-"),
        _ => Cell::blank(),
    };
    Row {
        id: r.id,
        side: r.client_side,
        instrument: r.instr.to_string(),
        cells: vec![
            Cell::number(r.id.to_string(), r.id as f64).tone(if open {
                Tone::Alert
            } else {
                Tone::Dim
            }),
            time(r.t),
            Cell::text(client),
            Cell::text(wants).tone(wanted),
            Cell::number(r.instr.to_string(), f64::from(r.instr.tenor().n_years())),
            Cell::number(r.size_mm.to_string(), r.size_mm as f64),
            left,
            you,
            Cell::text(result).tone(tone),
            cover,
        ],
        open,
    }
}

/// The oldest first.
pub fn order_rows(s: &Session) -> Vec<Row> {
    let row = |id: u64, what: String, rank: f64, side: Side, px: Cell, mm: i64| Row {
        id,
        side,
        cells: vec![
            Cell::number(id.to_string(), id as f64),
            Cell::number(&what, rank).tone(Tone::Mine),
            Cell::text(side.to_string()).tone(match side {
                Side::Buy => Tone::Up,
                Side::Sell => Tone::Down,
            }),
            px,
            Cell::number(mm.to_string(), mm as f64),
        ],
        instrument: what,
        open: !s.is_over(),
    };
    let outrights = s.sim().player_orders().into_iter().map(|(i, o)| {
        let px = Cell::number(o.px.to_string(), o.px.0 as f64);
        let rank = f64::from(i.tenor().n_years());
        row(o.id, i.to_string(), rank, o.side, px, o.size_mm)
    });
    let spreads = s.sim().player_spread_orders().into_iter().map(|(i, o)| {
        let px = Cell::number(spread_px(o.px), o.px.0 as f64);
        // After the outrights, by their legs.
        let rank = 1_000.0 * f64::from(i.long().n_years()) + f64::from(i.short().n_years());
        row(o.id, i.to_string(), rank, o.side, px, o.size_mm)
    });
    let flies = s.sim().player_fly_orders().into_iter().map(|(f, o)| {
        let px = Cell::number(spread_px(o.px), o.px.0 as f64);
        // After the spreads, by their legs.
        let years = [f.long(), f.belly(), f.short()].map(|t| f64::from(t.n_years()));
        let rank = 1e6 * (1.0 + years[0]) + 1_000.0 * years[1] + years[2];
        row(o.id, f.to_string(), rank, o.side, px, o.size_mm)
    });
    // After the HICPxT outrights; their prices are spreads but for the FR ZC.
    let fr = s.sim().player_fr_orders().into_iter().map(|(i, o)| {
        let px = crate::price::product_px(i.into(), o.px);
        let px = Cell::number(px, o.px.0 as f64);
        let rank = 100.0 + f64::from(i.tenor().n_years());
        row(o.id, i.to_string(), rank, o.side, px, o.size_mm)
    });
    let bonds = s.sim().player_bond_order_lines().into_iter().enumerate();
    let bonds = bonds.map(|(k, (code, book, side, o))| {
        let line = crate::lines::Line::Bond { code, book };
        let px = Cell::number(spread_px(o.px), o.px.0 as f64);
        row(o.id, line.to_string(), 1e9 + k as f64, side, px, o.size_mm)
    });
    // The fixings and the rolls (review C3), after the bonds.
    let rates = s.sim().player_rate_orders().into_iter().enumerate();
    let rates = rates.map(|(k, (line, o))| {
        let px = Cell::number(spread_px(o.px), o.px.0 as f64);
        row(
            o.id,
            line.to_string(),
            2e9 + k as f64,
            o.side,
            px,
            o.size_mm,
        )
    });
    let mut rows: Vec<Row> = outrights.chain(spreads).chain(flies).chain(fr).collect();
    rows.extend(bonds);
    rows.extend(rates);
    rows.sort_by_key(|r| r.id);
    rows
}

/// The oldest first; a package is one row.
pub fn trade_rows(s: &Session) -> Vec<Row> {
    let lines = trade_lines(s.sim().player_book().trades());
    let swaps = lines
        .iter()
        .enumerate()
        .map(|(n, l)| (l.t, trade_row(n, l)));
    // The bonds are not in the swap book: in time among the swaps.
    let bonds = s.view().bond_fills.iter().enumerate();
    let bonds = bonds.map(|(k, f)| (f.t, bond_row(lines.len() + k, f, s)));
    let mut rows: Vec<(SimTime, Row)> = swaps.chain(bonds).collect();
    rows.sort_by_key(|(t, _)| *t);
    rows.into_iter().map(|(_, r)| r).collect()
}

fn bond_row(n: usize, f: &BondFill, s: &Session) -> Row {
    let line = f.line(s.sim());
    let you = format!("{} {} {line}", f.side, f.size_mm);
    let role = if f.took { "bond took" } else { "bond made" };
    Row {
        id: n as u64,
        side: f.side,
        instrument: line.to_string(),
        cells: vec![
            time(f.t),
            Cell::text(you).tone(Tone::Mine),
            Cell::number(spread_px(f.px), f.px.0 as f64),
            Cell::text(role),
        ],
        open: false,
    }
}

fn trade_row(n: usize, l: &TradeLine) -> Row {
    let you = format!("{} {} {}", l.side, l.size_mm, l.what);
    Row {
        id: n as u64,
        side: l.side,
        instrument: l.what.to_string(),
        cells: vec![
            time(l.t),
            Cell::text(you).tone(Tone::Mine),
            Cell::number(product_px(l.what, l.px), l.px.0 as f64),
            Cell::text(role(l.role)),
        ],
        open: l.is_package(),
    }
}

/// How a trade was done.
pub fn role(role: TradeRole) -> &'static str {
    match role {
        TradeRole::Rfq => "RFQ",
        TradeRole::IdbAggressive => "IDB took",
        TradeRole::IdbPassive => "IDB made",
        TradeRole::Auction => "auction",
        TradeRole::SpreadAggressive => "spread took",
        TradeRole::SpreadPassive => "spread made",
    }
}

/// The rows to show, in order. `rows`: the oldest first.
pub fn arrange(mut rows: Vec<Row>, view: &BlotterView) -> Vec<Row> {
    let words: Vec<String> = view
        .filter
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    rows.retain(|r| {
        let cells: Vec<&str> = r.cells.iter().map(|c| c.text.as_str()).collect();
        let text = cells.join(" ").to_lowercase();
        view.side.is_none_or(|s| s == r.side)
            && view.instrument.as_ref().is_none_or(|i| *i == r.instrument)
            && words.iter().all(|w| text.contains(w))
    });
    rows.reverse();
    if let Some((column, descending)) = view.sort {
        rows.sort_by(|a, b| {
            // At the same time, in the order they were done.
            let ids = a.id.cmp(&b.id);
            let (Some(a), Some(b)) = (a.cells.get(column), b.cells.get(column)) else {
                return Ordering::Equal;
            };
            let order = a.key.compare(&b.key).then(ids);
            if descending { order.reverse() } else { order }
        });
    }
    rows
}

pub fn blotter(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BlotterView, pane: Id) {
    let row = ui.text_style_height(&egui::TextStyle::Monospace) + palette(ui).gap + 2.0;
    // Too short for its controls and a few rows, it scrolls as a whole: else its controls push
    // the table out of the pane, where no row can be seen.
    if ui.available_height() < 6.0 * row {
        ScrollArea::vertical()
            .id_salt(pane.with("page"))
            .auto_shrink(false)
            .show(ui, |ui| page(ui, v, view, pane, true));
    } else {
        page(ui, v, view, pane, false);
    }
}

/// `short`: in a pane that scrolls, the table as high as its rows.
fn page(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BlotterView, pane: Id, short: bool) {
    let pal = palette(ui);
    let (rfqs, orders) = (rfq_rows(v.session), order_rows(v.session));
    let trades = trade_rows(v.session);
    ui.horizontal_wrapped(|ui| {
        for (tab, text) in [
            (Tab::Rfqs, format!("RFQs ({})", rfqs.len())),
            (Tab::Orders, format!("my orders ({})", orders.len())),
            (Tab::Trades, format!("my trades ({})", trades.len())),
        ] {
            if ui.selectable_label(view.tab == tab, text).clicked() && view.tab != tab {
                view.show_tab(tab);
            }
        }
        ui.separator();
        filters(ui, v, view, pane);
        let live = orders.iter().any(|r| r.open);
        if view.tab == Tab::Orders && live && ui.button("cancel all").clicked() {
            v.bar.send("cxl all".into());
        }
    });
    let rows = match view.tab {
        Tab::Rfqs => rfqs,
        Tab::Orders => orders,
        Tab::Trades => trades,
    };
    let any = !rows.is_empty();
    let rows = arrange(rows, view);
    if rows.is_empty() {
        let text = if any {
            "nothing matches"
        } else {
            view.tab.empty()
        };
        ui.label(RichText::new(text).color(pal.dim));
        return;
    }
    table(ui, v, view, &rows, pane, short);
}

fn filters(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BlotterView, pane: Id) {
    let field = TextEdit::singleline(&mut view.filter)
        .id(pane.with("filter"))
        .hint_text("filter")
        .desired_width(90.0 * palette(ui).scale);
    let r = ui.add(field);
    v.typing.track(&r);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label("filter"));
    let side = view.side.map_or("all".into(), |s| s.to_string());
    ui.menu_button(format!("side: {side}"), |ui| {
        for side in [None, Some(Side::Buy), Some(Side::Sell)] {
            let text = side.map_or("all".into(), |s| s.to_string());
            if menu_item(ui, &text, &format!("side {text}")) {
                view.side = side;
            }
        }
    });
    let what = view.instrument.clone().unwrap_or_else(|| "all".into());
    ui.menu_button(format!("instrument: {what}"), |ui| {
        let sim = v.session.sim();
        // As the rows name them: the swap lines, the spreads and flies, the bonds.
        let lines = crate::lines::lines(v.session).into_iter();
        let (swaps, bonds): (Vec<_>, Vec<_>) =
            lines.partition(|l| matches!(l, crate::lines::Line::Swap(_)));
        let spreads = sim.spreads().into_iter().map(|s| s.to_string());
        let flies = sim.flies().into_iter().map(|f| f.to_string());
        if menu_item(ui, "all", "instrument all") {
            view.instrument = None;
        }
        let swaps = swaps.iter().map(ToString::to_string);
        let bonds = bonds.iter().map(ToString::to_string);
        // Some forty lines with the FR lines and the bonds: taller than a small window.
        let tall = ui.ctx().content_rect().height() * 0.6;
        ScrollArea::vertical().max_height(tall).show(ui, |ui| {
            for name in swaps.chain(spreads).chain(flies).chain(bonds) {
                if menu_item(ui, &name, &format!("instrument {name}")) {
                    view.instrument = Some(name);
                }
            }
        });
    });
    if view.filtered() && ui.button("clear filters").clicked() {
        view.filter.clear();
        (view.side, view.instrument) = (None, None);
    }
}

/// What was clicked: a line for the command bar, or the rank of a trade.
#[derive(Default)]
struct Clicked {
    line: Option<String>,
    trade: Option<u64>,
}

/// A line of the table: a row, or a leg of a package.
enum Shown<'a> {
    Row(&'a Row),
    Leg(String, String),
}

fn table(
    ui: &mut Ui,
    v: &mut Viewer<'_>,
    view: &mut BlotterView,
    rows: &[Row],
    pane: Id,
    short: bool,
) {
    let pal = palette(ui);
    let records = v.session.sim().player_book().trades();
    let lines = trade_lines(records);
    let opened = |id: u64| pane.with(("legs", id));
    let mut shown = Vec::new();
    for r in rows {
        shown.push(Shown::Row(r));
        let open = view.tab == Tab::Trades && ui.data(|d| d.get_temp(opened(r.id))) == Some(true);
        if open {
            let legs = &lines[r.id as usize].legs;
            shown.extend(legs.iter().map(|k| &records[*k]).map(|t| {
                let what = format!("{} {} {}", t.side, t.size_mm, t.instr);
                Shown::Leg(what, t.px.to_string())
            }));
        }
    }
    let tab = view.tab;
    let unit = char_width(ui);
    let mut widths = Vec::new();
    for (n, head) in tab.columns().iter().enumerate() {
        let legs = shown.iter().filter_map(|s| match (s, n) {
            (Shown::Leg(what, _), 1) => Some(what.as_str()),
            (Shown::Leg(_, px), 2) => Some(px.as_str()),
            _ => None,
        });
        let texts = rows.iter().map(|r| r.cells[n].text.as_str()).chain(legs);
        // With the mark of the order it is sorted in.
        let head = head.len()
            + if view.sort.is_some_and(|s| s.0 == n) {
                2
            } else {
                0
            };
        let content = longest(texts).max(head).max(tab.floor(n));
        let name = tab.width_name(tab.columns()[n]);
        widths.push(chars(&view.widths, &name, content));
    }
    let mut height = ui.text_style_height(&egui::TextStyle::Monospace) + pal.gap + 2.0;
    if view.tab == Tab::Orders {
        // Room for the buttons.
        height = height.max(ui.spacing().interact_size.y + 2.0);
    }
    let mut sort = None;
    let mut clicked = Clicked::default();
    let mut cancel = None;
    // The row of the RFQ a lesson step is about, and where its request and its result are.
    let about = match tab {
        Tab::Rfqs => rfq_about(v.session.view().rfqs.values()),
        _ => [None; 2],
    };
    let about = about.map(|id| {
        let id = id?;
        let at = shown
            .iter()
            .position(|s| matches!(s, Shown::Row(r) if r.id == id))?;
        Some((id, at))
    });
    let wanted = [Spot::Rfq, Spot::RfqResult].map(|s| marks::wanted(ui.ctx(), s));
    let mut parts = [Part::default(); 2];
    // Its row was not drawn this frame.
    let mut unseen = [false; 2];
    let clear = &mut v.clear;
    ScrollArea::horizontal()
        .id_salt("blotter")
        .auto_shrink([false, short])
        .show(ui, |ui| {
            let seen = ui.clip_rect();
            // The cells have their own room.
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut table = TableBuilder::new(ui)
                .id_salt(pane.with(("table", tab as u8)))
                .striped(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink([false, short])
                // In a short blotter the page scrolls, with every row in it.
                .vscroll(!short)
                .max_scroll_height(f32::INFINITY)
                .min_scrolled_height(0.0);
            // Where a row opens or is cancelled.
            let first = match tab {
                Tab::Rfqs => None,
                Tab::Orders => Some(8.0),
                Tab::Trades => Some(2.0),
            };
            for w in first.iter().chain(&widths) {
                table = table.column(Width::exact(w * unit + PAD).clip(true));
            }
            let asked = wanted.iter().zip(about).find_map(|(w, a)| a.filter(|_| *w));
            if let Some((_, at)) = asked {
                table = table.scroll_to_row(at, None);
            }
            let body = table
                .header(height, |mut row| {
                    if first.is_some() {
                        row.col(|_| {});
                    }
                    for (n, name) in tab.columns().iter().enumerate() {
                        row.col(|ui| {
                            aligned(ui, tab.is_number(n), |ui| {
                                if header(ui, &pal, view, n, name).clicked() {
                                    sort = Some(n);
                                }
                            });
                            let name = tab.width_name(name);
                            resize(ui, pane, &mut view.widths, &name, widths[n]);
                        });
                    }
                })
                .body(|body| {
                    body.rows(height, shown.len(), |mut row| match &shown[row.index()] {
                        Shown::Row(r) => {
                            if first.is_some() {
                                row.col(|ui| match tab {
                                    Tab::Orders if !r.open => {
                                        ui.label(RichText::new("ended").color(pal.dim));
                                    }
                                    Tab::Orders => {
                                        // The whole row, as one.
                                        let cell = ui.max_rect().intersect(ui.clip_rect());
                                        clear.push(cell.with_max_x(seen.right()));
                                        let label = format!("cancel {}", r.id);
                                        let pressed = held(ui, pane.with(("cancel", r.id)), |ui| {
                                            labelled_button(ui, "cancel", &label)
                                        });
                                        if pressed {
                                            cancel = Some(r.id);
                                        }
                                    }
                                    _ if r.open => {
                                        let label = format!("legs of {}", r.instrument);
                                        toggle(ui, opened(r.id), "", pal.mine, Some(&label));
                                    }
                                    _ => {}
                                });
                            }
                            let drawn = cells(&mut row, r, tab, &pal, pane, &mut clicked, clear);
                            // The request (side, tenor, size), then what became of it.
                            let cols = [3..=5, 7..=9];
                            for ((part, cols), a) in parts.iter_mut().zip(cols).zip(about) {
                                if a.is_some_and(|(id, _)| id == r.id) {
                                    for (rect, seen) in &drawn[cols] {
                                        part.add(*rect, *seen);
                                    }
                                }
                            }
                        }
                        Shown::Leg(what, px) => {
                            row.col(|_| {});
                            row.col(|ui| {
                                let text = RichText::new("leg").color(pal.dim);
                                aligned(ui, true, |ui| drop(ui.label(text)));
                            });
                            row.col(|ui| drop(ui.label(what)));
                            row.col(|ui| aligned(ui, true, |ui| drop(ui.label(px))));
                        }
                    });
                });
            // Not drawn, out of sight: where its row is, from its rank.
            for ((part, a), unseen) in parts.iter_mut().zip(about).zip(&mut unseen) {
                let Some((_, at)) = a.filter(|_| !part.rect.is_positive()) else {
                    continue;
                };
                let top =
                    body.inner_rect.top() - body.state.clamped_offset().y + at as f32 * height;
                let x = body.inner_rect.x_range();
                let row = Rect::from_x_y_ranges(x, top..=top + height);
                *part = Part {
                    rect: row,
                    seen: false,
                };
                *unseen = true;
            }
            // Sideways here, where the table scrolls so.
            let spots = [Spot::Rfq, Spot::RfqResult]
                .into_iter()
                .zip(parts)
                .zip(unseen);
            for ((spot, part), unseen) in spots {
                if part.rect.is_positive() && !unseen {
                    let at = if part.seen { part.rect } else { Rect::NOTHING };
                    marks::reveal(ui, spot, Rank::First, at, part.rect);
                }
            }
        });
    // Down out here, where a short blotter scrolls as a whole: the sideways area above takes
    // what is asked of it on both axes.
    for (wanted, part) in wanted.into_iter().zip(parts) {
        if wanted && part.rect.is_positive() && !part.seen {
            ui.scroll_to_rect(part.rect, None);
        }
    }
    if let Some(n) = sort {
        view.sort_by(n);
    }
    if let Some(line) = clicked.line {
        v.bar.set(line);
    }
    if let Some(n) = clicked.trade {
        match lines.get(n as usize) {
            // Of a package, its long leg.
            Some(l) => {
                let record = l.legs.last();
                let book = record.and_then(|k| v.session.sim().player_book().trades().get(*k));
                v.wanted.book = book.map(|t| t.instr.to_string());
            }
            // The bonds come after the swaps (`trade_rows`): their screens are in BONDS.
            None => v.wanted.look = Some(Look::Bonds),
        }
    }
    if let Some(id) = cancel {
        v.bar.send(format!("cxl {id}"));
    }
}

fn header(ui: &mut Ui, pal: &Palette, view: &BlotterView, n: usize, name: &str) -> Response {
    // A word of the order it is in, not a colour.
    let mark = match view.sort {
        Some((c, false)) if c == n => " ^",
        Some((c, true)) if c == n => " v",
        _ => "",
    };
    let text = RichText::new(format!("{name}{mark}")).color(pal.dim);
    let r = ui
        .add(Label::new(text).selectable(false).sense(Sense::click()))
        .on_hover_text("click: sort");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("sort by {name}")));
    r
}

/// The RFQs the steps of a lesson are about: the request to quote, the first open one not
/// quoted, else the last quoted; and the result to read, of the last one quoted.
fn rfq_about<'a>(rows: impl Iterator<Item = &'a RfqRow> + Clone) -> [Option<u64>; 2] {
    let open = |r: &&RfqRow| r.status == RfqStatus::Open && r.my_quote.is_none();
    let first = rows.clone().filter(open).map(|r| r.id).min();
    let quoted = rows.filter(|r| r.my_quote.is_some()).map(|r| r.id).max();
    [first.or(quoted), quoted]
}

/// Cells of a row, put together: where, and wholly in sight.
#[derive(Clone, Copy)]
struct Part {
    rect: Rect,
    seen: bool,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            rect: Rect::NOTHING,
            seen: true,
        }
    }
}

impl Part {
    fn add(&mut self, rect: Rect, seen: bool) {
        self.rect = self.rect.union(rect);
        self.seen &= seen;
    }
}

/// Draws the cells of a row; where each is, and if it is wholly in sight.
fn cells(
    row: &mut TableRow<'_, '_>,
    r: &Row,
    tab: Tab,
    pal: &Palette,
    pane: Id,
    clicked: &mut Clicked,
    clear: &mut Vec<Rect>,
) -> Vec<(Rect, bool)> {
    let mut drawn = Vec::new();
    for (n, c) in r.cells.iter().enumerate() {
        let mut seen = false;
        let (rect, _) = row.col(|ui| {
            seen = ui.clip_rect().expand(0.5).contains_rect(ui.max_rect());
            if tab == Tab::Rfqs && r.open {
                // Its countdown and what it counts for.
                clear.push(ui.max_rect().intersect(ui.clip_rect()));
            }
            aligned(ui, tab.is_number(n), |ui| {
                let text = RichText::new(&c.text).color(c.tone.colour(pal));
                if (tab, n) == (Tab::Trades, 1) {
                    let label = Label::new(text).truncate().selectable(false);
                    let label = label.sense(Sense::click());
                    let trade = held(ui, pane.with(("trade", r.id)), |ui| ui.add(label));
                    if trade
                        .on_hover_text("click: its line in the book, or a bond's in BONDS")
                        .clicked()
                    {
                        clicked.trade = Some(r.id);
                    }
                    return;
                }
                if tab != Tab::Rfqs || n > 0 || !r.open {
                    ui.add(Label::new(text).truncate());
                    return;
                }
                let label = Label::new(text.strong())
                    .selectable(false)
                    .sense(Sense::click());
                let number = held(ui, pane.with(("rfq", r.id)), |ui| ui.add(label));
                if number.on_hover_text("click: quote this RFQ").clicked() {
                    clicked.line = Some(format!("q {} ", r.id));
                }
            });
        });
        drawn.push((rect, seen));
    }
    drawn
}

fn aligned(ui: &mut Ui, number: bool, add: impl FnOnce(&mut Ui)) {
    if number {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Clear of the edge that is dragged.
            ui.add_space(PAD / 2.0);
            add(ui);
        });
    } else {
        ui.add_space(PAD / 2.0);
        add(ui);
    }
}

#[cfg(test)]
mod tests {
    use infl_core::{Bp8, Instrument, Party, Side, SimTime, Tenor};

    use super::*;

    fn rfq(id: u64, my_quote: Option<Bp8>, status: RfqStatus) -> RfqRow {
        RfqRow {
            id,
            t: SimTime::from_hms(9, 0, 0),
            client: Party::Client(1),
            instr: Instrument::HicpZc(Tenor::years(10).unwrap()),
            client_side: Side::Buy,
            size_mm: 25,
            deadline: SimTime::from_hms(9, 1, 0),
            dealers_in_comp: 4,
            my_quote,
            status,
        }
    }

    #[test]
    fn the_result_is_of_the_rfq_quoted_not_of_the_next_one() {
        let quoted = rfq(1, Some(Bp8(1680)), RfqStatus::Open);
        let next = rfq(2, None, RfqStatus::Open);
        let rows = [quoted, next];
        assert_eq!(rfq_about(rows.iter()), [Some(2), Some(1)]);
        assert_eq!(rfq_about(rows[..1].iter()), [Some(1), Some(1)]);
        assert_eq!(rfq_about(rows[1..].iter()), [Some(2), None]);
    }
}
