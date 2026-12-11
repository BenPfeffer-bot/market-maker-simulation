//! PnL of the day.

use egui::{RichText, Ui, Vec2};
use infl_sim::debrief::{Counts, trade_lines};

use super::{Viewer, eur_k, sparkline};
use crate::prefs::palette;

pub fn pnl(ui: &mut Ui, v: &mut Viewer<'_>) {
    let pal = palette(ui);
    let sim = v.session.sim();
    let pnl = v.session.pnl();
    let colour = if pnl >= 0.0 { pal.up } else { pal.down };
    ui.label(
        RichText::new(eur_k(pnl))
            .size(pal.size(24.0))
            .strong()
            .color(colour),
    );
    let rates = sim.fixings_on() || sim.rolls_on();
    let marked = match (sim.bonds_on(), rates) {
        (false, false) => "marked at IDB mid (ex your orders)",
        (true, false) => "marked at IDB mid (ex your orders), bonds at the screens' mids",
        (false, true) => "marked at IDB mid (ex your orders), fixings and rolls at their mids",
        (true, true) => {
            "marked at IDB mid (ex your orders), bonds, fixings and rolls at their screens' mids"
        }
    };
    ui.label(RichText::new(marked).color(pal.dim));
    let exit = eur_k(v.session.exit_pnl());
    // `Sim::player_exit_pnl` closes the swaps only.
    let how = match sim.bonds_on() || rates {
        true => "swaps only: touch, less own impact",
        false => "touch, less own impact",
    };
    ui.label(RichText::new(format!("exit {exit} ({how})")).color(pal.dim));
    let lines = trade_lines(sim.player_book().trades());
    let c = Counts::of(&lines);
    ui.label(format!("trades {}   volume {}mm", c.trades, c.volume_mm));
    if sim.bonds_on() {
        let (n, mm) = sim.player_bond_trades();
        let swaps = eur_k(sim.player_pnl());
        let bonds = eur_k(sim.player_bond_pnl());
        ui.label(format!("bond trades {n}   volume {mm}mm"));
        ui.label(RichText::new(format!("swaps {swaps}   bonds {bonds}")).color(pal.dim));
    }
    if rates {
        let (swaps, rates) = (eur_k(sim.player_pnl()), eur_k(sim.player_rate_pnl()));
        let text = format!("swaps {swaps}   fixings and rolls {rates}");
        ui.label(RichText::new(text).color(pal.dim));
    }
    if c.packages > 0 {
        ui.label(format!(
            "packages {}   size {}mm",
            c.packages, c.packages_mm
        ));
    }
    let w = ui.available_width().max(40.0);
    sparkline(
        ui,
        v.session.view().pnl.iter().map(|(_, p)| *p),
        Vec2::new(w, 50.0),
        colour,
    );
}
