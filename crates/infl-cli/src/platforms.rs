//! The auction platforms and the board of axes in the terminal.

use infl_data::ReplaySource;
use infl_sim::{PlatformPhase, PlatformStatus, PlatformView, Sim};

/// The platforms of the day, and the open windows the player is on.
pub(crate) fn view(sim: &Sim<ReplaySource>) {
    if !sim.has_platforms() {
        println!("  no platforms in this session");
        return;
    }
    for p in sim.platforms() {
        let lines: Vec<String> = p.lines.iter().map(|l| sim.line_name(*l)).collect();
        println!(
            "  #{:<2} {} to {}  {:<8} {:<11} {}  {:<18} {}",
            p.id,
            p.opens_at,
            p.closes_at,
            p.name,
            p.kind.to_string(),
            p.broker,
            state(&p),
            lines.join(" ")
        );
        for r in p.window.iter().flatten() {
            let flash = if r.flashing { "»" } else { " " };
            let own = r.own.map(|(side, mm)| format!("you {side} {mm}mm"));
            let px = r.line.px_text(r.mid);
            println!(
                "        {flash} {:<7} {px:>9}  {}",
                sim.line_name(r.line),
                own.unwrap_or_default()
            );
        }
        for r in &p.results {
            let px = r.line.px_text(r.px);
            let line = sim.line_name(r.line);
            println!("          {line:<7} {px:>9}  {}mm done", r.size_mm);
        }
    }
}

fn state(p: &PlatformView) -> &'static str {
    match (p.phase, p.status) {
        (PlatformPhase::Planned, _) => "planned",
        (PlatformPhase::Invited, PlatformStatus::Joined) => "joined",
        (PlatformPhase::Invited, PlatformStatus::Declined) => "declined",
        (PlatformPhase::Invited, _) => "invited",
        (PlatformPhase::Open, PlatformStatus::Joined) => "open, joined",
        (PlatformPhase::Open, PlatformStatus::Left) => "open, left",
        (PlatformPhase::Open, _) => "open, not joined",
        (PlatformPhase::Closed, PlatformStatus::Joined | PlatformStatus::Left) => "closed, joined",
        (PlatformPhase::Closed, _) => "closed",
    }
}

/// The board, and the enquiries that wait for the player.
pub(crate) fn axes(sim: &Sim<ReplaySource>) {
    let (axes, asked) = (sim.axes(), sim.player_enquiries());
    if axes.is_empty() {
        println!("  nothing on the board");
    }
    for a in axes {
        let at = a.px.map(|px| format!(" @ {px}")).unwrap_or_default();
        let whose = if a.mine { "yours" } else { "" };
        println!(
            "  #{:<4} {} {} {}mm{at}  until {}  {whose}",
            a.id, a.side, a.instr, a.size_mm, a.until
        );
    }
    for e in asked {
        let what = match e.px {
            Some(px) => format!("@ {px}: axe deal {0} / axe pass {0}", e.id),
            None => format!("your price: axe quote {0} <price> / axe pass {0}", e.id),
        };
        let left = (e.deadline.0 - sim.time().0) / 1000;
        println!(
            "  enquiry #{} on axe #{}: you {} {} {}mm {what}, {left}s left",
            e.id, e.axe_id, e.side, e.instr, e.size_mm
        );
    }
}
