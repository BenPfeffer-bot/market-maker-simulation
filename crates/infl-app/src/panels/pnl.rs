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
    ui.label(RichText::new("marked at IDB mid (ex your orders)").color(pal.dim));
    let exit = eur_k(v.session.exit_pnl());
    ui.label(RichText::new(format!("exit {exit} (touch, less own impact)")).color(pal.dim));
    let lines = trade_lines(sim.player_book().trades());
    let c = Counts::of(&lines);
    ui.label(format!("trades {}   volume {}mm", c.trades, c.volume_mm));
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
