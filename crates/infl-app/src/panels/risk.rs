//! Risk: the ladder by tenor, the DV01 buckets against their limits, the stop-loss.
//!
//! Every colour comes with a sign or a word.

use crate::marks::{self, Rank};
use infl_guide::Spot;
use std::collections::BTreeMap;

use egui::{Align2, Grid, RichText, Role, ScrollArea, Sense, Ui, Vec2, WidgetInfo};
use infl_core::{CpiIndex, Instrument};
use infl_data::ReplaySource;
use infl_risk::BUCKETS;
use infl_sim::Sim;

use super::{Viewer, eur_k};
use crate::prefs::{Palette, palette};

/// One swap line of the player's book: an HICPxT pillar or an FR ZC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rung {
    pub instr: Instrument,
    /// EUR mm, + = long inflation.
    pub position: i64,
    /// EUR per bp.
    pub dv01: f64,
    /// Since the open, where the book was flat: EUR, marked as the player's PnL is.
    pub pnl: f64,
}

/// Every pillar, then every FR ZC (with `frcpi`), traded or not. Sums to the swap book's DV01
/// and to its PnL; an FR–EA spread is booked as its two legs.
pub fn ladder(sim: &Sim<ReplaySource>) -> Vec<Rung> {
    let book = sim.player_book();
    let mut pnl: BTreeMap<Instrument, f64> = BTreeMap::new();
    for t in book.trades() {
        let signed = (t.side.sign() * t.size_mm) as f64 * book.pv01_table().of(t.instr);
        *pnl.entry(t.instr).or_default() += signed * (sim.mark_bp(t.instr) - t.px.as_bp());
    }
    let pillars = sim.pillars().iter().map(|t| Instrument::HicpZc(*t));
    let fr = sim.fr_lines().into_iter().filter(|i| !i.is_package());
    pillars
        .chain(fr)
        .map(|i| Rung {
            instr: i,
            position: book.position(i),
            dv01: book.dv01(i),
            pnl: pnl.get(&i).copied().unwrap_or(0.0),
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
    // The stop-loss is on the swaps (`Sim::check_risk`).
    let pnl = v.session.swap_pnl();
    if sim.limits().stopped_out() {
        let text = RichText::new("STOPPED OUT: reduce only");
        ui.label(text.color(pal.bad).strong());
    }
    let stop = stop_loss(sim, pnl);
    limit_bar(ui, stop.usage(), stop.status(), "stop-loss");
    let left = format!("{} to the stop-loss", eur_k(stop.left()));
    ui.label(RichText::new(left).color(stop.status().colour(&pal)));
    let exit = format!("exit PnL {}", eur_k(v.session.exit_pnl()));
    let (exit, how) = match sim.bonds_on() {
        true => (
            format!("{exit} (swaps only)"),
            "if every swap were closed now: touch, less own impact; the bonds are not in it",
        ),
        false => (
            exit,
            "if everything were closed now: touch, less own impact",
        ),
    };
    ui.label(RichText::new(exit).color(pal.dim))
        .on_hover_text(how);
    ui.separator();
    let title = ui
        .label(RichText::new("DV01 EUR/bp, limits").color(pal.dim))
        .rect;
    let grid = Grid::new("limits")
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
    let block = title.union(grid.response.rect);
    marks::reveal(ui, Spot::Dv01, Rank::First, block, block);
    if sim.frcpi() {
        by_index(ui, &pal, sim);
    }
    if sim.bonds_on() {
        ui.separator();
        bonds(ui, &pal, sim);
    }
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
                instr: rungs[0].instr,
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

/// The DV01 of each bucket on each index: the limits are on their sum.
fn by_index(ui: &mut Ui, pal: &Palette, sim: &Sim<ReplaySource>) {
    let book = sim.player_book();
    let text = "DV01 by index, EUR/bp (the limits are on the sum)";
    ui.label(RichText::new(text).color(pal.dim));
    Grid::new("by index")
        .striped(true)
        .spacing([8.0, pal.gap])
        .show(ui, |ui| {
            ui.label("");
            for b in BUCKETS
                .iter()
                .map(|b| format!("{b}y"))
                .chain(["tot".into()])
            {
                ui.label(RichText::new(format!("{b:>6}")).color(pal.dim));
            }
            ui.end_row();
            for index in [CpiIndex::HicpXt, CpiIndex::FrCpiXt] {
                let d = book.dv01_buckets_of(index);
                let total: f64 = d.iter().sum();
                let name = ui.label(index.to_string());
                let text = format!("{index} DV01 total {}", dv01_k(total));
                name.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
                for x in d.into_iter().chain([total]) {
                    ui.label(format!("{:>6}", dv01_k(x)));
                }
                ui.end_row();
            }
        });
}

/// The player's bonds, their DV01 on their yield, and their risk by bucket beside the swaps',
/// as `infl-cli play`'s `br` shows it.
fn bonds(ui: &mut Ui, pal: &Palette, sim: &Sim<ReplaySource>) {
    let r = sim.player_bond_risk();
    let text = "bonds: face EUR mm (+ long the bond), DV01 EUR/bp of its yield";
    ui.label(RichText::new(text).color(pal.dim));
    let held: Vec<_> = r.positions.iter().filter(|p| p.face_mm != 0).collect();
    if held.is_empty() {
        ui.label(RichText::new("no bonds").color(pal.dim));
    }
    Grid::new("bonds held")
        .striped(true)
        .spacing([12.0, pal.gap])
        .show(ui, |ui| {
            for p in held {
                let name = ui.label(RichText::new(&p.code).strong());
                let text = format!("{} {:+}mm DV01 {}", p.code, p.face_mm, dv01_k(p.dv01));
                name.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
                ui.label(RichText::new(format!("{:>+6}mm", p.face_mm)).color(pal.mine));
                ui.label(format!("{:>9}", dv01_k(p.dv01)));
                ui.end_row();
            }
        });
    let swaps = sim.player_book().dv01_buckets();
    Grid::new("bond buckets")
        .striped(true)
        .spacing([8.0, pal.gap])
        .show(ui, |ui| {
            for h in ["", "swaps infl.", "bonds infl.", "bonds nom."] {
                ui.label(RichText::new(format!("{h:>11}")).color(pal.dim));
            }
            ui.end_row();
            for (k, b) in BUCKETS.iter().enumerate() {
                ui.label(format!("{b}y"));
                for x in [swaps[k], r.inflation[k], r.nominal[k]] {
                    ui.label(format!("{:>11}", dv01_k(x)));
                }
                ui.end_row();
            }
        });
    let pnl = sim.player_bond_pnl();
    let text = format!("bond PnL {} (at the screens' mids)", eur_k(pnl));
    let colour = if pnl < 0.0 { pal.down } else { pal.up };
    ui.label(RichText::new(text).color(colour));
}

fn rung(ui: &mut Ui, pal: &Palette, r: &Rung) {
    let idle = r.position == 0 && r.pnl.abs() < 1e-9;
    let name = RichText::new(r.instr.to_string());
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
        r.instr,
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
