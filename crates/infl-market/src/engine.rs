//! The latent fair-value HICPxT ZC curve.
//!
//! BE(τ, t) = BE_open(τ) + Σ_k β_k(τ)·X_k(t) + γ_Brent(τ)·100·ln(B_t/B_open)
//!          + β_risk·z_t + flash jumps(τ) + ε_τ(t) + impact_τ(t)        (all in bp)
//!
//! X_k: level/slope/curvature OU factors; ε: fast mean-reverting per-pillar noise.
//! Driven only by `step(t)` calls and inputs; the RNG is seeded from the session seed.

use infl_core::{DriverId, MacroPrint, SimTime, Tenor, rng::stream_seed};
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

use crate::impact::{Impact, ImpactParams};
use crate::macro_jump::{ReadAcross, print_jump_bp};
use crate::params::{FactorParams, MarketParams};
use crate::source::MarketInput;

/// Market engine state.
#[derive(Clone, Debug)]
pub struct MarketEngine {
    params: MarketParams,
    impact_params: ImpactParams,
    pillars: Vec<Tenor>,
    open_bp: Vec<f64>,
    factors: [f64; 3],
    idio: Vec<f64>,
    jumps_bp: Vec<f64>,
    /// What the day's prints have told, for the read-across of the EA flash.
    read_across: ReadAcross,
    impact: Vec<Impact>,
    brent_open: Option<f64>,
    brent: Option<f64>,
    risk_off: f64,
    t: SimTime,
    rng: ChaCha8Rng,
}

pub(crate) fn ou_step(x: f64, p: FactorParams, dt_days: f64, z: f64) -> f64 {
    if dt_days <= 0.0 {
        return x;
    }
    let decay = (-p.kappa * dt_days).exp();
    let sd = if p.kappa > 0.0 {
        p.sigma * ((1.0 - decay * decay) / (2.0 * p.kappa)).sqrt()
    } else {
        p.sigma * dt_days.sqrt()
    };
    x * decay + sd * z
}

impl MarketEngine {
    /// `open` = opening ZC mids (decimal) by pillar; `seed` = session master seed.
    pub fn new(params: MarketParams, open: &[(Tenor, f64)], t0: SimTime, seed: u64) -> Self {
        let n = open.len();
        Self {
            params,
            impact_params: ImpactParams::default(),
            pillars: open.iter().map(|(t, _)| *t).collect(),
            open_bp: open.iter().map(|(_, r)| r * 10_000.0).collect(),
            factors: [0.0; 3],
            idio: vec![0.0; n],
            jumps_bp: vec![0.0; n],
            read_across: ReadAcross::default(),
            impact: vec![Impact::default(); n],
            brent_open: None,
            brent: None,
            risk_off: 0.0,
            t: t0,
            rng: ChaCha8Rng::seed_from_u64(stream_seed(seed, "market")),
        }
    }

    pub fn time(&self) -> SimTime {
        self.t
    }

    pub fn pillars(&self) -> &[Tenor] {
        &self.pillars
    }

    pub fn brent(&self) -> Option<f64> {
        self.brent
    }

    /// Advances diffusion to time `t` (no-op if `t` is not later).
    pub fn step(&mut self, t: SimTime) {
        let dt = t.days_since(self.t);
        if dt <= 0.0 {
            return;
        }
        for k in 0..3 {
            let z: f64 = StandardNormal.sample(&mut self.rng);
            self.factors[k] = ou_step(self.factors[k], self.params.factors[k], dt, z);
        }
        for i in 0..self.idio.len() {
            let z: f64 = StandardNormal.sample(&mut self.rng);
            self.idio[i] = ou_step(self.idio[i], self.params.idio, dt, z);
        }
        self.t = t;
    }

    /// Applies an exogenous input at the current time.
    pub fn apply(&mut self, input: &MarketInput) {
        match input {
            MarketInput::Driver {
                driver: DriverId::Brent,
                value,
            } => {
                if self.brent_open.is_none() {
                    self.brent_open = Some(*value);
                }
                self.brent = Some(*value);
            }
            MarketInput::Driver {
                driver: DriverId::RiskOff,
                value,
            } => self.risk_off = *value,
            MarketInput::Print(p) => self.apply_print(p),
            MarketInput::Headline(_) => {}
        }
    }

    fn apply_print(&mut self, p: &MacroPrint) {
        let shock = self.read_across.take(&self.params, p);
        for (i, tenor) in self.pillars.iter().enumerate() {
            self.jumps_bp[i] += print_jump_bp(&self.params, &shock, f64::from(tenor.n_years()));
        }
    }

    /// Parameters of the fair.
    pub fn params(&self) -> &MarketParams {
        &self.params
    }

    /// Parameters of the flow impact.
    pub fn impact_params(&self) -> &ImpactParams {
        &self.impact_params
    }

    /// Records one parent order's flow at pillar index `i` (signed EUR/bp, + = paid).
    pub fn add_flow(&mut self, i: usize, dv01: f64) {
        let p = self.impact_params;
        let amp = p.amplitude_bp(dv01);
        for (impact, onto) in self.impact.iter_mut().zip(&self.pillars) {
            impact.add(&p, self.t, p.tenor_weight(self.pillars[i], *onto) * amp);
        }
    }

    /// Fair ZC rate at pillar `i`, in bp.
    pub fn fair_bp(&self, i: usize) -> f64 {
        let tau = f64::from(self.pillars[i].n_years());
        let l = self.params.loadings(tau);
        let factors: f64 = (0..3).map(|k| l[k] * self.factors[k]).sum();
        let brent = match (self.brent, self.brent_open) {
            (Some(b), Some(b0)) => self.params.brent_beta(tau) * 100.0 * (b / b0).ln(),
            _ => 0.0,
        };
        self.open_bp[i]
            + factors
            + brent
            + self.params.risk_off_beta * self.risk_off
            + self.jumps_bp[i]
            + self.idio[i]
            + self.impact[i].total(&self.impact_params, self.t)
    }

    /// Fair curve: (tenor, rate in percent).
    pub fn fair_curve(&self) -> Vec<(Tenor, f64)> {
        (0..self.pillars.len())
            .map(|i| (self.pillars[i], self.fair_bp(i) / 100.0))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Vec<(Tenor, f64)> {
        [(1, 0.0245), (2, 0.0225), (10, 0.0209), (30, 0.0224)]
            .iter()
            .map(|(n, r)| (Tenor::years(*n).unwrap(), *r))
            .collect()
    }

    fn quiet() -> MarketEngine {
        MarketEngine::new(
            MarketParams::default().without_noise(),
            &open(),
            SimTime::from_hms(7, 0, 0),
            42,
        )
    }

    #[test]
    fn no_noise_no_inputs_keeps_open() {
        let mut m = quiet();
        m.step(SimTime::from_hms(18, 0, 0));
        assert!((m.fair_bp(0) - 245.0).abs() < 1e-9);
        assert!((m.fair_bp(3) - 224.0).abs() < 1e-9);
    }

    #[test]
    fn golden_brent_move() {
        let mut m = quiet();
        m.apply(&MarketInput::Driver {
            driver: DriverId::Brent,
            value: 80.0,
        });
        m.apply(&MarketInput::Driver {
            driver: DriverId::Brent,
            value: 88.0,
        });
        // +10% → 100·ln(1.1) = 9.531018 "%" × γ(1y) = (1.4e^{−0.25} + 0.3)
        let expected = (1.4 * (-0.25_f64).exp() + 0.3) * 100.0 * 1.1_f64.ln();
        assert!((m.fair_bp(0) - 245.0 - expected).abs() < 1e-9);
        assert!(m.fair_bp(0) - 245.0 > m.fair_bp(2) - 209.0);
    }

    #[test]
    fn golden_flash_jump_applied() {
        use infl_core::PrintKind;
        let mut m = quiet();
        let print = |kind, actual, consensus| MacroPrint {
            id: "x".into(),
            kind,
            actual,
            consensus,
            prior: 1.7,
        };
        m.apply(&MarketInput::Print(print(
            PrintKind::HicpFlashHeadline,
            1.9,
            1.7,
        )));
        m.apply(&MarketInput::Print(print(
            PrintKind::HicpFlashCore,
            2.4,
            2.2,
        )));
        // 1y: 14 bp (headline) + 12·e^{−0.2}·0.2 (core) = 14 + 1.964984 bp.
        let expected = 14.0 + 12.0 * (-0.2_f64).exp() * 0.2;
        assert!((m.fair_bp(0) - 245.0 - expected).abs() < 1e-6);
    }

    #[test]
    fn golden_flow_moves_its_pillar_and_its_neighbours() {
        let mut m = quiet();
        m.add_flow(2, 92_000.0);
        // 10y: 0.5 bp. 30y: 0.5·exp(−ln(3)²/0.245) = 0.5·0.007253 = 0.003627 bp. 2y and
        // 1y: exp(−ln(5)²/0.245) = 2.6e-5, nothing.
        assert!((m.fair_bp(2) - 209.0 - 0.5).abs() < 1e-9);
        assert!((m.fair_bp(3) - 224.0 - 0.003_627).abs() < 1e-5);
        assert!((m.fair_bp(1) - 225.0).abs() < 1e-4 && (m.fair_bp(0) - 245.0).abs() < 1e-4);
        // The same risk sold back in the 30y leaves the opposite impact there: the kernel is
        // symmetric in EUR/bp.
        let mut n = quiet();
        n.add_flow(3, 92_000.0);
        assert!((n.fair_bp(2) - 209.0 - (m.fair_bp(3) - 224.0)).abs() < 1e-12);
    }

    #[test]
    fn same_seed_same_path_different_seed_differs() {
        let run = |seed| {
            let mut m = MarketEngine::new(MarketParams::default(), &open(), SimTime(0), seed);
            for s in 1..=600 {
                m.step(SimTime(s * 1000));
            }
            m.fair_curve()
        };
        assert_eq!(run(42), run(42));
        assert_ne!(run(42), run(43));
    }
}
