//! Re-runs a session from its player commands and samples it after every sim step.

use infl_core::{Command, EventRecord, Instrument, SimTime, Tenor};
use infl_market::MarketDataSource;

use crate::Sim;

/// State of the market and of the player's book after one sim step.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub t: SimTime,
    /// [`Sim::mark_bp`] per pillar.
    pub mid_bp: Vec<f64>,
    /// Latent fair per pillar, bp; the public composite when quotes make the market.
    pub fair_bp: Vec<f64>,
    /// [`Sim::dispersion_bp`]; empty when there is a fair.
    pub dispersion_bp: Vec<f64>,
    /// Player position per pillar, EUR mm (+ = long inflation).
    pub positions: Vec<i64>,
    /// [`Sim::player_total_pnl`], EUR.
    pub pnl: f64,
    /// [`Sim::mark_bp`] of each FR swap of [`Timeline::fr_tenors`]; empty without them.
    pub fr_mid_bp: Vec<f64>,
    /// Player position in each FR swap of [`Timeline::fr_tenors`], EUR mm; empty without them.
    pub fr_positions: Vec<i64>,
    /// Per pillar, then per FR swap: whether its mark is a price seen at `t`
    /// ([`Sim::is_quoted`]), not the last mid an emptied book kept.
    pub quoted: Vec<bool>,
    /// Per pillar: the IDB book's mid as the desk matrix shows it (`OrderBook::mid_bp8`, bp); none
    /// when a side is empty, whatever the mark keeps.
    pub screen_bp: Vec<Option<f64>>,
}

/// One sample per sim step (and one at the start), sorted by strictly increasing time.
/// A sample includes the player commands applied at its time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub pillars: Vec<Tenor>,
    pub samples: Vec<Sample>,
    /// Tenors of the listed FR swaps (header flag `frcpi`); none without them.
    pub fr_tenors: Vec<Tenor>,
}

impl Timeline {
    /// The last sample at or before `t`.
    pub fn at(&self, t: SimTime) -> Option<&Sample> {
        let after = self.samples.partition_point(|s| s.t <= t);
        self.samples[..after].last()
    }

    /// The mark of `i` at `t`; `None` before the first sample, past the last one, or for
    /// an instrument that is not a pillar.
    pub fn mid_at(&self, i: Instrument, t: SimTime) -> Option<f64> {
        let last = self.samples.last()?;
        if t > last.t {
            return None;
        }
        let (tenors, mids): (_, fn(&Sample) -> &Vec<f64>) = match i {
            Instrument::HicpZc(_) => (&self.pillars, |s| &s.mid_bp),
            Instrument::FrZc(_) => (&self.fr_tenors, |s| &s.fr_mid_bp),
            Instrument::FrEa(_) | Instrument::Bond(_) => return None,
        };
        let k = tenors.iter().position(|p| *p == i.tenor())?;
        Some(mids(self.at(t)?)[k])
    }
}

/// A recorded session.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    /// Exactly the events of [`crate::replay_commands`].
    pub events: Vec<EventRecord>,
    pub timeline: Timeline,
    /// The samples left out of the timeline because a command at their time replaced them,
    /// in time order.
    pub replaced: Vec<Sample>,
    /// Sim time actually reached (the time of the last sample).
    pub end_t: SimTime,
}

/// Replays `commands` against the fresh session `sim` up to `end_t`, like
/// [`crate::replay_commands`], sampling after every step.
pub fn record<S: MarketDataSource>(
    sim: &mut Sim<S>,
    commands: &[(SimTime, Command)],
    end_t: SimTime,
) -> Result<Recording, String> {
    let mut events = Vec::new();
    let mut replaced = Vec::new();
    let mut timeline = Timeline {
        pillars: sim.pillars().to_vec(),
        samples: Vec::new(),
        fr_tenors: fr_swaps(sim).map(|i| i.tenor()).collect(),
    };
    // Opens the session (no step), so that the state at the start is sampled too.
    sim.run_until(sim.time(), false);
    timeline.samples.push(sample(sim));
    for (t, cmd) in commands {
        advance(sim, *t, &mut timeline);
        if sim.time() != *t {
            return Err(format!("cannot reach command time {t} (at {})", sim.time()));
        }
        // The outcome is journaled; a rejection is part of the replayed session.
        let _ = sim.command(cmd.clone());
        replaced.extend(timeline.samples.pop());
        timeline.samples.push(sample(sim));
        events.extend(sim.take_events());
    }
    advance(sim, end_t, &mut timeline);
    events.extend(sim.take_events());
    Ok(Recording {
        events,
        timeline,
        replaced,
        end_t: sim.time(),
    })
}

/// Steps toward `until`, sampling after every step.
fn advance<S: MarketDataSource>(sim: &mut Sim<S>, until: SimTime, timeline: &mut Timeline) {
    while sim.step_toward(until) {
        timeline.samples.push(sample(sim));
    }
}

fn sample<S: MarketDataSource>(sim: &Sim<S>) -> Sample {
    let instrs = || sim.pillars().iter().map(|t| Instrument::HicpZc(*t));
    Sample {
        t: sim.time(),
        mid_bp: instrs().map(|i| sim.mark_bp(i)).collect(),
        fair_bp: (0..sim.pillars().len()).map(|i| sim.fair_bp(i)).collect(),
        dispersion_bp: sim.dispersion_bp(),
        positions: instrs().map(|i| sim.player_book().position(i)).collect(),
        pnl: sim.player_total_pnl(),
        fr_mid_bp: fr_swaps(sim).map(|i| sim.mark_bp(i)).collect(),
        fr_positions: fr_swaps(sim)
            .map(|i| sim.player_book().position(i))
            .collect(),
        quoted: instrs()
            .chain(fr_swaps(sim))
            .map(|i| sim.is_quoted(i))
            .collect(),
        screen_bp: (0..sim.pillars().len())
            .map(|i| sim.order_book(i).mid_bp8().map(|m| m / 8.0))
            .collect(),
    }
}

/// The listed FR swaps, without the FR–EA spreads.
fn fr_swaps<S: MarketDataSource>(sim: &Sim<S>) -> impl Iterator<Item = Instrument> {
    let lines = sim.fr_lines().into_iter();
    lines.filter(|i| matches!(i, Instrument::FrZc(_)))
}
