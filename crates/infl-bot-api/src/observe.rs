//! What a bot sees, version 1.
//!
//! Prices are [`Bp8`] (eighths of a bp) as on the screens, rates and levels in bp, sizes in EUR
//! mm, risk in EUR/bp, PnL in EUR. Trades are the ones since the last observation.
//!
//! No field derives from the latent fair or from a dealer's view of it:
//! - `mark_bp` is the IDB mid of the others' quotes, else the last two-sided one at the end of a
//!   step, else the scenario's opening level (public) (`Sim::mark_bp`);
//! - `pnl` is the trades' prices against those marks, with the PV01 of the opening curves;
//! - `exit_pnl`, and so the reward, is the same at the others' touch (the last one if there is
//!   none, half a typical width off the mark before any), less the impact of closing the whole
//!   book by the impact parameters, which are constants (`Sim::player_exit_pnl`);
//! - `fills` leave out the fair that the trade records hold for the debrief.

use infl_core::{
    Bp8, DriverId, Event, EventRecord, Instrument, MacroPrint, Party, Side, SimTime, SpreadId,
};
use infl_data::ReplaySource;
use infl_sim::Sim;

/// Version of [`Observation`].
pub const OBSERVATION_VERSION: u32 = 1;

/// The desk at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    pub version: u32,
    pub t: SimTime,
    pub end: SimTime,
    /// By tenor.
    pub instruments: Vec<InstrumentObs>,
    /// The listed spreads, none if they are off.
    pub spreads: Vec<SpreadObs>,
    /// The RFQs still open to it.
    pub rfqs: Vec<RfqObs>,
    /// Its own resting orders, outright then spreads.
    pub orders: Vec<OrderObs>,
    /// The open auction, by instrument; empty if there is none.
    pub auction: Vec<AuctionObs>,
    pub risk: RiskObs,
    /// Last seen, USD/bbl.
    pub brent: Option<f64>,
    /// The releases out so far.
    pub prints: Vec<MacroPrint>,
    /// Trades of others, without names.
    pub tape: Vec<TapeObs>,
    /// Its own trades.
    pub fills: Vec<FillObs>,
    /// Why some of its last commands were refused.
    pub refused: Vec<String>,
}

/// An outright screen: best (price, size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InstrumentObs {
    pub instr: Instrument,
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
    /// What its book is marked at.
    pub mark_bp: f64,
    pub position_mm: i64,
}

/// A spread screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpreadObs {
    pub spread: SpreadId,
    pub bid: Option<(Bp8, i64)>,
    pub offer: Option<(Bp8, i64)>,
}

/// A client asking.
#[derive(Clone, Debug, PartialEq)]
pub struct RfqObs {
    pub rfq_id: u64,
    /// The kind of client.
    pub client: String,
    pub instr: Instrument,
    pub client_side: Side,
    pub size_mm: i64,
    pub ms_left: i64,
    /// Others asked.
    pub rivals: usize,
    /// Its own quote.
    pub quoted: Option<Bp8>,
}

/// What an order is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Outright(Instrument),
    Spread(SpreadId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrderObs {
    pub order_id: u64,
    pub what: What,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AuctionObs {
    pub instr: Instrument,
    pub frozen_mid: Bp8,
    pub flashing: bool,
    pub own: Option<(Side, i64)>,
    pub ms_left: i64,
}

/// Its risk against its limits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiskObs {
    /// 2y, 5y, 10y, 15y, 20y, 30y.
    pub bucket_dv01: [f64; 6],
    /// Share of the limit.
    pub bucket_usage: [f64; 6],
    pub total_dv01: f64,
    pub total_usage: f64,
    /// Official, at the mid.
    pub pnl: f64,
    pub exit_pnl: f64,
    /// Share of the stop-loss.
    pub stop_usage: f64,
    /// Reduce-only for the day.
    pub stopped_out: bool,
}

/// A trade of others. No side in an auction, nor of the volume of a work-up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TapeObs {
    pub what: What,
    pub side: Option<Side>,
    pub px: Bp8,
    pub size_mm: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillObs {
    pub instr: Instrument,
    pub side: Side,
    pub px: Bp8,
    pub size_mm: i64,
}

/// What was seen since the start, to which a screen does not go back.
#[derive(Clone, Debug, Default)]
pub(crate) struct Seen {
    brent: Option<f64>,
    prints: Vec<MacroPrint>,
    trades: usize,
    /// Volume of others in each open work-up, told at its end.
    worked: std::collections::BTreeMap<u64, i64>,
}

impl Seen {
    /// The one line of a work-up on the tape.
    fn worked_up(&mut self, event: &Event) -> Option<TapeObs> {
        let me = Party::Player;
        match event {
            Event::WorkupTrade {
                workup_id,
                buyer,
                seller,
                size_mm,
                ..
            } if *buyer != me && *seller != me => {
                *self.worked.entry(*workup_id).or_default() += size_mm;
                None
            }
            Event::WorkupEnd {
                workup_id,
                instr,
                px,
                ..
            } => Some(TapeObs {
                what: What::Outright(*instr),
                side: None,
                px: *px,
                size_mm: self.worked.remove(workup_id)?,
            }),
            _ => None,
        }
    }

    pub fn observe(
        &mut self,
        sim: &Sim<ReplaySource>,
        events: &[EventRecord],
        refused: Vec<String>,
    ) -> Observation {
        let mut tape = Vec::new();
        for r in events {
            match &r.event {
                Event::DriverTick {
                    driver: DriverId::Brent,
                    value,
                } => self.brent = Some(*value),
                Event::MacroRelease(p) => self.prints.push(p.clone()),
                event => tape.extend(on_tape(event).or_else(|| self.worked_up(event))),
            }
        }
        let book = sim.player_book();
        let fills = book.trades()[self.trades..].iter().map(|t| FillObs {
            instr: t.instr,
            side: t.side,
            px: t.px,
            size_mm: t.size_mm,
        });
        let fills: Vec<FillObs> = fills.collect();
        self.trades = book.trades().len();
        Observation {
            version: OBSERVATION_VERSION,
            t: sim.time(),
            end: sim.config().end,
            instruments: instruments(sim),
            spreads: spreads(sim),
            rfqs: rfqs(sim),
            orders: orders(sim),
            auction: auction(sim),
            risk: risk(sim),
            brent: self.brent,
            prints: self.prints.clone(),
            tape,
            fills,
            refused,
        }
    }
}

fn on_tape(event: &Event) -> Option<TapeObs> {
    let me = Party::Player;
    match event {
        Event::IdbTrade {
            instr,
            aggressor,
            aggressor_side,
            passive,
            px,
            size_mm,
            ..
        } if *aggressor != me && *passive != me => Some(TapeObs {
            what: What::Outright(*instr),
            side: Some(*aggressor_side),
            px: *px,
            size_mm: *size_mm,
        }),
        Event::SpreadTrade {
            spread,
            aggressor,
            aggressor_side,
            passive,
            px,
            size_mm,
            ..
        } if *aggressor != me && *passive != me => Some(TapeObs {
            what: What::Spread(*spread),
            side: Some(*aggressor_side),
            px: *px,
            size_mm: *size_mm,
        }),
        Event::AuctionTrade {
            instr,
            buyer,
            seller,
            px,
            size_mm,
            ..
        } if *buyer != me && *seller != me => Some(TapeObs {
            what: What::Outright(*instr),
            side: None,
            px: *px,
            size_mm: *size_mm,
        }),
        _ => None,
    }
}

fn instruments(sim: &Sim<ReplaySource>) -> Vec<InstrumentObs> {
    let line = |(i, tenor): (usize, &infl_core::Tenor)| {
        let instr = Instrument::HicpZc(*tenor);
        let book = sim.order_book(i);
        InstrumentObs {
            instr,
            bid: book.best(Side::Buy),
            offer: book.best(Side::Sell),
            mark_bp: sim.mark_bp(instr),
            position_mm: sim.player_book().position(instr),
        }
    };
    sim.pillars().iter().enumerate().map(line).collect()
}

fn spreads(sim: &Sim<ReplaySource>) -> Vec<SpreadObs> {
    let line = |spread| {
        let book = sim.spread_book(spread);
        SpreadObs {
            spread,
            bid: book.and_then(|b| b.best(Side::Buy)),
            offer: book.and_then(|b| b.best(Side::Sell)),
        }
    };
    sim.spreads().into_iter().map(line).collect()
}

fn rfqs(sim: &Sim<ReplaySource>) -> Vec<RfqObs> {
    let line = |r: &infl_sim::Rfq| RfqObs {
        rfq_id: r.id,
        client: sim.client_label(r.client),
        instr: r.instr,
        client_side: r.client_side,
        size_mm: r.size_mm,
        ms_left: r.deadline.0 - sim.time().0,
        rivals: r.panel.len() - 1,
        quoted: r.quotes.get(&Party::Player).map(|q| q.0),
    };
    sim.player_rfqs().into_iter().map(line).collect()
}

fn orders(sim: &Sim<ReplaySource>) -> Vec<OrderObs> {
    let outrights = sim.player_orders().into_iter();
    let outrights = outrights.map(|(i, o)| (What::Outright(i), o));
    let spreads = sim.player_spread_orders().into_iter();
    let spreads = spreads.map(|(s, o)| (What::Spread(s), o));
    outrights
        .chain(spreads)
        .map(|(what, o)| OrderObs {
            order_id: o.id,
            what,
            side: o.side,
            px: o.px,
            size_mm: o.size_mm,
        })
        .collect()
}

fn auction(sim: &Sim<ReplaySource>) -> Vec<AuctionObs> {
    let Some(a) = sim.auction() else {
        return Vec::new();
    };
    let ms_left = a.closes_at.0 - sim.time().0;
    let line = |l: infl_sim::AuctionLine| AuctionObs {
        instr: l.instr,
        frozen_mid: l.mid,
        flashing: l.flashing,
        own: l.own,
        ms_left,
    };
    a.lines.into_iter().map(line).collect()
}

fn risk(sim: &Sim<ReplaySource>) -> RiskObs {
    let limits = &sim.limits().cfg;
    let bucket_dv01 = sim.player_book().dv01_buckets();
    let total_dv01 = sim.player_book().total_dv01();
    let pnl = sim.player_pnl();
    RiskObs {
        bucket_dv01,
        bucket_usage: bucket_dv01.map(|d| d.abs() / limits.bucket_dv01),
        total_dv01,
        total_usage: total_dv01.abs() / limits.total_dv01,
        pnl,
        exit_pnl: sim.player_exit_pnl(),
        stop_usage: (-pnl).max(0.0) / limits.stop_loss,
        stopped_out: sim.limits().stopped_out(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_agents::{Agents, Dealer};
    use infl_core::Command;
    use infl_curves::FixingSeries;
    use infl_data::ReplayParams;
    use infl_market::{MarketEngine, MarketParams};
    use infl_risk::{Book, HeadOfDesk, LimitsConfig, Pv01Table};
    use infl_scenario::Scenario;
    use infl_sim::SimConfig;
    use std::path::Path;

    /// The shipped day with that market noise and nobody else: same drivers and prints, another
    /// latent fair.
    fn alone(noise_seed: u64) -> Sim<ReplaySource> {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let s = Scenario::load(&root.join("scenarios/2026-03-03")).unwrap();
        let csv = std::fs::read_to_string(root.join("data/fixings/hicpxt_ea_i15.csv")).unwrap();
        let fx = FixingSeries::from_csv_str(&csv).unwrap();
        let pv01 = Pv01Table::from_curves(s.date, &s.inflation_open, &s.discount_open, &fx, 10);
        let cfg = SimConfig {
            scenario_id: s.id.clone(),
            seed: 1,
            start: s.session_start,
            end: s.session_end,
            step_ms: s.step_ms,
            snapshot_every_ms: s.snapshot_every_ms,
            auctions: true,
            spreads: true,
            brokers: false,
            quotes: false,
            flies: false,
        };
        let params = MarketParams::default();
        Sim::new(
            cfg,
            MarketEngine::new(params, &s.inflation_open, s.session_start, noise_seed),
            ReplaySource::new(&s, 1, ReplayParams::for_scenario(&s)),
            Agents {
                dealers: Vec::<Dealer>::new(),
                clients: Vec::new(),
            },
            Book::new(pv01.unwrap()),
            LimitsConfig::default(),
            HeadOfDesk::new(Vec::new()),
        )
    }

    /// Two days whose public side is the same (the drivers, the prints, the player's own orders
    /// on an empty screen) and whose latent fairs differ: the same observations, through the
    /// flash and to the close.
    fn worked(buyer: Party, seller: Party, trade_id: u64, size_mm: i64) -> Event {
        Event::WorkupTrade {
            workup_id: 3,
            trade_id,
            instr: ten(),
            buyer,
            seller,
            px: Bp8(1600),
            size_mm,
        }
    }

    fn worked_up(volume_mm: i64) -> Event {
        Event::WorkupEnd {
            workup_id: 3,
            broker: infl_core::BrokerId(1),
            instr: ten(),
            px: Bp8(1600),
            volume_mm,
            why: infl_core::WorkupOver::NobodyLeft,
        }
    }

    fn ten() -> Instrument {
        Instrument::HicpZc(infl_core::Tenor::years(10).unwrap())
    }

    /// One line at the end, as on the desk: the volume of the others, without names or sides.
    #[test]
    fn a_work_up_of_others_is_one_line_of_the_tape() {
        let mut sim = alone(1);
        sim.run_until(sim.config().start, false);
        let mut seen = Seen::default();
        let mut tape = |events: &[Event]| {
            let records: Vec<EventRecord> = events
                .iter()
                .map(|event| EventRecord {
                    seq: 0,
                    t: sim.time(),
                    event: event.clone(),
                })
                .collect();
            seen.observe(&sim, &records, Vec::new()).tape
        };
        let (me, a, b) = (Party::Player, Party::Dealer(1), Party::Dealer(2));
        // Over two observations.
        let first = [worked(a, b, 11, 25), worked(me, a, 12, 10)];
        assert!(tape(&first).is_empty());
        let line = |size_mm| TapeObs {
            what: What::Outright(ten()),
            side: None,
            px: Bp8(1600),
            size_mm,
        };
        assert_eq!(tape(&[worked(b, me, 13, 5), worked_up(40)]), [line(25)]);
        assert_eq!(tape(&[worked_up(0)]), []);
        assert_eq!(tape(&[worked(me, a, 14, 5), worked_up(5)]), []);
    }

    #[test]
    fn the_latent_fair_changes_no_observation() {
        let observe = |noise_seed: u64| {
            let mut sim = alone(noise_seed);
            let mut seen = Seen::default();
            let start = sim.config().start;
            sim.run_until(start, false);
            let ten = sim.pillars()[6];
            for (side, px) in [(Side::Buy, 1_650), (Side::Sell, 1_700)] {
                let post = Command::Post {
                    instr: Instrument::HicpZc(ten),
                    side,
                    px: Bp8(px),
                    size_mm: 10,
                };
                sim.command(post).unwrap();
            }
            let mut all = Vec::new();
            let mut fairs = Vec::new();
            while !sim.is_over() {
                let next = sim.time().plus(5 * SimTime::MINUTE);
                sim.run_until(next, false);
                let events = sim.take_events();
                all.push(seen.observe(&sim, &events, Vec::new()));
                fairs.push(sim.market().fair_bp(6));
            }
            (all, fairs)
        };
        let (a, b) = (observe(1), observe(2));
        let apart = a.1.iter().zip(&b.1).map(|(x, y)| (x - y).abs());
        assert!(apart.fold(0.0, f64::max) > 1.0, "the fairs differ");
        assert_eq!(a.0, b.0);
        let last = a.0.last().unwrap();
        assert!(last.orders.len() == 2 && !last.prints.is_empty() && last.brent.is_some());
    }
}
