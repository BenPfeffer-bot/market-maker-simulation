//! Government bonds, read only: nominal and linker quotes, real yields, cash breakevens, iotas,
//! breakeven flies and forwards, carry. Synthetic levels, public mids only (see
//! [`crate::bonds`]); nothing here trades.

use egui::{Grid, RichText, ScrollArea, Ui};
use infl_core::bond::LinkerIndex;
use infl_pricing::sheet::{BondQuote, BondSheet};

use super::{Viewer, held};
use crate::menu::labelled_button;
use crate::prefs::{Palette, palette};

/// Said above the sheet.
pub const SYNTHETIC: &str = "synthetic levels (bonds.toml), priced at the public mids of the \
                             screen: read only";

pub fn bonds(ui: &mut Ui, v: &mut Viewer<'_>, pane: egui::Id) {
    let pal = palette(ui);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(SYNTHETIC).color(pal.dim));
        let lessons = held(ui, pane.with("lessons"), |ui| {
            labelled_button(ui, "lessons", "bond lessons in MATHS")
        });
        if lessons {
            v.wanted.maths = true;
        }
    });
    let Some(sheet) = v.session.bond_sheet() else {
        ui.label(RichText::new("no bonds in this scenario").color(pal.dim));
        return;
    };
    let sheet = sheet.clone();
    ScrollArea::both()
        .id_salt(pane.with("sheet"))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.style_mut().override_text_style = Some(egui::TextStyle::Monospace);
            nominals(ui, &sheet, &pal, pane);
            ui.separator();
            linkers(ui, &sheet, &pal, pane);
            ui.separator();
            packages(ui, &sheet, &pal, pane);
        });
}

fn head(ui: &mut Ui, pal: &Palette, words: &[&str]) {
    for w in words {
        ui.label(RichText::new(*w).color(pal.dim));
    }
    ui.end_row();
}

fn nominals(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(RichText::new(format!("NOMINALS, settle {}", sheet.settle)).strong());
    Grid::new(pane.with("nominals"))
        .striped(true)
        .show(ui, |ui| {
            head(
                ui,
                pal,
                &[
                    "bond",
                    "clean",
                    "yield %",
                    "z bp",
                    "par bp",
                    "proceeds",
                    "carry bp/m",
                ],
            );
            for q in sheet.quotes.iter().filter(|q| q.linker.is_none()) {
                ui.label(&q.code);
                ui.label(format!("{:.3}", q.clean));
                ui.label(format!("{:.3}", 100.0 * q.annual_yield));
                ui.label(format!("{:+.1}", q.z_bp));
                ui.label(format!("{:+.1}", q.par_bp));
                ui.label(format!("{:+.1}", q.proceeds_bp));
                ui.label(format!("{:+.1}", q.carry_bp));
                ui.end_row();
            }
        });
}

fn linkers(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(
        RichText::new("LINKERS (real price and yield; iota = z-spread less its comparator's)")
            .strong(),
    );
    Grid::new(pane.with("linkers"))
        .striped(true)
        .show(ui, |ui| {
            head(
                ui,
                pal,
                &[
                    "bond",
                    "index",
                    "ratio",
                    "real clean",
                    "cash",
                    "real %",
                    "adj %",
                    "cash BE bp",
                    "swap BE bp",
                    "iota z",
                    "iota par",
                    "iota proc",
                    "BE carry bp/m",
                ],
            );
            let linkers = sheet
                .quotes
                .iter()
                .filter_map(|q| Some((q, q.linker.as_ref()?)));
            for (q, l) in linkers {
                let comparator = |code: &str| sheet.get(code).map(|c: &BondQuote| c.par_bp);
                ui.label(&q.code);
                ui.label(match l.index {
                    LinkerIndex::HicpXt => "HICPxT",
                    LinkerIndex::FrCpiXt => "FRCPIxT",
                });
                ui.label(format!("{:.5}", l.ratio));
                ui.label(format!("{:.3}", q.clean));
                ui.label(format!("{:.3}", q.dirty));
                ui.label(format!("{:.3}", 100.0 * q.annual_yield));
                ui.label(format!("{:.3}", 100.0 * l.adjusted_yield));
                ui.label(format!("{:.1}", 1e4 * l.breakeven));
                ui.label(format!("{:.1}", 1e4 * l.swap_breakeven));
                ui.label(format!("{:+.1}", l.iota_bp));
                let par = comparator(&l.comparator).map(|c| q.par_bp - c);
                ui.label(par.map_or("-".into(), |x| format!("{x:+.1}")));
                ui.label(format!("{:+.1}", l.proceeds_iota_bp));
                ui.label(format!("{:+.1}", l.breakeven_carry_bp));
                ui.end_row();
            }
        });
}

fn packages(ui: &mut Ui, sheet: &BondSheet, pal: &Palette, pane: egui::Id) {
    ui.label(RichText::new("BREAKEVEN FLIES (adjusted, 2 × belly − wings)").strong());
    Grid::new(pane.with("flies")).striped(true).show(ui, |ui| {
        head(ui, pal, &["short", "belly", "long", "bp"]);
        for f in &sheet.flies {
            ui.label(&f.short);
            ui.label(&f.belly);
            ui.label(&f.long);
            ui.label(format!("{:+.1}", f.bp));
            ui.end_row();
        }
    });
    ui.label(RichText::new("FORWARD BREAKEVENS").strong());
    Grid::new(pane.with("forwards"))
        .striped(true)
        .show(ui, |ui| {
            head(ui, pal, &["near", "far", "bp"]);
            for f in &sheet.forwards {
                ui.label(&f.near);
                ui.label(&f.far);
                ui.label(format!("{:.1}", 1e4 * f.rate));
                ui.end_row();
            }
        });
}
