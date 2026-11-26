//! Flow impact: propagator model, linear in DV01, spread over the curve.
//!
//! A flow of signed risk q (EUR/bp, + = paid / bought inflation) at tenor a moves the fair of
//! tenor b by k(a, b) · λ·q · (φ + (1 − φ)·e^{−(t − t0)/τ}) bp: a permanent share φ plus a
//! temporary part that decays with time constant τ. k is a Gaussian of ln a − ln b, 1 at a.
//!
//! Why linear: it is the only shape that cannot be pumped. A permanent impact that is not
//! linear in size can be farmed by round trips (Huberman and Stanzl, "Price manipulation and
//! quasi-arbitrage", Econometrica 2004), and so can a temporary one that decays
//! exponentially (Gatheral, "No-dynamic-arbitrage and market impact", Quantitative Finance
//! 2010): the square root of each fill let 25 × 1mm move as much as 625mm at once. A
//! symmetric, positive definite k extends this across tenors.
//! ✗ Square root of the size: realistic for one large order, but not additive.

use infl_core::{SimTime, Tenor};

/// Impact parameters (placeholders, reference/assumptions.md).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImpactParams {
    /// λ: bp of impact per EUR/bp of flow.
    pub bp_per_dv01: f64,
    pub permanent_share: f64,
    pub decay_ms: f64,
    /// Standard deviation of the tenor kernel, in ln(years).
    pub tenor_sd: f64,
}

impl Default for ImpactParams {
    /// Design review: 100mm of 10y (92k EUR/bp) moves the 10y by 0.5 bp at once, 0.1 bp an
    /// hour later, and 60% of it is felt in the 7y.
    fn default() -> Self {
        Self {
            bp_per_dv01: 0.5 / 92_000.0,
            permanent_share: 0.2,
            decay_ms: 5.0 * 60_000.0,
            tenor_sd: 0.35,
        }
    }
}

impl ImpactParams {
    /// Impact in bp on the traded tenor, `dt_ms` after it traded, of a signed flow of `dv01`
    /// EUR/bp. `dt_ms` = 0 gives the full amplitude.
    pub fn kernel_bp(&self, dv01: f64, dt_ms: i64) -> f64 {
        let share = self.permanent_share + (1.0 - self.permanent_share) * self.decay(dt_ms);
        self.amplitude_bp(dv01) * share
    }

    /// Same, on tenor `onto` of a flow in tenor `from`.
    pub fn cross_bp(&self, from: Tenor, onto: Tenor, dv01: f64, dt_ms: i64) -> f64 {
        self.tenor_weight(from, onto) * self.kernel_bp(dv01, dt_ms)
    }

    /// Full impact in bp on the traded tenor at the time of a signed flow of `dv01`.
    pub fn amplitude_bp(&self, dv01: f64) -> f64 {
        self.bp_per_dv01 * dv01
    }

    /// Share of a flow's impact in `from` felt in `onto`.
    pub fn tenor_weight(&self, from: Tenor, onto: Tenor) -> f64 {
        let x = (f64::from(from.n_years()) / f64::from(onto.n_years())).ln() / self.tenor_sd;
        (-0.5 * x * x).exp()
    }

    /// Share of the temporary impact left after `dt_ms`.
    fn decay(&self, dt_ms: i64) -> f64 {
        (-(dt_ms as f64) / self.decay_ms).exp()
    }
}

/// Impact state of one pillar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Impact {
    permanent_bp: f64,
    /// Temporary impact at `as_of`.
    temporary_bp: f64,
    as_of: SimTime,
}

impl Impact {
    /// Adds a flow that moves this pillar by `amp_bp` at time `t`.
    pub fn add(&mut self, p: &ImpactParams, t: SimTime, amp_bp: f64) {
        let (permanent, temporary) = self.components(p, t);
        *self = Self {
            permanent_bp: permanent + p.permanent_share * amp_bp,
            temporary_bp: temporary + (1.0 - p.permanent_share) * amp_bp,
            as_of: t,
        };
    }

    /// (permanent, temporary) impact in bp at time `t`.
    pub fn components(&self, p: &ImpactParams, t: SimTime) -> (f64, f64) {
        let left = p.decay(t.0 - self.as_of.0);
        (self.permanent_bp, self.temporary_bp * left)
    }

    /// Total impact in bp at `t`.
    pub fn total(&self, p: &ImpactParams, t: SimTime) -> f64 {
        let (a, b) = self.components(p, t);
        a + b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(n: u32) -> Tenor {
        Tenor::years(n).unwrap()
    }

    #[test]
    fn golden_impact_decay() {
        let p = ImpactParams::default();
        let mut i = Impact::default();
        // 92k EUR/bp paid (100mm of 10y): 0.5 bp; permanent 20% = 0.1, temporary 0.4.
        i.add(&p, SimTime(0), p.amplitude_bp(92_000.0));
        let (perm, temp) = i.components(&p, SimTime(0));
        assert!((perm - 0.1).abs() < 1e-12 && (temp - 0.4).abs() < 1e-12);
        // After one decay constant (5 min): temp = 0.4·e^{−1}.
        let (perm, temp) = i.components(&p, SimTime(300_000));
        assert!((perm - 0.1).abs() < 1e-12);
        assert!((temp - 0.4 * (-1.0_f64).exp()).abs() < 1e-12);
        // The opposite flow cancels the permanent part; the temporary part is what had
        // decayed meanwhile: 0.4·e^{−1} − 0.4.
        i.add(&p, SimTime(300_000), p.amplitude_bp(-92_000.0));
        let (perm, temp) = i.components(&p, SimTime(300_000));
        assert!(perm.abs() < 1e-12);
        assert!((temp - 0.4 * ((-1.0_f64).exp() - 1.0)).abs() < 1e-12);
        assert!(i.total(&p, SimTime(100 * 300_000)).abs() < 1e-12);
    }

    #[test]
    fn golden_kernel_is_linear_in_dv01() {
        let p = ImpactParams::default();
        // dt = 0: 0.5 bp per 92k EUR/bp, odd in the flow; twice the risk moves twice as much.
        assert!((p.kernel_bp(92_000.0, 0) - 0.5).abs() < 1e-12);
        assert!((p.kernel_bp(-184_000.0, 0) + 1.0).abs() < 1e-12);
        // One decay constant: 0.5·(0.2 + 0.8·e^{−1}); then only the permanent 0.1 remains.
        let one_tau = 0.5 * (0.2 + 0.8 * (-1.0_f64).exp());
        assert!((p.kernel_bp(92_000.0, 300_000) - one_tau).abs() < 1e-12);
        assert!((p.kernel_bp(92_000.0, 100 * 300_000) - 0.1).abs() < 1e-12);
        assert!(p.kernel_bp(0.0, 0).abs() < 1e-12);
    }

    #[test]
    fn splitting_a_flow_does_not_change_its_impact() {
        // 25 × 1mm and 1 × 25mm of 10y (920 EUR/bp per mm) at once: 0.125 bp both ways.
        let p = ImpactParams::default();
        let (mut one, mut split) = (Impact::default(), Impact::default());
        one.add(&p, SimTime(0), p.amplitude_bp(23_000.0));
        for _ in 0..25 {
            split.add(&p, SimTime(0), p.amplitude_bp(920.0));
        }
        assert!((one.total(&p, SimTime(0)) - 0.125).abs() < 1e-12);
        for t in [0, 60_000, 3_600_000] {
            let d = one.total(&p, SimTime(t)) - split.total(&p, SimTime(t));
            assert!(d.abs() < 1e-12);
        }
        // One a second: within 10% at the end, the first ones having decayed for 24 s.
        let mut slow = Impact::default();
        for s in 0..25 {
            slow.add(&p, SimTime(s * 1000), p.amplitude_bp(920.0));
        }
        let end = slow.total(&p, SimTime(24_000));
        assert!(end < 0.125 && end > 0.9 * 0.125, "{end}");
    }

    #[test]
    fn golden_tenor_weights() {
        let p = ImpactParams::default();
        // exp(−ln(10/7)²/(2·0.35²)) = exp(−0.127217/0.245) = 0.594965;
        // exp(−ln(12/10)²/0.245) = exp(−0.0332411/0.245) = 0.873124.
        assert!((p.tenor_weight(ty(10), ty(7)) - 0.594_965).abs() < 1e-5);
        assert!((p.tenor_weight(ty(10), ty(12)) - 0.873_124).abs() < 1e-5);
        assert!((p.tenor_weight(ty(10), ty(10)) - 1.0).abs() < 1e-15);
        // Symmetric (buying a then selling b cannot be pumped), falling, and far apart none.
        assert!((p.tenor_weight(ty(2), ty(5)) - p.tenor_weight(ty(5), ty(2))).abs() < 1e-15);
        let w: Vec<f64> = [10, 12, 15, 20, 30]
            .iter()
            .map(|n| p.tenor_weight(ty(10), ty(*n)))
            .collect();
        assert!(w.windows(2).all(|x| x[1] < x[0]));
        assert!(p.tenor_weight(ty(1), ty(10)) < 1e-6);
    }

    #[test]
    fn impact_total_is_the_sum_of_kernels() {
        let p = ImpactParams {
            bp_per_dv01: 3e-6,
            permanent_share: 0.35,
            decay_ms: 90_000.0,
            tenor_sd: 0.5,
        };
        let mut i = Impact::default();
        i.add(&p, SimTime(0), p.amplitude_bp(40_000.0));
        i.add(&p, SimTime(60_000), p.amplitude_bp(-15_000.0));
        let t = SimTime(150_000);
        let want = p.kernel_bp(40_000.0, 150_000) + p.kernel_bp(-15_000.0, 90_000);
        assert!(want.abs() > 1e-3, "the check must not be vacuous");
        assert!((i.total(&p, t) - want).abs() < 1e-12);
    }
}
