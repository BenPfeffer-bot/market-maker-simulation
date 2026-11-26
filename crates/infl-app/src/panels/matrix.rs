//! Correlations and betas of the running session, and what a Brent move would mean.
//!
//! Every figure is on changes of what the screens showed ([`Samples`]), over steps that do
//! not overlap, with the number of observations and the standard error of the textbook
//! regression (see [`infl_stats`]). Nothing of the latent market is read.

use egui::{DragValue, Grid, Id, RichText, ScrollArea, TextEdit, Ui};
use infl_core::{DriverId, SimTime, Tenor};
use infl_curves::forward_zc;
use infl_stats::{Fit, SMALL_SAMPLE, changes};
use serde::{Deserialize, Serialize};

use super::Viewer;
use crate::prefs::palette;
use crate::reference::{SAMPLE_MS, Samples};

/// How far after a print its move is read.
const PRINT_AFTER: i64 = 5 * SimTime::MINUTE;

/// €STR tenor shown beside the drivers.
const RATE_YEARS: u32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Window {
    M15,
    H1,
    #[default]
    Day,
}

impl Window {
    const ALL: [Window; 3] = [Self::M15, Self::H1, Self::Day];

    fn name(self) -> &'static str {
        match self {
            Self::M15 => "15m",
            Self::H1 => "1h",
            Self::Day => "day",
        }
    }

    /// Samples it spans.
    fn samples(self) -> usize {
        let ms = match self {
            Self::M15 => 15 * SimTime::MINUTE,
            Self::H1 => 60 * SimTime::MINUTE,
            Self::Day => SimTime::DAY,
        };
        (ms / SAMPLE_MS) as usize
    }
}

/// Length of one change, in samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Step {
    S30,
    #[default]
    M1,
    M5,
}

impl Step {
    const ALL: [Step; 3] = [Self::S30, Self::M1, Self::M5];

    fn name(self) -> &'static str {
        match self {
            Self::S30 => "30s",
            Self::M1 => "1m",
            Self::M5 => "5m",
        }
    }

    fn samples(self) -> usize {
        let ms = match self {
            Self::S30 => 30 * SimTime::SECOND,
            Self::M1 => SimTime::MINUTE,
            Self::M5 => 5 * SimTime::MINUTE,
        };
        (ms / SAMPLE_MS) as usize
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Against {
    #[default]
    Drivers,
    Tenors,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Figure {
    #[default]
    Beta,
    Corr,
}

/// Choices of a matrix panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatrixView {
    pub window: Window,
    pub step: Step,
    pub against: Against,
    pub figure: Figure,
    /// Spreads, flies and forwards beside the tenors: `2s5s 2s5s10s 5y5y`.
    pub also: String,
    /// Brent move of the pricing helper, per cent.
    pub brent_pct: f64,
}

impl Default for MatrixView {
    fn default() -> Self {
        Self {
            window: Window::default(),
            step: Step::default(),
            against: Against::default(),
            figure: Figure::default(),
            also: "2s5s 5s10s 2s5s10s 5y5y".into(),
            brent_pct: 1.0,
        }
    }
}

/// A row: an outright or a combination of outrights, in years.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Outright(u32),
    Spread(u32, u32),
    Fly(u32, u32, u32),
    /// Starts in, lasts.
    Forward(u32, u32),
}

impl Line {
    /// `2s5s`, `2s5s10s`, `5y5y`, in any case.
    fn parse(word: &str) -> Option<Line> {
        let w = word.to_lowercase();
        let numbers = |unit: char| -> Option<Vec<u32>> {
            let inner = w.strip_suffix(unit)?;
            inner.split(unit).map(|n| n.parse().ok()).collect()
        };
        if let Some(n) = numbers('s') {
            return match n[..] {
                [a, b] if a < b => Some(Line::Spread(a, b)),
                [a, b, c] if a < b && b < c => Some(Line::Fly(a, b, c)),
                _ => None,
            };
        }
        match numbers('y')?[..] {
            [a, n] if a > 0 && n > 0 => Some(Line::Forward(a, n)),
            _ => None,
        }
    }

    fn name(self) -> String {
        match self {
            Line::Outright(a) => format!("{a}y"),
            Line::Spread(a, b) => format!("{a}s{b}s"),
            Line::Fly(a, b, c) => format!("{a}s{b}s{c}s"),
            Line::Forward(a, n) => format!("{a}y{n}y"),
        }
    }

    /// The outrights it is made of.
    fn legs(self) -> Vec<u32> {
        match self {
            Line::Outright(a) => vec![a],
            Line::Spread(a, b) => vec![a, b],
            Line::Fly(a, b, c) => vec![a, b, c],
            Line::Forward(a, n) => vec![a, a + n],
        }
    }

    /// Its level in bp from the mids of its legs. Same conventions as the spreads panel: long
    /// less short, `2·belly − wings`, annual compounding for a forward.
    fn level(self, mids: &[f64]) -> Option<f64> {
        match (self, mids) {
            (Line::Outright(_), [a]) => Some(*a),
            (Line::Spread(..), [a, b]) => Some(b - a),
            (Line::Fly(..), [a, b, c]) => Some(2.0 * b - a - c),
            (Line::Forward(s, n), [a, b]) => {
                let (s, e) = (Tenor::years(s)?, Tenor::years(s + n)?);
                forward_zc(s, a / 10_000.0, e, b / 10_000.0).map(|f| f * 10_000.0)
            }
            _ => None,
        }
    }

    /// Its level at every sample.
    fn series(self, samples: &Samples, pillar: impl Fn(u32) -> Option<usize>) -> Vec<Option<f64>> {
        let legs: Option<Vec<&[Option<f64>]>> = self
            .legs()
            .into_iter()
            .map(|y| pillar(y).map(|i| samples.mid(i)))
            .collect();
        let Some(legs) = legs else {
            return Vec::new();
        };
        (0..samples.len())
            .map(|k| {
                let mids: Option<Vec<f64>> = legs.iter().map(|l| *l.get(k)?).collect();
                self.level(&mids?)
            })
            .collect()
    }
}

/// The tenors of the session, then the lines of `also` it can make. Also what was not read.
fn lines(years: &[u32], also: &str) -> (Vec<Line>, Vec<String>) {
    let mut out: Vec<Line> = years.iter().map(|y| Line::Outright(*y)).collect();
    let mut bad = Vec::new();
    for word in also.split([' ', ',']).filter(|w| !w.is_empty()) {
        match Line::parse(word) {
            Some(l) if l.legs().iter().all(|y| years.contains(y)) => {
                if !out.contains(&l) {
                    out.push(l);
                }
            }
            _ => bad.push(word.to_string()),
        }
    }
    (out, bad)
}

/// A column: name, unit of one step of it, and its changes.
struct Column {
    name: String,
    unit: &'static str,
    changes: Vec<Option<f64>>,
}

impl Column {
    /// No change in it that is not zero.
    fn still(&self) -> bool {
        self.changes.iter().flatten().all(|x| x.abs() < 1e-12)
    }
}

fn driver_name(d: DriverId) -> (&'static str, &'static str) {
    match d {
        DriverId::Brent => ("Brent", "1% of Brent"),
        DriverId::RiskOff => ("risk off", "1 point of the risk index"),
    }
}

/// Fits of every line against every column.
struct Table {
    rows: Vec<(Line, Vec<Fit>)>,
    columns: Vec<(String, &'static str)>,
}

impl Table {
    /// `rows`: each line with its changes.
    fn new(rows: &[(Line, Vec<Option<f64>>)], columns: &[Column]) -> Self {
        let rows = rows
            .iter()
            .map(|(line, y)| {
                let fit = |c: &Column| {
                    // Both end on the last sample, so a shorter one is aligned on its end.
                    let n = y.len().min(c.changes.len());
                    let x = &c.changes[c.changes.len() - n..];
                    let y = &y[y.len() - n..];
                    Fit::of(x.iter().copied().zip(y.iter().copied()))
                };
                (*line, columns.iter().map(fit).collect())
            })
            .collect();
        let columns = columns.iter().map(|c| (c.name.clone(), c.unit)).collect();
        Self { rows, columns }
    }

    /// The most observations of a cell.
    fn most(&self) -> usize {
        let cells = self.rows.iter().flat_map(|(_, f)| f);
        cells.map(|f| f.n).max().unwrap_or(0)
    }
}

fn beta_text(f: &Fit) -> String {
    match (f.beta, f.beta_se) {
        (Some(b), Some(se)) => format!("{b:+.2}±{se:.2}"),
        _ => "-".into(),
    }
}

fn corr_text(f: &Fit) -> String {
    match (f.corr, f.corr_se) {
        (Some(c), Some(se)) => format!("{c:+.2}±{se:.2}"),
        _ => "-".into(),
    }
}

/// `1y: +1.23 ± 0.40 bp` for a move of `pct` per cent.
fn helper_text(line: Line, f: &Fit, pct: f64) -> String {
    let name = line.name();
    match (f.beta, f.beta_se) {
        (Some(b), Some(se)) => format!(
            "{name:<7} {:+6.2} ± {:.2} bp   beta {}   n {}{}",
            b * pct,
            (se * pct).abs(),
            beta_text(f),
            f.n,
            if f.is_small() { " (small)" } else { "" },
        ),
        _ => format!("{name:<7} not enough moves yet, n {}", f.n),
    }
}

pub fn matrix(ui: &mut Ui, v: &mut Viewer<'_>, view: &mut MatrixView, pane: Id) {
    let pal = palette(ui);
    ui.horizontal_wrapped(|ui| {
        for w in Window::ALL {
            ui.selectable_value(&mut view.window, w, w.name())
                .on_hover_text("window");
        }
        ui.separator();
        for s in Step::ALL {
            ui.selectable_value(&mut view.step, s, format!("step {}", s.name()))
                .on_hover_text("length of one change; changes do not overlap");
        }
        ui.separator();
        ui.selectable_value(&mut view.against, Against::Drivers, "drivers");
        ui.selectable_value(&mut view.against, Against::Tenors, "tenors");
        ui.separator();
        ui.selectable_value(&mut view.figure, Figure::Beta, "beta");
        ui.selectable_value(&mut view.figure, Figure::Corr, "correlation");
        let field = TextEdit::singleline(&mut view.also)
            .id(pane.with("also"))
            .hint_text("2s5s 2s5s10s 5y5y")
            .desired_width(150.0 * pal.scale);
        let r = ui.add(field);
        v.typing.track(&r);
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_label("spreads, flies, forwards"));
    });

    let s = &*v.session;
    let samples = &s.reference().samples;
    let pillars = s.sim().pillars();
    let years: Vec<u32> = pillars.iter().map(|t| t.n_years()).collect();
    let pillar = |y: u32| years.iter().position(|x| *x == y);
    let (list, bad) = lines(&years, &view.also);
    if !bad.is_empty() {
        let text = format!("not a line of these tenors: {}", bad.join(" "));
        ui.label(RichText::new(text).color(pal.bad));
    }
    let (lag, span) = (view.step.samples(), view.window.samples());
    let moved = |values: &[Option<f64>]| changes(values, lag, span);
    let rows: Vec<(Line, Vec<Option<f64>>)> = list
        .iter()
        .map(|l| (*l, moved(&l.series(samples, pillar))))
        .collect();
    let brent = samples
        .drivers()
        .find(|(d, _)| *d == DriverId::Brent)
        .map_or_else(Vec::new, |(_, x)| moved(x));
    let columns: Vec<Column> = match view.against {
        Against::Tenors => rows
            .iter()
            .filter(|(l, _)| matches!(l, Line::Outright(_)))
            .map(|(l, y)| Column {
                name: l.name(),
                unit: "1 bp",
                changes: y.clone(),
            })
            .collect(),
        Against::Drivers => {
            let mut out: Vec<Column> = [DriverId::Brent, DriverId::RiskOff]
                .into_iter()
                .map(|d| {
                    let (name, unit) = driver_name(d);
                    let x = samples.drivers().find(|(k, _)| *k == d);
                    Column {
                        name: name.into(),
                        unit,
                        changes: x.map_or_else(Vec::new, |(_, x)| moved(x)),
                    }
                })
                .collect();
            let rate = Tenor::years(RATE_YEARS).and_then(|t| samples.rate(t));
            out.push(Column {
                name: format!("€STR {RATE_YEARS}y"),
                unit: "1 bp",
                changes: moved(&vec![rate; samples.len()]),
            });
            out
        }
    };
    let table = Table::new(&rows, &columns);
    let n = table.most();
    let mut note = format!(
        "changes over {}, {} window, up to {n} observations; ± one standard error",
        view.step.name(),
        view.window.name()
    );
    if n < SMALL_SAMPLE {
        note += &format!(". SMALL SAMPLE (under {SMALL_SAMPLE}): read the errors, not the figures");
    }
    let colour = if n < SMALL_SAMPLE { pal.alert } else { pal.dim };
    ui.label(RichText::new(note).color(colour)).on_hover_text(
        "Least squares with a constant on the mids of the screens so far. Quotes move with a \
         delay, so short steps understate a beta; the errors suppose independent changes, so \
         they are a floor. A dash: too few changes, or it did not move. The €STR curve and the \
         risk index do not move in every scenario.",
    );

    let still: Vec<&str> = columns
        .iter()
        .filter(|c| c.still())
        .map(|c| c.name.as_str())
        .collect();
    if !still.is_empty() {
        let text = format!("has not moved in this window: {}", still.join(", "));
        ui.label(RichText::new(text).color(pal.dim));
    }

    ScrollArea::both()
        .id_salt(pane.with("matrix"))
        .show(ui, |ui| {
            let print = samples
                .last_prints()
                .filter(|_| view.against == Against::Drivers);
            Grid::new(pane.with("grid"))
                .striped(true)
                .spacing([10.0, pal.gap])
                .show(ui, |ui| {
                    ui.label("");
                    for (name, unit) in &table.columns {
                        ui.label(RichText::new(name).color(pal.dim))
                            .on_hover_text(format!("bp per {unit}"));
                    }
                    if let Some(p) = print {
                        let at = &p.at.to_string()[..5];
                        ui.label(RichText::new(format!("print {at}")).color(pal.dim))
                            .on_hover_text(
                                "bp from the last mid before it to the first one 5 minutes after: one event, \
                             so no error; a headline and a core surprise at the same time \
                             cannot be told apart",
                            );
                    }
                    ui.end_row();
                    for (line, fits) in &table.rows {
                        ui.label(RichText::new(line.name()).strong());
                        for (f, (name, unit)) in fits.iter().zip(&table.columns) {
                            let text = match view.figure {
                                Figure::Beta => beta_text(f),
                                Figure::Corr => corr_text(f),
                            };
                            let colour = if f.is_clear() { pal.strong } else { pal.dim };
                            ui.label(RichText::new(text).color(colour))
                                .on_hover_text(format!(
                                    "{} on {name}: beta {} bp per {unit}, correlation {}, {} \
                                 observations{}",
                                    line.name(),
                                    beta_text(f),
                                    corr_text(f),
                                    f.n,
                                    if f.is_small() { ", small sample" } else { "" },
                                ));
                        }
                        if let Some(p) = print {
                            let series = line.series(samples, pillar);
                            let moved = samples.around(&series, p.at, PRINT_AFTER);
                            let text = moved.map_or_else(|| "-".into(), |m| format!("{m:+.2}"));
                            ui.label(text).on_hover_text(print_hover(p.headline, moved));
                        }
                        ui.end_row();
                    }
                });

            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Brent");
                let r = ui.add(
                    DragValue::new(&mut view.brent_pct)
                        .range(-20.0..=20.0)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix("%"),
                );
                v.typing.track(&r);
                let text = format!(
                    "means, with the betas of the {} window ({} steps):",
                    view.window.name(),
                    view.step.name()
                );
                ui.label(text);
            });
            let on_brent = Table::new(
                &rows,
                &[Column {
                    name: "Brent".into(),
                    unit: "1%",
                    changes: brent,
                }],
            );
            for (line, fits) in &on_brent.rows {
                let f = &fits[0];
                let colour = if f.is_clear() { pal.text } else { pal.dim };
                let text = helper_text(*line, f, view.brent_pct);
                ui.label(RichText::new(text).monospace().color(colour));
            }
        });
}

/// What a move on a print says.
fn print_hover(headline: Option<f64>, moved: Option<f64>) -> String {
    match (headline, moved) {
        (Some(s), Some(m)) if s.abs() > 1e-9 => format!(
            "{:+.2} bp per +0.1 of headline surprise ({s:+.1}); 1 print, no error",
            m / s * 0.1
        ),
        _ => "no headline surprise to divide by".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn lines_are_read_by_name() {
        assert_eq!(Line::parse("2s5s"), Some(Line::Spread(2, 5)));
        assert_eq!(Line::parse("2S5S10S"), Some(Line::Fly(2, 5, 10)));
        assert_eq!(Line::parse("5Y5Y"), Some(Line::Forward(5, 5)));
        for bad in [
            "", "s", "5s2s", "2s", "y", "5y", "0y5y", "2s5", "x", "2s2s", "1s2s3s4s",
        ] {
            assert_eq!(Line::parse(bad), None, "{bad}");
        }
        let (l, bad) = lines(&[2, 5, 10], "2s5s, 5y5y 2s7s 2s5s x");
        assert_eq!(l.len(), 5, "three tenors, a spread once, a forward");
        assert_eq!(bad, ["2s7s", "x"]);
        assert_eq!(l.last().unwrap().name(), "5y5y");
    }

    // 2s5s = 205 - 220; 2s5s10s = 2*205 - 220 - 209 = -19.
    // 5y5y of 2% and 2.4987804805% is 3% (golden of `forward_zc`).
    #[test]
    fn levels_follow_the_desk_conventions() {
        assert!(near(
            Line::Spread(2, 5).level(&[220.0, 205.0]).unwrap(),
            -15.0
        ));
        let fly = Line::Fly(2, 5, 10).level(&[220.0, 205.0, 209.0]).unwrap();
        assert!(near(fly, -19.0));
        let z10 = (1.0506_f64.sqrt() - 1.0) * 10_000.0;
        let f = Line::Forward(5, 5).level(&[200.0, z10]).unwrap();
        assert!((f - 300.0).abs() < 1e-6, "{f}");
    }

    // y = 2 x on changes: beta 2, whatever the levels, and aligned on the end.
    #[test]
    fn the_table_is_on_changes_aligned_on_the_last_sample() {
        let x: Vec<Option<f64>> = [1.0, -1.0, 2.0, 0.5].map(Some).to_vec();
        let y: Vec<Option<f64>> = [-2.0, 4.0, 1.0].map(Some).to_vec();
        let t = Table::new(
            &[(Line::Outright(2), y)],
            &[Column {
                name: "x".into(),
                unit: "1",
                changes: x,
            }],
        );
        let f = &t.rows[0].1[0];
        assert_eq!((f.n, t.most()), (3, 3));
        assert!(near(f.beta.unwrap(), 2.0));
        assert!(f.is_small());
    }

    #[test]
    fn the_helper_scales_the_beta_and_its_error() {
        let f = Fit {
            n: 40,
            beta: Some(0.8),
            beta_se: Some(0.2),
            corr: Some(0.5),
            corr_se: Some(0.1),
        };
        let text = helper_text(Line::Outright(2), &f, 2.0);
        assert!(text.contains("+1.60 ± 0.40 bp"), "{text}");
        assert!(
            text.contains("beta +0.80±0.20") && text.contains("n 40"),
            "{text}"
        );
        let text = helper_text(Line::Outright(2), &f, -1.0);
        assert!(text.contains("-0.80 ± 0.20 bp"), "{text}");
        let none = helper_text(Line::Outright(2), &Fit::default(), 1.0);
        assert!(none.contains("not enough"), "{none}");
    }

    #[test]
    fn a_print_gives_a_move_per_tenth_of_surprise() {
        assert!(print_hover(Some(0.2), Some(14.0)).contains("+7.00 bp per +0.1"));
        assert!(print_hover(None, Some(1.0)).contains("no headline"));
        assert!(print_hover(Some(0.0), Some(1.0)).contains("no headline"));
    }

    #[test]
    fn windows_and_steps_are_whole_samples() {
        assert_eq!(Window::ALL.map(Window::samples), [30, 120, 2880]);
        assert_eq!(Step::ALL.map(Step::samples), [1, 2, 10]);
    }
}
