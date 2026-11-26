//! `infl-cli run`: headless day with agents only, curve printed every N minutes.

use std::io::Write;
use std::path::Path;

use infl_core::{DriverId, Event, SimTime};
use infl_curves::FixingSeries;
use infl_market::MarketParams;
use infl_scenario::Scenario;
use infl_sim::{build_session, hash_events};

use crate::{AnyResult, read};

#[allow(clippy::too_many_arguments)]
pub fn run(
    id: &str,
    seed: Option<u64>,
    dir: &Path,
    fixings: &Path,
    every_min: i64,
    no_noise: bool,
    auctions: bool,
    brokers: bool,
) -> AnyResult<()> {
    if every_min <= 0 {
        return Err("--every-min must be positive".into());
    }
    let s = Scenario::load(&dir.join(id))?;
    let seed = seed.unwrap_or(s.default_seed);
    let params = if no_noise {
        MarketParams::default().without_noise()
    } else {
        MarketParams::default()
    };
    let fx = FixingSeries::from_csv_str(&read(fixings)?)?;
    let mut sim = build_session(&s, seed, &fx, params, auctions)?.with_brokers(brokers);
    sim.run_until(SimTime::from_hms(47, 0, 0), false);
    let events = sim.take_events();

    let mut out = std::io::stdout().lock();
    let shown = ["1y", "2y", "5y", "10y", "15y", "20y", "30y"];
    let idx: Vec<usize> = shown
        .iter()
        .map(|t| {
            s.inflation_open
                .iter()
                .position(|(p, _)| p.to_string() == *t)
                .ok_or(format!("scenario lacks {t}"))
        })
        .collect::<Result<_, _>>()?;
    writeln!(
        out,
        "scenario {}  {}  seed {seed}{}",
        s.id,
        s.title,
        if no_noise { "  (no noise)" } else { "" }
    )?;
    writeln!(out, "fair HICPxT ZC curve, bp (latent mid, not the screen)")?;
    let header: String = shown.iter().map(|t| format!("{t:>8}")).collect();
    writeln!(out, "{:>8}  {:>6}{header}", "CET", "Brent")?;

    let every_ms = every_min * SimTime::MINUTE;
    let mut brent = f64::NAN;
    let mut snaps: Vec<(SimTime, Vec<f64>)> = Vec::new();
    let (mut rfqs, mut idb) = (0, 0);
    for r in &events {
        match &r.event {
            Event::DriverTick {
                driver: DriverId::Brent,
                value,
            } => brent = *value,
            Event::MacroRelease(p) => writeln!(
                out,
                ">> {}  {}  {:?}: {:.1}% vs {:.1}% exp. (prior {:.1}%), surprise {:+.1}pp",
                r.t,
                p.id,
                p.kind,
                p.actual,
                p.consensus,
                p.prior,
                p.surprise()
            )?,
            Event::Headline(h) => writeln!(out, ">> {}  {}", r.t, h.text)?,
            Event::RfqIn { .. } => rfqs += 1,
            Event::IdbTrade { .. } => idb += 1,
            Event::FairCurveSnapshot { pillars } => {
                let v: Vec<f64> = idx.iter().map(|i| pillars[*i].1).collect();
                if (r.t.0 - s.session_start.0) % every_ms == 0 || r.t == s.session_end {
                    let cols: String = v.iter().map(|x| format!("{:>8.2}", x * 100.0)).collect();
                    writeln!(out, "{:>8}  {brent:>6.2}{cols}", r.t.to_string())?;
                }
                snaps.push((r.t, v));
            }
            _ => {}
        }
    }

    let at = |t: SimTime| snaps.iter().find(|(x, _)| *x == t).map(|(_, v)| v);
    let first = &snaps.first().ok_or("no snapshots")?.1;
    let last = &snaps.last().ok_or("no snapshots")?.1;
    writeln!(out)?;
    writeln!(out, "{:<18}{header}", "change, bp")?;
    let mut row = |label: &str, a: &[f64], b: &[f64]| {
        let cols: String = a
            .iter()
            .zip(b)
            .map(|(x, y)| format!("{:>8.2}", (y - x) * 100.0))
            .collect();
        writeln!(out, "{label:<18}{cols}")
    };
    if let Some(p) = s.prints.first()
        && let (Some(a), Some(b)) = (at(p.time.plus(-SimTime::MINUTE)), at(p.time))
    {
        let before = p.time.plus(-SimTime::MINUTE).to_string();
        row(
            &format!("{} → {}", &before[..5], &p.time.to_string()[..5]),
            a,
            b,
        )?;
    }
    row("open → close", first, last)?;
    writeln!(out)?;
    writeln!(out, "flow: {rfqs} client RFQs, {idb} IDB trades")?;
    writeln!(out, "journal hash {:016x}", hash_events(&events))?;
    Ok(())
}
