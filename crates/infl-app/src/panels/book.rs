//! The book: what the player concretely holds, what it makes or loses if the curve moves, how
//! it came, and the player's own notes.
//!
//! Everything is computed by [`infl_book`] from the player's trades and the public marks. The
//! panel only prepares lines in the command bar; notes are the desk's, they never reach the sim.

use std::collections::BTreeMap;
use std::path::Path;

use egui::{
    Color32, Grid, Id, Label, RichText, Role, ScrollArea, Sense, TextEdit, Ui, Vec2, WidgetInfo,
};
use infl_book::position::carry;
use infl_book::{
    CarryBase, CarryRoll, Channel, Exposure, Feed, Fill, Hedges, Line, LineId, Move, Origins,
    Position, Shape, Target, ZcLine, adjacent_spreads, fills, forwards, go_flat, hedges,
    ladder_buckets, origins, path, positions, suggest,
};
use infl_core::{EventRecord, Instrument, PrintKind, Side, SimTime, Tenor};
use infl_curves::FixingSeries;
use infl_risk::BUCKETS;
use infl_scenario::Scenario;
use serde::{Deserialize, Serialize};

use super::{Viewer, eur_k, held, sparkline};
use crate::menu::labelled_button;
use crate::prefs::{Palette, palette};
use crate::session::Session;

/// What the book needs of a session beyond its trades and its marks.
pub struct DeskBook {
    feed: Feed,
    /// `None`: no fixings to carry with, so no carry is shown.
    pub carry: Option<CarryBase>,
}

impl DeskBook {
    pub(crate) fn load(scenario: &Scenario, fixings: &Path) -> Self {
        let text = std::fs::read_to_string(fixings).ok();
        let series = text.and_then(|t| FixingSeries::from_csv_str(&t).ok());
        let base = |f: FixingSeries| CarryBase::new(scenario.date, &scenario.discount_open, &f);
        Self {
            feed: Feed::default(),
            carry: series.and_then(|f| base(f).ok()),
        }
    }

    pub(crate) fn apply(&mut self, r: &EventRecord) {
        self.feed.apply(r);
    }
}

/// A note of the player on a line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Which session it was written in.
    pub session: String,
    pub line: String,
    pub t: SimTime,
    pub text: String,
}

/// Notes kept; the oldest go first.
pub const NOTES_CAP: usize = 500;
/// Characters of one.
const NOTE_CHARS: usize = 300;

/// The player's notes, saved with the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub list: Vec<Note>,
}

impl Notes {
    pub fn add(&mut self, note: Note) {
        let text: String = note.text.trim().chars().take(NOTE_CHARS).collect();
        if !text.is_empty() {
            self.list.push(Note { text, ..note });
        }
        let over = self.list.len().saturating_sub(NOTES_CAP);
        self.list.drain(..over);
    }

    /// Of a line in a session, with their ranks.
    pub fn of<'a>(
        &'a self,
        session: &'a str,
        line: &'a str,
    ) -> impl Iterator<Item = (usize, &'a Note)> {
        let all = self.list.iter().enumerate();
        all.filter(move |(_, n)| n.session == session && n.line == line)
    }

    pub fn remove(&mut self, rank: usize) {
        if rank < self.list.len() {
            self.list.remove(rank);
        }
    }
}

/// The name of a session in the notes: its journal, or the scenario and the seed without one.
pub fn session_name(s: &Session) -> String {
    let journal = s.journal_path().and_then(Path::file_stem);
    match journal {
        Some(j) => j.to_string_lossy().into_owned(),
        None => format!("{} seed {}", s.scenario().id, s.sim().config().seed),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Positions,
    Risk,
    WhatIf,
    History,
}

/// What the panel shows, and what is typed in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookView {
    pub tab: Tab,
    /// The line that is open.
    pub line: Option<String>,
    /// As typed, bp.
    pub parallel: String,
    pub steepen: String,
    pub fly: String,
    /// Points, and percent of it that stays.
    pub surprise: String,
    pub stays: String,
    /// `5y +2, 10y -1`.
    pub typed: String,
    /// Rank in [`targets`].
    pub target: usize,
}

impl Default for BookView {
    fn default() -> Self {
        Self {
            tab: Tab::default(),
            line: None,
            parallel: String::new(),
            steepen: String::new(),
            fly: String::new(),
            surprise: String::new(),
            stays: "100".into(),
            typed: String::new(),
            target: 0,
        }
    }
}

impl BookView {
    pub fn open_line(&mut self, line: String) {
        self.line = Some(line);
        self.tab = Tab::History;
    }

    /// The move that is typed, or what cannot be read in it.
    pub fn curve_move(&self) -> Result<Move, String> {
        let number = |name: &str, text: &str| match text.trim().replace(',', ".").as_str() {
            "" => Ok(0.0),
            t => match t.parse::<f64>() {
                Ok(x) if x.is_finite() && x.abs() <= 1_000.0 => Ok(x),
                _ => Err(format!("{name}: `{t}` is not a number")),
            },
        };
        let mut typed = BTreeMap::new();
        let tokens = self.typed.replace([',', ';'], " ");
        let tokens: Vec<&str> = tokens.split_whitespace().collect();
        for pair in tokens.chunks(2) {
            let [tenor, bp] = pair else {
                return Err(format!("`{}`: a tenor and its move, as 5y +2", pair[0]));
            };
            let t: Tenor = tenor.parse().map_err(|_| format!("no tenor `{tenor}`"))?;
            typed.insert(t.n_years(), number(tenor, bp)?);
        }
        Ok(Move {
            parallel: number("parallel", &self.parallel)?,
            steepen: number("steepener", &self.steepen)?,
            fly: number("fly", &self.fly)?,
            surprise: (
                number("surprise", &self.surprise)?,
                number("stays", &self.stays)? / 100.0,
            ),
            typed,
        })
    }
}

/// The book at this moment.
pub struct Snapshot {
    pub lines: Vec<Box<dyn Line>>,
    pub fills: Vec<Fill>,
    pub marks: BTreeMap<LineId, f64>,
    pub positions: Vec<Position>,
    pub origins: BTreeMap<LineId, Origins>,
    pub carry: BTreeMap<LineId, CarryRoll>,
}

impl Snapshot {
    pub fn of(s: &Session) -> Self {
        let sim = s.sim();
        let book = sim.player_book();
        let mark = |t: Tenor| sim.mark_bp(Instrument::HicpZc(t));
        let curve: Vec<(Tenor, f64)> = sim
            .pillars()
            .iter()
            .map(|t| (*t, mark(*t) / 10_000.0))
            .collect();
        let base = s.desk_book().carry.as_ref();
        let terms = base.and_then(|b| b.terms(&curve).ok()).unwrap_or_default();
        let line = |t: &Tenor| -> Box<dyn Line> {
            let terms = terms.iter().find(|(of, _)| of == t).map(|(_, c)| *c);
            Box::new(ZcLine::new(*t, book.pv01_table().get(*t), terms))
        };
        let mut lines: Vec<Box<dyn Line>> = sim.pillars().iter().map(line).collect();
        let mut marks: BTreeMap<LineId, f64> = lines
            .iter()
            .zip(sim.pillars())
            .map(|(l, t)| (l.id().clone(), mark(*t)))
            .collect();
        // The FR ZC lines after the pillars; an FR–EA package is booked as its two legs.
        for t in sim.fr_lines().into_iter().filter_map(|i| match i {
            Instrument::FrZc(t) => Some(t),
            _ => None,
        }) {
            let fr = Instrument::FrZc(t);
            let l = ZcLine::french(t, book.pv01_table().of(fr));
            marks.insert(l.id().clone(), sim.mark_bp(fr));
            lines.push(Box::new(l));
        }
        let fills = fills(book.trades(), &s.desk_book().feed);
        let positions = positions(&fills, &lines);
        let origins = origins(&fills, &lines, |id| marks[id]);
        let carry = lines
            .iter()
            .filter_map(|l| Some((l.id().clone(), carry(&fills, l.as_ref())?)))
            .collect();
        Self {
            lines,
            fills,
            marks,
            positions,
            origins,
            carry,
        }
    }

    fn line(&self, id: &LineId) -> &dyn Line {
        infl_book::line::find(&self.lines, id).expect("a position is in a line")
    }

    /// (years, DV01) of every line, traded or not.
    pub fn ladder(&self) -> Vec<(f64, f64)> {
        let dv01 = |l: &dyn Line| {
            let p = self.positions.iter().find(|p| p.line == *l.id());
            p.map_or(0.0, |p| p.dv01(l))
        };
        let all = self.lines.iter().map(Box::as_ref);
        all.map(|l| (l.years(), dv01(l))).collect()
    }

    /// Realised and open PnL of a position.
    pub fn pnl(&self, p: &Position) -> (f64, f64) {
        let open = p.open_pnl(self.line(&p.line), self.marks[&p.line]);
        (p.realised, open)
    }

    pub fn hedges(&self) -> Hedges {
        hedges(&self.fills, &self.lines)
    }

    /// EUR mm by line, of those that are not flat.
    fn held(&self) -> BTreeMap<LineId, i64> {
        let open = self.positions.iter().filter(|p| p.net_mm != 0);
        open.map(|p| (p.line.clone(), p.net_mm)).collect()
    }
}

/// What can be flattened, by name.
pub fn targets(snap: &Snapshot) -> Vec<(String, Target)> {
    let mut out = vec![
        ("everything".into(), Target::Everything),
        ("level (total DV01)".into(), Target::Level),
        (Shape::Slope.name().into(), Target::Slope),
        (Shape::Curvature.name().into(), Target::Curvature),
    ];
    let bucket = |(i, b): (usize, &u32)| (format!("bucket {b}y"), Target::Bucket(i));
    out.extend(BUCKETS.iter().enumerate().map(bucket));
    let line = |l: LineId| (format!("line {l}"), Target::Line(l));
    let open = snap.positions.iter().filter(|p| p.net_mm != 0);
    out.extend(open.map(|p| line(p.line.clone())));
    out
}

fn dv01_k(x: f64) -> String {
    format!("{:+.1}k", x / 1000.0 + 0.0)
}

/// EUR, signed.
fn eur(x: f64) -> String {
    format!("{:+.0}", x + 0.0)
}

/// `1h05`, `12 min`.
fn age(now: SimTime, t: SimTime) -> String {
    let min = (now.0 - t.0) / SimTime::MINUTE;
    if min >= 60 {
        format!("{}h{:02}", min / 60, min % 60)
    } else {
        format!("{min} min")
    }
}

fn years(y: f64) -> String {
    format!("{y:.0}Y")
}

pub fn book(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BookView, pane: Id) {
    let snap = Snapshot::of(v.session);
    ui.horizontal_wrapped(|ui| {
        for (tab, text) in [
            (Tab::Positions, "POSITIONS"),
            (Tab::Risk, "EXPOSURE"),
            (Tab::WhatIf, "WHAT IF"),
            (Tab::History, "HISTORY"),
        ] {
            ui.selectable_value(&mut view.tab, tab, text);
        }
    });
    ui.separator();
    ScrollArea::both()
        .id_salt(pane.with(view.tab as u8))
        .auto_shrink(false)
        .show(ui, |ui| {
            summary(ui, v, &snap);
            match view.tab {
                Tab::Positions => positions_tab(ui, view, &snap, pane),
                Tab::Risk => risk_tab(ui, v, &snap),
                Tab::WhatIf => what_if_tab(ui, v, view, &snap, pane),
                Tab::History => history_tab(ui, v, view, &snap, pane),
            }
        });
}

/// What it comes down to, on every tab.
fn summary(ui: &mut Ui, v: &Viewer<'_>, snap: &Snapshot) {
    let pal = palette(ui);
    if snap.fills.is_empty() {
        ui.label(RichText::new("no trade yet").color(pal.dim));
        return;
    }
    let e = Exposure::of(&snap.ladder());
    let (mut realised, mut open) = (0.0, 0.0);
    for p in &snap.positions {
        let (r, o) = snap.pnl(p);
        realised += r;
        open += o;
    }
    let total = realised + open;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("PnL {}", eur_k(total)))
                .strong()
                .color(tone(&pal, total)),
        );
        let text = format!("= realised {} + open {}", eur_k(realised), eur_k(open));
        ui.label(text).on_hover_text(METHOD);
        let text = format!("| DV01 net {} gross {}", dv01_k(e.level), dv01_abs(e.gross));
        ui.label(text);
        let oldest = match snap.hedges().oldest() {
            Some(t) => format!(
                "| oldest open risk {t}, {} ago",
                age(v.session.sim().time(), t)
            ),
            None => "| no open risk".into(),
        };
        ui.label(oldest).on_hover_text(OPEN_RISK);
    });
    ui.add_space(4.0);
}

const METHOD: &str = "Average cost, restarted when the line is flat or changes sign. Realised: what \
     was closed, against that average. Open: what is left, at the IDB mid without your orders. \
     They add up to the official PnL.";
const OPEN_RISK: &str =
    "The risk of a trade that nothing has closed in its line or offset in another.";
const ORIGIN: &str = "Against the public mid just before each trade. Client edge: RFQs. Market \
     making: your prices hit or lifted. Hedging: what you paid to cross, and auctions. Holding: \
     the mid moving on what you held.";
const CARRY: &str = "EUR per calendar day, next month shared evenly. Carry: forwards realised \
     (accretion of the value, nothing at par). Roll: ZC quotes unchanged by tenor, seasonality \
     included; it is in no PnL of the day.";

fn tone(pal: &Palette, x: f64) -> Color32 {
    if x < 0.0 { pal.down } else { pal.up }
}

fn heads(ui: &mut Ui, pal: &Palette, names: &[&str]) {
    for (i, h) in names.iter().enumerate() {
        let text = if i == 0 {
            (*h).into()
        } else {
            format!("{h:>9}")
        };
        ui.label(RichText::new(text).color(pal.dim));
    }
    ui.end_row();
}

fn cell(ui: &mut Ui, text: impl AsRef<str>) {
    ui.label(format!("{:>9}", text.as_ref()));
}

fn money(ui: &mut Ui, pal: &Palette, x: f64) {
    ui.label(RichText::new(format!("{:>9}", eur(x))).color(tone(pal, x)));
}

fn section(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(pal.dim));
}

fn grid(name: &str, columns: usize, pal: &Palette) -> Grid {
    Grid::new(name)
        .striped(true)
        .num_columns(columns)
        .min_col_width(0.0)
        .spacing([8.0, pal.gap])
}

/// What can be clicked, named `label`.
fn link(ui: &mut Ui, id: Id, text: RichText, label: &str, hint: &str) -> bool {
    let text = Label::new(text).selectable(false).sense(Sense::click());
    let r = held(ui, id, |ui| ui.add(text)).on_hover_text(hint);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    r.clicked()
}

fn positions_tab(ui: &mut Ui, view: &mut BookView, snap: &Snapshot, pane: Id) {
    let pal = palette(ui);
    if snap.positions.is_empty() {
        return;
    }
    let mut opened = None;
    section(ui, &pal, "LINES, EUR mm (+ long inflation)");
    grid("lines", 11, &pal).show(ui, |ui| {
        heads(
            ui,
            &pal,
            &[
                "line", "net", "gross", "entry", "mark", "realised", "open", "PnL", "DV01",
                "carry/d", "roll/d",
            ],
        );
        let mut total = (0, 0.0, 0.0, 0.0, CarryRoll::default());
        for p in &snap.positions {
            let line = snap.line(&p.line);
            let (realised, open) = snap.pnl(p);
            let dv01 = p.dv01(line);
            let name = RichText::new(p.line.to_string()).strong().color(pal.mine);
            let label = format!("book line {}", p.line);
            if link(
                ui,
                pane.with(("line", &p.line)),
                name,
                &label,
                "click: its history",
            ) {
                opened = Some(p.line.to_string());
            }
            cell(ui, format!("{:+}", p.net_mm));
            cell(ui, p.gross_mm().to_string());
            cell(ui, p.avg.map_or("-".into(), |a| line.px_text(a)));
            cell(ui, line.px_text(snap.marks[&p.line]));
            money(ui, &pal, realised);
            money(ui, &pal, open);
            money(ui, &pal, realised + open);
            cell(ui, dv01_k(dv01));
            carry_cells(ui, snap.carry.get(&p.line));
            ui.end_row();
            total.0 += p.gross_mm();
            total.1 += realised;
            total.2 += open;
            total.3 += dv01;
            if let Some(c) = snap.carry.get(&p.line) {
                total.4 += *c;
            }
        }
        ui.label(RichText::new("total").strong());
        cell(ui, "");
        cell(ui, total.0.to_string());
        cell(ui, "");
        cell(ui, "");
        money(ui, &pal, total.1);
        money(ui, &pal, total.2);
        money(ui, &pal, total.1 + total.2);
        cell(ui, dv01_k(total.3));
        let known = !snap.carry.is_empty();
        carry_cells(ui, known.then_some(&total.4));
        ui.end_row();
    });
    ui.label(
        RichText::new("entry: average cost · carry and roll: EUR per day, next month")
            .color(pal.dim),
    )
    .on_hover_text(format!("{METHOD}\n{CARRY}"));

    section(ui, &pal, "PnL BY ORIGIN, EUR");
    grid("origins", 6, &pal).show(ui, |ui| {
        heads(
            ui,
            &pal,
            &["line", "client", "making", "hedging", "holding", "PnL"],
        );
        let mut total = Origins::default();
        let row = |ui: &mut Ui, name: RichText, o: &Origins| {
            ui.label(name);
            for (_, x) in o.named() {
                money(ui, &pal, x);
            }
            money(ui, &pal, o.total());
            ui.end_row();
        };
        for p in &snap.positions {
            let o = snap.origins.get(&p.line).copied().unwrap_or_default();
            row(ui, RichText::new(p.line.to_string()), &o);
            total += o;
        }
        row(ui, RichText::new("total").strong(), &total);
    });
    ui.label(RichText::new("against the public mid of each trade").color(pal.dim))
        .on_hover_text(ORIGIN);

    section(ui, &pal, "HOW IT CAME, EUR mm: net (gross)");
    grid("channels", 6, &pal).show(ui, |ui| {
        let names: Vec<&str> = std::iter::once("line")
            .chain(Channel::ALL.map(Channel::name))
            .collect();
        heads(ui, &pal, &names);
        for p in &snap.positions {
            ui.label(p.line.to_string());
            for c in Channel::ALL {
                let text = match p.channels.get(&c) {
                    Some((net, gross)) => format!("{net:+} ({gross})"),
                    None => "·".into(),
                };
                cell(ui, text);
            }
            ui.end_row();
        }
    });
    if let Some(line) = opened {
        view.open_line(line);
    }
}

fn carry_cells(ui: &mut Ui, c: Option<&CarryRoll>) {
    match c {
        Some(c) => {
            cell(ui, eur(c.carry));
            cell(ui, eur(c.roll));
        }
        None => {
            cell(ui, "-");
            cell(ui, "-");
        }
    }
}

/// `SELL 25 10y 10:31`.
fn trade_text(f: &Fill) -> String {
    format!("{} {} {} {}", f.side, f.mm, f.line, f.t)
}

fn risk_tab(ui: &mut Ui, v: &Viewer<'_>, snap: &Snapshot) {
    let pal = palette(ui);
    let ladder = snap.ladder();
    let e = Exposure::of(&ladder);
    section(ui, &pal, "EXPOSURE, EUR for +1 bp of");
    grid("exposure", 2, &pal).show(ui, |ui| {
        for (s, x) in Shape::ALL.into_iter().zip([e.level, e.slope, e.curvature]) {
            ui.label(s.name());
            cell(ui, dv01_k(x));
            ui.end_row();
        }
    });
    ui.label(RichText::new("shapes of the moves").color(pal.dim)).on_hover_text(
        "bp at 2y, 10y and 30y, linear between, flat outside. Level: +1 everywhere. Slope 2s30s: \
         -1/2, 0, +1/2. Curvature, the fly 2 x 10y - 2y - 30y: -1/4, +1/4, -1/4.",
    );

    section(ui, &pal, "DV01 BY BUCKET, EUR/bp");
    grid("buckets", 7, &pal).show(ui, |ui| {
        for (b, d) in BUCKETS.iter().zip(ladder_buckets(&ladder)) {
            ui.label(format!("{b}y"));
            cell(ui, dv01_k(d));
            ui.end_row();
        }
        ui.label(RichText::new("total").strong());
        cell(ui, dv01_k(e.level));
        ui.end_row();
    });

    section(ui, &pal, "HEDGES: what each trade offsets");
    let h = snap.hedges();
    if h.hedges.is_empty() {
        ui.label(RichText::new("nothing hedged").color(pal.dim));
    }
    for hedge in &h.hedges {
        let f = &snap.fills[hedge.fill];
        let offsets: Vec<String> = hedge
            .offsets
            .iter()
            .map(|o| {
                let of = &snap.fills[o.of];
                let how = match o.years_apart.round() as i64 {
                    0 => "closed".into(),
                    n => format!("hedged, {n}y apart"),
                };
                format!("{} of {} ({how})", dv01_abs(o.dv01), trade_text(of))
            })
            .collect();
        let left = match hedge.left.abs() {
            x if x < 1.0 => "nothing left over".into(),
            _ => format!("{} left over", dv01_k(hedge.left)),
        };
        let head = format!("{} {}: {left}", trade_text(f), dv01_k(hedge.dv01));
        ui.label(head);
        ui.label(RichText::new(format!("    {}", offsets.join(" · "))).color(pal.dim));
    }
    section(ui, &pal, "OPEN RISK: offset by nothing, oldest first");
    let now = v.session.sim().time();
    for l in h.open() {
        let f = &snap.fills[l.fill];
        let way = if l.free > 0.0 { "long" } else { "short" };
        let text = format!(
            "{} ({}): {} {way}, for {}",
            trade_text(f),
            f.channel.name(),
            dv01_abs(l.free),
            age(now, l.t)
        );
        ui.label(text);
    }
    if h.open().next().is_none() {
        ui.label(RichText::new("none").color(pal.dim));
    }

    section(
        ui,
        &pal,
        "THE SAME BOOK IN FORWARDS, EUR for +1 bp of the forward",
    );
    // On the HICPxT curve, each FR line's DV01 with the pillar of its tenor (the risk ladder's
    // buckets count them so too).
    let at = |y: f64| -> f64 {
        let same = ladder.iter().filter(|(x, _)| (x - y).abs() < 1e-9);
        same.map(|(_, d)| d).sum()
    };
    let hicp = snap
        .lines
        .iter()
        .zip(&ladder)
        .take(v.session.sim().pillars().len());
    let curve: Vec<(f64, f64, f64)> = hicp
        .map(|(l, (y, _))| (*y, snap.marks[l.id()] / 10_000.0, at(*y)))
        .collect();
    let merged: Vec<(f64, f64)> = curve.iter().map(|(y, _, d)| (*y, *d)).collect();
    let spreads = adjacent_spreads(&merged);
    grid("forwards", 5, &pal).show(ui, |ui| {
        heads(
            ui,
            &pal,
            &["forward", "rate %", "EUR/bp", "spread", "EUR/bp"],
        );
        for (i, f) in forwards(&curve).iter().enumerate() {
            ui.label(format!("{}{}", years(f.from), years(f.to - f.from)));
            cell(ui, format!("{:.3}", f.rate * 100.0));
            cell(ui, dv01_k(f.dv01));
            match i.checked_sub(1).and_then(|i| spreads.get(i)) {
                Some((a, b, d)) => {
                    cell(ui, format!("{a:.0}s{b:.0}s"));
                    cell(ui, dv01_k(*d));
                }
                None => {
                    cell(ui, "outright");
                    cell(ui, dv01_k(e.level));
                }
            }
            ui.end_row();
        }
    });
    ui.label(
        RichText::new("left: forwards · right: an outright of the first line and spreads")
            .color(pal.dim),
    )
    .on_hover_text(
        "Two other ways to write the same position. A forward AYBY starts in A years and \
             lasts B years, annual compounding, no seasonality. Spreads: long the far leg, short \
             the near one, between neighbouring lines.",
    );
}

fn dv01_abs(x: f64) -> String {
    format!("{:.1}k", x.abs() / 1000.0)
}

/// A text field of the what-if, named `name`.
fn field(ui: &mut Ui, v: &mut Viewer<'_>, id: Id, name: &str, text: &mut String, width: f32) {
    let r = ui.add(
        TextEdit::singleline(text)
            .id(id.with(name))
            .desired_width(width * palette(ui).scale),
    );
    v.typing.track(&r);
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_label(format!("what if {name}")));
}

/// The next print of the scenario: what the player knows of it.
fn next_print(s: &Session) -> Option<String> {
    let now = s.sim().time();
    let p = s
        .scenario()
        .prints
        .iter()
        .find(|p| p.time > now && p.print.kind == PrintKind::HicpFlashHeadline)?;
    Some(format!(
        "next: flash HICP {}, consensus {:.1}%",
        p.time, p.print.consensus
    ))
}

fn what_if_tab(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BookView, snap: &Snapshot, pane: Id) {
    let pal = palette(ui);
    let ladder = snap.ladder();
    section(ui, &pal, "IF THE CURVE MOVES, bp (first order)");
    ui.horizontal_wrapped(|ui| {
        for (name, text) in [
            ("parallel", &mut view.parallel),
            ("2s30s", &mut view.steepen),
            ("fly", &mut view.fly),
        ] {
            ui.label(name);
            field(ui, v, pane, name, text, 45.0);
        }
        ui.label("by tenor");
        field(ui, v, pane, "by tenor", &mut view.typed, 160.0);
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("surprise, points");
        field(ui, v, pane, "surprise", &mut view.surprise, 45.0);
        ui.label("stays, %");
        field(ui, v, pane, "stays", &mut view.stays, 45.0);
        let next = next_print(v.session).unwrap_or_else(|| "no flash HICP to come".into());
        ui.label(RichText::new(next).color(pal.dim)).on_hover_text(
            "A headline surprise of s points lifts the index of the month by s%; the share that \
             stays lifts every later one. A ZC rate of N years moves by share x 100 x s / N bp. \
             The share is your view.",
        );
    });
    match view.curve_move() {
        Err(e) => {
            ui.label(RichText::new(e).color(pal.bad));
        }
        Ok(m) => {
            grid("move", 4, &pal).show(ui, |ui| {
                heads(ui, &pal, &["line", "bp", "DV01", "PnL"]);
                for (l, (y, d)) in snap.lines.iter().zip(&ladder) {
                    if d.abs() < 1e-9 {
                        continue;
                    }
                    ui.label(l.id().to_string());
                    cell(ui, format!("{:+.2}", m.at(*y) + 0.0));
                    cell(ui, dv01_k(*d));
                    money(ui, &pal, d * m.at(*y));
                    ui.end_row();
                }
                ui.label(RichText::new("total").strong());
                cell(ui, "");
                cell(ui, "");
                money(ui, &pal, m.pnl(&ladder));
                ui.end_row();
            });
        }
    }
    let ten = |m: Move| eur_k(m.pnl(&ladder));
    let quick = format!(
        "+5 bp: {}   2s30s +5: {}   fly +5: {}",
        ten(Move {
            parallel: 5.0,
            ..Move::default()
        }),
        ten(Move {
            steepen: 5.0,
            ..Move::default()
        }),
        ten(Move {
            fly: 5.0,
            ..Move::default()
        }),
    );
    ui.label(RichText::new(quick).color(pal.dim));

    flat(ui, v, snap, &pal);
    flatten(ui, v, view, snap, &pal);
}

/// Closing everything at the screen, now.
fn flat(ui: &mut Ui, v: &Viewer<'_>, snap: &Snapshot, pal: &Palette) {
    section(ui, pal, "GOING FLAT AT THE SCREEN, NOW");
    let s = &*v.session;
    let mut cost = 0.0;
    let mut beyond = false;
    let open: Vec<&Position> = snap.positions.iter().filter(|p| p.net_mm != 0).collect();
    if open.is_empty() {
        ui.label(RichText::new("flat").color(pal.dim));
        return;
    }
    grid("flat", 5, pal).show(ui, |ui| {
        heads(ui, pal, &["line", "to do", "at", "cost", "beyond"]);
        for p in open {
            let line = snap.line(&p.line);
            let levels = others(s, p);
            let Some(e) = go_flat(
                p.net_mm,
                &levels,
                snap.marks[&p.line],
                line.value_per_unit(),
            ) else {
                continue;
            };
            ui.label(p.line.to_string());
            cell(ui, format!("{} {}", e.side, p.net_mm.abs()));
            cell(ui, e.avg.map_or("-".into(), |a| line.px_text(a)));
            money(ui, pal, -e.cost);
            let text = match e.beyond_mm {
                0 => "-".into(),
                mm => format!("{mm}mm"),
            };
            cell(ui, text);
            ui.end_row();
            cost += e.cost;
            beyond |= e.beyond_mm > 0;
        }
        ui.label(RichText::new("total").strong());
        cell(ui, "");
        cell(ui, "");
        money(ui, pal, -cost);
        ui.end_row();
    });
    let note = if beyond {
        "beyond: more than the screen takes, not in the cost"
    } else {
        "against the mark, through the sizes on the screen; no impact"
    };
    ui.label(RichText::new(note).color(pal.dim));
}

/// What the screen takes of a position: the others' levels, best first, in bp.
fn others(s: &Session, p: &Position) -> Vec<(f64, i64)> {
    let side = if p.net_mm > 0 { Side::Buy } else { Side::Sell };
    let instr = p.line.as_str().parse::<Instrument>().ok();
    let Some(book) = instr.and_then(|i| crate::lines::swap_book(s, i)) else {
        return Vec::new();
    };
    let mine = s.own_orders(book);
    let levels = s.levels(book, side).into_iter().map(|(px, mm)| {
        let own = mine.iter().filter(|o| o.side == side && o.px == px);
        (px.as_bp(), mm - own.map(|o| o.size_mm).sum::<i64>())
    });
    levels.filter(|(_, mm)| *mm > 0).collect()
}

/// The smallest trades that flatten what is chosen: prepared, never sent.
fn flatten(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BookView, snap: &Snapshot, pal: &Palette) {
    section(
        ui,
        pal,
        "FLATTEN: the smallest trades (prepared in the bar, never sent)",
    );
    let all = targets(snap);
    view.target = view.target.min(all.len() - 1);
    ui.horizontal_wrapped(|ui| {
        for (i, (name, _)) in all.iter().enumerate() {
            ui.selectable_value(&mut view.target, i, name);
        }
    });
    let lines: Vec<&dyn Line> = snap.lines.iter().map(Box::as_ref).collect();
    let target = &all[view.target].1;
    let Some(s) = suggest(target, &lines, &snap.held()) else {
        ui.label(RichText::new("nothing to do").color(pal.dim));
        return;
    };
    for (id, side, mm) in &s.trades {
        let Some(order) = snap.line(id).order(*side, *mm) else {
            continue;
        };
        ui.horizontal(|ui| {
            if labelled_button(ui, "prepare", &format!("prepare {order}")) {
                v.bar.set(order.clone());
            }
            ui.label(format!("{side} {mm} {id}"));
        });
    }
    let after = format!(
        "{} {} -> {}   then level {} slope {} curvature {}",
        all[view.target].0,
        dv01_k(s.before),
        dv01_k(s.after),
        dv01_k(s.exposure.level),
        dv01_k(s.exposure.slope),
        dv01_k(s.exposure.curvature),
    );
    ui.label(RichText::new(after).color(pal.dim));
}

fn history_tab(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut BookView, snap: &Snapshot, pane: Id) {
    let pal = palette(ui);
    let shown = |l: &String| snap.positions.iter().any(|p| p.line.as_str() == l);
    let first = || snap.positions.first().map(|p| p.line.to_string());
    let Some(name) = view.line.clone().filter(shown).or_else(first) else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        for p in &snap.positions {
            let line = p.line.to_string();
            let label = format!("history of {line}");
            let r = ui.selectable_label(line == name, &line);
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            if r.clicked() {
                view.line = Some(line);
            }
        }
    });
    let id = LineId::new(name.as_str());
    let Some(p) = snap.positions.iter().find(|p| p.line == id) else {
        return;
    };
    let line = snap.line(&id);
    let (realised, open) = snap.pnl(p);
    let now = v.session.sim().time();
    let since = match p.since {
        Some(t) => format!("open since {t}, {}", age(now, t)),
        None => "flat".into(),
    };
    let entry = p.avg.map_or("-".into(), |a| line.px_text(a));
    let head = format!(
        "{name} {}: net {:+}mm, entry {entry} {}, realised {}, open {}, {since}",
        line.kind(),
        p.net_mm,
        line.unit(),
        eur(realised),
        eur(open),
    );
    ui.label(head);
    let points = path(&snap.fills, &id);
    let steps = steps(v.session.scenario().session_start, now, &points);
    section(ui, &pal, "POSITION OVER THE DAY, EUR mm");
    let width = ui.available_width().clamp(60.0, 700.0);
    sparkline(
        ui,
        steps.iter().map(|x| *x as f64),
        Vec2::new(width, 60.0),
        pal.mine,
    );
    let (lo, hi) = (steps.iter().min(), steps.iter().max());
    let range = format!("from {:+} to {:+}", lo.unwrap_or(&0), hi.unwrap_or(&0));
    ui.label(RichText::new(range).color(pal.dim));
    section(ui, &pal, "TRADES");
    grid("trades", 7, &pal).show(ui, |ui| {
        heads(
            ui,
            &pal,
            &["time", "you", "mm", "price", "how", "mid then", "net after"],
        );
        for (point, n) in points.iter().zip(&p.fills) {
            let f = &snap.fills[*n];
            ui.label(f.t.to_string());
            let colour = if f.side == Side::Buy {
                pal.up
            } else {
                pal.down
            };
            ui.label(RichText::new(format!("{:>9}", f.side.to_string())).color(colour));
            cell(ui, f.mm.to_string());
            cell(ui, line.px_text(f.px));
            let way = match (f.channel, f.taken) {
                (Channel::Idb | Channel::Package, true) => format!("{} took", f.channel.name()),
                (Channel::Idb | Channel::Package, false) => format!("{} made", f.channel.name()),
                (c, _) => c.name().into(),
            };
            let way = match f.with {
                Some(p) => format!("{way} {}", v.session.sim().client_label(p)),
                None => way,
            };
            cell(ui, way);
            cell(ui, line.px_text(f.mid));
            cell(ui, format!("{:+}", point.net_mm));
            ui.end_row();
        }
    });
    notes(ui, v, &name, &pal, pane);
}

/// The position at even steps of the day, so that it can be drawn against time.
pub fn steps(start: SimTime, now: SimTime, points: &[infl_book::Point]) -> Vec<i64> {
    const N: i64 = 300;
    let span = (now.0 - start.0).max(1);
    let mut out = Vec::new();
    for k in 0..=N {
        let t = start.0 + span * k / N;
        let last = points.iter().rev().find(|p| p.t.0 <= t);
        out.push(last.map_or(0, |p| p.net_mm));
    }
    out
}

fn notes(ui: &mut Ui, v: &mut Viewer<'_>, line: &str, pal: &Palette, pane: Id) {
    section(ui, pal, "NOTES (kept with the settings)");
    let session = session_name(v.session);
    let mut gone = None;
    for (rank, n) in v.notes.of(&session, line) {
        ui.horizontal_wrapped(|ui| {
            if labelled_button(ui, "x", &format!("remove note {rank}")) {
                gone = Some(rank);
            }
            ui.label(RichText::new(n.t.to_string()).color(pal.dim));
            ui.label(&n.text);
        });
    }
    if let Some(rank) = gone {
        v.notes.remove(rank);
    }
    // What is being typed is the panel's, not saved.
    let id = pane.with(("note", line));
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut add = false;
    ui.horizontal(|ui| {
        let r = ui.add(
            TextEdit::singleline(&mut text)
                .id(id.with("field"))
                .hint_text("why this position?")
                .desired_width(260.0 * pal.scale),
        );
        v.typing.track(&r);
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_label("note"));
        add = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        add |= labelled_button(ui, "add", "add note");
    });
    if add {
        v.notes.add(Note {
            session,
            line: line.into(),
            t: v.session.sim().time(),
            text: std::mem::take(&mut text),
        });
    }
    ui.data_mut(|d| d.insert_temp(id, text));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_move_is_read_or_says_what_it_cannot_read() {
        let mut view = BookView {
            parallel: "1,5".into(),
            typed: "5y +2, 10y -1.5".into(),
            surprise: "0.2".into(),
            ..BookView::default()
        };
        let m = view.curve_move().unwrap();
        assert!((m.parallel - 1.5).abs() < 1e-12);
        assert!((m.typed[&10] + 1.5).abs() < 1e-12 && m.typed.len() == 2);
        assert!((m.surprise.1 - 1.0).abs() < 1e-12);
        for bad in ["5y", "5q 2", "5y two", "5y inf", "5y 2 10y"] {
            view.typed = bad.into();
            assert!(view.curve_move().is_err(), "{bad}");
        }
        view.typed.clear();
        view.fly = "nan".into();
        assert!(view.curve_move().is_err());
    }

    #[test]
    fn notes_are_of_a_line_and_a_session_and_the_oldest_go_first() {
        let note = |line: &str, text: &str| Note {
            session: "a".into(),
            line: line.into(),
            t: SimTime(0),
            text: text.into(),
        };
        let mut n = Notes::default();
        n.add(note("10y", "  "));
        assert!(n.list.is_empty());
        n.add(note("5y", "against the RFQ"));
        n.add(note("10y", "hedge"));
        assert_eq!(
            n.of("a", "10y").map(|(_, n)| &*n.text).collect::<Vec<_>>(),
            ["hedge"]
        );
        assert_eq!(n.of("b", "10y").count(), 0);
        n.remove(0);
        n.remove(9);
        assert_eq!(n.list.len(), 1);
        for k in 0..NOTES_CAP + 3 {
            n.add(note("10y", &k.to_string()));
        }
        assert_eq!(n.list.len(), NOTES_CAP);
        assert_eq!(n.list[0].text, "3");
    }

    #[test]
    fn the_day_is_sampled_by_time_not_by_trade() {
        let at = |s: i64, net_mm| infl_book::Point {
            t: SimTime(s),
            net_mm,
            fill: 0,
        };
        // +25 a third of the way, −15 at the end.
        let x = steps(SimTime(0), SimTime(300), &[at(100, 25), at(300, -15)]);
        assert_eq!(
            (x.len(), x[0], x[99], x[100], x[299], x[300]),
            (301, 0, 0, 25, 25, -15)
        );
    }
}
