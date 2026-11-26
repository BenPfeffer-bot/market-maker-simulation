//! Macro panel: day calendar, week ahead, auctions, headlines.
//!
//! A click on a row opens its card: what it is, its figures and history as known then, what a
//! surprise does in this game, and its source, which opens in the browser on a second click.
//!
//! Reads the scenario's optional macro calendar and the scheduled prints. Nothing is
//! shown before it was published ([`Entry::seen`], released prints).

use std::cmp::Reverse;
use std::collections::BTreeSet;

use egui::style::ScrollAnimation;
use egui::text::LayoutJob;
use egui::{
    Align, Align2, Color32, Id, Label, Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Ui,
    Vec2, WidgetInfo,
};
use infl_core::{PrintKind, SimTime, Tenor};
use infl_market::MarketParams;
use infl_scenario::calendar::{Entry, EntryKind, MacroCalendar, NaiveDate, Status, day_label};

use super::Viewer;
use super::link::source_link;
use crate::menu::labelled_button;
use crate::prefs::palette;
use crate::reference::Reference;
use crate::view::CalendarRow;

const TEXT: f32 = 11.0;
/// Figure columns, in characters.
const FIGURE_CHARS: f32 = 7.0;
/// Past values on a card.
const HISTORY: usize = 8;
/// Panel width, in characters, from which the figures sit on the title's line.
const WIDE_CHARS: f32 = 70.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Day,
    Week,
    Auctions,
    Headlines,
}

/// Panel state, kept in egui memory. An empty filter shows everything.
#[derive(Clone, Default)]
struct State {
    tab: Tab,
    countries: BTreeSet<String>,
    kinds: BTreeSet<EntryKind>,
    /// Filter chips unfolded.
    unfolded: bool,
    /// Number of past rows the day list was last scrolled to.
    scrolled: Option<usize>,
    /// The entry whose card is open.
    card: Option<Key>,
}

/// What tells an entry from the others of a calendar.
type Key = (NaiveDate, Option<SimTime>, String, String);

fn key(e: &Entry) -> Key {
    (e.date, e.time, e.country.clone(), e.title.clone())
}

impl State {
    fn shows(&self, e: &Entry) -> bool {
        (self.countries.is_empty() || self.countries.contains(&e.country))
            && (self.tab == Tab::Auctions || self.kinds.is_empty() || self.kinds.contains(&e.kind))
    }
}

pub fn macro_(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let id = pane.with("macro");
    let mut st: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (tab, name) in [
            (Tab::Day, "DAY"),
            (Tab::Week, "WEEK AHEAD"),
            (Tab::Auctions, "AUCTIONS"),
            (Tab::Headlines, "HEADLINES"),
        ] {
            ui.selectable_value(&mut st.tab, tab, RichText::new(name).size(pal.size(TEXT)));
        }
    });

    let now = v.session.sim().time();
    let day = v.session.scenario().date;
    let cal = v.session.calendar();
    let view = v.session.view();
    if st.tab == Tab::Headlines {
        ScrollArea::vertical()
            .id_salt("headlines")
            .auto_shrink(false)
            .show(ui, |ui| {
                for (t, h) in view.headlines.iter().rev() {
                    ui.label(RichText::new(format!("{t}  {h}")).size(pal.size(TEXT)));
                }
            });
    } else {
        let today = day_rows(cal, day, &view.calendar, now);
        let ahead: Vec<Entry> = cal.week_ahead(day).map(|e| e.seen(day, now)).collect();
        let earlier: Vec<Entry> = cal
            .earlier_this_week(day)
            .map(|e| e.seen(day, now))
            .collect();
        let coming: Vec<Entry> = today.iter().chain(&ahead).cloned().collect();
        let high = next_event(&coming, day, now, 3).cloned();
        if let Some(e) = next_event(&coming, day, now, 1) {
            let c = if e.importance == 3 {
                pal.alert
            } else {
                pal.text
            };
            let time = e.time.map(hhmm).unwrap_or_default();
            let what = format!("NEXT {time} {} {}", e.country, e.title);
            let text = format!("{what}, {}", due(e, day, now));
            ui.label(RichText::new(text).size(pal.size(TEXT)).color(c));
        }
        filters(ui, &mut st, cal, &today);
        ui.separator();
        let mut everything = coming.iter().chain(&earlier);
        if let Some(e) = everything.find(|e| st.card.as_ref() == Some(&key(e))) {
            let tenors = v.session.sim().pillars();
            let kind = print_kind(&view.calendar, e);
            let lines = card(e, kind, v.session.reference(), tenors, (day, now));
            if details_card(ui, e, &lines) {
                st.card = None;
            }
        }

        let (main, below) = match st.tab {
            Tab::Day => (today, Vec::new()),
            Tab::Week => (ahead, earlier),
            _ => {
                let auction = |e: &Entry| e.kind == EntryKind::Auction;
                (
                    coming.into_iter().filter(auction).collect(),
                    earlier.into_iter().filter(auction).collect(),
                )
            }
        };
        let empty = main.is_empty() && below.is_empty();
        if st.tab != Tab::Auctions && !empty {
            column_heads(ui);
        }
        ScrollArea::vertical()
            .id_salt(("calendar", st.tab as u8))
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = pal.gap;
                if empty {
                    let text = if cal.entries().is_empty() {
                        "no calendar for this scenario"
                    } else {
                        "nothing scheduled"
                    };
                    ui.label(RichText::new(text).size(pal.size(TEXT)).color(pal.dim));
                    return;
                }
                let main: Vec<Entry> = main.into_iter().filter(|e| st.shows(e)).collect();
                let below: Vec<Entry> = below.into_iter().filter(|e| st.shows(e)).collect();
                if main.is_empty() && below.is_empty() {
                    ui.label(
                        RichText::new("nothing matches the filters")
                            .size(pal.size(TEXT))
                            .color(pal.dim),
                    );
                    return;
                }
                let details = st.tab == Tab::Auctions;
                let mut clicked = None;
                let latest = list(ui, &main, (day, now), high.as_ref(), details, &mut clicked);
                let past = main.iter().filter(|e| is_past(e, day, now)).count();
                // Follow the clock, without fighting a manual scroll in between.
                if st.tab == Tab::Day && st.scrolled != Some(past) {
                    st.scrolled = Some(past);
                    if let Some(r) = latest {
                        r.scroll_to_me_animation(Some(Align::TOP), ScrollAnimation::none());
                    }
                }
                if !below.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new("earlier this week")
                            .size(pal.size(TEXT))
                            .color(pal.dim),
                    );
                    list(ui, &below, (day, now), None, details, &mut clicked);
                }
                if clicked.is_some() {
                    st.card = clicked;
                }
            });
    }
    ui.data_mut(|d| d.insert_temp(id, st));
}

/// Country and kind chips, folded under one line; none selected shows everything.
fn filters(ui: &mut Ui, st: &mut State, cal: &MacroCalendar, today: &[Entry]) {
    let pal = palette(ui);
    let chip = |ui: &mut Ui, on: bool, name: &str| {
        let text = RichText::new(name).size(pal.size(TEXT));
        ui.selectable_label(on, text).clicked()
    };
    ui.spacing_mut().button_padding = Vec2::new(3.0, 0.0);
    ui.spacing_mut().interact_size.y = pal.size(TEXT) + 3.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(1.0, 1.0);
        let kinds = st.kinds.iter().map(|k| kind_name(*k));
        let on: Vec<&str> = st
            .countries
            .iter()
            .map(String::as_str)
            .chain(kinds)
            .collect();
        let on = if on.is_empty() {
            "all".into()
        } else {
            on.join(" ")
        };
        if chip(ui, st.unfolded, &format!("filter: {on}")) {
            st.unfolded = !st.unfolded;
        }
        if !st.unfolded {
            return;
        }
        ui.end_row();
        let all = || cal.entries().iter().chain(today);
        let countries: BTreeSet<&String> = all().map(|e| &e.country).collect();
        for c in countries {
            if chip(ui, st.countries.contains(c), c) && !st.countries.remove(c) {
                st.countries.insert(c.clone());
            }
        }
        if st.tab != Tab::Auctions {
            ui.end_row();
            let kinds: BTreeSet<EntryKind> = all().map(|e| e.kind).collect();
            for k in kinds {
                if chip(ui, st.kinds.contains(&k), kind_name(k)) && !st.kinds.remove(&k) {
                    st.kinds.insert(k);
                }
            }
        }
    });
}

/// Whether `e` is behind us.
fn is_past(e: &Entry, day: NaiveDate, now: SimTime) -> bool {
    e.date < day || (e.date == day && e.time.is_some_and(|t| t <= now))
}

/// The rows under day headings. Returns the first row of the latest past time.
fn list(
    ui: &mut Ui,
    rows: &[Entry],
    (day, now): (NaiveDate, SimTime),
    high: Option<&Entry>,
    details: bool,
    clicked: &mut Option<Key>,
) -> Option<Response> {
    let pal = palette(ui);
    let moment = |e: &Entry| (e.date, e.time);
    let latest = rows.iter().rfind(|e| is_past(e, day, now)).map(moment);
    let mut heading = None;
    let mut anchor = None;
    for e in rows {
        if heading != Some(e.date) {
            heading = Some(e.date);
            ui.label(
                RichText::new(day_label(e.date))
                    .size(pal.size(TEXT))
                    .color(pal.dim),
            );
        }
        let next = high.is_some_and(|h| moment(h) == moment(e) && h.importance == e.importance);
        let resp = row(ui, e, is_past(e, day, now), next, details);
        if resp.clicked() {
            *clicked = Some(key(e));
        }
        if Some(moment(e)) == latest && anchor.is_none() {
            anchor = Some(resp);
        }
    }
    anchor
}

/// Character width and usable row width.
fn metrics(ui: &Ui) -> (f32, f32) {
    let pal = palette(ui);
    let w = ui
        .painter()
        .layout_no_wrap("0".into(), pal.font(TEXT), pal.dim)
        .size()
        .x;
    // Room for the floating scroll bar.
    (w, (ui.available_width() - 8.0).max(120.0))
}

fn column_heads(ui: &mut Ui) {
    let pal = palette(ui);
    let (w, width) = metrics(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, pal.size(TEXT) + 2.0), Sense::hover());
    for (k, name) in ["act", "cons", "prior"].into_iter().enumerate() {
        ui.painter().text(
            Pos2::new(rect.right() - (2 - k) as f32 * FIGURE_CHARS * w, rect.top()),
            Align2::RIGHT_TOP,
            name,
            pal.font(TEXT),
            pal.dim,
        );
    }
}

/// One entry: time, country, importance, title, figures (on their own line when the
/// panel is narrow), then the auction details.
fn row(ui: &mut Ui, e: &Entry, past: bool, next: bool, details: bool) -> Response {
    let pal = palette(ui);
    let font = pal.font(TEXT);
    let (w, width) = metrics(ui);
    let colour = match (next, past, e.importance) {
        (true, ..) => pal.alert,
        (_, true, _) => pal.dim,
        (.., 3) => pal.strong,
        _ => pal.text,
    };
    let figures = [e.actual, e.consensus, e.prior];
    let has_figures = figures.iter().any(Option::is_some);
    let wide = width >= WIDE_CHARS * w;
    let x_title = 4.0 + 12.0 * w;
    let x_figures = width - 3.0 * FIGURE_CHARS * w;
    let wrap = |text: String, c: Color32, to: f32| {
        let job = LayoutJob::simple(text, font.clone(), c, (to - x_title).max(8.0 * w));
        ui.painter().layout_job(job)
    };
    let title = wrap(
        e.title.clone(),
        colour,
        if wide { x_figures - w } else { width },
    );
    let sale = [&e.issuer, &e.size, &e.instruments]
        .into_iter()
        .filter_map(|x| x.as_deref())
        .collect::<Vec<_>>()
        .join(" | ");
    let details = (details && !sale.is_empty()).then(|| wrap(sale.clone(), pal.dim, width));
    let line = title.rows.first().map_or(pal.size(TEXT), |r| r.height());
    let figures_below = has_figures && !wide;
    let height = title.size().y
        + if figures_below { line } else { 0.0 }
        + details.as_ref().map_or(0.0, |d| d.size().y);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    // Rows move with the clock: the place of a row does not name it.
    let resp = ui.interact(rect, ui.scope_id().with(key(e)), Sense::click());

    let p = ui.painter();
    if next {
        p.rect_filled(rect, 0.0, pal.alert.gamma_multiply(0.10));
        let bar = Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height()));
        p.rect_filled(bar, 0.0, pal.alert);
    }
    let at = |x: f32, y: f32| rect.min + Vec2::new(x, y);
    let time = e.time.map_or_else(|| "--:--".into(), hhmm);
    p.text(at(4.0, 0.0), Align2::LEFT_TOP, &time, font.clone(), colour);
    let x_country = 4.0 + 6.0 * w;
    p.text(
        at(x_country, 0.0),
        Align2::LEFT_TOP,
        &e.country,
        font.clone(),
        colour,
    );
    for k in 0..3 {
        let on = k < e.importance;
        let c = if on { colour } else { pal.faint };
        let x = 4.0 + 9.2 * w + f32::from(k) * 5.0;
        p.circle_filled(at(x, line / 2.0), 1.8, c);
    }
    let mut y = title.size().y;
    if has_figures {
        let y_fig = if wide { 0.0 } else { y };
        for (k, x) in figures.into_iter().enumerate() {
            let c = match (k, e.actual, e.consensus) {
                (0, Some(a), Some(c)) if a > c + 1e-9 => pal.down,
                (0, Some(a), Some(c)) if a < c - 1e-9 => pal.up,
                (0, ..) => pal.strong,
                _ => colour,
            };
            p.text(
                at(width - (2 - k) as f32 * FIGURE_CHARS * w, y_fig),
                Align2::RIGHT_TOP,
                figure(x, &e.unit),
                font.clone(),
                c,
            );
        }
    }
    p.galley(at(x_title, 0.0), title, colour);
    if figures_below {
        y += line;
    }
    if let Some(d) = &details {
        p.galley(at(x_title, y), d.clone(), pal.dim);
    }

    let mut said = format!("{time} {} {}", e.country, e.title);
    for (name, x) in [("act", e.actual), ("cons", e.consensus), ("prior", e.prior)] {
        if x.is_some() {
            said += &format!(" {name} {}", figure(x, &e.unit));
        }
    }
    if details.is_some() {
        said += &format!(" {sale}");
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &said));
    resp.on_hover_text(format!(
        "{}\n{}{} {}, importance {}/3\nsource ({}): {}\nactual above consensus: in the colour of what falls, below: of what rises\nclick: details and source",
        e.title,
        if sale.is_empty() { sale } else { sale + "\n" },
        e.country,
        kind_name(e.kind),
        e.importance,
        status_name(e.status),
        e.source,
    ))
}

/// Kind of the print an entry stands for.
fn print_kind(prints: &[CalendarRow], e: &Entry) -> Option<PrintKind> {
    let id = e.print_id.as_ref()?;
    let row = prints.iter().find(|c| c.print.id == *id)?;
    Some(row.print.kind)
}

/// What a surprise of +0.1 does to each tenor in this game, from its own parameters: the fair
/// curve jumps by the surprise only, the consensus being in the price.
fn effect(kind: Option<PrintKind>, tenors: &[Tenor]) -> String {
    let (s_h, s_c) = match kind {
        Some(PrintKind::HicpFlashHeadline) => (0.1, 0.0),
        Some(PrintKind::HicpFlashCore) => (0.0, 0.1),
        None => return "in this game: no driver reads it, no direct move of the curve".into(),
    };
    let p = MarketParams::default();
    let moves: Vec<String> = tenors
        .iter()
        .map(|t| {
            let bp = p.flash_jump_bp(f64::from(t.n_years()), s_h, s_c);
            format!("{t} {bp:+.1}")
        })
        .collect();
    format!(
        "in this game, bp per +0.1 of surprise: {}",
        moves.join("  ")
    )
}

/// What the card of an entry says, the source aside.
fn card(
    e: &Entry,
    kind: Option<PrintKind>,
    r: &Reference,
    tenors: &[Tenor],
    (day, now): (NaiveDate, SimTime),
) -> Vec<String> {
    let series = e.series.as_ref().and_then(|id| r.series.get(id));
    let mut out = Vec::new();
    match series {
        Some(s) => {
            out.push(s.title.clone());
            out.push(s.about.clone());
        }
        None => out.push(
            match e.kind {
                EntryKind::Data => "statistics release",
                EntryKind::Auction => "government debt auction",
                EntryKind::Speech => "speech",
                EntryKind::CentralBank => "central bank publication",
                EntryKind::Holiday => "holiday",
                EntryKind::Other => "other event",
            }
            .into(),
        ),
    }
    if e.kind == EntryKind::Auction {
        for x in [&e.issuer, &e.instruments, &e.size].into_iter().flatten() {
            out.push(x.clone());
        }
    }
    if e.kind == EntryKind::Data {
        let known = e
            .known_on
            .map_or_else(String::new, |d| format!(" (of {d})"));
        let consensus = e
            .consensus
            .map_or_else(|| "none public".into(), |c| figure(Some(c), &e.unit));
        out.push(format!(
            "consensus {consensus}, prior {}{known}, actual {}",
            figure(e.prior, &e.unit),
            e.actual
                .map_or_else(|| "not out".into(), |a| figure(Some(a), &e.unit)),
        ));
        if let (Some(a), Some(c)) = (e.actual, e.consensus) {
            out.push(format!("surprise {:+.1}", a - c));
        }
    }
    if let Some(s) = series {
        let history = s.history(day, now);
        let last = history.iter().rev().take(HISTORY).rev();
        let values: Vec<String> = last
            .map(|h| format!("{} {:.1}{}", h.period, h.value, s.unit))
            .collect();
        if !values.is_empty() {
            out.push(format!("history: {}", values.join("  ")));
        }
        let (moved, of) = s.revised(day, now);
        out.push(format!(
            "periods published more than once: {of}, revised: {moved}"
        ));
        for v in s.revisions(day, now) {
            out.push(format!(
                "  {} {:.1} -> {:.1} ({}, {})",
                v.period,
                v.from,
                v.to,
                v.stage,
                v.at.date()
            ));
        }
    }
    if e.kind == EntryKind::Data {
        out.push(effect(kind, tenors));
    }
    out
}

/// Draws a card. Returns whether it was closed.
fn details_card(ui: &mut Ui, e: &Entry, lines: &[String]) -> bool {
    let pal = palette(ui);
    let mut close = false;
    ui.group(|ui| {
        ui.horizontal_wrapped(|ui| {
            close = labelled_button(ui, "x", "close the card");
            let time = e.time.map_or_else(|| "--:--".into(), hhmm);
            let text = format!("{} {time} {} {}", day_label(e.date), e.country, e.title);
            ui.label(RichText::new(text).strong().size(pal.size(TEXT)));
        });
        // The list below keeps its place in a low panel.
        let most = (ui.available_height() * 0.5).max(60.0);
        ScrollArea::vertical()
            .id_salt("card")
            .max_height(most)
            .show(ui, |ui| {
                for l in lines {
                    let text = RichText::new(l).size(pal.size(TEXT));
                    ui.add(Label::new(text).wrap());
                }
            });
        let status = format!("source ({})", status_name(e.status));
        ui.label(RichText::new(status).color(pal.dim).size(pal.size(TEXT)));
        source_link(ui, &e.source);
    });
    ui.separator();
    close
}

fn kind_name(k: EntryKind) -> &'static str {
    match k {
        EntryKind::Data => "data",
        EntryKind::Auction => "auction",
        EntryKind::Speech => "speech",
        EntryKind::CentralBank => "cb",
        EntryKind::Holiday => "holiday",
        EntryKind::Other => "other",
    }
}

fn status_name(s: Status) -> &'static str {
    match s {
        Status::Public => "public",
        Status::Press => "press",
        Status::Synthetic => "synthetic",
    }
}

fn hhmm(t: SimTime) -> String {
    t.to_string()[..5].to_owned()
}

/// The scenario day: calendar entries and scheduled prints, each print once. A print
/// supplies its own figures; its actual shows once the sim has released it.
fn day_rows(
    cal: &MacroCalendar,
    day: NaiveDate,
    prints: &[CalendarRow],
    now: SimTime,
) -> Vec<Entry> {
    let mut rows: Vec<Entry> = cal
        .on(day)
        .filter(|e| e.print_id.is_none())
        .map(|e| e.seen(day, now))
        .collect();
    for c in prints {
        let linked = cal
            .entries()
            .iter()
            .find(|e| e.print_id.as_deref() == Some(c.print.id.as_str()));
        let title = match c.print.kind {
            PrintKind::HicpFlashHeadline => "HICP flash y/y",
            PrintKind::HicpFlashCore => "HICP core flash y/y",
        };
        rows.push(Entry {
            date: day,
            time: Some(c.t),
            country: linked.map_or_else(|| "EA".into(), |e| e.country.clone()),
            title: linked.map_or_else(|| title.into(), |e| e.title.clone()),
            kind: EntryKind::Data,
            importance: linked.map_or(3, |e| e.importance),
            consensus: Some(c.print.consensus),
            prior: Some(c.print.prior),
            actual: c.released.then_some(c.print.actual),
            unit: "%".into(),
            issuer: None,
            instruments: None,
            size: None,
            known_on: None,
            print_id: Some(c.print.id.clone()),
            series: linked.and_then(|e| e.series.clone()),
            source: linked.map_or_else(|| c.print.id.clone(), |e| e.source.clone()),
            status: linked.map_or(Status::Public, |e| e.status),
        });
    }
    rows.sort_by_key(|e| (e.time, Reverse(e.importance)));
    rows
}

/// First timed entry still to come, of at least `importance`. `rows` in time order.
fn next_event(rows: &[Entry], day: NaiveDate, now: SimTime, importance: u8) -> Option<&Entry> {
    rows.iter().find(|e| {
        e.importance >= importance
            && e.time
                .is_some_and(|t| e.date > day || (e.date == day && t > now))
    })
}

/// `in 1h05`, `in 14 min`, `in 40 s`; rounded up.
fn countdown(ms: i64) -> String {
    let secs = (ms + SimTime::SECOND - 1) / SimTime::SECOND;
    let mins = (ms + SimTime::MINUTE - 1) / SimTime::MINUTE;
    if secs < 60 {
        format!("in {secs} s")
    } else if mins < 60 {
        format!("in {mins} min")
    } else {
        format!("in {}h{:02}", mins / 60, mins % 60)
    }
}

/// When `e` is due, seen from `day` at `now`.
fn due(e: &Entry, day: NaiveDate, now: SimTime) -> String {
    match e.time {
        Some(t) if e.date == day => countdown(t.0 - now.0),
        Some(t) => format!("{} {}", day_label(e.date), hhmm(t)),
        None => day_label(e.date),
    }
}

/// `1.9%`, `-0.3%`, `50.8`.
fn figure(x: Option<f64>, unit: &str) -> String {
    x.map_or_else(|| "-".into(), |x| format!("{x:.1}{unit}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::MacroPrint;

    const CAL: &str = r#"
[[entries]]
date = "2026-03-03"
time = "11:00"
country = "EA"
title = "HICP flash y/y (Feb)"
kind = "data"
importance = 3
unit = "%"
print_id = "P1"
source = "x"
status = "public"
[[entries]]
date = "2026-03-03"
time = "10:00"
country = "IT"
title = "Early"
kind = "data"
importance = 1
actual = 1.6
source = "x"
status = "public"
[[entries]]
date = "2026-03-03"
country = "GB"
title = "Untimed"
kind = "other"
importance = 3
source = "x"
status = "public"
[[entries]]
date = "2026-03-04"
time = "10:00"
country = "IT"
title = "Tomorrow"
kind = "data"
importance = 2
source = "x"
status = "public"
"#;

    fn day() -> NaiveDate {
        "2026-03-03".parse().unwrap()
    }
    fn t(s: &str) -> SimTime {
        s.parse().unwrap()
    }
    fn print(id: &str, kind: PrintKind, released: bool) -> CalendarRow {
        CalendarRow {
            t: t("11:00"),
            print: MacroPrint {
                id: id.into(),
                kind,
                actual: 1.9,
                consensus: 1.7,
                prior: 1.65,
            },
            released,
        }
    }
    fn titles(rows: &[Entry]) -> Vec<&str> {
        rows.iter().map(|e| e.title.as_str()).collect()
    }

    #[test]
    fn a_linked_print_is_shown_once_with_its_own_figures() {
        let cal = MacroCalendar::from_toml(CAL).unwrap();
        let prints = [print("P1", PrintKind::HicpFlashHeadline, false)];
        let rows = day_rows(&cal, day(), &prints, t("10:30"));
        assert_eq!(titles(&rows), ["Untimed", "Early", "HICP flash y/y (Feb)"]);
        let p = &rows[2];
        assert!((p.consensus.unwrap() - 1.7).abs() < 1e-12);
        assert!((p.prior.unwrap() - 1.65).abs() < 1e-12);
        assert!(p.actual.is_none(), "not released");
        assert!(rows[1].actual.is_some(), "its time has passed");
    }

    #[test]
    fn a_print_shows_its_actual_once_released_and_not_by_the_clock() {
        let cal = MacroCalendar::from_toml(CAL).unwrap();
        let held = [print("P1", PrintKind::HicpFlashHeadline, false)];
        let rows = day_rows(&cal, day(), &held, t("11:00"));
        assert!(rows[2].actual.is_none());
        let out = [print("P1", PrintKind::HicpFlashHeadline, true)];
        let rows = day_rows(&cal, day(), &out, t("11:00"));
        assert!((rows[2].actual.unwrap() - 1.9).abs() < 1e-12);
    }

    #[test]
    fn prints_stay_without_a_calendar() {
        let prints = [
            print("P1", PrintKind::HicpFlashHeadline, false),
            print("P2", PrintKind::HicpFlashCore, true),
        ];
        let rows = day_rows(&MacroCalendar::default(), day(), &prints, t("10:00"));
        assert_eq!(titles(&rows), ["HICP flash y/y", "HICP core flash y/y"]);
        for r in &rows {
            assert_eq!((r.country.as_str(), r.importance), ("EA", 3));
            assert_eq!((r.date, r.time), (day(), Some(t("11:00"))));
        }
        assert!(rows[0].actual.is_none());
        assert!(rows[1].actual.is_some());
    }

    #[test]
    fn next_event_skips_past_untimed_and_minor() {
        let cal = MacroCalendar::from_toml(CAL).unwrap();
        let prints = [print("P1", PrintKind::HicpFlashHeadline, false)];
        let next = |now: &str, min: u8| {
            let mut rows = day_rows(&cal, day(), &prints, t(now));
            rows.extend(cal.week_ahead(day()).cloned());
            next_event(&rows, day(), t(now), min).map(|e| e.title.clone())
        };
        assert_eq!(next("09:00", 1).as_deref(), Some("Early"));
        assert_eq!(next("09:00", 3).as_deref(), Some("HICP flash y/y (Feb)"));
        assert_eq!(next("10:00", 1).as_deref(), Some("HICP flash y/y (Feb)"));
        assert_eq!(next("11:00", 1).as_deref(), Some("Tomorrow"));
        assert_eq!(next("11:00", 3), None);
    }

    #[test]
    fn at_the_same_time_the_most_important_comes_first() {
        let cal = CAL.replace("10:00", "11:00");
        let cal = MacroCalendar::from_toml(&cal).unwrap();
        let prints = [print("P1", PrintKind::HicpFlashHeadline, false)];
        let rows = day_rows(&cal, day(), &prints, t("09:00"));
        assert_eq!(titles(&rows), ["Untimed", "HICP flash y/y (Feb)", "Early"]);
    }

    #[test]
    fn countdowns() {
        for (ms, want) in [
            (1, "in 1 s"),
            (40 * SimTime::SECOND, "in 40 s"),
            (SimTime::MINUTE, "in 1 min"),
            (14 * SimTime::MINUTE - 1, "in 14 min"),
            (59 * SimTime::MINUTE + 1, "in 1h00"),
            (65 * SimTime::MINUTE, "in 1h05"),
        ] {
            assert_eq!(countdown(ms), want, "{ms}");
        }
        let cal = MacroCalendar::from_toml(CAL).unwrap();
        let e = |title: &str| cal.entries().iter().find(|e| e.title == title).unwrap();
        assert_eq!(due(e("Early"), day(), t("09:00")), "in 1h00");
        assert_eq!(due(e("Tomorrow"), day(), t("09:00")), "WED 4 MAR 10:00");
    }

    #[test]
    fn figures() {
        assert_eq!(figure(Some(1.9), "%"), "1.9%");
        assert_eq!(figure(Some(-0.3), "%"), "-0.3%");
        assert_eq!(figure(Some(50.8), ""), "50.8");
        assert_eq!(figure(None, "%"), "-");
    }

    // 100 x 0.7 x 0.1 / tau: 7.0 bp at 1y, 1.4 at 5y, 0.7 at 10y. Core: 12 e^(-tau/5) x 0.1:
    // 12 x 0.818731 x 0.1 = 0.98 at 1y, 12 x 0.135335 x 0.1 = 0.16 at 10y.
    #[test]
    fn golden_effect_of_a_surprise_by_tenor() {
        let tenors: Vec<Tenor> = [1, 5, 10].into_iter().filter_map(Tenor::years).collect();
        let h = effect(Some(PrintKind::HicpFlashHeadline), &tenors);
        assert!(h.ends_with("1y +7.0  5y +1.4  10y +0.7"), "{h}");
        let c = effect(Some(PrintKind::HicpFlashCore), &tenors);
        assert!(c.ends_with("1y +1.0  5y +0.4  10y +0.2"), "{c}");
        assert!(effect(None, &tenors).contains("no driver"));
    }
}
