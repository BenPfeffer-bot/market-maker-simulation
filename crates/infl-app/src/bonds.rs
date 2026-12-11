//! The bonds on the desk: the sheet of `infl_pricing::sheet` at the screen's public mids. Read
//! only: nothing here trades or reaches the sim.
//!
//! The swaps are the marks of the IDB (the mid of the others' prices, else the last one, else the
//! opening level). What the drivers explain of their move since the opening is read from public
//! facts with the game's own parameters, as the macro cards do: Brent since the open (100 × log)
//! times its beta, and the flash surprises out so far. The sheet is computed again every
//! [`EVERY_MS`] of sim time. Its levels are synthetic (`bonds.toml`).

use std::path::Path;

use infl_core::{Instrument, SimTime, Tenor};
use infl_curves::{FixingSeries, Seasonality};
use infl_market::{MarketParams, ReadAcross, Shock, print_jump_bp};
use infl_pricing::sheet::{BondMarket, BondSheet, IndexData, SheetInputs};
use infl_scenario::Scenario;

use crate::view::CalendarRow;

/// How often the sheet is computed again, sim ms.
pub const EVERY_MS: i64 = 30 * SimTime::SECOND;
/// Years of fixings of the seasonality, as for the instrument sheets.
const SEASONAL_YEARS: u32 = 10;

/// The public facts the drivers are read from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drivers {
    /// Brent at the open and now.
    pub brent: Option<(f64, f64)>,
    /// Prints out so far, as read in order (`infl_market::ReadAcross`).
    pub surprises: Vec<Shock>,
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
                .map(|shock| print_jump_bp(&p, shock, tau))
                .sum::<f64>()
    }

    /// How far French CPI news has moved the FR–EA swap spread at `tau` years, bp: the FRCPIxT
    /// projection takes it on top of the EA swaps.
    pub fn fr_ea_bp(&self, tau: f64) -> f64 {
        let p = MarketParams::default();
        let prints = self.surprises.iter();
        prints.map(|shock| shock.fr_ea_jump_bp(&p, tau)).sum()
    }

    /// From the calendar of the desk: the surprises of the flash prints out, together.
    pub fn of(brent_open: Option<f64>, brent: Option<f64>, calendar: &[CalendarRow]) -> Self {
        let (p, mut read) = (MarketParams::default(), ReadAcross::default());
        let out = calendar.iter().filter(|c| c.released);
        Self {
            brent: brent_open.zip(brent),
            surprises: out.map(|c| read.take(&p, &c.print)).collect(),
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
    /// Of the scenario in `dir`, if it has bonds, on the HICPxT `fixings` and the FRCPIxT
    /// `french` ones the session trades on. Each index is known by its own rule, as the swaps
    /// on it see it.
    pub fn load(
        dir: &Path,
        scenario: &Scenario,
        fixings: &Path,
        french: &Path,
    ) -> Result<Option<Self>, String> {
        let Some(setup) = infl_scenario::bonds::load(dir).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let read = |path: &Path| -> Result<FixingSeries, String> {
            let csv =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            FixingSeries::from_csv_str(&csv).map_err(|e| e.to_string())
        };
        let data = |fixings: FixingSeries| -> Result<IndexData, String> {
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
            hicpxt: data(read(fixings)?.known_as_of(scenario.date))?,
            frcpixt: data(read(french)?.known_by_m_plus_2(scenario.date))?,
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
            let sheet = self
                .market
                .quote(&swaps, &|tau| drivers.explain_bp(tau), &|tau| {
                    drivers.fr_ea_bp(tau)
                });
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
    use infl_core::{MacroPrint, PrintKind};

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
        assert!(d.fr_ea_bp(10.0).abs() < 1e-15, "no French CPI news");
    }

    /// A French CPI flash 1.5 vs 1.0 moves the FR curve by 70·0.5/τ and the EA one by 0.194 of
    /// it: the FR–EA spread by 0.806·35/10 = 2.821 bp at 10y; the EA explanation takes 0.679.
    #[test]
    fn golden_french_cpi_moves_the_fr_ea_spread() {
        let mut fr = row(PrintKind::FrCpiFlash, 1.5, true);
        fr.print.consensus = 1.0;
        let d = Drivers::of(None, None, &[fr]);
        assert!(
            (d.fr_ea_bp(10.0) - 2.821).abs() < 1e-9,
            "{}",
            d.fr_ea_bp(10.0)
        );
        assert!(
            (d.explain_bp(10.0) - 0.679).abs() < 1e-9,
            "{}",
            d.explain_bp(10.0)
        );
    }
}
