//! The named banks of a session: the player's and the dealers'.

use std::cell::Cell;

use infl_agents::belief::{Beliefs, Grid, Line};
use infl_agents::seen::{Ladder, Screen, ScreenLine};
use infl_agents::{Action, FlowMix, Seat, Temperament};
use infl_core::{Bp8, Instrument, Party, Side, SimTime, Tenor};
use infl_market::MarketDataSource;
use infl_risk::{Limits, LimitsConfig, bucket_weights};
use infl_scenario::banks::{Bank, choose};

use infl_venue::OrderBook;

use crate::Sim;

fn seat(b: &Bank) -> Seat {
    let t = &b.temperament;
    Seat {
        code: b.code.clone(),
        bucket_dv01: b.limits.bucket_dv01,
        total_dv01: b.limits.total_dv01,
        temperament: Temperament {
            width: t.width,
            requote_ms: t.requote_s * SimTime::SECOND,
            reaction_ms: t.reaction_s * SimTime::SECOND,
            aggressiveness: t.aggressiveness,
            lean: t.lean,
        },
    }
}

fn flow(b: &Bank) -> FlowMix {
    FlowMix {
        ldi: b.flow.ldi,
        insurer: b.flow.insurer,
        macro_hf: b.flow.macro_hf,
        rv_hf: b.flow.rv_hf,
        corporate: b.flow.corporate,
    }
}

/// The best prices of the first three owners on each side.
fn ladder(book: &OrderBook) -> Ladder {
    let side = |side| {
        let mut owners: Vec<(Party, Bp8)> = Vec::new();
        for _ in 0..3 {
            let next = Cell::new(None);
            let px = book.best_where(side, |owner| {
                let new = owners.iter().all(|o| o.0 != owner);
                if new {
                    next.set(Some(owner));
                }
                new
            });
            owners.extend(next.get().zip(px));
        }
        owners
    };
    Ladder {
        bids: side(Side::Buy),
        offers: side(Side::Sell),
    }
}

impl<S: MarketDataSource> Sim<S> {
    /// The player trades for the bank of that code, with its limits, and the others are the
    /// dealers (off by default). To be called before the session starts.
    pub fn with_banks(mut self, banks: &[Bank], code: &str) -> Result<Self, String> {
        assert!(!self.started, "the session has started");
        let (mine, others) = choose(banks, code).map_err(|e| e.to_string())?;
        self.limits = Limits::new(LimitsConfig {
            bucket_dv01: mine.limits.bucket_dv01,
            total_dv01: mine.limits.total_dv01,
            stop_loss: mine.limits.stop_loss,
            ..LimitsConfig::default()
        });
        let dealers: Vec<_> = others.iter().map(|b| (seat(b), flow(b))).collect();
        let grid = self.grid();
        let (seed, open) = (self.cfg.seed, self.cfg.start);
        self.agents
            .seat_banks(seed, flow(&mine), &dealers, &grid, open);
        self.banks = std::iter::once(mine).chain(others).collect();
        Ok(self)
    }

    /// How instruments map to the buckets of the risk reports.
    fn grid(&self) -> Grid {
        let pillars = self.market.pillars().iter().zip(&self.pv01);
        let line = |(tenor, pv01): (&Tenor, &f64)| Line {
            instr: Instrument::HicpZc(*tenor),
            pv01: *pv01,
            weights: bucket_weights(tenor.n_years()),
        };
        Grid {
            lines: pillars.map(line).collect(),
        }
    }

    /// The traders of the banks act on the screen as it stands, before anyone quotes again.
    pub(crate) fn bank_step(&mut self) {
        let actions = self.bank_actions();
        self.apply_agent_actions(actions);
    }

    fn bank_actions(&mut self) -> Vec<Action> {
        if self.banks.is_empty() {
            return Vec::new();
        }
        let ladders: Vec<Ladder> = self.books.iter().map(ladder).collect();
        let traders: Vec<Party> = self.agents.dealers.iter().map(|d| d.party()).collect();
        let mut actions = Vec::new();
        for me in traders {
            let books = self.market.pillars().iter().zip(&ladders);
            let line = |(tenor, book): (&Tenor, &Ladder)| {
                ScreenLine::of(Instrument::HicpZc(*tenor), book, me)
            };
            let lines: Vec<ScreenLine> = books.map(line).collect();
            let screen = Screen {
                t: self.t,
                lines: &lines,
            };
            actions.extend(self.agents.on_screen(me, &screen));
        }
        actions
    }

    /// What the trader of a bank believes: hidden, for the debrief and the tests only.
    pub fn trader_beliefs(&self, who: Party) -> Option<&Beliefs> {
        self.agents.beliefs(who)
    }

    /// The bank of the player or of a dealer, if banks have names.
    pub fn bank(&self, who: Party) -> Option<&Bank> {
        match who {
            Party::Player => self.banks.first(),
            Party::Dealer(i) if i > 0 => self.banks.get(usize::from(i)),
            _ => None,
        }
    }

    /// Who is who, if banks have names: "you BNP Paribas (BNP), DLR1 ...".
    pub fn bank_legend(&self) -> Option<String> {
        let seats =
            std::iter::once("you".to_owned()).chain((1..).map(|i| Party::Dealer(i).to_string()));
        let banks = self
            .banks
            .iter()
            .map(|b| format!("{} ({})", b.name, b.code));
        let parts: Vec<String> = seats.zip(banks).map(|(s, b)| format!("{s} {b}")).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// Its code.
    pub fn bank_of(&self, who: Party) -> Option<&str> {
        self.bank(who).map(|b| b.code.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Command;
    use infl_data::ReplaySource;
    use std::path::Path;

    /// The shipped day at `t`, with a bid of the player just below the offers of the others and
    /// an offer just above their bids in the 10y: stale, for whoever sees the rest.
    fn session(t: SimTime, side: Side, waits_s: i64) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let dir = root.join("scenarios");
        let fixings = root.join("data/fixings/hicpxt_ea_i15.csv");
        let (_, _, sim) = crate::Inputs::load(&dir, "2026-03-03", &fixings)
            .and_then(|i| i.with_bank(&dir, Some("HLB")))
            .and_then(|i| i.session(Some(42), true))
            .unwrap();
        let mut sim = sim.with_spreads(true);
        sim.run_until(t, false);
        let instr = Instrument::HicpZc(Tenor::years(10).unwrap());
        let i = sim.pillar_of(instr).unwrap();
        let best = |side| sim.books[i].best_against(side, Party::Player).unwrap();
        let px = match side {
            Side::Sell => Bp8(best(Side::Buy).0 + 1),
            Side::Buy => Bp8(best(Side::Sell).0 - 1),
        };
        let post = Command::Post {
            instr,
            side,
            px,
            size_mm: 10,
        };
        sim.command(post).unwrap();
        sim.run_until(t.plus(waits_s * SimTime::SECOND), false);
        sim.take_events();
        sim
    }

    /// What the traders do at the next step, before anything else moves, and how they tilt their prices then.
    fn decisions(sim: &mut Sim<ReplaySource>) -> (Vec<Action>, Vec<[f64; 2]>) {
        sim.t = sim.t.plus(sim.cfg.step_ms);
        let actions = sim.bank_actions();
        let dealers = sim.agents.dealers.iter();
        let n = sim.market.pillars().len();
        let tilts = dealers.flat_map(|d| (0..n).map(|i| d.tilt_bp(i))).collect();
        (actions, tilts)
    }

    /// The latent fair jumps by several bp in every tenor, hidden: at that time they take, lean
    /// and shade exactly as if it had not. The seconds that follow make it public.
    #[test]
    fn a_hidden_move_of_the_fair_changes_no_decision() {
        let (mut takes, mut leans) = (0, 0);
        for t in [SimTime::from_hms(9, 30, 0)] {
            for side in [Side::Buy, Side::Sell] {
                for waits_s in 0..4 {
                    for sign in [1.0, -1.0] {
                        let mut moved = session(t, side, waits_s);
                        let before = moved.market.fair_bp(6);
                        for i in 0..moved.books.len() {
                            moved.market.add_flow(i, sign * 500_000.0);
                        }
                        assert!((moved.market.fair_bp(6) - before).abs() > 2.0);
                        let want = decisions(&mut session(t, side, waits_s));
                        let got = decisions(&mut moved);
                        assert_eq!(got, want, "{t} {side} {waits_s}");
                        let aggress = |a: &&Action| matches!(a, Action::Aggress { .. });
                        takes += got.0.iter().filter(aggress).count();
                        leans += got.1.iter().filter(|t| t[0].abs() > 0.0).count();
                    }
                }
            }
        }
        assert!(
            takes > 0 && leans > 0,
            "{takes} takes, {leans} leans: nothing to compare"
        );
    }
}
