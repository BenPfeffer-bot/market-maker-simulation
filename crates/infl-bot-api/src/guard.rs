//! Hard limits as rules: what a bot may not even try.

use infl_core::{
    Command, FlyId, Instrument, Party, PlatformLine, Side, SpreadId, fly_legs, spread_legs,
};
use infl_data::ReplaySource;
use infl_risk::{BUCKETS, bucket_weights};
use infl_sim::Sim;

type Session = Sim<ReplaySource>;
/// Risk that may trade: instrument, side, EUR mm.
type Leg = (Instrument, Side, i64);

fn legs_of(sim: &Session, spread: SpreadId, side: Side, size_mm: i64) -> [Leg; 2] {
    let pv01 = |t| sim.player_book().pv01_table().get(t);
    let short_mm = spread_legs(size_mm, pv01(spread.short()), pv01(spread.long()));
    let [(short, short_side), (long, long_side)] = spread.legs(side);
    [(short, short_side, short_mm), (long, long_side, size_mm)]
}

fn fly_legs_of(sim: &Session, fly: FlyId, side: Side, size_mm: i64) -> [Leg; 3] {
    let pv01 = |t| sim.player_book().pv01_table().get(t);
    let wing = |t| fly_legs(size_mm, pv01(fly.belly()), pv01(t));
    let sizes = [wing(fly.short()), size_mm, wing(fly.long())];
    let legs = fly.legs(side);
    [0, 1, 2].map(|n| (legs[n].0, legs[n].1, sizes[n]))
}

fn line_legs(sim: &Session, line: PlatformLine, side: Side, size_mm: i64) -> Vec<Leg> {
    match line {
        PlatformLine::Outright(i) => vec![(i, side, size_mm)],
        PlatformLine::Spread(s) => legs_of(sim, s, side, size_mm).to_vec(),
        PlatformLine::Fly(f) => fly_legs_of(sim, f, side, size_mm).to_vec(),
        // On the bond screens or the rate lines' books, with their own limits.
        PlatformLine::Bond(..)
        | PlatformLine::Fixing(_)
        | PlatformLine::Roll(_)
        | PlatformLine::Switch(_) => Vec::new(),
    }
}

/// What is live and may trade, but the quote on the RFQ or the interest the command replaces.
fn pending(sim: &Session, cmd: &Command) -> Vec<Leg> {
    let mut out: Vec<Leg> = Vec::new();
    for (instr, o) in sim.player_orders() {
        out.push((instr, o.side, o.size_mm));
    }
    for (spread, o) in sim.player_spread_orders() {
        out.extend(legs_of(sim, spread, o.side, o.size_mm));
    }
    for (fly, o) in sim.player_fly_orders() {
        out.extend(fly_legs_of(sim, fly, o.side, o.size_mm));
    }
    for s in sim.player_shows() {
        out.push((s.instr, s.side, s.size_mm));
    }
    for r in sim.player_rfqs() {
        let replaced = matches!(cmd, Command::QuoteRfq { rfq_id, .. } if *rfq_id == r.id);
        if r.quotes.contains_key(&Party::Player) && !replaced {
            out.push((r.instr, r.client_side.opposite(), r.size_mm));
        }
    }
    for line in sim.auction().map(|a| a.lines).unwrap_or_default() {
        let replaced = matches!(cmd, Command::Interest { instr, .. } if *instr == line.instr);
        if let Some((side, mm)) = line.own.filter(|_| !replaced) {
            out.push((line.instr, side, mm));
        }
    }
    for p in sim.platforms() {
        for r in p.window.into_iter().flatten() {
            let replaced = match cmd {
                Command::Interest { instr, .. } => r.line == (*instr).into(),
                Command::PlatformInterest {
                    platform_id, line, ..
                } => (*platform_id, *line) == (p.id, r.line),
                _ => false,
            };
            if let Some((side, mm)) = r.own.filter(|_| !replaced) {
                out.extend(line_legs(sim, r.line, side, mm));
            }
        }
    }
    out
}

/// What the command adds.
fn added(sim: &Session, cmd: &Command) -> Vec<Leg> {
    match *cmd {
        Command::QuoteRfq { rfq_id, .. } => sim
            .rfq(rfq_id)
            .map(|r| (r.instr, r.client_side.opposite(), r.size_mm))
            .into_iter()
            .collect(),
        Command::Post {
            instr,
            side,
            size_mm,
            ..
        }
        | Command::Aggress {
            instr,
            side,
            size_mm,
        }
        | Command::Interest {
            instr,
            side,
            size_mm,
        }
        | Command::Show {
            instr,
            side,
            size_mm,
            ..
        } => vec![(instr, side, size_mm)],
        Command::TwoWay { instr, size_mm, .. } => {
            vec![(instr, Side::Buy, size_mm), (instr, Side::Sell, size_mm)]
        }
        Command::PostSpread {
            spread,
            side,
            size_mm,
            ..
        }
        | Command::AggressSpread {
            spread,
            side,
            size_mm,
        } => legs_of(sim, spread, side, size_mm).to_vec(),
        Command::TwoWaySpread {
            spread, size_mm, ..
        } => [Side::Buy, Side::Sell]
            .into_iter()
            .flat_map(|side| legs_of(sim, spread, side, size_mm))
            .collect(),
        Command::PostFly {
            fly, side, size_mm, ..
        }
        | Command::AggressFly { fly, side, size_mm } => {
            fly_legs_of(sim, fly, side, size_mm).to_vec()
        }
        Command::TwoWayFly { fly, size_mm, .. } => [Side::Buy, Side::Sell]
            .into_iter()
            .flat_map(|side| fly_legs_of(sim, fly, side, size_mm))
            .collect(),
        Command::PlatformInterest {
            line,
            side,
            size_mm,
            ..
        } => line_legs(sim, line, side, size_mm),
        // An axe is indicative: what it may trade is counted when an enquiry is answered.
        Command::AxeDeal { enquiry_id } | Command::AxeQuote { enquiry_id, .. } => {
            let all = sim.player_enquiries().into_iter();
            all.filter(|e| e.id == enquiry_id)
                .map(|e| (e.instr, e.side, e.size_mm))
                .collect()
        }
        Command::JoinPlatform { .. }
        | Command::DeclinePlatform { .. }
        | Command::LeavePlatform { .. }
        | Command::PullPlatform { .. }
        | Command::Axe { .. }
        | Command::AxeOff { .. }
        | Command::AxePass { .. }
        | Command::PassRfq { .. }
        | Command::Cancel { .. }
        | Command::CancelAll
        | Command::PullInterest { .. }
        // Of an order or a price that is counted already.
        | Command::Deal { .. }
        | Command::DealOnly { .. }
        | Command::Repeat { .. }
        | Command::Private { .. }
        | Command::Spin { .. }
        | Command::Withdraw { .. }
        | Command::AskColour { .. }
        | Command::NoMore { .. }
        | Command::Join { .. }
        // Bonds are not in the swap buckets: the sim holds them to its face limit.
        | Command::BondPost { .. }
        | Command::BondAggress { .. }
        | Command::RatePost { .. }
        | Command::RateAggress { .. }
        | Command::BondInterest { .. }
        | Command::PullBondInterest { .. } => Vec::new(),
        Command::More {
            workup_id,
            size_mm,
            side,
        } => more_of(sim, workup_id, size_mm, side),
    }
}

/// What more in a work-up adds: either side if it is not said.
fn more_of(sim: &Session, id: Option<u64>, size_mm: i64, side: Option<Side>) -> Vec<Leg> {
    let all = sim.player_workups().into_iter();
    let mut of = all.filter(|w| id.map_or(w.turn.is_some(), |id| w.id == id));
    let Some(w) = of.next() else {
        return Vec::new();
    };
    let may = side.or(w.turn.and_then(|t| t.1));
    let sides = may.map_or(vec![Side::Buy, Side::Sell], |s| vec![s]);
    sides.into_iter().map(|s| (w.instr, s, size_mm)).collect()
}

/// EUR/bp per bucket of the legs on one side, unsigned.
fn risk(sim: &Session, legs: &[Leg], side: Side) -> [f64; 6] {
    let mut out = [0.0; 6];
    for (instr, _, mm) in legs.iter().filter(|l| l.1 == side) {
        // Not a listed instrument: the venue refuses it.
        if sim.pillar_of(*instr).is_none() {
            continue;
        }
        let dv01 = *mm as f64 * sim.player_book().pv01_table().get(instr.tenor());
        for (k, w) in bucket_weights(instr.tenor().n_years()) {
            out[k] += w * dv01;
        }
    }
    out
}

/// Refuses a command that could take a bucket or the total beyond its limit, if all that is live
/// on one side trades. What reduces is always allowed.
pub(crate) fn check(sim: &Session, cmd: &Command) -> Result<(), String> {
    // Absurd sizes and prices: the session refuses them, and their risk means nothing.
    cmd.check()?;
    let new = added(sim, cmd);
    if new.is_empty() {
        return Ok(());
    }
    let pending = pending(sim, cmd);
    let held = sim.player_book().dv01_buckets();
    let limits = &sim.limits().cfg;
    for side in [Side::Buy, Side::Sell] {
        let sign = side.sign() as f64;
        let (live, adds) = (risk(sim, &pending, side), risk(sim, &new, side));
        let total: f64 = adds.iter().sum();
        let mut lines: Vec<(String, f64, f64, f64)> = (0..6)
            .map(|k| {
                let after = sign * held[k] + live[k] + adds[k];
                let name = format!("{}y", BUCKETS[k]);
                (name, adds[k], after, limits.bucket_dv01)
            })
            .collect();
        let all = sign * held.iter().sum::<f64>() + live.iter().sum::<f64>() + total;
        lines.push(("total".into(), total, all, limits.total_dv01));
        for (name, adds, after, limit) in lines {
            if adds > 0.0 && after > limit {
                return Err(format!(
                    "{name} limit: {side} could take it to {:.0}k of {:.0}k EUR/bp",
                    after / 1000.0,
                    limit / 1000.0
                ));
            }
        }
    }
    Ok(())
}
