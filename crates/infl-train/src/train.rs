//! The training run: ES generations on seeded days, then the held-out test against `Rules`.
//!
//! Seeds: the days of generation g are `train_base + g·days .. train_base + (g+1)·days`, with
//! `train_base = 1 000 000 + 100 000 · seed`; the held-out seeds are `1 ..= held_out`, so the two
//! never meet while `held_out < 1 000 000`. Every candidate of a generation plays the same days
//! (common random numbers), so their ranks compare traders, not days.
//!
//! Variants: a training day plays a variant drawn from the pool (every surprise of
//! `surprises`, with the oil trend as is and, with `brent`, mirrored); each held-out seed is
//! played three times, on a downside surprise, none and an upside one (`held_out_days`), and
//! judged seed by seed against `Rules` on each kind.

use crate::es::Es;
use crate::fitness::{DayResult, DaySpec, Setup, Trader, evaluate, held_out_days, train_day};
use crate::init::rules_params;
use crate::mode::Mode;
use crate::variants::Variant;
use infl_agents::policy::{
    FADE_RANGE, Knobs, LEAN_RANGE, Mlp, REQUOTE_RANGE, TAKE_RANGE, WIDTH_RANGE,
};

/// What a run is made of.
#[derive(Clone, Debug)]
pub struct TrainConfig {
    pub seed: u64,
    pub gens: usize,
    /// Candidates per generation, even (antithetic pairs).
    pub pop: usize,
    /// Days per evaluation.
    pub days: usize,
    pub hidden: usize,
    pub sigma: f64,
    pub step: f64,
    /// Held-out seeds.
    pub held_out: usize,
    /// Workers; the result does not depend on it.
    pub threads: usize,
    /// Surprises of the training days, tenths of a point.
    pub surprises: Vec<i32>,
    /// The oil trend mirrored on half of the days too.
    pub brent: bool,
    /// What the run may change (`mode`).
    pub mode: Mode,
}

/// One generation.
#[derive(Clone, Debug, PartialEq)]
pub struct Generation {
    /// Mean fitness of the candidates, EUR per day.
    pub mean: f64,
    /// Fitness of the best candidate, EUR per day.
    pub best: f64,
    /// Fitness of the centre of the generation (the parameters before its step) less that of
    /// `Rules`, on the same days, EUR per day: what the curve of a run shows.
    pub centre_vs_rules: f64,
}

/// The held-out days of one kind.
#[derive(Clone, Debug)]
pub struct KindReport {
    /// "down", "none" or "up", then "_brent_as_is" or "_brent_mirrored".
    pub kind: String,
    /// Exit PnL, policy minus Rules, seed by seed.
    pub paired: Paired,
    /// Mean lean knob.
    pub lean_policy: f64,
    pub lean_rules: f64,
    /// Mean knobs (`fitness::KNOB_NAMES`).
    pub knobs_policy: [f64; 5],
    pub knobs_rules: [f64; 5],
    /// Mean over the days of the policy's standard deviation of each knob within a day.
    pub knobs_sd_policy: [f64; 5],
    /// Mean net EUR/bp of the bank at the close.
    pub close_dv01_policy: f64,
    pub close_dv01_rules: f64,
    /// Day-mean share of the RFQs asked that it won, and EUR mm it traded on the IDB screen.
    pub rfq_share_policy: f64,
    pub rfq_share_rules: f64,
    pub idb_mm_policy: f64,
    pub idb_mm_rules: f64,
    /// Against a control, if one was given: exit PnL, policy minus control, seed by seed, and
    /// the control's within-day knob sd.
    pub vs_control: Option<Paired>,
    pub knobs_sd_control: Option<[f64; 5]>,
}

/// The outcome of a run.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub bank: String,
    pub player: String,
    pub config: TrainConfig,
    pub params: Vec<f64>,
    pub generations: Vec<Generation>,
    /// Down, none, up on the oil as is, then (with `brent`) on the oil mirrored.
    pub by_kind: Vec<KindReport>,
}

impl TrainConfig {
    pub fn train_seeds(&self) -> std::ops::Range<u64> {
        let base = 1_000_000 + 100_000 * self.seed;
        base..base + (self.gens * self.days) as u64
    }

    pub fn held_out_seeds(&self) -> std::ops::RangeInclusive<u64> {
        1..=self.held_out as u64
    }

    /// The variants of the training days.
    pub fn pool(&self) -> Vec<Variant> {
        let mirrored: &[bool] = if self.brent { &[false, true] } else { &[false] };
        self.surprises
            .iter()
            .flat_map(|&surprise_tenths| {
                mirrored.iter().map(move |&brent_mirrored| Variant {
                    surprise_tenths,
                    brent_mirrored,
                })
            })
            .collect()
    }

    /// The held-out days, three or six per seed.
    pub fn held_out_days(&self) -> Vec<DaySpec> {
        self.held_out_seeds()
            .flat_map(|s| held_out_days(s, self.brent))
            .collect()
    }

    /// Every variant a run plays, to load in its `Setup`.
    pub fn all_variants(&self) -> Vec<Variant> {
        let mut all = self.pool();
        all.extend(self.held_out_days().iter().map(|d| d.variant));
        all.sort();
        all.dedup();
        all
    }
}

/// Trains the trader of the bank of `setup`; `log` hears of each generation.
pub fn train(
    setup: &Setup,
    config: &TrainConfig,
    log: &mut dyn FnMut(usize, &Generation),
) -> Outcome {
    assert!(
        config.pop >= 2 && config.pop.is_multiple_of(2),
        "an even population"
    );
    let n = Mlp::n_params(config.hidden);
    let start = rules_params(config.hidden, setup.rules_knobs(), config.seed);
    debug_assert_eq!(start.len(), n);
    let mode = config.mode;
    let full = |x: &[f64]| mode.full(config.hidden, &start, x);
    let mut es = Es::new(
        mode.part(config.hidden, &start),
        config.sigma,
        config.step,
        config.pop / 2,
        config.seed,
    );
    let pool = config.pool();
    let seeds: Vec<u64> = config.train_seeds().collect();
    let mut generations = Vec::with_capacity(config.gens);
    for (g, seeds) in seeds
        .chunks(config.days.max(1))
        .enumerate()
        .take(config.gens)
    {
        let days: Vec<DaySpec> = seeds.iter().map(|s| train_day(*s, &pool)).collect();
        let candidates: Vec<Vec<f64>> = es.candidates().iter().map(|x| full(x)).collect();
        let centre = full(&es.params);
        let mlp = |p| Trader::Mlp {
            hidden: config.hidden,
            params: p,
        };
        let mut traders: Vec<Trader> = candidates.iter().map(|p| mlp(p)).collect();
        // The centre and Rules, last, on the same days.
        traders.push(mlp(&centre));
        traders.push(Trader::Rules);
        let results = evaluate(setup, &traders, &days, config.threads);
        let mut fitness = generation_fitness(&results, mode, setup.rules_knobs());
        let rules = fitness.pop().expect("Rules");
        let centre = fitness.pop().expect("the centre");
        let generation = Generation {
            mean: fitness.iter().sum::<f64>() / fitness.len() as f64,
            best: fitness.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            centre_vs_rules: centre - rules,
        };
        log(g, &generation);
        generations.push(generation);
        es.update(&fitness);
    }
    let params = full(&es.params);
    let by_kind = held_out(setup, config.hidden, &params, None, config);
    Outcome {
        bank: setup.bank().to_owned(),
        player: setup.player().to_owned(),
        config: config.clone(),
        params,
        generations,
        by_kind,
    }
}

/// The held-out days of `config` for the net of these parameters against `Rules`, by kind of
/// day: down, none, up on the oil as is, then (with `brent`) mirrored.
pub fn held_out(
    setup: &Setup,
    hidden: usize,
    params: &[f64],
    control: Option<(usize, &[f64])>,
    config: &TrainConfig,
) -> Vec<KindReport> {
    let held = config.held_out_days();
    let mut traders = vec![Trader::Mlp { hidden, params }, Trader::Rules];
    if let Some((hidden, params)) = control {
        traders.push(Trader::Mlp { hidden, params });
    }
    let results = evaluate(setup, &traders, &held, config.threads);
    let per_seed = held.len() / config.held_out.max(1);
    (0..per_seed)
        .map(|k| {
            // Day k of each seed's.
            let of = |r: &[DayResult]| -> Vec<DayResult> {
                r.iter().skip(k).step_by(per_seed).copied().collect()
            };
            let (policy, rules) = (of(&results[0]), of(&results[1]));
            let control = results.get(2).map(|r| of(r));
            let share = |d: &DayResult| d.rfqs_won as f64 / d.rfqs_asked.max(1) as f64;
            let mean = |r: &[DayResult], f: fn(&DayResult) -> f64| {
                r.iter().map(f).sum::<f64>() / r.len().max(1) as f64
            };
            let v = held[k].variant;
            let kind = ["down", "none", "up"][(v.surprise_tenths.signum() + 1) as usize];
            let oil = if v.brent_mirrored {
                "mirrored"
            } else {
                "as_is"
            };
            KindReport {
                kind: format!("{kind}_brent_{oil}"),
                paired: paired(&policy, &rules),
                lean_policy: mean(&policy, |d| d.lean),
                lean_rules: mean(&rules, |d| d.lean),
                knobs_policy: std::array::from_fn(|i| {
                    policy.iter().map(|d| d.knobs[i]).sum::<f64>() / policy.len().max(1) as f64
                }),
                knobs_sd_policy: std::array::from_fn(|i| {
                    policy.iter().map(|d| d.knobs_sd[i]).sum::<f64>() / policy.len().max(1) as f64
                }),
                knobs_rules: std::array::from_fn(|i| {
                    rules.iter().map(|d| d.knobs[i]).sum::<f64>() / rules.len().max(1) as f64
                }),
                close_dv01_policy: mean(&policy, |d| d.close_dv01),
                close_dv01_rules: mean(&rules, |d| d.close_dv01),
                rfq_share_policy: mean(&policy, share),
                rfq_share_rules: mean(&rules, share),
                idb_mm_policy: mean(&policy, |d| d.idb_mm as f64),
                idb_mm_rules: mean(&rules, |d| d.idb_mm as f64),
                vs_control: control.as_ref().map(|c| paired(&policy, c)),
                knobs_sd_control: control.as_ref().map(|c| {
                    std::array::from_fn(|i| {
                        c.iter().map(|d| d.knobs_sd[i]).sum::<f64>() / c.len().max(1) as f64
                    })
                }),
            }
        })
        .collect()
}

/// The fitness of each trader of a generation, EUR per day, Rules last: its mean exit PnL (in
/// `Player`: what it made on the player) less the limit penalties, and in `State` and `Player`
/// the price of its day-mean knobs away from Rules and of its activity (mean IDB volume, mean
/// share of RFQs won) below Rules' on the same days; in `Player`, also whatever its mean exit PnL
/// falls below Rules'.
pub fn generation_fitness(results: &[Vec<DayResult>], mode: Mode, rules: &Knobs) -> Vec<f64> {
    let rules_days = results.last().map_or(&[][..], Vec::as_slice);
    let (idb_rules, share_rules) = activity(rules_days);
    let exit = |days: &[DayResult]| {
        days.iter().map(|d| d.exit_pnl).sum::<f64>() / days.len().max(1) as f64
    };
    let exit_rules = exit(rules_days);
    results
        .iter()
        .map(|days| {
            let paid = |d: &DayResult| {
                let earned = if mode.against_player() {
                    d.vs_player - d.penalty
                } else {
                    d.fitness()
                };
                earned - mode.knob_penalty(&d.knobs_all, rules)
            };
            let mean = days.iter().map(paid).sum::<f64>() / days.len().max(1) as f64;
            let (idb, share) = activity(days);
            let book = if mode.against_player() {
                (exit_rules - exit(days)).max(0.0)
            } else {
                0.0
            };
            mean - mode.activity_penalty(idb, idb_rules, share, share_rules) - book
        })
        .collect()
}

/// Mean IDB volume (EUR mm) and mean share of the RFQs asked that it won, over days.
pub fn activity(days: &[DayResult]) -> (f64, f64) {
    let n = days.len().max(1) as f64;
    let idb = days.iter().map(|d| d.idb_mm as f64).sum::<f64>() / n;
    let share = days
        .iter()
        .map(|d| d.rfqs_won as f64 / d.rfqs_asked.max(1) as f64)
        .sum::<f64>()
        / n;
    (idb, share)
}

/// Why a policy is not accepted, cell by cell, if it is not: it must beat Rules (paired mean
/// exit PnL above zero; the control, if given, is a reference only); its day-mean RFQ share and IDB
/// volume must stay within `activity` (0.2: ±20 %) of Rules'; one knob at least must move
/// within a day (standard deviation over its decisions, averaged over the days) by `min_sd`
/// of its range, of the five of `fitness::KNOB_NAMES`, where a constant temperament moves none.
pub fn refusals(cells: &[KindReport], activity: f64, min_sd: f64) -> Vec<String> {
    let ranges = [
        LEAN_RANGE,
        FADE_RANGE,
        TAKE_RANGE,
        WIDTH_RANGE,
        REQUOTE_RANGE,
    ];
    let within = |got: f64, rules: f64| (got - rules).abs() <= activity * rules.abs();
    let mut out = Vec::new();
    for c in cells {
        let k = &c.kind;
        if c.paired.mean <= 0.0 {
            out.push(format!(
                "{k}: does not beat Rules ({:+.0} EUR/day)",
                c.paired.mean
            ));
        }
        if !within(c.rfq_share_policy, c.rfq_share_rules) {
            out.push(format!(
                "{k}: RFQ share {:.2} against {:.2} for Rules",
                c.rfq_share_policy, c.rfq_share_rules
            ));
        }
        if !within(c.idb_mm_policy, c.idb_mm_rules) {
            out.push(format!(
                "{k}: IDB {:.0} mm against {:.0} for Rules",
                c.idb_mm_policy, c.idb_mm_rules
            ));
        }
        let moves = c
            .knobs_sd_policy
            .iter()
            .zip(ranges)
            .map(|(sd, (lo, hi))| sd / (hi - lo))
            .fold(0.0, f64::max);
        if moves < min_sd {
            out.push(format!(
                "{k}: no knob moves within a day by {min_sd} of its range (at most {moves:.3})"
            ));
        }
    }
    out
}

impl Outcome {
    /// The weights, then their provenance.
    pub fn to_toml(&self) -> String {
        let c = &self.config;
        let list = |xs: &mut dyn Iterator<Item = String>| {
            format!("[{}]", xs.collect::<Vec<_>>().join(", "))
        };
        let train = c.train_seeds();
        let held = c.held_out_seeds();
        let name = format!("{}-{}-s{}", self.bank.to_lowercase(), c.mode.name(), c.seed);
        let mut out = Mlp::from_params(c.hidden, &self.params)
            .named(name)
            .to_toml();
        if !out.ends_with('\n') {
            out.push('\n');
        }
        let lines = [
            String::new(),
            "# How these weights were trained: `infl-cli train`, evolution strategies (infl-train).".into(),
            "[provenance]".into(),
            format!("bank = \"{}\"", self.bank),
            format!("player = \"{}\"", self.player),
            format!("seed = {}", c.seed),
            format!("gens = {}", c.gens),
            format!("pop = {}", c.pop),
            format!("days = {}", c.days),
            format!("hidden = {}", c.hidden),
            format!("sigma = {:?}", c.sigma),
            format!("step = {:?}", c.step),
            "# free: every parameter; state: all but the output biases (frozen at Rules), the".into(),
            "# fitness paying lambda * sum_k ((day-mean knob_k - Rules_k) / range_k)^2, and lambda *".into(),
            "# s^2 for each of the mean IDB volume and RFQ share whose ratio to Rules' on the same".into(),
            "# days falls s below 0.9 (at activity_lambda); bias: the".into(),
            "# output biases only (a constant temperament, the control of state); player: as".into(),
            "# state, paid on what the bank makes on the player, and paying whatever its exit PnL".into(),
            "# falls below Rules'.".into(),
            format!("mode = \"{}\"", c.mode.name()),
            format!(
                "lambda = {:?}",
                match c.mode {
                    Mode::State { lambda, .. } | Mode::Player { lambda, .. } => lambda,
                    _ => 0.0,
                }
            ),
            format!(
                "activity_lambda = {:?}",
                match c.mode {
                    Mode::State {
                        activity_lambda, ..
                    }
                    | Mode::Player {
                        activity_lambda, ..
                    } => activity_lambda,
                    _ => 0.0,
                }
            ),
            "# Days: synthetic variants of the scenario day, written outside scenarios/ by".into(),
            "# infl-train/src/variants.rs: every print's actual = consensus + surprise; with".into(),
            "# brent_mirrored, the Brent anchors also reflected around the open (the first anchor".into(),
            "# of drivers.csv), to the cent. Training: a variant per seed, drawn by a hash of the".into(),
            "# seed. Held-out: each seed played down, none and up, the same size (1-3 tenths),".into(),
            "# on the oil as is and, with brent_mirrored, mirrored.".into(),
            format!("train_surprises_tenths = {}", list(&mut c.surprises.iter().map(i32::to_string))),
            format!("brent_mirrored = {}", c.brent),
            "rule = \"value' = 2 * open - value\"".into(),
            "# First and last, inclusive; disjoint.".into(),
            format!("train_seeds = [{}, {}]", train.start, train.end.saturating_sub(1)),
            format!("held_out_seeds = [{}, {}]", held.start(), held.end()),
            "# Per generation, EUR per day: the centre less Rules on the generation's days (the".into(),
            "# curve), and the mean and best fitness of the candidates.".into(),
            format!(
                "fitness_centre_vs_rules = {}",
                list(&mut self.generations.iter().map(|g| format!("{:?}", g.centre_vs_rules)))
            ),
            format!("fitness_mean = {}", list(&mut self.generations.iter().map(|g| format!("{:?}", g.mean)))),
            format!("fitness_best = {}", list(&mut self.generations.iter().map(|g| format!("{:?}", g.best)))),
        ];
        for l in lines {
            out.push_str(&l);
            out.push('\n');
        }
        for k in &self.by_kind {
            let p = &k.paired;
            let lines = [
                String::new(),
                format!("[provenance.held_out.{}]", k.kind),
                "# Exit PnL, policy minus Rules seed by seed: mean and sd EUR per day, n, share"
                    .into(),
                "# of the seeds where the policy did better. Lean knob and net close EUR/bp."
                    .into(),
                format!("paired_mean = {:?}", p.mean),
                format!("paired_sd = {:?}", p.sd),
                format!("paired_n = {}", p.n),
                format!("paired_wins = {:?}", p.wins),
                format!("lean_policy = {:?}", k.lean_policy),
                format!("lean_rules = {:?}", k.lean_rules),
                "# Mean knobs: lean, fade (over buckets), take_margin, width, requote.".into(),
                format!("knobs_policy = {:?}", k.knobs_policy),
                format!("knobs_rules = {:?}", k.knobs_rules),
                "# Their sd within a day (policy): how much what it sees moves them.".into(),
                format!("knobs_sd_policy = {:?}", k.knobs_sd_policy),
                format!("close_dv01_policy = {:?}", k.close_dv01_policy),
                format!("close_dv01_rules = {:?}", k.close_dv01_rules),
                "# Activity: day-mean share of the RFQs asked that it won; EUR mm on the IDB."
                    .into(),
                format!("rfq_share_policy = {:?}", k.rfq_share_policy),
                format!("rfq_share_rules = {:?}", k.rfq_share_rules),
                format!("idb_mm_policy = {:?}", k.idb_mm_policy),
                format!("idb_mm_rules = {:?}", k.idb_mm_rules),
            ];
            for l in lines {
                out.push_str(&l);
                out.push('\n');
            }
        }
        out
    }
}

/// Policy minus Rules, seed by seed, on exit PnL.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paired {
    pub n: usize,
    /// EUR per day.
    pub mean: f64,
    /// Sample standard deviation of the differences, EUR per day.
    pub sd: f64,
    /// Share of the seeds where the policy did strictly better.
    pub wins: f64,
}

/// The paired differences of two runs of the same seeds, in the same order.
pub fn paired(policy: &[DayResult], rules: &[DayResult]) -> Paired {
    assert_eq!(policy.len(), rules.len(), "the same seeds");
    let d: Vec<f64> = policy
        .iter()
        .zip(rules)
        .map(|(p, r)| p.exit_pnl - r.exit_pnl)
        .collect();
    let n = d.len();
    let mean = d.iter().sum::<f64>() / n.max(1) as f64;
    let ss = d.iter().map(|x| (x - mean).powi(2)).sum::<f64>();
    let sd = (ss / (n.max(2) - 1) as f64).sqrt();
    let wins = d.iter().filter(|x| **x > 0.0).count() as f64 / n.max(1) as f64;
    Paired { n, mean, sd, wins }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exits(xs: &[f64]) -> Vec<DayResult> {
        xs.iter()
            .map(|x| DayResult {
                exit_pnl: *x,
                ..DayResult::default()
            })
            .collect()
    }

    fn cell(mean: f64, vs_control: f64, share: f64, idb: f64, sd: f64) -> KindReport {
        let p = |mean| Paired {
            n: 20,
            mean,
            sd: 1.0,
            wins: 0.5,
        };
        KindReport {
            kind: "none_brent_as_is".into(),
            paired: p(mean),
            lean_policy: 0.0,
            lean_rules: 0.0,
            knobs_policy: [0.0; 5],
            knobs_rules: [0.0; 5],
            knobs_sd_policy: [sd; 5],
            close_dv01_policy: 0.0,
            close_dv01_rules: 0.0,
            rfq_share_policy: share,
            rfq_share_rules: 0.40,
            idb_mm_policy: idb,
            idb_mm_rules: 100.0,
            vs_control: Some(p(vs_control)),
            knobs_sd_control: Some([0.0; 5]),
        }
    }

    #[test]
    fn a_candidate_that_trades_less_pays_for_it() {
        let rules_knobs = Knobs {
            lean: [0.5; 6],
            fade: [0.5; 6],
            take_margin: 1.0,
            width: 1.0,
            requote: 1.0,
        };
        let day = |exit: f64, idb_mm: i64, won: usize| DayResult {
            exit_pnl: exit,
            idb_mm,
            rfqs_won: won,
            rfqs_asked: 10,
            knobs_all: crate::mode::knobs_flat(&rules_knobs),
            ..DayResult::default()
        };
        // Two days each. The busy one trades as Rules; the quiet one IDB 60 against 100 (0.3
        // short of 0.9) and RFQs 2 of 10 against 4 (0.4 short): 2e7 · (0.09 + 0.16) = 5 000 000.
        let busy = vec![day(-100.0, 100, 4), day(-300.0, 100, 4)];
        let quiet = vec![day(-100.0, 60, 2), day(-300.0, 60, 2)];
        let rules = vec![day(-500.0, 100, 4), day(-700.0, 100, 4)];
        let f = generation_fitness(
            &[busy, quiet, rules],
            Mode::State {
                lambda: 2e6,
                activity_lambda: 2e7,
            },
            &rules_knobs,
        );
        assert!((f[0] - -200.0).abs() < 1e-6, "{f:?}");
        assert!((f[1] - (-200.0 - 5_000_000.0)).abs() < 1e-6, "{f:?}");
        assert!((f[2] - -600.0).abs() < 1e-6, "{f:?}");
        // Bias and Free pay nothing.
        let f = generation_fitness(
            &[vec![day(-100.0, 60, 2)], vec![day(-500.0, 100, 4)]],
            Mode::Bias,
            &rules_knobs,
        );
        assert!((f[0] - -100.0).abs() < 1e-6, "{f:?}");
    }

    #[test]
    fn against_the_player_the_bank_is_paid_on_the_player_and_pays_for_its_whole_book() {
        let rules_knobs = Knobs {
            lean: [0.5; 6],
            fade: [0.5; 6],
            take_margin: 1.0,
            width: 1.0,
            requote: 1.0,
        };
        let day = |exit: f64, vs_player: f64| DayResult {
            exit_pnl: exit,
            vs_player,
            idb_mm: 100,
            rfqs_won: 4,
            rfqs_asked: 10,
            knobs_all: crate::mode::knobs_flat(&rules_knobs),
            ..DayResult::default()
        };
        let mode = Mode::Player {
            lambda: 2e6,
            activity_lambda: 2e7,
        };
        // Rules: exit 1 000 and 3 000 (mean 2 000), 100 and 300 on the player (mean 200).
        let rules = vec![day(1_000.0, 100.0), day(3_000.0, 300.0)];
        // Takes 500 more from the player, whole book as Rules: 700.
        let sharp = vec![day(1_500.0, 600.0), day(2_500.0, 800.0)];
        // Takes 1 000 more from the player but its book falls 1 500 below Rules: 1 200 − 1 500.
        let greedy = vec![day(0.0, 1_100.0), day(1_000.0, 1_300.0)];
        let f = generation_fitness(&[sharp, greedy, rules], mode, &rules_knobs);
        assert!((f[0] - 700.0).abs() < 1e-6, "{f:?}");
        assert!((f[1] - (1_200.0 - 1_500.0)).abs() < 1e-6, "{f:?}");
        assert!((f[2] - 200.0).abs() < 1e-6, "{f:?}");
    }

    #[test]
    fn what_refuses_a_policy() {
        // Ranges of the five: 1, 1, 1, 0.7, 1.5. An sd of 0.06 moves lean by 0.06 of its range;
        // one of 0.03 moves width, the most, by 0.03 / 0.7 = 0.043 < 0.05.
        let good = cell(10.0, 1.0, 0.44, 85.0, 0.06);
        assert!(refusals(std::slice::from_ref(&good), 0.2, 0.05).is_empty());
        // Losing to the control is reported, not refused: controls win by trading less.
        let below_control = cell(10.0, -1.0, 0.40, 100.0, 0.06);
        assert!(refusals(&[below_control], 0.2, 0.05).is_empty());
        let cases = [
            (cell(-1.0, 1.0, 0.40, 100.0, 0.06), "Rules"),
            (cell(10.0, 1.0, 0.31, 100.0, 0.06), "RFQ"),
            (cell(10.0, 1.0, 0.40, 121.0, 0.06), "IDB"),
            (cell(10.0, 1.0, 0.40, 100.0, 0.03), "within a day"),
        ];
        for (c, why) in cases {
            let r = refusals(&[good.clone(), c], 0.2, 0.05);
            assert_eq!(r.len(), 1, "{r:?}");
            assert!(r[0].contains(why), "{why}: {r:?}");
        }
    }

    #[test]
    fn hand_computed_paired_differences() {
        // Differences 2, -1, 4, 0: mean 1.25; squared deviations 0.5625 + 5.0625 + 7.5625 +
        // 1.5625 = 14.75, over n - 1 = 3: sd = sqrt(4.91667) = 2.21736; better on 2 of 4.
        let p = paired(&exits(&[3.0, 1.0, 5.0, 0.0]), &exits(&[1.0, 2.0, 1.0, 0.0]));
        assert_eq!(p.n, 4);
        assert!((p.mean - 1.25).abs() < 1e-12);
        assert!((p.sd - 2.217_355_782_608_345).abs() < 1e-12, "{}", p.sd);
        assert!((p.wins - 0.5).abs() < 1e-12);
    }
}
