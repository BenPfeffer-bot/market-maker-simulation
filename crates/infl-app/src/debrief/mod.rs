//! The debrief (PLAN.md §8, M6): where the PnL came from, what each flow became, who was
//! informed, and an accelerated replay of the day.

mod app;
mod cursor;
mod journal;
mod markouts;
mod names;
mod replay;
mod tables;
mod text;

use std::path::Path;

use egui::{RichText, Ui};
use infl_core::{Event, Tenor};
use infl_sim::debrief::Debrief;

pub use app::DebriefApp;
pub use cursor::{MAX_SPEED, ReplayCursor};
pub use journal::debrief_journal;
pub use names::Names;
pub use text::eur;

use crate::panels::REPAINT;
use crate::prefs::palette;
use crate::session::Session;

/// Index of the close in [`infl_risk::HORIZONS`].
const CLOSE: usize = infl_risk::HORIZONS.len() - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Attribution,
    Markouts,
    Reveal,
    Replay,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Attribution, Tab::Markouts, Tab::Reveal, Tab::Replay];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Attribution => "ATTRIBUTION",
            Tab::Markouts => "MARKOUTS",
            Tab::Reveal => "REVEAL",
            Tab::Replay => "REPLAY",
        }
    }
}

/// Whose flows the markout tab lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    MyTrades,
    /// Every agent flow that traded, whoever was the dealer.
    AllFlows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Bp,
    Eur,
}

/// A debrief and what the player is looking at in it.
pub struct DebriefView {
    pub debrief: Debrief,
    /// Scenario, seed and the time the session stopped.
    pub title: String,
    pub tab: Tab,
    pub source: Source,
    pub unit: Unit,
    /// Selected row of [`Source::MyTrades`] (index in `debrief.lines`).
    pub trade: usize,
    /// Selected row of [`Source::AllFlows`] (index in `debrief.flows`).
    pub flow: Option<usize>,
    pub informed_only: bool,
    /// List the auction interests that never traded too.
    pub untraded_auctions: bool,
    /// Replayed tenor, index in the timeline's pillars.
    pub pillar: usize,
    pub cursor: ReplayCursor,
    pub names: Names,
}

impl DebriefView {
    pub fn new(debrief: Debrief) -> Self {
        let r = &debrief.recording;
        let title = match r.events.first().map(|e| &e.event) {
            Some(Event::SessionStart { scenario_id, seed }) => {
                format!("{scenario_id}  seed {seed}  stopped at {}", r.end_t)
            }
            _ => format!("stopped at {}", r.end_t),
        };
        let start = r.timeline.samples.first().map_or(r.end_t, |s| s.t);
        let ten = Tenor::years(10);
        let pillars = &r.timeline.pillars;
        Self {
            title,
            tab: Tab::Attribution,
            source: Source::MyTrades,
            unit: Unit::Bp,
            trade: 0,
            flow: None,
            informed_only: false,
            untraded_auctions: false,
            pillar: pillars.iter().position(|t| Some(*t) == ten).unwrap_or(0),
            cursor: ReplayCursor::new(start, r.end_t),
            names: Names::default(),
            debrief,
        }
    }

    /// Of the session played.
    pub fn of_session(s: &Session) -> Result<Self, String> {
        let view = Self::new(s.debrief()?);
        Ok(view.told(Names::of_sim(s.sim()), s.who()))
    }

    /// Of a saved journal, with the French fixings it was played with.
    pub fn of_journal(
        path: &Path,
        scenarios_dir: &Path,
        fixings: &Path,
        fr_fixings: &Path,
    ) -> Result<Self, String> {
        let (debrief, names, who) = journal::read(path, scenarios_dir, fixings, fr_fixings)?;
        Ok(Self::new(debrief).told(names, who))
    }

    fn told(mut self, names: Names, who: Option<String>) -> Self {
        self.names = names;
        if let Some(who) = who {
            self.title = format!("{}  {who}", self.title);
        }
        self
    }

    /// One frame, `wall_dt_s` wall seconds after the last one.
    pub fn show(&mut self, ui: &mut Ui, wall_dt_s: f64) {
        let pal = palette(ui);
        // Off its tab the replay waits.
        if self.tab == Tab::Replay {
            self.cursor.advance(wall_dt_s);
        }
        ui.horizontal_wrapped(|ui| {
            for tab in Tab::ALL {
                ui.selectable_value(&mut self.tab, tab, RichText::new(tab.name()).strong());
            }
            ui.separator();
            let pnl = self.debrief.pnl;
            ui.label(
                RichText::new(format!("PnL {} EUR", eur(pnl)))
                    .strong()
                    .color(tables::colour(&pal, pnl)),
            );
            let exit = eur(self.debrief.exit_pnl);
            let others = self.debrief.bond_pnl.or(self.debrief.rate_pnl);
            let (exit, how) = match others {
                Some(_) => (
                    format!("exit PnL {exit} EUR (swaps only)"),
                    "the swaps at the touch, less own impact; the bonds, the fixings and the \
                     rolls are not in it",
                ),
                None => (format!("exit PnL {exit} EUR"), "touch, less own impact"),
            };
            ui.label(RichText::new(exit).color(pal.dim))
                .on_hover_text(how);
            ui.separator();
            ui.label(RichText::new(&self.title).color(pal.dim));
        });
        ui.separator();
        match self.tab {
            Tab::Attribution => tables::attribution(ui, &self.debrief, &self.names),
            Tab::Markouts => markouts::show(ui, self),
            Tab::Reveal => tables::reveal(ui, self),
            Tab::Replay => replay::show(ui, self),
        }
        if self.tab == Tab::Replay && self.cursor.playing() {
            ui.ctx().request_repaint_after(REPAINT);
        }
    }

    /// Plays or pauses the replay, when it is on screen (space bar).
    pub fn toggle(&mut self) {
        if self.tab == Tab::Replay {
            self.cursor.toggle();
        }
    }
}
