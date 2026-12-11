//! The rate lines of `infl-cli play --fixing-swaps` and `--rolls`: the next twelve HICPxT prints
//! in year-on-year rate, and each pillar's ZC roll.

use infl_core::{Event, Party, PlatformLine, Side, spread_px_text};
use infl_data::ReplaySource;
use infl_sim::Sim;

use crate::bonds::top;
use crate::eur;

pub(crate) const HELP: &str = "\
rates     (with --fixing-swaps) lift mar26 25 / hit mar26 25   (pay / receive the YoY rate of a print)
          (with --rolls) lift roll10y 25   (pay next month's 10y ZC rate less today's)
          bid mar26 215.25 25 / offer roll10y 4.5 25   bp on the quarter, size in EUR mm
          int #3 mar26 buy 25 / int #9 roll10y sell 25   on the fixings / rolls platform
          rates  screens";

/// What the desk prints of a rate-line event: the player's orders and trades.
pub(crate) fn event_line(e: &Event) -> Option<String> {
    match e {
        Event::RateOrder {
            order_id,
            by: Party::Player,
            line,
            side,
            px,
            size_mm,
        } => Some(format!(
            "RATE  order #{order_id} {side} {line} {size_mm}mm @ {} bp",
            spread_px_text(*px)
        )),
        Event::RateTrade {
            line,
            aggressor,
            aggressor_side,
            passive,
            px,
            size_mm,
            ..
        } => {
            let side = if *aggressor == Party::Player {
                *aggressor_side
            } else if *passive == Party::Player {
                aggressor_side.opposite()
            } else {
                return None;
            };
            let paid = if side == Side::Buy {
                "paid"
            } else {
                "received"
            };
            Some(format!(
                "RATE  {paid} {line} {size_mm}mm @ {} bp",
                spread_px_text(*px)
            ))
        }
        _ => None,
    }
}

/// The rate lines' screens and the player's notional by line.
pub(crate) fn view(sim: &Sim<ReplaySource>) {
    let screens = sim.rate_screens();
    if screens.is_empty() {
        println!("  no fixings or rolls in this session (play with --fixing-swaps or --rolls)");
        return;
    }
    println!(
        "  {:<8} {:>17}  {:>8}  {:>6}",
        "line", "bid/off (bp)", "fair", "yours"
    );
    for s in screens {
        let ((b, bq), (o, oq)) = (top(s.bid), top(s.offer));
        let name = match s.line {
            PlatformLine::Fixing(_) => format!("{} YoY", s.line),
            _ => s.line.to_string(),
        };
        println!(
            "  {name:<8} {b:>7}/{o:<7} {bq:>2}x{oq:<2} {:>8.2}  {:>+5}mm",
            s.fair_bp, s.held_mm
        );
    }
    println!("  PnL {}", eur(sim.player_rate_pnl()));
}
