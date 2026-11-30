//! What a run may change, and what it pays for moving away from the temperament.
//!
//! - `Free`: every parameter (the first runs: they found a re-tuned temperament).
//! - `State`: every parameter but the output biases, frozen at `Rules`
//!   (`init::rules_params`), and the fitness pays `lambda · Σ_k ((m_k − r_k)/(hi_k − lo_k))²`,
//!   where m_k is the day-mean of knob k over its decisions and r_k its Rules value: on average
//!   over a day the trader keeps its temperament, and only what it sees can move its knobs. It
//!   also pays `activity_lambda · s²` for trading less than Rules (`Mode::activity_penalty`).
//! - `Bias`: the output biases only, `w2` staying zero: a constant temperament, tuned (the
//!   control of `State`, the approach C of the design).

use infl_agents::belief::BUCKETS;
use infl_agents::policy::{
    FADE_RANGE, Knobs, LEAN_RANGE, Mlp, N_KNOBS, REQUOTE_RANGE, TAKE_RANGE, WIDTH_RANGE,
};

/// How far below Rules a run's activity may fall before it pays (10 %, the orchestrator's guard).
pub const ACTIVITY_SLACK: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Free,
    /// `lambda`: price of the knobs, EUR per squared range (2e6); `activity_lambda`: price of
    /// trading less, EUR per squared shortfall (2e7: a quarter below Rules costs 512 000, more
    /// than what trading less gained the first runs).
    State {
        lambda: f64,
        activity_lambda: f64,
    },
    Bias,
    /// As `State`, but paid on what the bank makes on its trades with the player
    /// (`DayResult::vs_player`), and paying whatever its whole book (exit PnL) falls below
    /// Rules' on the same days: it may not buy the player's money with its own.
    Player {
        lambda: f64,
        activity_lambda: f64,
    },
}

impl Mode {
    /// The prices of the knobs and of the activity, for the modes that pay them.
    fn prices(&self) -> Option<(f64, f64)> {
        match *self {
            Mode::State {
                lambda,
                activity_lambda,
            }
            | Mode::Player {
                lambda,
                activity_lambda,
            } => Some((lambda, activity_lambda)),
            Mode::Free | Mode::Bias => None,
        }
    }

    /// Whether its fitness is the bank's take on the player.
    pub fn against_player(&self) -> bool {
        matches!(self, Mode::Player { .. })
    }

    /// Its name in the provenance and on the command line.
    pub fn name(&self) -> &'static str {
        match self {
            Mode::Free => "free",
            Mode::State { .. } => "state",
            Mode::Bias => "bias",
            Mode::Player { .. } => "player",
        }
    }

    /// The indices of the flat parameters of a `hidden`-wide net a run moves, in order.
    pub fn moved(&self, hidden: usize) -> Vec<usize> {
        let n = Mlp::n_params(hidden);
        // The flat order of `Mlp`: w1, b1, w2, then b2, the last N_KNOBS.
        match self {
            Mode::Free => (0..n).collect(),
            Mode::State { .. } | Mode::Player { .. } => (0..n - N_KNOBS).collect(),
            Mode::Bias => (n - N_KNOBS..n).collect(),
        }
    }

    /// The full parameters: `start`, with `moved` set to `x`.
    pub fn full(&self, hidden: usize, start: &[f64], x: &[f64]) -> Vec<f64> {
        let moved = self.moved(hidden);
        assert_eq!(x.len(), moved.len(), "one value per moved parameter");
        let mut p = start.to_vec();
        for (i, v) in moved.into_iter().zip(x) {
            p[i] = *v;
        }
        p
    }

    /// The moved part of `start`.
    pub fn part(&self, hidden: usize, start: &[f64]) -> Vec<f64> {
        self.moved(hidden).into_iter().map(|i| start[i]).collect()
    }

    /// What trading less than Rules costs over a generation's days, EUR: in `State`, for each of
    /// the mean IDB volume and the mean share of RFQs won, `lambda · s²` where `s` is how far the
    /// ratio to Rules' (on the same days) falls below `1 − ACTIVITY_SLACK`, at `activity_lambda`.
    pub fn activity_penalty(&self, idb: f64, idb_rules: f64, share: f64, share_rules: f64) -> f64 {
        let Some((_, lambda)) = self.prices() else {
            return 0.0;
        };
        let short = |x: f64, rules: f64| {
            if rules > 0.0 {
                ((1.0 - ACTIVITY_SLACK) - x / rules).max(0.0)
            } else {
                0.0
            }
        };
        lambda * (short(idb, idb_rules).powi(2) + short(share, share_rules).powi(2))
    }

    /// What a day's mean knobs cost, EUR.
    pub fn knob_penalty(&self, day_mean: &[f64; N_KNOBS], rules: &Knobs) -> f64 {
        let Some((lambda, _)) = self.prices() else {
            return 0.0;
        };
        let r = knobs_flat(rules);
        let sum: f64 = ranges()
            .iter()
            .zip(day_mean.iter().zip(r))
            .map(|((lo, hi), (m, r))| ((m - r) / (hi - lo)).powi(2))
            .sum();
        lambda * sum
    }
}

/// The knobs in the order of the outputs of `Mlp`.
pub fn knobs_flat(k: &Knobs) -> [f64; N_KNOBS] {
    let mut out = [0.0; N_KNOBS];
    out[..BUCKETS].copy_from_slice(&k.lean);
    out[BUCKETS..2 * BUCKETS].copy_from_slice(&k.fade);
    out[2 * BUCKETS] = k.take_margin;
    out[2 * BUCKETS + 1] = k.width;
    out[2 * BUCKETS + 2] = k.requote;
    out
}

/// The range of each output of `Mlp`.
pub fn ranges() -> [(f64, f64); N_KNOBS] {
    std::array::from_fn(|k| match k {
        k if k < BUCKETS => LEAN_RANGE,
        k if k < 2 * BUCKETS => FADE_RANGE,
        k if k == 2 * BUCKETS => TAKE_RANGE,
        k if k == 2 * BUCKETS + 1 => WIDTH_RANGE,
        _ => REQUOTE_RANGE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_mode_moves() {
        let n = Mlp::n_params(4);
        let all: Vec<usize> = (0..n).collect();
        assert_eq!(Mode::Free.moved(4), all);
        // b2 is last: the knobs' biases.
        assert_eq!(
            Mode::State {
                lambda: 1.0,
                activity_lambda: 1.0
            }
            .moved(4),
            all[..n - N_KNOBS]
        );
        assert_eq!(Mode::Bias.moved(4), all[n - N_KNOBS..]);
    }

    #[test]
    fn the_full_parameters_keep_what_is_not_moved() {
        let start: Vec<f64> = (0..Mlp::n_params(2)).map(|i| i as f64).collect();
        let n = start.len();
        let x = vec![-1.0; N_KNOBS];
        let p = Mode::Bias.full(2, &start, &x);
        assert_eq!(p[..n - N_KNOBS], start[..n - N_KNOBS]);
        assert!(p[n - N_KNOBS..].iter().all(|v| (v + 1.0).abs() < 1e-15));
        assert_eq!(Mode::Free.full(2, &start, &start), start);
    }

    #[test]
    fn a_hand_computed_activity_penalty() {
        let m = Mode::State {
            lambda: 2e6,
            activity_lambda: 2e7,
        };
        // IDB 60 against 100: 0.9 - 0.6 = 0.3 short, 0.09; share 0.40 against 0.40: none.
        // 2e7 · 0.09 = 1 800 000.
        let got = m.activity_penalty(60.0, 100.0, 0.40, 0.40);
        assert!((got - 1_800_000.0).abs() < 1e-6, "{got}");
        // A quarter below Rules on IDB: 0.15 short, 2e7 · 0.0225 = 450 000.
        let got = m.activity_penalty(75.0, 100.0, 0.40, 0.40);
        assert!((got - 450_000.0).abs() < 1e-6, "{got}");
        // Within 10 %, or above: nothing.
        assert!(m.activity_penalty(95.0, 100.0, 0.37, 0.40).abs() < 1e-12);
        assert!(m.activity_penalty(130.0, 100.0, 0.50, 0.40).abs() < 1e-12);
        // Share 0.20 against 0.40: 0.4 short, 0.16; IDB 80 against 100: 0.1 short, 0.01.
        // 2e7 · 0.17 = 3 400 000.
        let got = m.activity_penalty(80.0, 100.0, 0.20, 0.40);
        assert!((got - 3_400_000.0).abs() < 1e-6, "{got}");
        // Rules did nothing: no ratio, no price. Other modes never pay.
        assert!(m.activity_penalty(0.0, 0.0, 0.0, 0.0).abs() < 1e-12);
        assert!(Mode::Bias.activity_penalty(10.0, 100.0, 0.1, 0.4).abs() < 1e-12);
        assert!(Mode::Free.activity_penalty(10.0, 100.0, 0.1, 0.4).abs() < 1e-12);
    }

    #[test]
    fn a_hand_computed_knob_penalty() {
        let rules = Knobs {
            lean: [0.5; BUCKETS],
            fade: [0.5; BUCKETS],
            take_margin: 1.0,
            width: 1.0,
            requote: 1.0,
        };
        let mut day = knobs_flat(&rules);
        // Width 1.35 on a range of 0.7: (0.35/0.7)² = 0.25; lean of one bucket 0.6 on a range
        // of 1: 0.01. At lambda 2 000 000: 2e6 · 0.26 = 520 000.
        day[2 * BUCKETS + 1] = 1.35;
        day[0] = 0.6;
        let m = Mode::State {
            lambda: 2e6,
            activity_lambda: 2e7,
        };
        let got = m.knob_penalty(&day, &rules);
        assert!((got - 520_000.0).abs() < 1e-6, "{got}");
        assert!(Mode::Free.knob_penalty(&day, &rules).abs() < 1e-12);
        assert!(Mode::Bias.knob_penalty(&day, &rules).abs() < 1e-12);
    }
}
