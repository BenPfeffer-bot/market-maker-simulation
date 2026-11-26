//! The bonds on the desk: the sheet of `infl_pricing::sheet` at the screen's public mids. Read
//! only: nothing here trades or reaches the sim.
//!
//! The swaps are the marks of the IDB (the mid of the others' prices, else the last one, else the
//! opening level). What the drivers explain of their move since the opening is read from public
//! facts with the game's own parameters, as the macro cards do: Brent since the open (100 × log)
//! times its beta, and the flash surprises out so far. The sheet is computed again every
//! [`EVERY_MS`] of sim time. Its levels are synthetic (`bonds.toml`).

use std::path::Path;

use infl_core::{Instrument, PrintKind, SimTime, Tenor};
use infl_curves::{FixingSeries, Seasonality};
use infl_market::MarketParams;
use infl_pricing::sheet::{BondMarket, BondSheet, IndexData, SheetInputs};
use infl_scenario::Scenario;

use crate::view::CalendarRow;

/// How often the sheet is computed again, sim ms.
pub const EVERY_MS: i64 = 30 * SimTime::SECOND;
/// Years of fixings of the seasonality, as for the instrument sheets.
const SEASONAL_YEARS: u32 = 10;
/// The French index, beside the euro area's.
pub const FRCPIXT: &str = "frcpixt_fr_i15.csv";

/// The public facts the drivers are read from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drivers {
    /// Brent at the open and now.
    pub brent: Option<(f64, f64)>,
    /// Surprises out so far, pp: headline, core.
    pub surprises: Vec<(f64, f64)>,
}

impl Drivers {
    /// What they explain of the move of the `tau`-year swap, bp.
    pub fn explain_bp(&self, tau: f64) -> f64 {
        let p = MarketParams::default();
        let brent = self
            .brent
            .filter(|(open, now)| *open > 0.0 && *now > 0.0)
            .map_or(0.0, |(open, now)| {
                100.0 * (now / open).ln() * p.brent_beta(tau)
            });
        let prints = self.surprises.iter();
        brent
            + prints
                .map(|(h, c)| p.flash_jump_bp(tau, *h, *c))
                .sum::<f64>()
    }

    /// From the calendar of the desk: the surprises of the flash prints out, together.
    pub fn of(brent_open: Option<f64>, brent: Option<f64>, calendar: &[CalendarRow]) -> Self {
        let out = calendar.iter().filter(|c| c.released);
        let surprise = |c: &CalendarRow| match c.print.kind {
            PrintKind::HicpFlashHeadline => (c.print.surprise(), 0.0),
            PrintKind::HicpFlashCore => (0.0, c.print.surprise()),
        };
        Self {
            brent: brent_open.zip(brent),
            surprises: out.map(surprise).collect(),
        }
    }
}

/// The bonds of a session.
#[derive(Clone, Debug)]
pub struct DeskBonds {
    market: BondMarket,
    pillars: Vec<Tenor>,
    sheet: Option<(SimTime, BondSheet)>,
}

impl DeskBonds {
    /// Of the scenario in `dir`, if it has bonds; the French fixings sit beside `fixings`.
    pub fn load(dir: &Path, scenario: &Scenario, fixings: &Path) -> Result<Option<Self>, String> {
        let Some(setup) = infl_scenario::bonds::load(dir).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let french = fixings.with_file_name(FRCPIXT);
        let data = |path: &Path| -> Result<IndexData, String> {
            let csv =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let all = FixingSeries::from_csv_str(&csv).map_err(|e| e.to_string())?;
            let fixings = all.known_as_of(scenario.date);
            let (last, _) = fixings.last().ok_or("no fixing")?;
            let seasonality =
                Seasonality::estimate(&fixings, last, SEASONAL_YEARS).map_err(|e| e.to_string())?;
            Ok(IndexData {
                fixings,
                seasonality,
            })
        };
        let inputs = SheetInputs {
            trade_date: scenario.date,
            discount: scenario.discount_open.clone(),
            swaps: scenario.inflation_open.clone(),
            hicpxt: data(fixings)?,
            frcpixt: data(&french)?,
        };
        let market = BondMarket::new(setup, inputs).map_err(|e| e.to_string())?;
        let pillars = scenario.inflation_open.iter().map(|(t, _)| *t).collect();
        Ok(Some(Self {
            market,
            pillars,
            sheet: None,
        }))
    }

    /// The sheet at `now`, at the marks given in bp, computed again if it is older than
    /// [`EVERY_MS`].
    pub fn sheet(
        &mut self,
        now: SimTime,
        mark_bp: impl Fn(Instrument) -> f64,
        drivers: &Drivers,
    ) -> Option<&BondSheet> {
        let fresh = self
            .sheet
            .as_ref()
            .is_some_and(|(t, _)| now.0 - t.0 < EVERY_MS && *t <= now);
        if !fresh {
            let swaps: Vec<(Tenor, f64)> = self
                .pillars
                .iter()
                .map(|t| (*t, mark_bp(Instrument::HicpZc(*t)) / 1e4))
                .collect();
            let sheet = self.market.quote(&swaps, &|tau| drivers.explain_bp(tau));
            self.sheet = sheet.ok().map(|s| (now, s));
        }
        self.sheet.as_ref().map(|(_, s)| s)
    }

    /// The sheet at the opening.
    pub fn open(&self) -> Option<BondSheet> {
        self.market.open().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::MacroPrint;

    fn row(kind: PrintKind, actual: f64, released: bool) -> CalendarRow {
        CalendarRow {
            t: SimTime::from_hms(11, 0, 0),
            print: MacroPrint {
                id: "x".into(),
                kind,
                actual,
                consensus: 1.7,
                prior: 1.8,
            },
            released,
        }
    }

    /// Brent from 80 to 84 is 100 × ln(1.05) = 4.879 log-per-cent; a headline 0.2 pp above, a
    /// core 0.1 below; what is not out does not count.
    #[test]
    fn golden_what_the_drivers_explain() {
        let p = MarketParams::default();
        let calendar = [
            row(PrintKind::HicpFlashHeadline, 1.9, true),
            row(PrintKind::HicpFlashCore, 1.6, true),
            row(PrintKind::HicpFlashHeadline, 3.0, false),
        ];
        let d = Drivers::of(Some(80.0), Some(84.0), &calendar);
        for tau in [2.0, 10.0, 30.0] {
            let want = 100.0 * 1.05_f64.ln() * p.brent_beta(tau)
                + p.flash_jump_bp(tau, 0.2, 0.0)
                + p.flash_jump_bp(tau, 0.0, -0.1);
            assert!((d.explain_bp(tau) - want).abs() < 1e-9, "{tau}");
        }
        assert!((100.0 * 1.05_f64.ln() - 4.879).abs() < 1e-3);
        assert!(Drivers::default().explain_bp(10.0).abs() < 1e-12);
        let none = Drivers::of(None, Some(84.0), &[]);
        assert!(none.explain_bp(10.0).abs() < 1e-12);
    }
}
