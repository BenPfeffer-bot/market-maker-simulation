//! Client archetypes: mandate → view → instrument → size → urgency → channel.

use infl_core::{Instrument, Party, Side, SimTime, SpreadId};
use rand::Rng;
use rand_chacha::ChaCha8Rng;

use crate::opinion::Opinion;
use crate::params::{idb_clip_mm, idb_width_bp, spread_width_bp};
use crate::{Action, KnownPrint, MarketView, ceil_tick, floor_tick};

/// Client archetypes of the vertical slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Archetype {
    /// Pension fund hedging inflation-linked liabilities: buys long-end inflation.
    Ldi,
    /// Insurer ALM: buys 10–20y inflation, steady.
    Insurer,
    /// Macro hedge fund: directional on oil and prints, front end. May be informed.
    MacroHf,
    /// Relative-value fund: fades curve moves (2y vs 10y).
    RvHf,
    /// Corporate/utility with inflation-linked revenue: sells (pays) inflation, rare, large.
    Corporate,
    /// Linker asset-swap supply: investors who buy linkers on asset swap pay long-end inflation
    /// (15-30y) to the dealers. Only with named banks; a stand-in until the linkers of M9 (D).
    Supply,
}

/// Supply: RFQs per hour on a typical day (D, reference/assumptions.md). With the sizes and
/// tenors below, about 0.8 x 11.5 h x 117k = 1.08M EUR/bp a day, against the 0.9M the LDI and
/// insurer clients buy in 15-30y over the trainer's variant days (`hedging_diag.rs`).
pub const SUPPLY_PER_HOUR: f64 = 0.8;
/// Supply: how much more or less comes on a day, a multiple drawn once (D): some days the
/// street gets no relief, some days more than it needs.
pub const SUPPLY_DAY: std::ops::RangeInclusive<f64> = 0.3..=1.7;
/// Supply: more of it when long-end breakevens are rich, up more than this since the open, bp.
pub const SUPPLY_RICH_BP: f64 = 1.0;
pub const SUPPLY_RICH_BOOST: f64 = 1.3;

impl Archetype {
    pub fn name(self) -> &'static str {
        match self {
            Archetype::Ldi => "LDI pension fund",
            Archetype::Insurer => "insurer ALM",
            Archetype::MacroHf => "macro HF",
            Archetype::RvHf => "RV HF",
            Archetype::Corporate => "corporate payer",
            Archetype::Supply => "linker ASW supply",
        }
    }
}

/// A client agent.
#[derive(Clone, Debug)]
pub struct Client {
    id: u16,
    pub archetype: Archetype,
    informed: bool,
    prints: Vec<KnownPrint>,
    rng: ChaCha8Rng,
    brent_hist: Vec<(SimTime, f64)>,
    /// Whom it may ask for a price, and how often.
    asks: Vec<(Party, f64)>,
    /// What it thinks the curve is worth, when quotes make the market.
    opinion: Option<Opinion>,
    /// Multiple of its typical arrival rate, for the day.
    intensity: f64,
}

/// Size of a spread, EUR mm of its long leg, whose short leg is worth `short_mm`.
fn spread_size_mm(short_mm: i64, pv01_short: f64, pv01_long: f64) -> i64 {
    ((short_mm as f64 * pv01_short / pv01_long).round() as i64).max(1)
}

/// What the RV fund trades, years.
const RV_SPREAD: [u32; 2] = [2, 10];

struct Plan {
    years: u32,
    side: Side,
    size_mm: i64,
    tolerance_bp: f64,
    deadline_s: i64,
    via_idb: bool,
    informed: bool,
    why: String,
}

impl Client {
    pub fn new(
        id: u16,
        archetype: Archetype,
        informed: bool,
        prints: Vec<KnownPrint>,
        rng: ChaCha8Rng,
    ) -> Self {
        Self {
            id,
            archetype,
            informed,
            prints,
            rng,
            brent_hist: Vec::new(),
            asks: crate::bank::default_asks(),
            opinion: None,
            intensity: 1.0,
        }
    }

    /// The linker asset-swap supply of a day with named banks, `rng` its own stream: how much
    /// comes that day is its first draw.
    pub fn supply(id: u16, mut rng: ChaCha8Rng) -> Self {
        let intensity = rng.random_range(SUPPLY_DAY);
        Self {
            intensity,
            ..Self::new(id, Archetype::Supply, false, Vec::new(), rng)
        }
    }

    /// Quotes make the market: it has its own opinion.
    pub(crate) fn opine(&mut self, opinion: Opinion) {
        self.opinion = Some(opinion);
    }

    /// Hidden during a session.
    pub(crate) fn opinion(&self) -> Option<&Opinion> {
        self.opinion.as_ref()
    }

    /// Something happened: its opinion takes in what it can see of it.
    pub(crate) fn on_event(&mut self, t: SimTime, event: &infl_core::Event) {
        if let Some(opinion) = &mut self.opinion {
            opinion.on_event(t, event);
        }
    }

    /// Time passes, and it looks at the composite.
    pub(crate) fn look(&mut self, t: SimTime, composite_bp: &[f64]) {
        if let Some(opinion) = &mut self.opinion {
            opinion.step(t, composite_bp);
        }
    }

    /// What it takes the curve to be worth: its opinion, or the fair of a market that has one.
    fn fair_bp(&self, view: &MarketView, i: usize) -> f64 {
        let opinion = self.opinion.as_ref();
        opinion.map_or_else(|| view.fair_bp[i], |o| o.bp(i))
    }

    /// Whom it may ask for a price from now on, and how often.
    pub(crate) fn asks(&mut self, asks: Vec<(Party, f64)>) {
        self.asks = asks;
    }

    pub fn party(&self) -> Party {
        Party::Client(self.id)
    }

    pub(crate) fn id(&self) -> u16 {
        self.id
    }

    fn pick<T: Copy>(&mut self, items: &[(T, f64)]) -> T {
        let total: f64 = items.iter().map(|x| x.1).sum();
        let mut u = self.rng.random::<f64>() * total;
        for (v, w) in items {
            if u < *w {
                return *v;
            }
            u -= w;
        }
        items[items.len() - 1].0
    }

    /// (arrival rate per hour, plan generator) for the current state.
    fn decide(&mut self, view: &MarketView) -> Option<(f64, Plan)> {
        let brent_mom = {
            let old = self
                .brent_hist
                .iter()
                .find(|(t, _)| view.t.0 - t.0 <= 30 * 60_000)
                .map(|x| x.1);
            match (old, view.brent) {
                (Some(o), Some(b)) => (b / o).ln(),
                _ => 0.0,
            }
        };
        let moved = |y: u32| {
            view.index_of(y)
                .map(|i| self.fair_bp(view, i) - view.open_bp[i])
                .unwrap_or(0.0)
        };
        let (moved_2y, moved_10y, moved_30y) = (moved(2), moved(10), moved(30));
        match self.archetype {
            Archetype::Ldi => {
                let dip = moved_30y < -1.0;
                let years = self.pick(&[(20, 0.3), (25, 0.2), (30, 0.5)]);
                let size_mm = self.pick(&[(25, 0.4), (50, 0.4), (100, 0.2)]);
                let why = if dip {
                    "liability hedge, adding on the dip in long-end breakevens"
                } else {
                    "scheduled liability hedge"
                };
                Some((
                    if dip { 0.7 } else { 0.35 },
                    Plan {
                        years,
                        side: Side::Buy,
                        size_mm,
                        tolerance_bp: 1.5,
                        deadline_s: 45,
                        via_idb: false,
                        informed: false,
                        why: why.into(),
                    },
                ))
            }
            Archetype::Insurer => {
                let years = self.pick(&[(10, 0.4), (15, 0.35), (20, 0.25)]);
                let size_mm = self.pick(&[(10, 0.3), (25, 0.5), (50, 0.2)]);
                Some((
                    0.3,
                    Plan {
                        years,
                        side: Side::Buy,
                        size_mm,
                        tolerance_bp: 1.0,
                        deadline_s: 40,
                        via_idb: false,
                        informed: false,
                        why: "ALM matching of inflation-linked liabilities".into(),
                    },
                ))
            }
            Archetype::MacroHf => {
                let next = self.prints.iter().find(|p| p.time >= view.t).copied();
                let last = self.prints.iter().rev().find(|p| p.time < view.t).copied();
                let years = self.pick(&[(1, 0.3), (2, 0.4), (5, 0.3)]);
                let size_mm = self.pick(&[(25, 0.6), (50, 0.4)]);
                let via_idb = self.rng.random::<f64>() < 0.3;
                if let (true, Some(p)) = (self.informed, next) {
                    let lead = p.time.0 - view.t.0;
                    if lead <= 45 * 60_000 && p.surprise.abs() > 0.05 {
                        let side = if p.surprise > 0.0 {
                            Side::Buy
                        } else {
                            Side::Sell
                        };
                        return Some((
                            2.0,
                            Plan {
                                years,
                                side,
                                size_mm,
                                tolerance_bp: 1.0,
                                deadline_s: 20,
                                via_idb,
                                informed: true,
                                why: format!(
                                    "positions ahead of the print: expects a {:+.1}pp surprise",
                                    p.surprise
                                ),
                            },
                        ));
                    }
                }
                if let Some(p) = last {
                    let since = view.t.0 - p.time.0;
                    if since <= 30 * 60_000 && p.surprise.abs() > 0.05 {
                        let side = if p.surprise > 0.0 {
                            Side::Buy
                        } else {
                            Side::Sell
                        };
                        return Some((
                            1.5,
                            Plan {
                                years,
                                side,
                                size_mm,
                                tolerance_bp: 1.25,
                                deadline_s: 20,
                                via_idb,
                                informed: false,
                                why: "chasing the print".into(),
                            },
                        ));
                    }
                }
                let side = if brent_mom >= 0.0 {
                    Side::Buy
                } else {
                    Side::Sell
                };
                Some((
                    0.5,
                    Plan {
                        years,
                        side,
                        size_mm,
                        tolerance_bp: 0.75,
                        deadline_s: 25,
                        via_idb,
                        informed: false,
                        why: format!("oil momentum {:+.1}% over 30 min", brent_mom * 100.0),
                    },
                ))
            }
            Archetype::RvHf => {
                let steepening = moved_2y - moved_10y;
                if steepening.abs() < 5.0 {
                    return None;
                }
                let side = if steepening > 0.0 {
                    Side::Sell
                } else {
                    Side::Buy
                };
                Some((
                    0.8,
                    Plan {
                        years: 2,
                        side,
                        size_mm: 25,
                        tolerance_bp: 0.5,
                        deadline_s: 20,
                        via_idb: false,
                        informed: false,
                        why: format!("fading a {steepening:+.1}bp move in 2s10s since the open"),
                    },
                ))
            }
            Archetype::Supply => {
                let rich = moved_30y > SUPPLY_RICH_BP;
                let years = self.pick(&[(15, 0.1), (20, 0.3), (25, 0.2), (30, 0.4)]);
                let size_mm = self.pick(&[(25, 0.3), (50, 0.4), (100, 0.3)]);
                let boost = if rich { SUPPLY_RICH_BOOST } else { 1.0 };
                let why = if rich {
                    "linker asset swaps, more of them with long-end breakevens rich"
                } else {
                    "linker asset swaps: pays inflation against the linkers it bought"
                };
                Some((
                    SUPPLY_PER_HOUR * self.intensity * boost,
                    Plan {
                        years,
                        side: Side::Sell,
                        size_mm,
                        tolerance_bp: 1.0,
                        deadline_s: 45,
                        via_idb: false,
                        informed: false,
                        why: why.into(),
                    },
                ))
            }
            Archetype::Corporate => {
                let years = self.pick(&[(5, 0.3), (7, 0.3), (10, 0.4)]);
                let size_mm = self.pick(&[(50, 0.5), (100, 0.5)]);
                Some((
                    0.2,
                    Plan {
                        years,
                        side: Side::Sell,
                        size_mm,
                        tolerance_bp: 2.0,
                        deadline_s: 60,
                        via_idb: false,
                        informed: false,
                        why: "hedging inflation-linked revenues (pays inflation)".into(),
                    },
                ))
            }
        }
    }

    /// The RV fund's plan on 2s10s, its stated view, when the broker quotes it: at the screen
    /// within its tolerance, or nothing. Its 2y side is the short leg of the spread.
    fn on_the_spread(&self, view: &MarketView, plan: &Plan) -> Option<[Action; 2]> {
        let [short, long] = RV_SPREAD.map(|y| view.index_of(y));
        let (short, long) = (short?, long?);
        let spread = SpreadId::new(view.pillars[short], view.pillars[long])?;
        if !view.spreads.contains(&spread) {
            return None;
        }
        let side = plan.side.opposite();
        let fair = self.fair_bp(view, long) - self.fair_bp(view, short);
        let moved = fair - (view.open_bp[long] - view.open_bp[short]);
        let half = spread_width_bp(RV_SPREAD[0], RV_SPREAD[1]) / 2.0;
        let pays = half + plan.tolerance_bp;
        let limit = match side {
            Side::Buy => ceil_tick(fair + pays),
            Side::Sell => floor_tick(fair - pays),
        };
        // The same risk as in the 2y, where 25mm are 4.9k EUR/bp: not 25mm of the 10y (23k).
        let size_mm = spread_size_mm(plan.size_mm, view.pv01[short], view.pv01[long]);
        let name = self.archetype.name();
        Some([
            Action::Intent {
                agent: self.party(),
                archetype: name.into(),
                informed: plan.informed,
                text: format!(
                    "{name} {side} {size_mm}mm {spread}: fading a {moved:+.1}bp move since the open"
                ),
            },
            Action::AggressSpread {
                by: self.party(),
                spread,
                side,
                size_mm,
                limit,
            },
        ])
    }

    pub fn on_step(&mut self, view: &MarketView, dt_ms: i64, out: &mut Vec<Action>) {
        if let Some(b) = view.brent
            && view.t.0 % 60_000 == 0
        {
            self.brent_hist.push((view.t, b));
            self.brent_hist
                .retain(|(t, _)| view.t.0 - t.0 <= 31 * 60_000);
        }
        let Some((rate_per_hour, plan)) = self.decide(view) else {
            return;
        };
        let p_arrival = rate_per_hour * dt_ms as f64 / 3_600_000.0;
        if self.rng.random::<f64>() >= p_arrival {
            return;
        }
        if self.archetype == Archetype::RvHf
            && let Some(actions) = self.on_the_spread(view, &plan)
        {
            out.extend(actions);
            return;
        }
        let Some(i) = view.index_of(plan.years) else {
            return;
        };
        let instr = Instrument::HicpZc(view.pillars[i]);
        out.push(Action::Intent {
            agent: self.party(),
            archetype: self.archetype.name().into(),
            informed: plan.informed,
            text: format!(
                "{} {} {}mm {}: {}",
                self.archetype.name(),
                plan.side,
                plan.size_mm,
                instr,
                plan.why
            ),
        });
        let half = idb_width_bp(plan.years) / 2.0;
        let limit = match plan.side {
            Side::Buy => ceil_tick(self.fair_bp(view, i) + half + plan.tolerance_bp),
            Side::Sell => floor_tick(self.fair_bp(view, i) - half - plan.tolerance_bp),
        };
        if plan.via_idb {
            out.push(Action::Aggress {
                by: self.party(),
                instr,
                side: plan.side,
                size_mm: idb_clip_mm(plan.years),
                limit,
            });
            return;
        }
        let mut panel = Vec::new();
        for (who, p) in &self.asks {
            if self.rng.random::<f64>() < *p {
                panel.push(*who);
            }
        }
        if panel.is_empty() {
            panel.push(Party::Dealer(1));
        }
        out.push(Action::OpenRfq {
            client: self.party(),
            instr,
            side: plan.side,
            size_mm: plan.size_mm,
            deadline: view.t.plus(plan.deadline_s * 1000),
            panel,
            limit,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Tenor;
    use rand::SeedableRng;

    fn pillars() -> Vec<Tenor> {
        [2, 10, 15, 20, 25, 30]
            .map(|y| Tenor::years(y).unwrap())
            .to_vec()
    }

    /// Its plan at the open, the 30y `moved` bp above it.
    fn plan(c: &mut Client, moved: f64) -> (f64, Plan) {
        let pillars = pillars();
        let open = [200.0; 6];
        let mut fair = open;
        fair[5] += moved;
        let view = MarketView {
            t: SimTime(0),
            pillars: &pillars,
            fair_bp: &fair,
            open_bp: &open,
            best: &[(None, None); 6],
            pv01: &[100.0; 6],
            brent: None,
            auction: None,
            spreads: &[],
        };
        c.decide(&view).unwrap()
    }

    #[test]
    fn supply_pays_long_end_inflation_in_the_usual_sizes() {
        let mut c = Client::supply(9, ChaCha8Rng::seed_from_u64(1));
        for _ in 0..500 {
            let (_, p) = plan(&mut c, 0.0);
            assert_eq!(p.side, Side::Sell);
            assert!([15, 20, 25, 30].contains(&p.years), "{}", p.years);
            assert!([25, 50, 100].contains(&p.size_mm), "{}", p.size_mm);
            assert!(!p.via_idb && !p.informed);
        }
    }

    #[test]
    fn golden_supply_rate() {
        // 0.8 an hour times the day's multiple, 1.3 times that with the 30y 1 bp or more above
        // its open.
        for seed in 0..50 {
            let mut c = Client::supply(9, ChaCha8Rng::seed_from_u64(seed));
            let k = c.intensity;
            assert!((0.3..=1.7).contains(&k), "{k}");
            assert!((plan(&mut c, 0.0).0 - 0.8 * k).abs() < 1e-12);
            assert!((plan(&mut c, 1.0).0 - 0.8 * k).abs() < 1e-12);
            assert!((plan(&mut c, 1.01).0 - 1.04 * k).abs() < 1e-12);
        }
        // Days differ.
        let k = |s| Client::supply(9, ChaCha8Rng::seed_from_u64(s)).intensity;
        assert!((k(1) - k(2)).abs() > 1e-6);
    }

    #[test]
    fn other_clients_keep_a_typical_day() {
        let c = Client::new(
            1,
            Archetype::Ldi,
            false,
            Vec::new(),
            ChaCha8Rng::seed_from_u64(1),
        );
        assert!((c.intensity - 1.0).abs() < 1e-12);
    }
}
