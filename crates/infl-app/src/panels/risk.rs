//! Risk: the ladder by tenor, the DV01 buckets against their limits, the stop-loss.
//!
//! Every colour comes with a sign or a word.

use std::collections::BTreeMap;

use egui::{Align2, Grid, RichText, Role, ScrollArea, Sense, Ui, Vec2, WidgetInfo};
use infl_core::{Instrument, Tenor};
use infl_data::ReplaySource;
use infl_risk::BUCKETS;
use infl_sim::Sim;

use super::{Viewer, eur_k};
use crate::prefs::{Palette, palette};

/// One tenor of the player's book.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rung {
    pub tenor: Tenor,
    /// EUR mm, + = long inflation.
    pub position: i64,
    /// EUR per bp.
    pub dv01: f64,
    /// Since the open, where the book was flat: EUR, marked as the player's PnL is.
    pub pnl: f64,
}

/// Every tenor, traded or not. Sums to the book's DV01 and to the player's PnL.
pub fn ladder(sim: &Sim<ReplaySource>) -> Vec<Rung> {
    let book = sim.player_book();
    let mut pnl: BTreeMap<Instrument, f64> = BTreeMap::new();
    for t in book.trades() {
        let signed = (t.side.sign() * t.size_mm) as f64 * book.pv01_table().get(t.instr.tenor());
        *pnl.entry(t.instr).or_default() += signed * (sim.mark_bp(t.instr) - t.px.as_bp());
    }
    sim.pillars()
        .iter()
        .map(|tenor| {
            let i = Instrument::HicpZc(*tenor);
            Rung {
                tenor: *tenor,
                position: book.position(i),
                dv01: book.dv01(i),
                pnl: pnl.get(&i).copied().unwrap_or(0.0),
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Breach,
}

impl Status {
    pub(crate) fn of(usage: f64, warn: f64) -> Self {
        if usage >= 1.0 {
            Status::Breach
        } else if usage >= warn {
            Status::Warn
        } else {
            Status::Ok
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "WARN",
            Status::Breach => "BREACH",
        }
    }

    pub(crate) fn colour(self, pal: &Palette) -> egui::Color32 {
        match self {
            Status::Ok => pal.up,
            Status::Warn => pal.alert,
            Status::Breach => pal.bad,
        }
    }
}

/// A DV01 against its limit, EUR per bp.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub name: String,
    pub used: f64,
    limit: f64,
    warn: f64,
}

impl Limit {
    pub fn new(name: String, used: f64, limit: f64, warn: f64) -> Self {
        Self {
            name,
            used,
            limit,
            warn,
        }
    }

    pub fn usage(&self) -> f64 {
        self.used.abs() / self.limit
    }

    pub fn left(&self) -> f64 {
        self.limit - self.used.abs()
    }

    pub fn status(&self) -> Status {
        Status::of(self.usage(), self.warn)
    }
}

/// The buckets, then the total.
pub fn limits(sim: &Sim<ReplaySource>) -> Vec<Limit> {
    let cfg = &sim.limits().cfg;
    let book = sim.player_book();
    let buckets = BUCKETS.iter().zip(book.dv01_buckets());
    let mut out: Vec<Limit> = buckets
        .map(|(b, d)| Limit::new(format!("{b}y"), d, cfg.bucket_dv01, cfg.warn_ratio))
        .collect();
    let total = book.total_dv01();
    let limit = Limit::new("total".into(), total, cfg.total_dv01, cfg.warn_ratio);
    out.push(limit);
    out
}

/// The loss of the day against the stop-loss, EUR.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopLoss {
    pnl: f64,
    limit: f64,
    warn: f64,
}

impl StopLoss {
    pub fn usage(&self) -> f64 {
        (-self.pnl).max(0.0) / self.limit
    }

    /// What can still be lost; negative: past it.
    pub fn left(&self) -> f64 {
        self.limit + self.pnl
    }

    pub fn status(&self) -> Status {
        Status::of(self.usage(), self.warn)
    }
}

pub fn stop_loss(sim: &Sim<ReplaySource>, pnl: f64) -> StopLoss {
    let cfg = &sim.limits().cfg;
    StopLoss {
        pnl,
        limit: cfg.stop_loss,
        warn: cfg.warn_ratio,
    }
}

/// How much of a limit is used, and in which state it is. Square: its length is the usage.
fn limit_bar(ui: &mut Ui, usage: f64, status: Status, what: &str) {
    let pal = palette(ui);
    let text = format!("{:.0}% {}", usage * 100.0, status.word());
    let label = format!("{what} {text}");
    // What has no name beside it says it.
    let text = if what.starts_with("limit") {
        text
    } else {
        label.clone()
    };
    let width = ui.available_width().clamp(60.0, 220.0 * pal.scale);
    let size = Vec2::new(
        width,
        ui.text_style_height(&egui::TextStyle::Monospace) + 1.0,
    );
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &label));
    let p = ui.painter();
    p.rect_filled(rect, 0.0, pal.grid);
    if usage > 0.0 {
        let mut used = rect;
        used.set_width(rect.width() * usage.min(1.0) as f32);
        p.rect_filled(used, 0.0, status.colour(&pal).gamma_multiply(0.6));
    }
    let at = rect.left_center() + Vec2::new(4.0, 0.0);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    p.text(at, Align2::LEFT_CENTER, text, font, pal.strong);
}

/// A DV01 in thousands, signed.
fn dv01_k(x: f64) -> String {
    format!("{:+.1}k", x / 1000.0)
}

pub fn risk(ui: &mut Ui, v: &mut Viewer<'_>) {
    ScrollArea::both()
        .id_salt("risk")
        .auto_shrink(false)
        .show(ui, |ui| contents(ui, v));
}

fn contents(ui: &mut Ui, v: &mut Viewer<'_>) {
    let pal = palette(ui);
    let sim = v.session.sim();
    let pnl = v.session.pnl();
    if sim.limits().stopped_out() {
        let text = RichText::new("STOPPED OUT: reduce only");
        ui.label(text.color(pal.bad).strong());
    }
    let stop = stop_loss(sim, pnl);
    limit_bar(ui, stop.usage(), stop.status(), "stop-loss");
    let left = format!("{} to the stop-loss", eur_k(stop.left()));
    ui.label(RichText::new(left).color(stop.status().colour(&pal)));
    let exit = format!("exit PnL {}", eur_k(v.session.exit_pnl()));
    ui.label(RichText::new(exit).color(pal.dim))
        .on_hover_text("if everything were closed now: touch, less own impact");
    ui.separator();
    ui.label(RichText::new("DV01 EUR/bp, limits").color(pal.dim));
    Grid::new("limits")
        .num_columns(3)
        .min_col_width(0.0)
        .min_row_height(0.0)
        .spacing([8.0, pal.gap])
        .show(ui, |ui| {
            for l in limits(sim) {
                let name = RichText::new(&l.name);
                let strong = l.name == "total";
                ui.label(if strong { name.strong() } else { name });
                ui.label(format!("{:>8}", dv01_k(l.used)));
                limit_bar(ui, l.usage(), l.status(), &format!("limit {}", l.name));
                ui.end_row();
            }
        });
    ui.separator();
    let rungs = ladder(sim);
    ui.label(
        RichText::new("ladder: position EUR mm (+ long inflation), since the open").color(pal.dim),
    );
    if rungs.iter().all(|r| r.position == 0) {
        ui.label(RichText::new("no position").color(pal.dim));
    }
    Grid::new("ladder")
        .striped(true)
        .num_columns(4)
        .spacing([12.0, pal.gap])
        .show(ui, |ui| {
            for h in ["", "pos", "DV01 EUR/bp", "PnL"] {
                ui.label(RichText::new(format!("{h:>7}")).color(pal.dim));
            }
            ui.end_row();
            for r in &rungs {
                rung(ui, &pal, r);
            }
            let total = Rung {
                tenor: rungs[0].tenor,
                position: 0,
                dv01: rungs.iter().map(|r| r.dv01).sum(),
                pnl: rungs.iter().map(|r| r.pnl).sum(),
            };
            let text = format!("total DV01 {} PnL {}", dv01_k(total.dv01), eur_k(total.pnl));
            let name = ui.label(RichText::new("total").strong());
            name.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
            ui.label("");
            amounts(ui, &pal, &total);
            ui.end_row();
        });
}

fn rung(ui: &mut Ui, pal: &Palette, r: &Rung) {
    let idle = r.position == 0 && r.pnl.abs() < 1e-9;
    let name = RichText::new(r.tenor.to_string());
    let name = ui.label(if idle {
        name.color(pal.dim)
    } else {
        name.strong()
    });
    if idle {
        for w in [7, 11, 7] {
            ui.label(RichText::new(format!("{:>w$}", "·")).color(pal.dim));
        }
        ui.end_row();
        return;
    }
    let text = format!(
        "{} {:+} DV01 {} PnL {}",
        r.tenor,
        r.position,
        dv01_k(r.dv01),
        eur_k(r.pnl)
    );
    name.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
    ui.label(RichText::new(format!("{:>+7}", r.position)).color(pal.mine));
    amounts(ui, pal, r);
    ui.end_row();
}

fn amounts(ui: &mut Ui, pal: &Palette, r: &Rung) {
    ui.label(format!("{:>11}", dv01_k(r.dv01)));
    let colour = if r.pnl < 0.0 { pal.down } else { pal.up };
    ui.label(RichText::new(format!("{:>7}", eur_k(r.pnl))).color(colour));
}
