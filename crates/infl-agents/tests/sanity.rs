//! Agent sanity (PLAN.md section 10) that needs no session: what a client decides, whatever
//! the market it is shown. The rest is in `infl-sim/tests/agent_sanity.rs`.

use infl_agents::{Action, Agents, Archetype, KnownPrint, MarketView};
use infl_core::{Side, SimTime, Tenor};

const YEARS: [u32; 12] = [1, 2, 3, 4, 5, 7, 10, 12, 15, 20, 25, 30];
/// Long enough a step for every arrival rate to be certain.
const DT_MS: i64 = 8 * 3_600_000;

/// The model has no rebalancing at all (`client.rs`: "scheduled liability hedge" or "adding
/// on the dip"), so the LDI has no reason to sell: it must never do so, by RFQ or on the IDB.
#[test]
fn the_ldi_never_sells_inflation() {
    let pillars: Vec<Tenor> = YEARS.iter().map(|y| Tenor::years(*y).unwrap()).collect();
    let open = [210.0; 12];
    let best = [(None, None); 12];
    let pv01 = [500.0; 12];
    let mut orders = 0;
    for seed in 1..=50 {
        for surprise in [-0.5, 0.5] {
            let prints = [KnownPrint::flash(SimTime::from_hms(11, 0, 0), surprise)];
            let releases = [(SimTime::from_hms(11, 0, 0), infl_core::Window::FLASH)];
            for move_bp in [-60.0, -5.0, 0.0, 5.0, 60.0] {
                let mut agents =
                    Agents::default_population(seed, pillars.len(), &releases, &prints);
                let fair = open.map(|bp| bp + move_bp);
                // Brent falls or rises through the day, the print in the middle of it.
                for (hour, minute) in [(8, 0), (10, 30), (10, 59), (11, 5), (15, 0), (18, 0)] {
                    for brent in [60.0, 90.0] {
                        let view = MarketView {
                            t: SimTime::from_hms(hour, minute, 0),
                            pillars: &pillars,
                            fair_bp: &fair,
                            open_bp: &open,
                            best: &best,
                            pv01: &pv01,
                            brent: Some(brent),
                            auction: None,
                            spreads: &[],
                        };
                        let mut out = Vec::new();
                        for c in &mut agents.clients {
                            if c.archetype == Archetype::Ldi {
                                c.on_step(&view, DT_MS, &mut out);
                            }
                        }
                        for a in &out {
                            let side = match a {
                                Action::OpenRfq { side, .. } | Action::Aggress { side, .. } => {
                                    *side
                                }
                                Action::Intent { .. } => continue,
                                other => panic!("the LDI does not {other:?}"),
                            };
                            orders += 1;
                            assert_eq!(side, Side::Buy, "seed {seed} {move_bp:+} bp: {a:?}");
                        }
                    }
                }
            }
        }
    }
    // Two LDI clients, every step: 50 seeds × 2 surprises × 5 moves × 12 steps × 2.
    assert_eq!(orders, 12_000);
}
