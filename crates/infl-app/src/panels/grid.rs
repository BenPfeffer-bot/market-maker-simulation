//! The broker's grid: outrights, spreads, and the flies and forwards that only the outrights
//! imply, in groups that fold.
//!
//! A click on a price prepares the line that trades it, on an empty side the line that fills
//! it. Who is behind a price is never read, except the player. DV01: EUR per bp of 1 mm, of the
//! long leg for a spread (its size is the long leg's).

use egui::{Align, Id, Label, Layout, RichText, Role, ScrollArea, Sense, Ui, WidgetInfo};
use egui_extras::{Column as Width, TableBuilder, TableRow};
use infl_core::{Bp8, BrokerId, DEFAULT_CLIP_MM, Instrument, Side, Tenor};
use infl_venue::Order;
use serde::{Deserialize, Serialize};

use super::columns::{PAD, Widths, char_width, chars, longest, resize};
use super::market::{Quote, change_colour, change_text, dash};
use super::spreads::{FLIES, FORWARDS, SpreadDef};
use super::{Viewer, held, pulsing, spread_px};
use crate::menu::{menu_check, menu_item};
use crate::prefs::{Palette, palette};
use crate::session::Session;

/// Of the column of the instruments.
const NAME: &str = "instrument";
const PER_BP: f64 = Bp8::PER_BP as f64;

/// A column that can be hidden. The instrument cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Column {
    MyOrder,
    BidQty,
    Bid,
    Mid,
    Offer,
    OfferQty,
    Change,
    Dv01,
    /// When quotes make the market: the brokers' composite, and each broker's own curve.
    Composite,
    Broker1,
    Broker2,
    Broker3,
}

impl Column {
    pub const ALL: [Column; 12] = [
        Column::MyOrder,
        Column::BidQty,
        Column::Bid,
        Column::Mid,
        Column::Offer,
        Column::OfferQty,
        Column::Change,
        Column::Dv01,
        Column::Composite,
        Column::Broker1,
        Column::Broker2,
        Column::Broker3,
    ];

    /// Of the curves of a quote-driven market; none otherwise.
    fn curve(self) -> Option<usize> {
        match self {
            Column::Composite => Some(0),
            Column::Broker1 => Some(1),
            Column::Broker2 => Some(2),
            Column::Broker3 => Some(3),
            _ => None,
        }
    }

    fn head(self) -> &'static str {
        match self {
            Column::MyOrder => "my order",
            Column::BidQty | Column::OfferQty => "qty",
            Column::Bid => "bid",
            Column::Mid => "MID",
            Column::Offer => "offer",
            Column::Change => "chg bp",
            Column::Dv01 => "DV01 EUR/mm",
            Column::Composite => "COMPOSITE",
            Column::Broker1 => "BRK1",
            Column::Broker2 => "BRK2",
            Column::Broker3 => "BRK3",
        }
    }

    /// In the menu: the two quantities are told apart.
    fn name(self) -> &'static str {
        match self {
            Column::BidQty => "bid qty",
            Column::OfferQty => "offer qty",
            Column::Dv01 => "DV01",
            c => c.head(),
        }
    }

    /// Characters that its figures take: it does not move with each of them.
    fn floor(self) -> usize {
        match self {
            Column::MyOrder => 0,
            Column::BidQty | Column::OfferQty => 3,
            Column::Bid | Column::Offer => 7,
            Column::Mid => 8,
            Column::Change | Column::Dv01 => 5,
            Column::Composite | Column::Broker1 | Column::Broker2 | Column::Broker3 => 8,
        }
    }

    fn text(self, l: &Line) -> String {
        match self {
            Column::MyOrder => l.own.clone(),
            Column::BidQty => l.prices[0].qty.clone(),
            Column::Bid => l.prices[0].text.clone(),
            Column::Mid => l.mid.clone(),
            Column::Offer => l.prices[1].text.clone(),
            Column::OfferQty => l.prices[1].qty.clone(),
            Column::Change => dash(l.change.map(change_text)),
            Column::Dv01 => l.dv01.map(|d| format!("{d:.0}")).unwrap_or_default(),
            c => c.curve().map(|k| l.curves[k].clone()).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Group {
    Outrights,
    Spreads,
    Flies,
    Forwards,
}

impl Group {
    const ALL: [Group; 4] = [
        Group::Outrights,
        Group::Spreads,
        Group::Flies,
        Group::Forwards,
    ];

    fn name(self) -> &'static str {
        match self {
            Group::Outrights => "OUTRIGHTS",
            Group::Spreads => "SPREADS",
            Group::Flies => "FLIES",
            Group::Forwards => "FORWARDS",
        }
    }
}

/// What a grid hides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridView {
    pub hidden: Vec<Column>,
    pub collapsed: Vec<Group>,
    pub widths: Widths,
}

impl GridView {
    /// Those it shows; the curves only when `quotes` make the market.
    fn columns(&self, quotes: bool) -> Vec<Column> {
        let shown = |c: &Column| !self.hidden.contains(c) && (quotes || c.curve().is_none());
        Column::ALL.into_iter().filter(shown).collect()
    }
}

/// One side of a line.
#[derive(Clone, Debug, PartialEq)]
struct Price {
    text: String,
    qty: String,
    /// The line that trades it, or fills it when it is empty.
    prepares: Option<String>,
    /// The player's own is at the top.
    mine: bool,
}

/// A line of the grid.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    name: String,
    /// Of the IDB panel; `None`: implied, not tradable.
    idb: Option<usize>,
    own: String,
    /// Bid, then offer.
    prices: [Price; 2],
    mid: String,
    change: Option<f64>,
    dv01: Option<f64>,
    /// An auction is on with interest in it.
    flashing: bool,
    /// The composite and each broker's curve, when quotes make the market; empty otherwise.
    curves: [String; 4],
}

/// The composite and the brokers' curves at a level `of` the outrights' (bp): an outright's, or a
/// spread's, with that many decimals.
fn curves(s: &Session, of: impl Fn(&dyn Fn(usize) -> Option<f64>) -> Option<f64>) -> [String; 4] {
    let sim = s.sim();
    let Some(composite) = sim.composite_bp() else {
        return Default::default();
    };
    let text = |bp: Option<f64>| dash(bp.map(|bp| format!("{bp:.3}")));
    let broker = |b: u8| text(of(&|i| sim.broker_curve_bp(BrokerId(b), i)));
    [
        text(of(&|i| composite.get(i).copied())),
        broker(1),
        broker(2),
        broker(3),
    ]
}

impl Line {
    fn shown_name(&self) -> String {
        match self.idb {
            None => format!("{} implied", self.name),
            Some(_) if self.own.is_empty() => self.name.clone(),
            Some(_) => format!("{}*", self.name),
        }
    }
}

/// The player's orders: the best of each side, and how many others.
fn own_text(own: &[Order], px: impl Fn(Bp8) -> String) -> String {
    let best = |side: Side| {
        let of_side = own.iter().filter(|o| o.side == side);
        of_side.reduce(|a, b| if side.prefers(a.px, b.px) { b } else { a })
    };
    let (bid, offer) = (best(Side::Buy), best(Side::Sell));
    let shown = [bid, offer].iter().flatten().count();
    let mut text = match (bid, offer) {
        (Some(b), Some(o)) => format!("{} {} / {} {}", b.size_mm, px(b.px), px(o.px), o.size_mm),
        (Some(b), None) => format!("bid {} {}", b.size_mm, px(b.px)),
        (None, Some(o)) => format!("offer {} {}", o.size_mm, px(o.px)),
        (None, None) => String::new(),
    };
    let more = own.len() - shown;
    if more > 0 {
        text += &format!(" +{more}");
    }
    text
}

/// Best price and size of a book, bid then offer.
type Tops = [Option<(Bp8, i64)>; 2];

/// Bid and offer of what trades as `name`.
fn prices(tops: Tops, own: &[Order], name: &str, px: impl Fn(Bp8) -> String) -> [Price; 2] {
    let sides = [(Side::Buy, "hit", "bid"), (Side::Sell, "lift", "offer")];
    let mut tops = tops.into_iter();
    sides.map(|(side, take, post)| {
        let Some((best, mm)) = tops.next().flatten() else {
            return Price {
                text: "-".into(),
                qty: "-".into(),
                prepares: Some(format!("{post} {name} ")),
                mine: false,
            };
        };
        let at_best = own.iter().filter(|o| o.side == side && o.px == best);
        let mine: i64 = at_best.map(|o| o.size_mm).sum();
        Price {
            text: px(best),
            qty: mm.to_string(),
            prepares: (mm > mine).then(|| format!("{take} {name} {}", mm - mine)),
            mine: mine > 0,
        }
    })
}

fn outrights(s: &Session) -> Vec<Line> {
    let sim = s.sim();
    let auction = sim.auction();
    let table = sim.player_book().pv01_table();
    let lines = sim.pillars().iter().enumerate().map(|(i, tenor)| {
        let instr = Instrument::HicpZc(*tenor);
        let book = sim.order_book(i);
        let q = Quote::of(s, i);
        let own = s.own_orders(book);
        let name = tenor.to_string();
        let mut lines = auction.iter().flat_map(|a| &a.lines);
        Line {
            idb: Some(i),
            own: own_text(&own, |p| p.to_string()),
            prices: prices([q.bid, q.offer], &own, &name, |p| p.to_string()),
            // Half an eighth, 0.0625 bp, is exact in four decimals.
            mid: dash(q.mid_ticks().map(|m| format!("{:.4}", m / PER_BP))),
            change: q.change_bp(),
            dv01: Some(table.get(*tenor)),
            flashing: lines.any(|l| l.instr == instr && l.flashing),
            curves: curves(s, |at| at(i)),
            name,
        }
    });
    lines.collect()
}

fn spreads(s: &Session, quote: &impl Fn(u32) -> Option<Quote>) -> Vec<Line> {
    let sim = s.sim();
    let table = sim.player_book().pv01_table();
    let first = sim.pillars().len();
    let lines = sim.spreads().into_iter().enumerate().filter_map(|(n, id)| {
        let book = sim.spread_book(id)?;
        let own = s.own_orders(book);
        let tops = [Side::Buy, Side::Sell].map(|side| s.best(book, side));
        let mid = tops[0].zip(tops[1]);
        let mid = mid.map(|((b, _), (a, _))| (b.0 + a.0) as f64 / 2.0);
        let def = SpreadDef::Spread(id.short().n_years(), id.long().n_years());
        let name = id.to_string();
        Some(Line {
            idb: Some(first + n),
            own: own_text(&own, spread_px),
            prices: prices(tops, &own, &name, spread_px),
            mid: dash(mid.map(|m| format!("{:+.4}", m / PER_BP))),
            change: def.price(quote).change_bp,
            dv01: Some(table.get(id.long())),
            flashing: false,
            curves: curves(s, |at| {
                let leg = |t: Tenor| at(sim.pillar_of(Instrument::HicpZc(t))?);
                Some(leg(id.long())? - leg(id.short())?)
            }),
            name,
        })
    });
    lines.collect()
}

fn implied(defs: &[SpreadDef], quote: &impl Fn(u32) -> Option<Quote>) -> Vec<Line> {
    defs.iter()
        .map(|d| {
            let p = d.price(quote);
            let signed = !matches!(d, SpreadDef::Forward(..));
            let [bid, mid, offer, _] = p.cells(signed);
            let side = |text| Price {
                text,
                qty: String::new(),
                prepares: None,
                mine: false,
            };
            Line {
                name: d.name(),
                idb: None,
                own: String::new(),
                prices: [side(bid), side(offer)],
                mid,
                change: p.change_bp,
                dv01: None,
                flashing: false,
                curves: Default::default(),
            }
        })
        .collect()
}

fn lines(s: &Session, group: Group) -> Vec<Line> {
    let quote = |years: u32| {
        let tenor = Tenor::years(years)?;
        Some(Quote::of(s, s.sim().pillar_of(Instrument::HicpZc(tenor))?))
    };
    match group {
        Group::Outrights => outrights(s),
        Group::Spreads => spreads(s, &quote),
        Group::Flies => implied(&FLIES, &quote),
        Group::Forwards => implied(&FORWARDS, &quote),
    }
}

/// Numbers end in one line.
fn right(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        // Clear of the edge that is dragged.
        ui.add_space(PAD / 2.0);
        add(ui);
    });
}

/// What was clicked.
#[derive(Default)]
struct Clicked {
    depth: Option<usize>,
    line: Option<String>,
    fold: Option<Group>,
}

pub fn grid(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut GridView, pane: Id) {
    let pal = palette(ui);
    ui.horizontal(|ui| {
        ui.menu_button("Columns", |ui| {
            for c in Column::ALL {
                let mut on = !view.hidden.contains(&c);
                if menu_check(ui, &mut on, c.name(), &format!("column {}", c.name())) {
                    view.hidden.retain(|h| *h != c);
                    if !on {
                        view.hidden.push(c);
                    }
                }
            }
        });
        ui.label(RichText::new("bp, sizes EUR mm").color(pal.dim))
            .on_hover_text(
                "Click a price to prepare the trade, with Shift or by its menu to give it to a broker, an empty side to prepare an order, a name \
                 for its depth. * you have orders. DV01: EUR per bp of 1mm, of the long leg for a \
                 spread. Implied: from the outrights, not tradable.",
            );
    });
    let columns = view.columns(v.session.sim().composite_bp().is_some());
    let groups: Vec<(Group, Vec<Line>)> = Group::ALL
        .into_iter()
        .map(|g| match view.collapsed.contains(&g) {
            true => (g, Vec::new()),
            false => (g, lines(v.session, g)),
        })
        .collect();
    let shown = || groups.iter().flat_map(|(_, l)| l);
    let names: Vec<String> = shown().map(Line::shown_name).collect();
    let heads = Group::ALL.map(|g| format!("- {}", g.name()));
    let all = names.iter().chain(&heads).map(String::as_str);
    let name_chars = chars(&view.widths, NAME, longest(all));
    let widths: Vec<f32> = columns
        .iter()
        .map(|c| {
            let texts: Vec<String> = shown().map(|l| c.text(l)).collect();
            let content = longest(texts.iter().map(String::as_str));
            let content = content.max(c.head().len()).max(c.floor());
            chars(&view.widths, c.name(), content)
        })
        .collect();
    let unit = char_width(ui);
    let height = ui.text_style_height(&egui::TextStyle::Monospace) + pal.gap;
    let mut clicked = Clicked::default();
    let cell = |chars: f32| Width::exact(chars * unit + PAD).clip(true);
    ScrollArea::horizontal()
        .id_salt("grid")
        .auto_shrink(false)
        .show(ui, |ui| {
            // The cells have their own room.
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut table = TableBuilder::new(ui)
                .id_salt(pane.with("grid"))
                .striped(true)
                .cell_layout(Layout::left_to_right(Align::Center))
                .auto_shrink(false)
                .max_scroll_height(f32::INFINITY)
                .min_scrolled_height(0.0)
                .column(cell(name_chars));
            for w in &widths {
                table = table.column(cell(*w));
            }
            table
                .header(height, |mut row| {
                    row.col(|ui| resize(ui, pane, &mut view.widths, NAME, name_chars));
                    for (c, w) in columns.iter().zip(&widths) {
                        row.col(|ui| {
                            right(ui, |ui| {
                                let text = RichText::new(c.head()).color(pal.dim);
                                ui.add(Label::new(text).truncate());
                            });
                            resize(ui, pane, &mut view.widths, c.name(), *w);
                        });
                    }
                })
                .body(|mut body| {
                    for (group, lines) in &groups {
                        let folded = view.collapsed.contains(group);
                        body.row(height, |mut row| {
                            row.col(|ui| {
                                let id = pane.with(group.name());
                                if held(ui, id, |ui| group_head(ui, &pal, *group, folded)) {
                                    clicked.fold = Some(*group);
                                }
                            });
                        });
                        for line in lines {
                            body.row(height, |mut row| {
                                draw(&mut row, line, &columns, &pal, v, pane, &mut clicked);
                            });
                        }
                    }
                });
        });
    if let Some(g) = clicked.fold {
        if view.collapsed.contains(&g) {
            view.collapsed.retain(|c| *c != g);
        } else {
            view.collapsed.push(g);
        }
    }
    if let Some(n) = clicked.depth {
        v.wanted.idb = Some(n);
    }
    if let Some(line) = clicked.line {
        v.bar.set(line);
    }
}

fn group_head(ui: &mut Ui, pal: &Palette, group: Group, folded: bool) -> bool {
    let mark = if folded { "+" } else { "-" };
    let text = RichText::new(format!("{mark} {}", group.name()))
        .color(pal.dim)
        .strong();
    let r = ui.add(Label::new(text).selectable(false).sense(Sense::click()));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, group.name()));
    r.clicked()
}

fn draw(
    row: &mut TableRow<'_, '_>,
    l: &Line,
    columns: &[Column],
    pal: &Palette,
    v: &Viewer<'_>,
    pane: Id,
    clicked: &mut Clicked,
) {
    let id = pane.with(&l.name);
    row.col(|ui| {
        let Some(n) = l.idb else {
            let text = RichText::new(l.shown_name()).color(pal.dim);
            ui.add(Label::new(text).truncate())
                .on_hover_text("implied by the outrights: not tradable");
            return;
        };
        let text = l.shown_name();
        let name = RichText::new(&text).strong().color(pal.strong);
        let label = Label::new(name).selectable(false).sense(Sense::click());
        let r = held(ui, id, |ui| ui.add(label)).on_hover_text("click: its depth");
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &text));
        if r.clicked() {
            clicked.depth = Some(n);
        }
    });
    for c in columns {
        row.col(|ui| {
            right(ui, |ui| match c {
                Column::MyOrder if l.own.is_empty() => {}
                Column::MyOrder => {
                    let text = RichText::new(&l.own).strong().color(pal.mine);
                    let r = ui.add(Label::new(text).truncate());
                    r.widget_info(|| {
                        let text = format!("{} my order {}", l.name, l.own);
                        WidgetInfo::labeled(Role::Label, true, text)
                    });
                }
                Column::BidQty => drop(ui.add(Label::new(&l.prices[0].qty).truncate())),
                Column::Bid => held(ui, id.with(0), |ui| price(ui, l, 0, pal, v, clicked)),
                Column::Mid => {
                    let text = RichText::new(&l.mid).strong().color(pal.strong);
                    let text = if l.flashing {
                        pulsing(pal, text, v.now)
                    } else {
                        text
                    };
                    ui.add(Label::new(text).truncate());
                }
                Column::Offer => held(ui, id.with(1), |ui| price(ui, l, 1, pal, v, clicked)),
                Column::OfferQty => drop(ui.add(Label::new(&l.prices[1].qty).truncate())),
                Column::Change => {
                    let text = RichText::new(dash(l.change.map(change_text)));
                    let text = text.color(change_colour(pal, l.change));
                    ui.add(Label::new(text).truncate());
                }
                Column::Composite | Column::Broker1 | Column::Broker2 | Column::Broker3 => {
                    let c = *c;
                    let text = c.text(l);
                    let r = ui.add(Label::new(RichText::new(&text).color(pal.dim)).truncate());
                    r.widget_info(|| {
                        let text = format!("{} {} {text}", l.name, c.head());
                        WidgetInfo::labeled(Role::Label, true, text)
                    });
                }
                Column::Dv01 => {
                    if let Some(d) = l.dv01 {
                        let text = format!("{d:.0}");
                        let shown = RichText::new(&text).color(pal.dim);
                        let r = ui.add(Label::new(shown).truncate());
                        r.widget_info(|| {
                            let text = format!("{} DV01 {text}", l.name);
                            WidgetInfo::labeled(Role::Label, true, text)
                        });
                    }
                }
            })
        });
    }
}

/// The bid (`k` 0) or the offer (1).
fn price(ui: &mut Ui, l: &Line, k: usize, pal: &Palette, v: &Viewer<'_>, clicked: &mut Clicked) {
    let p = &l.prices[k];
    let pillars = v.session.sim().pillars().len();
    let mut text = RichText::new(&p.text);
    text = match l.idb {
        _ if p.mine => text.strong().color(pal.mine),
        None => text.color(pal.text),
        Some(i) if i < pillars => {
            let (colour, flash) = v.ticks.style(pal, i, k, v.now);
            let text = text.strong().color(colour);
            if flash {
                text.background_color(colour.gamma_multiply(0.25))
            } else {
                text
            }
        }
        Some(_) => text.strong().color(pal.strong),
    };
    let outright = l.idb.is_some_and(|i| i < pillars);
    let brokers = outright && v.session.prefs().brokers && !v.session.is_over();
    let sense = if p.prepares.is_some() || brokers {
        Sense::click()
    } else {
        Sense::hover()
    };
    let hint = match (&p.prepares, l.idb) {
        (Some(line), _) => format!("click: {line}"),
        (None, Some(_)) => "your order".into(),
        (None, None) => "implied by the outrights: not tradable".into(),
    };
    let r = ui
        .add(Label::new(text).truncate().selectable(false).sense(sense))
        .on_hover_text(hint);
    let side = ["bid", "offer"][k];
    r.widget_info(|| {
        let text = format!("{} {side} {}", l.name, p.text);
        WidgetInfo::labeled(Role::Button, p.prepares.is_some(), text)
    });
    if r.clicked() && brokers && ui.input(|i| i.modifiers.shift) {
        clicked.line = Some(show_line(l, k, BrokerId::DEFAULT));
        return;
    }
    if r.clicked() && p.prepares.is_some() {
        clicked.line = p.prepares.clone();
    }
    if brokers {
        // The player's own best too: it can be improved at a broker.
        r.context_menu(|ui| {
            for b in crate::brokers::all() {
                let text = format!("give {} {} to {b}", article(side), side);
                if menu_item(ui, &text, &text) {
                    clicked.line = Some(show_line(l, k, b));
                }
            }
        });
    }
}

fn article(side: &str) -> &'static str {
    if side == "offer" { "an" } else { "a" }
}

/// The line that gives a broker the price of a side, to be bettered; without a price if there
/// is none.
fn show_line(l: &Line, k: usize, b: BrokerId) -> String {
    let p = &l.prices[k];
    let side = ["bid", "offer"][k];
    let to = match b {
        BrokerId::DEFAULT => String::new(),
        BrokerId(n) => format!(" @{n}"),
    };
    if p.text == "-" {
        return format!("show {} ", l.name);
    }
    format!("show {} {} {side} {DEFAULT_CLIP_MM}{to}", l.name, p.text)
}
