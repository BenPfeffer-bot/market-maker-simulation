//! Market engine parameters. All values are v1 placeholders to be calibrated with desk
//! input (PLAN.md Q10) and documented per scenario in M11.

/// OU factor parameters. `sigma` is in bp per √day (24h), `kappa` per day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FactorParams {
    pub kappa: f64,
    pub sigma: f64,
}

/// Engine parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct MarketParams {
    /// Level, slope, curvature factors (bp).
    pub factors: [FactorParams; 3],
    /// Nelson–Siegel decay, years: slope loading (1 − e^{−τ/λ})/(τ/λ).
    pub ns_lambda: f64,
    /// Per-pillar idiosyncratic noise (fast mean-reverting).
    pub idio: FactorParams,
    /// Brent beta γ(τ) = b0·e^{−τ/τ0} + b_inf, in bp of BE per 1% Brent move.
    pub brent_b0: f64,
    pub brent_tau0: f64,
    pub brent_binf: f64,
    /// Risk-off beta, bp per unit z-score (negative: risk-off lowers breakevens).
    pub risk_off_beta: f64,
    /// Share of a headline flash surprise assumed to persist in the index level.
    pub flash_persistence: f64,
    /// Core surprise loading c(τ) = core_c0·e^{−τ/core_tau}, bp per pp of core surprise.
    pub core_c0: f64,
    pub core_tau: f64,
    /// The macro prints of `macro.toml` (header flag `macro`).
    pub macro_prints: crate::MacroParams,
}

impl Default for MarketParams {
    fn default() -> Self {
        Self {
            factors: [
                FactorParams {
                    kappa: 0.05,
                    sigma: 2.0,
                },
                FactorParams {
                    kappa: 0.05,
                    sigma: 2.5,
                },
                FactorParams {
                    kappa: 0.05,
                    sigma: 1.5,
                },
            ],
            ns_lambda: 3.0,
            idio: FactorParams {
                kappa: 20.0,
                sigma: 0.3,
            },
            brent_b0: 1.4,
            brent_tau0: 4.0,
            brent_binf: 0.3,
            risk_off_beta: -2.0,
            flash_persistence: 0.7,
            core_c0: 12.0,
            core_tau: 5.0,
            macro_prints: crate::MacroParams::default(),
        }
    }
}

impl MarketParams {
    /// Same parameters with all stochastic terms switched off (for tests and sanity runs).
    pub fn without_noise(mut self) -> Self {
        for f in &mut self.factors {
            f.sigma = 0.0;
        }
        self.idio.sigma = 0.0;
        self
    }

    /// Factor loadings at tenor `tau` (years): level, slope, curvature.
    pub fn loadings(&self, tau: f64) -> [f64; 3] {
        let x = tau / self.ns_lambda;
        let slope = (1.0 - (-x).exp()) / x;
        [1.0, slope, slope - (-x).exp()]
    }

    /// Brent beta at tenor `tau`, bp per 1% Brent move.
    pub fn brent_beta(&self, tau: f64) -> f64 {
        self.brent_b0 * (-tau / self.brent_tau0).exp() + self.brent_binf
    }

    /// Jump (bp) of the `tau`-year ZC rate for a headline surprise `s_h` and a core
    /// surprise `s_c` (both in percentage points).
    ///
    /// Headline: a y/y surprise of s pp lifts the reference-month index level by ≈ s%.
    /// If a share p persists in all later fixings, an N-year ZC rate moves by ≈ p·s%/N,
    /// i.e. 100·p·s/N bp. Core: a longer-lived expectations effect c(τ)·s_c.
    pub fn flash_jump_bp(&self, tau: f64, s_h: f64, s_c: f64) -> f64 {
        100.0 * self.flash_persistence * s_h / tau
            + self.core_c0 * (-tau / self.core_tau).exp() * s_c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_flash_jump() {
        let p = MarketParams::default();
        // Headline +0.2pp, core 0: 1y = 100·0.7·0.2/1 = 14 bp; 10y = 1.4 bp.
        assert!((p.flash_jump_bp(1.0, 0.2, 0.0) - 14.0).abs() < 1e-12);
        assert!((p.flash_jump_bp(10.0, 0.2, 0.0) - 1.4).abs() < 1e-12);
        // Core +0.2pp at 5y: 12·e^{−1}·0.2 = 0.882886… bp.
        assert!((p.flash_jump_bp(5.0, 0.0, 0.2) - 12.0 * (-1.0_f64).exp() * 0.2).abs() < 1e-12);
    }

    #[test]
    fn golden_brent_beta_decays() {
        let p = MarketParams::default();
        // 2y: 1.4·e^{−0.5} + 0.3 = 1.149143…; 10y: 1.4·e^{−2.5} + 0.3 = 0.414919…
        assert!((p.brent_beta(2.0) - (1.4 * (-0.5_f64).exp() + 0.3)).abs() < 1e-12);
        assert!((p.brent_beta(10.0) - 0.414_919).abs() < 1e-6);
        assert!(p.brent_beta(1.0) > p.brent_beta(5.0) && p.brent_beta(5.0) > p.brent_beta(30.0));
    }

    #[test]
    fn loadings_shape() {
        let p = MarketParams::default();
        let short = p.loadings(1.0);
        let long = p.loadings(30.0);
        assert!((short[0] - 1.0).abs() < 1e-15);
        assert!(short[1] > long[1]);
        assert!(p.loadings(3.0)[2] > short[2] && p.loadings(3.0)[2] > long[2]);
    }
}
