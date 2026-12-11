//! The latent FR–EA spread (M8, journal header flag `frcpi`): one OU factor in bp, common to
//! every tenor, added to the scenario's opening FR–EA curve (PLAN.md §3.1, "FR–EA spread
//! factor"). Its own RNG stream `frcpi`, derived from the master seed: building it, or not,
//! moves no other stream.

use infl_core::SimTime;
use infl_core::rng::stream_seed;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal};

use crate::engine::ou_step;
use crate::params::FactorParams;

/// The FR–EA spread factor.
#[derive(Clone, Debug)]
pub struct FrSpreadFactor {
    x_bp: f64,
    params: FactorParams,
    t: SimTime,
    rng: ChaCha8Rng,
}

impl FrSpreadFactor {
    /// At zero at `t0`; `half_life_days` and `vol_bp_per_sqrt_day` per 24h day, as the factors of
    /// the engine.
    pub fn new(seed: u64, half_life_days: f64, vol_bp_per_sqrt_day: f64, t0: SimTime) -> Self {
        Self {
            x_bp: 0.0,
            params: FactorParams {
                kappa: std::f64::consts::LN_2 / half_life_days,
                sigma: vol_bp_per_sqrt_day,
            },
            t: t0,
            rng: ChaCha8Rng::seed_from_u64(stream_seed(seed, "frcpi")),
        }
    }

    /// Value now, bp.
    pub fn bp(&self) -> f64 {
        self.x_bp
    }

    /// Advances to `t` (no-op if `t` is not later).
    pub fn step(&mut self, t: SimTime) {
        let dt = t.days_since(self.t);
        if dt <= 0.0 {
            return;
        }
        let z: f64 = StandardNormal.sample(&mut self.rng);
        self.x_bp = ou_step(self.x_bp, self.params, dt, z);
        self.t = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(seed: u64) -> Vec<f64> {
        let t0 = SimTime::from_hms(7, 0, 0);
        let mut f = FrSpreadFactor::new(seed, 5.0, 1.5, t0);
        (1..=600)
            .map(|k| {
                f.step(t0.plus(k * 1000));
                f.bp()
            })
            .collect()
    }

    #[test]
    fn the_same_seed_gives_the_same_path() {
        assert_eq!(path(42), path(42));
        assert_ne!(path(42), path(43));
    }

    #[test]
    fn golden_spread_of_the_factor_after_a_day() {
        // Exact OU: Var = σ²·(1 − e^{−2κ})/(2κ) after one day, κ = ln 2 / 5 = 0.138629:
        // 2.25 · (1 − e^{−0.277259}) / 0.277259 = 2.25 · 0.875251 = 1.96932, sd 1.4033 bp.
        let t0 = SimTime::from_hms(0, 0, 0);
        let n = 4000;
        let var = (0..n)
            .map(|seed| {
                let mut f = FrSpreadFactor::new(seed, 5.0, 1.5, t0);
                f.step(t0.plus(24 * 3_600_000));
                f.bp() * f.bp()
            })
            .sum::<f64>()
            / n as f64;
        // 4000 draws: the sample variance is within ±2.2% at one standard error.
        assert!((var / 1.969_32 - 1.0).abs() < 0.07, "{var}");
    }

    #[test]
    fn without_volatility_it_stays_at_zero() {
        let t0 = SimTime::from_hms(7, 0, 0);
        let mut f = FrSpreadFactor::new(1, 5.0, 0.0, t0);
        f.step(t0.plus(3_600_000));
        assert!(f.bp().abs() < 1e-15);
    }
}
