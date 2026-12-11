//! The bonds of `infl-cli play --bonds`: the linker and breakeven screens, the player's bond
//! trades at their cash prices, and the risk of bonds beside the swaps'.

use infl_core::{BondLeg, Event, Party, Side, spread_px_text};
use infl_data::ReplaySource;
use infl_risk::BUCKETS;
use infl_sim::Sim;

use crate::eur;

pub(crate) const HELP: &str = "\
bonds     (with --bonds) lift DBRI33 10 / hit DBRI33 10   (buy / sell the linker at the screen, real yield)
          lift DBRI33BE 10 / hit DBRI33BE 10   (buy: long the linker, short its comparator)
          bid DBRI33 85.25 10 / offer DBRI33BE 120.5 10   bp on the quarter, size in mm of face
          (with --nominals) lift OAT36 10 / hit DBR33 10   the comparators on their own books
          (with --iotas) lift DBRI33IO 10   buy the cash breakeven, receive the ZC swaps
          (with --switches) lift OATEI29/36 10 / hit DBRI30/33BE 10   buy: the long, sell: the short
          (with --switches) lift OATEI29/36/47 10   a fly: buy the belly, sell the wings
          bonds  screens     br  bond risk";

/// A bond leg as it settles.
fn leg_text(sim: &Sim<ReplaySource>, l: &BondLeg) -> String {
    let code = sim.bond_code(l.bond).unwrap_or("?");
    let cash = l.cash_cents as f64 / 100.0;
    let ratio = if l.ratio_e5 == 100_000 {
        String::new()
    } else {
        format!(" ratio {:.5}", l.ratio_e5 as f64 / 1e5)
    };
    format!(
        "{} {}mm @ {} bp clean {}{ratio} cash {}",
        code,
        l.face_mm,
        spread_px_text(l.yield_px),
        l.clean,
        eur(cash)
    )
}

/// The player's side of a trade, if the player is in it.
fn mine(aggressor: Party, side: Side, passive: Party) -> Option<Side> {
    if aggressor == Party::Player {
        Some(side)
    } else if passive == Party::Player {
        Some(side.opposite())
    } else {
        None
    }
}

fn bought(side: Side) -> &'static str {
    match side {
        Side::Buy => "bought",
        Side::Sell => "sold",
    }
}

/// What the desk prints of a bond event: the player's orders and trades.
pub(crate) fn event_line(sim: &Sim<ReplaySource>, e: &Event) -> Option<String> {
    match e {
        Event::BondOrder {
            order_id,
            by: Party::Player,
            bond,
            book,
            side,
            px,
            size_mm,
        } => {
            let code = sim.bond_code(*bond).unwrap_or("?");
            Some(format!(
                "BOND  order #{order_id} {side} {code}{} {size_mm}mm @ {} bp",
                book.suffix(),
                spread_px_text(*px)
            ))
        }
        Event::SwitchOrder {
            order_id,
            by: Party::Player,
            switch,
            side,
            px,
            size_mm,
        } => {
            let code = sim
                .switch_name(*switch)
                .unwrap_or_else(|| switch.to_string());
            Some(format!(
                "SWITCH order #{order_id} {side} {code} {size_mm}mm @ {} bp",
                spread_px_text(*px)
            ))
        }
        Event::BondTrade {
            aggressor,
            aggressor_side,
            passive,
            leg,
            ..
        } => {
            let side = mine(*aggressor, *aggressor_side, *passive)?;
            Some(format!("BOND  you {} {}", bought(side), leg_text(sim, leg)))
        }
        Event::BreakevenTrade {
            aggressor,
            aggressor_side,
            passive,
            linker,
            px,
            size_mm,
            legs,
            ..
        } => {
            let side = mine(*aggressor, *aggressor_side, *passive)?;
            let code = sim.bond_code(*linker).unwrap_or("?");
            let [l, c] = legs;
            Some(format!(
                "BE    you {} {code}BE {size_mm}mm @ {} bp\n            linker     {}\n            comparator {}",
                bought(side),
                spread_px_text(*px),
                leg_text(sim, l),
                leg_text(sim, c)
            ))
        }
        Event::IotaTrade {
            aggressor,
            aggressor_side,
            passive,
            linker,
            px,
            size_mm,
            be_px,
            swaps,
            ..
        } => {
            let side = mine(*aggressor, *aggressor_side, *passive)?;
            let code = sim.bond_code(*linker).unwrap_or("?");
            let swaps: Vec<String> = swaps
                .iter()
                .map(|(i, p, mm)| format!("{i} {mm}mm @ {p}"))
                .collect();
            Some(format!(
                "IOTA  you {} {code}IO {size_mm}mm @ {} bp: breakeven @ {} bp, swaps the other way {}",
                bought(side),
                spread_px_text(*px),
                spread_px_text(*be_px),
                swaps.join(", ")
            ))
        }
        Event::SwitchTrade {
            aggressor,
            aggressor_side,
            passive,
            switch,
            px,
            size_mm,
            legs,
            ..
        } => {
            let side = mine(*aggressor, *aggressor_side, *passive)?;
            let code = sim
                .switch_name(*switch)
                .unwrap_or_else(|| switch.to_string());
            let legs: Vec<String> = legs
                .iter()
                .map(|l| format!("\n            {}", leg_text(sim, l)))
                .collect();
            Some(format!(
                "SWITCH you {} {code} {size_mm}mm @ {} bp{}",
                bought(side),
                spread_px_text(*px),
                legs.concat()
            ))
        }
        _ => None,
    }
}

pub(crate) fn top(x: Option<(infl_core::Bp8, i64)>) -> (String, String) {
    match x {
        Some((px, mm)) => (spread_px_text(px), mm.to_string()),
        None => ("-".into(), "-".into()),
    }
}

/// The linker and breakeven screens.
pub(crate) fn view(sim: &Sim<ReplaySource>) {
    if !sim.bonds_on() {
        println!("  no bonds in this session (play with --bonds)");
        return;
    }
    println!(
        "  {:<9} {:>17}  {:>8}   {:>17}  {:>16}  {:>8}  vs",
        "linker", "real yield bid/off", "sheet", "breakeven bid/off", "implied", "sheet"
    );
    for code in sim.bond_linkers() {
        let Some(s) = sim.bond_screen(&code) else {
            continue;
        };
        let ((lb, lbq), (lo, loq)) = (top(s.linker_bid), top(s.linker_offer));
        let ((bb, _), (bo, _)) = (top(s.be_bid), top(s.be_offer));
        let implied = match s.implied_be {
            (Some(b), Some(o)) => format!("{b:.2}/{o:.2}"),
            _ => "-".into(),
        };
        let iota = match s.sheet_iota_bp {
            Some(sheet) => {
                let ((ib, _), (io, _)) = (top(s.iota_bid), top(s.iota_offer));
                format!("  iota {ib}/{io} (sheet {sheet:.2})")
            }
            None => String::new(),
        };
        println!(
            "  {code:<9} {lb:>7}/{lo:<7} {lbq:>2}x{loq:<2} {:>8.2}   {bb:>8}/{bo:<8}  {implied:>16}  {:>8.2}  {}{iota}",
            s.sheet_real_bp, s.sheet_be_bp, s.comparator
        );
    }
    if sim.nominals_on() {
        println!("  {:<9} {:>17}  {:>8}", "nominal", "yield bid/off", "sheet");
    }
    for code in sim.bond_nominals() {
        let Some(n) = sim.nominal_screen(&code) else {
            continue;
        };
        let ((b, bq), (o, oq)) = (top(n.bid), top(n.offer));
        println!(
            "  {code:<9} {b:>7}/{o:<7} {bq:>2}x{oq:<2} {:>8.2}",
            n.sheet_bp
        );
    }
    if sim.switches_on() {
        println!(
            "  {:<13} {:>17}  {:>8}  {:>5}",
            "switch", "bid/off", "sheet", "held"
        );
    }
    for s in sim.switch_screens() {
        let ((b, bq), (o, oq)) = (top(s.bid), top(s.offer));
        println!(
            "  {:<13} {b:>7}/{o:<7} {bq:>2}x{oq:<2} {:>8.2}  {:>5}",
            s.code, s.sheet_bp, s.held_mm
        );
    }
    for (code, book, side, o) in sim.player_bond_order_lines() {
        let be = book.suffix();
        let px = spread_px_text(o.px);
        println!(
            "  your order #{} {side} {code}{be} {}mm @ {px} bp",
            o.id, o.size_mm
        );
    }
}

/// The player's bonds and their risk, beside the swaps'.
pub(crate) fn view_risk(sim: &Sim<ReplaySource>) {
    if !sim.bonds_on() {
        return;
    }
    let r = sim.player_bond_risk();
    println!("  bonds (EUR mm of face, + = long the bond) and DV01 (EUR/bp of its yield):");
    for p in r.positions.iter().filter(|p| p.face_mm != 0) {
        println!("    {:<9} {:>+6}mm  {:>10}", p.code, p.face_mm, eur(p.dv01));
    }
    let swaps = sim.player_book().dv01_buckets();
    println!("  buckets      swaps infl.  bonds infl.  bonds nominal");
    for (k, bk) in BUCKETS.iter().enumerate() {
        println!(
            "    {bk:>2}y   {:>12} {:>12} {:>14}",
            eur(swaps[k]),
            eur(r.inflation[k]),
            eur(r.nominal[k])
        );
    }
    let sum = |x: &[f64]| x.iter().sum::<f64>();
    println!(
        "    tot   {:>12} {:>12} {:>14}",
        eur(sum(&swaps)),
        eur(sum(&r.inflation)),
        eur(sum(&r.nominal))
    );
    println!(
        "  bond PnL {} (at the screens' mids)   total with swaps {}",
        eur(sim.player_bond_pnl()),
        eur(sim.player_total_pnl())
    );
}
