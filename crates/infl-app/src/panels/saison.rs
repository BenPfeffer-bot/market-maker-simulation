//! Seasonality made visible: the twelve monthly factors the HICPxT curve is built with, the
//! change of the index it expects month by month (the index carry, January's fall), and each
//! linker's breakeven read raw and seasonally adjusted. Read only; French labels.
//!
//! Factors and changes come from the book's [`infl_book::CarryBase`] on the mids of the screen,
//! breakevens from the bond sheet ([`infl_pricing::sheet::LinkerQuote`]).

use egui::{Grid, Id, RichText, ScrollArea, Ui};
use infl_core::{Instrument, Tenor};
use infl_pricing::sheet::BondQuote;

use super::Viewer;
use crate::prefs::palette;

/// Reference months of index carry shown.
const MONTHS_AHEAD: u32 = 12;

const MOIS: [&str; 12] = [
    "janv", "févr", "mars", "avr", "mai", "juin", "juil", "août", "sept", "oct", "nov", "déc",
];

pub const TITLE: &str = "SAISONNALITÉ : l'indice HICPxT n'est pas désaisonnalisé, la courbe porte \
                         le motif de chaque mois";

pub fn saison(ui: &mut Ui, v: &mut Viewer<'_>, pane: Id) {
    let pal = palette(ui);
    let s = &*v.session;
    let sim = s.sim();
    let curve: Vec<(Tenor, f64)> = sim
        .pillars()
        .iter()
        .map(|t| (*t, sim.mark_bp(Instrument::HicpZc(*t)) / 10_000.0))
        .collect();
    let carry = s.desk_book().carry.as_ref();
    let factors = carry.map(|c| c.seasonality());
    let accruals = carry.and_then(|c| c.accruals(&curve, MONTHS_AHEAD).ok());
    let linkers: Vec<BondQuote> = v
        .session
        .bond_sheet()
        .map(|sheet| {
            sheet
                .quotes
                .iter()
                .filter(|q| q.linker.is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    ScrollArea::both()
        .id_salt(pane.with("saison"))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.label(RichText::new(TITLE).strong());
            let Some(factors) = factors else {
                ui.label(RichText::new("pas de fixings : pas de saisonnalité").color(pal.dim));
                return;
            };
            ui.label(
                RichText::new(
                    "Facteurs saisonniers, variation log en % de l'indice par mois civil : la \
                     moyenne des dix dernières années moins la tendance ; leur somme est nulle.",
                )
                .color(pal.dim),
            );
            Grid::new(pane.with("facteurs"))
                .num_columns(6)
                .spacing([14.0, 2.0])
                .show(ui, |ui| {
                    for m in 1..=12_u32 {
                        let text =
                            format!("{} {:+.2}", MOIS[m as usize - 1], 100.0 * factors.factor(m));
                        ui.label(RichText::new(text).monospace());
                        if m % 6 == 0 {
                            ui.end_row();
                        }
                    }
                });
            ui.separator();
            ui.label(
                RichText::new(
                    "PORTAGE DE L'INDICE : ce que l'indice de référence doit gagner chaque mois",
                )
                .strong(),
            );
            ui.label(
                RichText::new(
                    "Courbe des mids de l'écran. Un linker ou un swap dont l'indice de référence \
                     passe par ce mois touche cette variation : en janvier, l'indice baisse. \
                     Variations log, 100 × ln(indice du mois / indice du mois d'avant) : saison \
                     et tendance s'additionnent. Annualisé : le mois répété douze fois, \
                     exp(12 × variation) − 1.",
                )
                .color(pal.dim),
            );
            if let Some(accruals) = &accruals {
                Grid::new(pane.with("portage"))
                    .striped(true)
                    .show(ui, |ui| {
                        for h in [
                            "mois",
                            "variation log %",
                            "dont saison log %",
                            "tendance log %",
                            "annualisé %",
                        ] {
                            ui.label(RichText::new(h).color(pal.dim));
                        }
                        ui.end_row();
                        for a in accruals {
                            let row = |t: String| {
                                let t = RichText::new(t).monospace();
                                if a.change < 0.0 { t.color(pal.down) } else { t }
                            };
                            ui.label(row(format!(
                                "{} {}",
                                MOIS[a.month.month() as usize - 1],
                                a.month.year()
                            )));
                            ui.label(row(format!("{:+.3}", 100.0 * a.change)));
                            ui.label(row(format!("{:+.3}", 100.0 * a.seasonal)));
                            ui.label(row(format!("{:+.3}", 100.0 * a.trend())));
                            ui.label(row(format!("{:+.2}", 100.0 * a.annualised())));
                            ui.end_row();
                        }
                    });
            }
            ui.separator();
            linker_table(ui, pane, &linkers);
        });
}

/// Each linker's breakeven raw and adjusted, shortest first: the season weighs most on the
/// short ones.
fn linker_table(ui: &mut Ui, pane: Id, linkers: &[BondQuote]) {
    let pal = palette(ui);
    ui.label(RichText::new("BREAKEVEN DES LINKERS : brut et désaisonnalisé, bp").strong());
    if linkers.is_empty() {
        ui.label(RichText::new("pas d'obligations dans ce scénario").color(pal.dim));
        return;
    }
    ui.label(
        RichText::new(
            "Le brut lit le rendement réel coté tel quel ; le désaisonnalisé retire la saison des \
             mois qui restent à courir. L'écart vient du mois de référence de l'échéance, \
             réparti sur les années qui restent : il pèse le plus sur les linkers courts.",
        )
        .color(pal.dim),
    );
    let mut rows: Vec<&BondQuote> = linkers.iter().collect();
    rows.sort_by(|a, b| a.years.total_cmp(&b.years));
    Grid::new(pane.with("be")).striped(true).show(ui, |ui| {
        for h in ["linker", "années", "BE brut", "BE désais.", "écart"] {
            ui.label(RichText::new(h).color(pal.dim));
        }
        ui.end_row();
        for q in rows {
            let Some(l) = &q.linker else { continue };
            ui.label(&q.code);
            ui.label(format!("{:.1}", q.years));
            ui.label(format!("{:.1}", 1e4 * l.breakeven));
            ui.label(format!("{:.1}", 1e4 * l.adjusted_breakeven));
            ui.label(format!(
                "{:+.1}",
                1e4 * (l.adjusted_breakeven - l.breakeven)
            ));
            ui.end_row();
        }
    });
}
