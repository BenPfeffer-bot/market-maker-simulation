//! The named banks of a session: the player's and the dealers'.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use infl_agents::belief::{Beliefs, Grid, Line};
use infl_agents::policy::{Knobs, Mlp, Policy};
use infl_agents::seen::{Ladder, Screen, ScreenLine};
use infl_agents::{Action, FlowMix, Seat, Temperament};
use infl_core::{Bp8, Instrument, Party, Side, SimTime, Tenor};
use infl_market::MarketDataSource;
use infl_risk::{Book, Limits, LimitsConfig, bucket_weights};
use infl_scenario::banks::{Bank, choose, read_policy};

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

/// The texts of the policy files `banks` name, by path under `scenarios_dir`, each checked to
/// read as a policy. A missing or malformed file is an error naming the bank and the path.
pub fn read_policies(
    scenarios_dir: &Path,
    banks: &[Bank],
) -> Result<BTreeMap<String, String>, String> {
    let mut texts = BTreeMap::new();
    for b in banks {
        let Some(path) = &b.policy else { continue };
        if !texts.contains_key(path) {
            let text = read_policy(scenarios_dir, path)
                .map_err(|e| format!("{}: policy {path}: {e}", b.code))?;
            Mlp::from_toml(&text).map_err(|e| format!("{}: policy {path}: {e}", b.code))?;
            texts.insert(path.clone(), text);
        }
    }
    Ok(texts)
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
        let pv01 = self.book.pv01_table().clone();
        let n = u8::try_from(dealers.len()).map_err(|e| e.to_string())?;
        self.bank_books = (1..=n)
            .map(|i| (Party::Dealer(i), Book::new(pv01.clone())))
            .collect();
        Ok(self)
    }

    /// With `on`, the traders of the banks may run a policy instead of their temperament: the
    /// one their entry in `banks.toml` names ([`Sim::with_policy_texts`]) or one given by
    /// [`Sim::set_policy`]. Off (the default), they run their temperament and nothing changes.
    /// The journal header says which (`policies`). To be called before the session starts.
    pub fn with_policies(mut self, on: bool) -> Self {
        assert!(!self.started, "the session has started");
        self.policies = on;
        self
    }

    /// Whether the traders of the banks may run policies.
    pub fn policies(&self) -> bool {
        self.policies
    }

    /// The trader of the bank of that code (a dealer's, in any case) runs `policy`. Policies must
    /// be on, and the session not started.
    pub fn set_policy(&mut self, code: &str, policy: Box<dyn Policy>) -> Result<(), String> {
        if self.started {
            return Err("the session has started".into());
        }
        if !self.policies {
            return Err("policies are off: `with_policies(true)` first".into());
        }
        let seat = self
            .banks
            .iter()
            .position(|b| b.code.eq_ignore_ascii_case(code));
        let who = match seat {
            None => return Err(format!("no bank `{code}` in this session")),
            Some(0) => return Err(format!("`{code}` is the player's bank: it has no trader")),
            Some(i) => Party::Dealer(u8::try_from(i).map_err(|e| e.to_string())?),
        };
        if self.agents.set_policy(who, Arc::from(policy)) {
            Ok(())
        } else {
            Err(format!("`{code}` has no trader"))
        }
    }

    /// The dealers' banks whose entry names a policy file: (code, path under the scenarios
    /// directory), in seat order.
    pub fn policy_paths(&self) -> Vec<(String, String)> {
        let dealers = self.banks.iter().skip(1);
        let named = dealers.filter_map(|b| b.policy.clone().map(|p| (b.code.clone(), p)));
        named.collect()
    }

    /// With policies on, each dealer's bank that names a policy file runs it, from `texts` (by
    /// path, see [`read_policies`]); off, nothing. To be called after the banks are seated.
    pub fn with_policy_texts(mut self, texts: &BTreeMap<String, String>) -> Result<Self, String> {
        if !self.policies {
            return Ok(self);
        }
        for (code, path) in self.policy_paths() {
            let text = texts
                .get(&path)
                .ok_or_else(|| format!("{code}: policy {path} was not read"))?;
            let mlp = Mlp::from_toml(text).map_err(|e| format!("{code}: policy {path}: {e}"))?;
            self.set_policy(&code, Box::new(mlp))?;
        }
        Ok(self)
    }

    /// [`Sim::with_policy_texts`], reading the files under `scenarios_dir`. Reads nothing with
    /// policies off.
    pub fn load_policies(self, scenarios_dir: &Path) -> Result<Self, String> {
        if !self.policies {
            return Ok(self);
        }
        let texts = read_policies(scenarios_dir, &self.banks)?;
        self.with_policy_texts(&texts)
    }

    /// The dealer that trades for the bank of that code, and its book.
    fn bank_book(&self, code: &str) -> Option<(Party, &Book)> {
        let i = self
            .banks
            .iter()
            .position(|b| b.code.eq_ignore_ascii_case(code))?;
        let who = Party::Dealer(u8::try_from(i).ok()?);
        self.bank_books.get(&who).map(|book| (who, book))
    }

    /// The book of the bank of that code, every trade of its trader: hidden, for the trainer and
    /// the debrief. None for the player's bank (see [`Sim::player_book`]) or an unknown code.
    pub fn bank_book_of(&self, code: &str) -> Option<&Book> {
        self.bank_book(code).map(|(_, book)| book)
    }

    /// What the bank of that code would make if it closed everything now, as
    /// [`Sim::player_exit_pnl`] is for the player: its own book, on the mid and the touches of
    /// everyone but itself. None if no dealer's bank has that code.
    pub fn bank_exit_pnl(&self, code: &str) -> Option<f64> {
        let (who, book) = self.bank_book(code)?;
        let mark = |instr: Instrument| self.mark_now_excluding_bp(instr, who);
        Some(infl_risk::exit_pnl(
            book,
            mark,
            |instr, side| self.touch_excluding_bp(instr, side, who),
            |from, onto, q| {
                // Nothing on the FR lines moves the fair (frcpi.rs).
                if !(from.is_hicp() && onto.is_hicp()) {
                    return 0.0;
                }
                self.impact_params()
                    .cross_bp(from.tenor(), onto.tenor(), q, 0)
            },
        ))
    }

    /// How much of its limits the bank of that code uses: EUR/bp held by bucket and in total
    /// (net), as values, the units of its limits (`bucket_dv01`, `total_dv01`). None if no
    /// dealer's bank has that code.
    pub fn bank_limit_usage(&self, code: &str) -> Option<([f64; 6], f64)> {
        let (_, book) = self.bank_book(code)?;
        let buckets = book.dv01_buckets();
        let total = buckets.iter().sum::<f64>().abs();
        Some((buckets.map(f64::abs), total))
    }

    /// [`Sim::mark_now_bp`], without `who`'s own orders.
    fn mark_now_excluding_bp(&self, instr: Instrument, who: Party) -> f64 {
        if let Some(bp) = self.fr_mark_of(instr, who) {
            return bp;
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        if let Some(bp) = self.composite_mark_bp(i) {
            return bp;
        }
        self.books[i]
            .mid_excluding_bp8(who)
            .unwrap_or(self.last_mid_bp8[i])
            / 8.0
    }

    /// [`Sim::touch_bp`], without `who`'s own orders.
    fn touch_excluding_bp(&self, instr: Instrument, side: Side, who: Party) -> f64 {
        if let Instrument::FrZc(t) = instr {
            return self.fr_touch_of(t, side, who);
        }
        let i = self.pillar_of(instr).expect("tradable instrument");
        match self.books[i].touch_excluding(who).or(self.last_touch[i]) {
            Some((bid, _)) if side == Side::Buy => bid.as_bp(),
            Some((_, offer)) => offer.as_bp(),
            None => {
                let half = infl_agents::params::idb_width_bp(instr.tenor().n_years()) / 2.0;
                self.mark_now_excluding_bp(instr, who) - side.sign() as f64 * half
            }
        }
    }

    /// What the policy of the trader of `who` last set: hidden, for the debrief and the tests.
    pub fn trader_knobs(&self, who: Party) -> Option<Knobs> {
        self.agents.knobs(who)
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

    /// Every venue a bank can trade on: the IDB, RFQs, auctions, spreads, brokers and their
    /// work-ups. At the close each bank's book holds what its dealer holds, pillar by pillar.
    #[test]
    fn a_banks_book_holds_what_its_dealer_holds() {
        for platforms in [false, true] {
            banks_books_hold_what_dealers_hold(platforms);
        }
    }

    /// With the auctions, or the platforms instead.
    fn banks_books_hold_what_dealers_hold(platforms: bool) {
        let scenarios = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenarios"));
        let fixings = Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/fixings/hicpxt_ea_i15.csv"
        ));
        let inputs = crate::Inputs::load(scenarios, "2026-03-03", fixings)
            .unwrap()
            .with_bank(scenarios, Some("ORS"))
            .unwrap()
            .with_platforms(scenarios, platforms)
            .unwrap();
        let (_, _, sim) = inputs.session(Some(42), !platforms).unwrap();
        let mut sim = sim.with_spreads(true).with_brokers(true).with_colour(true);
        sim.run_until(SimTime::from_hms(23, 0, 0), false);
        let (mut traded, mut crossed) = (0, 0);
        for (i, bank) in sim.banks.iter().enumerate().skip(1) {
            let book = sim.bank_book_of(&bank.code).unwrap();
            traded += book.trades().len();
            let auction = |t: &&infl_risk::TradeRecord| t.role == infl_risk::TradeRole::Auction;
            crossed += book.trades().iter().filter(auction).count();
            let dealer = &sim.agents.dealers[i - 1];
            assert_eq!(dealer.party(), Party::Dealer(i as u8));
            for (k, tenor) in sim.pillars().iter().enumerate() {
                let held = book.position(Instrument::HicpZc(*tenor));
                assert_eq!(held, dealer.inventory()[k], "{} {tenor}", bank.code);
            }
            let (buckets, total) = sim.bank_limit_usage(&bank.code).unwrap();
            let net: f64 = book.dv01_buckets().iter().sum();
            assert!((total - net.abs()).abs() < 1e-6 && buckets.iter().all(|b| *b >= 0.0));
            assert!(sim.bank_exit_pnl(&bank.code).unwrap().is_finite());
        }
        assert!(
            traded > 100 && crossed > 0,
            "{traded} trades, {crossed} crossed"
        );
        assert!(sim.bank_book_of("ORS").is_none() && sim.bank_exit_pnl("ORS").is_none());
        assert!(sim.bank_exit_pnl("XYZ").is_none());
    }
}
