//! A scripted player, judged against the naive trader (see `exploits.rs`).

use infl_core::{Bp8, Command, Instrument, Side, SimTime, SpreadId, Tenor};
use infl_data::ReplaySource;
use infl_sim::Sim;

/// Above the naive trader, EUR: 2% of the stop-loss (placeholder).
pub const SLACK_EUR: f64 = 10_000.0;

pub fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

pub fn at(h: i64, m: i64, s: i64) -> SimTime {
    SimTime::from_hms(h, m, s)
}

/// A player and the same day without flow; in a quote-driven market, which has no path but what
/// its parties make of it, the same day without that player.
pub struct Bot {
    pub seed: u64,
    pub sim: Sim<ReplaySource>,
    pub no_flow: Sim<ReplaySource>,
    /// PnL of the naive trader's trades, marked later: (signed EUR/bp, pillar, fair).
    naive: Vec<(f64, usize, f64)>,
}

impl Bot {
    pub fn new(seed: u64) -> Self {
        Self::make(seed, |sim| sim)
    }

    fn make(seed: u64, with: impl Fn(Sim<ReplaySource>) -> Sim<ReplaySource>) -> Self {
        let mut bot = Self::on(seed, with(super::session(seed, true)));
        if super::with_quotes() {
            bot.no_flow = with(super::session(seed, true));
        }
        bot
    }

    /// Level of the reference day at a pillar: its latent fair, or its composite.
    fn reference_bp(&self, i: usize) -> f64 {
        match self.no_flow.composite_bp() {
            // At the close, the official mark of that day.
            Some(_) => {
                let tenor = self.no_flow.pillars()[i];
                self.no_flow.mark_bp(Instrument::HicpZc(tenor))
            }
            None => self.no_flow.market().fair_bp(i),
        }
    }

    /// The same day with the broker's spreads.
    pub fn with_spreads(seed: u64) -> Self {
        Self::make(seed, |sim| sim.with_spreads(true))
    }

    /// The same day with prices given to brokers.
    pub fn with_brokers(seed: u64) -> Self {
        Self::make(seed, |sim| sim.with_brokers(true))
    }

    /// With spreads and brokers.
    pub fn with_spreads_and_brokers(seed: u64) -> Self {
        Self::make(seed, |sim| sim.with_spreads(true).with_brokers(true))
    }

    /// The session `make` builds; when quotes make the market, judged against another one it builds,
    /// without the player.
    pub fn of(seed: u64, make: impl Fn(u64) -> Sim<ReplaySource>) -> Self {
        let mut bot = Self::on(seed, make(seed));
        if super::with_quotes() {
            bot.no_flow = make(seed);
        }
        bot
    }

    pub fn on(seed: u64, sim: Sim<ReplaySource>) -> Self {
        Self {
            seed,
            sim,
            no_flow: super::no_flow_session(seed),
            naive: Vec::new(),
        }
    }

    /// Adds the trades done since the last call to the naive trader's.
    pub fn shadow(&mut self) {
        for t in &self.sim.player_book().trades()[self.naive.len()..] {
            let i = self.sim.pillar_of(t.instr).unwrap();
            let dv01 = t.side.sign() as f64
                * t.size_mm as f64
                * self.sim.player_book().pv01_table().get(t.instr.tenor());
            self.naive.push((dv01, i, self.reference_bp(i)));
        }
    }

    pub fn until(&mut self, t: SimTime) {
        while self.sim.time() < t && !self.sim.is_over() {
            let next = self.sim.time().plus(SimTime::SECOND);
            self.sim.run_until(next, false);
            self.no_flow.run_until(next, false);
            self.shadow();
        }
    }

    pub fn wait(&mut self, s: i64) {
        self.until(self.sim.time().plus(s * SimTime::SECOND));
    }

    /// The error, if refused, is the player's problem.
    pub fn send(&mut self, cmd: Command) -> Result<(), String> {
        let r = self.sim.command(cmd);
        self.shadow();
        r
    }

    pub fn aggress(&mut self, years: u32, side: Side, size_mm: i64) {
        let _ = self.send(Command::Aggress {
            instr: zc(years),
            side,
            size_mm,
        });
    }

    pub fn lift(&mut self, years: u32, size_mm: i64) {
        self.aggress(years, Side::Buy, size_mm);
    }

    /// Trades a spread at its best price; whether it did.
    pub fn spread(&mut self, spread: &str, side: Side, size_mm: i64) -> bool {
        let cmd = Command::AggressSpread {
            spread: spread.parse().unwrap(),
            side,
            size_mm,
        };
        self.send(cmd).is_ok()
    }

    pub fn post_spread(&mut self, spread: &str, side: Side, px: Bp8, size_mm: i64) {
        let _ = self.send(Command::PostSpread {
            spread: spread.parse().unwrap(),
            side,
            px,
            size_mm,
        });
    }

    /// Trades the short leg of a spread as its side does, DV01-neutral with `mm` of the long
    /// leg on the other side; and the long leg.
    pub fn legs(&mut self, spread: &str, side: Side, mm: i64) {
        let s: SpreadId = spread.parse().unwrap();
        let pv01 = |t| self.sim.player_book().pv01_table().get(t);
        let short_mm = infl_core::spread_legs(mm, pv01(s.short()), pv01(s.long()));
        self.aggress(s.long().n_years(), side, mm);
        self.aggress(s.short().n_years(), side.opposite(), short_mm);
    }

    pub fn position(&self, years: u32) -> i64 {
        self.sim.player_book().position(zc(years))
    }

    /// Crosses the spread every 10 s until flat, for at most `tries`.
    pub fn flatten(&mut self, tries: usize) {
        for _ in 0..tries {
            let open = self.sim.player_book().positions();
            if open.is_empty() {
                return;
            }
            for (instr, mm) in open {
                let side = if mm > 0 { Side::Sell } else { Side::Buy };
                self.aggress(instr.tenor().n_years(), side, mm.abs());
            }
            self.wait(10);
        }
    }

    pub fn naive_pnl(&self) -> f64 {
        self.naive
            .iter()
            .map(|(dv01, i, fair)| dv01 * (self.reference_bp(*i) - fair))
            .sum()
    }

    /// Exit PnL above the naive trader's PnL.
    pub fn exit_above(&self) -> f64 {
        self.sim.player_exit_pnl() - self.naive_pnl()
    }

    /// PnL, and what it is worth above the naive trader's.
    pub fn result(&self) -> (f64, f64) {
        let pnl = self.sim.player_pnl();
        (pnl, pnl - self.naive_pnl())
    }
}
