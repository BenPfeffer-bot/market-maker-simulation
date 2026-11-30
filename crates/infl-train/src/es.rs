//! Antithetic evolution strategies (Salimans et al. 2017, "Evolution Strategies as a Scalable
//! Alternative to Reinforcement Learning", arXiv:1703.03864), with centred-rank fitness shaping
//! (Wierstra et al. 2014, "Natural Evolution Strategies", JMLR 15).
//!
//! A generation draws `pairs` noise vectors ε from its own stream, derived from the seed and the
//! generation, and evaluates θ + σε and θ − σε. The update is plain gradient ascent:
//! θ ← θ + α / (n σ) · Σ uᵢ εᵢ, where uᵢ is the centred rank of candidate i and n the number of
//! candidates.

/// SplitMix64 (Steele, Lea, Flood 2014, "Fast splittable pseudorandom number generators";
/// reference code by S. Vigna, <https://prng.di.unimi.it/splitmix64.c>).
#[derive(Clone, Debug)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1), 53 bits.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Standard normal, Box-Muller.
    pub fn normal(&mut self) -> f64 {
        // 1 - u is in (0, 1], so its log is finite. The sine of the pair is not used.
        let u1 = 1.0 - self.next_f64();
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// Centred ranks in [-0.5, 0.5]: the worst gets -0.5, the best 0.5; ties are broken by index.
pub fn centred_ranks(fitness: &[f64]) -> Vec<f64> {
    let n = fitness.len();
    let mut order: Vec<usize> = (0..n).collect();
    // A stable sort keeps the lower index first among equals; NaN sorts as the worst.
    order.sort_by(|&a, &b| {
        let key = |i: usize| {
            if fitness[i].is_nan() {
                f64::NEG_INFINITY
            } else {
                fitness[i]
            }
        };
        key(a).total_cmp(&key(b))
    });
    let mut ranks = vec![0.0; n];
    let top = (n.max(2) - 1) as f64;
    for (rank, &i) in order.iter().enumerate() {
        ranks[i] = rank as f64 / top - 0.5;
    }
    ranks
}

/// The state of a run.
#[derive(Clone, Debug)]
pub struct Es {
    pub params: Vec<f64>,
    pub sigma: f64,
    pub step: f64,
    pub pairs: usize,
    seed: u64,
    generation: u64,
}

impl Es {
    pub fn new(params: Vec<f64>, sigma: f64, step: f64, pairs: usize, seed: u64) -> Self {
        Self {
            params,
            sigma,
            step,
            pairs,
            seed,
            generation: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The candidates of this generation: θ + σεᵢ at 2i, θ − σεᵢ at 2i + 1.
    pub fn candidates(&self) -> Vec<Vec<f64>> {
        let mut out = Vec::with_capacity(2 * self.pairs);
        for eps in self.noise() {
            let at = |sign: f64| {
                let p = self.params.iter().zip(&eps);
                p.map(|(t, e)| t + sign * self.sigma * e).collect()
            };
            out.push(at(1.0));
            out.push(at(-1.0));
        }
        out
    }

    /// Moves θ by the fitness of the candidates, in their order, and starts the next generation.
    pub fn update(&mut self, fitness: &[f64]) {
        assert_eq!(fitness.len(), 2 * self.pairs, "one fitness per candidate");
        let u = centred_ranks(fitness);
        let n = fitness.len() as f64;
        let mut grad = vec![0.0; self.params.len()];
        for (i, eps) in self.noise().iter().enumerate() {
            let w = u[2 * i] - u[2 * i + 1];
            for (g, e) in grad.iter_mut().zip(eps) {
                *g += w * e;
            }
        }
        let scale = self.step / (n * self.sigma);
        for (t, g) in self.params.iter_mut().zip(&grad) {
            *t += scale * g;
        }
        self.generation += 1;
    }

    /// The noise of this generation, one vector per pair, from its own stream.
    fn noise(&self) -> Vec<Vec<f64>> {
        let mut mix = SplitMix64::new(self.seed);
        let stream = mix.next_u64() ^ self.generation.wrapping_mul(0xd1b5_4a32_d192_ed03);
        let mut rng = SplitMix64::new(stream);
        let dim = self.params.len();
        (0..self.pairs)
            .map(|_| (0..dim).map(|_| rng.normal()).collect())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix_matches_the_reference_outputs() {
        // splitmix64.c with x = 0: the first three outputs.
        let mut r = SplitMix64::new(0);
        assert_eq!(r.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(r.next_u64(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(r.next_u64(), 0x06c4_5d18_8009_454f);
    }

    #[test]
    fn uniforms_are_in_the_unit_interval_and_normals_are_standard() {
        let mut r = SplitMix64::new(7);
        let n = 100_000;
        let u: Vec<f64> = (0..n).map(|_| r.next_f64()).collect();
        assert!(u.iter().all(|x| (0.0..1.0).contains(x)));
        let z: Vec<f64> = (0..n).map(|_| r.normal()).collect();
        let mean = z.iter().sum::<f64>() / n as f64;
        let var = z.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n as f64;
        // Standard errors: 1/sqrt(n) = 0.003 for the mean, sqrt(2/n) = 0.0045 for the variance.
        assert!(mean.abs() < 0.015, "{mean}");
        assert!((var - 1.0).abs() < 0.025, "{var}");
    }

    #[test]
    fn ranks_are_centred_and_ties_go_by_index() {
        // Sorted: 1.0 (index 1) < 2.0 (index 2) < 3.0 (index 0); ranks 0, 1, 2 over n - 1 = 2,
        // less one half.
        let got = centred_ranks(&[3.0, 1.0, 2.0]);
        let want = [0.5, -0.5, 0.0];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-12, "{got:?}");
        }
        // Equal: the first is ranked lower.
        let got = centred_ranks(&[5.0, 5.0]);
        assert!((got[0] + 0.5).abs() < 1e-12 && (got[1] - 0.5).abs() < 1e-12);
    }

    #[test]
    fn candidates_come_in_antithetic_pairs_around_the_parameters() {
        let es = Es::new(vec![1.0, -2.0, 0.5], 0.1, 0.05, 4, 42);
        let c = es.candidates();
        assert_eq!(c.len(), 8);
        for pair in c.chunks(2) {
            for k in 0..3 {
                let mid = (pair[0][k] + pair[1][k]) / 2.0;
                assert!((mid - es.params[k]).abs() < 1e-12);
            }
            assert!(pair[0] != pair[1]);
        }
        // Each pair has its own noise.
        assert!(c[0] != c[2]);
    }

    #[test]
    fn a_hand_computed_update() {
        // One pair, one parameter: θ = 0, σ = 0.5, α = 0.2; candidates θ ± σε. The + candidate
        // is the better one: ranks (+0.5, -0.5). Gradient: (0.5 ε - 0.5 (-ε)) / (2 · 0.5) = ε,
        // so θ' = 0.2 ε, whatever ε is.
        let mut es = Es::new(vec![0.0], 0.5, 0.2, 1, 3);
        let c = es.candidates();
        let eps = (c[0][0] - 0.0) / 0.5;
        es.update(&[1.0, 0.0]);
        assert!(
            (es.params[0] - 0.2 * eps).abs() < 1e-12,
            "{} {eps}",
            es.params[0]
        );
        assert_eq!(es.generation(), 1);
    }

    const TARGET: [f64; 5] = [1.0, -2.0, 3.0, 0.5, -1.5];

    /// The toy: f(θ) = -|θ - target|², from θ = 0; the parameters after `gens`.
    fn toy(seed: u64, gens: usize) -> Vec<f64> {
        let mut es = Es::new(vec![0.0; 5], 0.1, 0.1, 16, seed);
        let f = |p: &Vec<f64>| {
            -p.iter()
                .zip(TARGET)
                .map(|(x, t)| (x - t).powi(2))
                .sum::<f64>()
        };
        for _ in 0..gens {
            let fitness: Vec<f64> = es.candidates().iter().map(f).collect();
            es.update(&fitness);
        }
        es.params
    }

    #[test]
    fn it_converges_on_a_quadratic() {
        let p = toy(1, 300);
        let dist = p
            .iter()
            .zip(TARGET)
            .map(|(x, t)| (x - t).powi(2))
            .sum::<f64>()
            .sqrt();
        // From a distance of 4.06.
        assert!(dist < 0.1, "{dist}");
    }

    #[test]
    fn the_same_seed_gives_the_same_parameters_bit_for_bit() {
        let bits = |v: Vec<f64>| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(toy(9, 50)), bits(toy(9, 50)));
        assert_ne!(bits(toy(9, 50)), bits(toy(10, 50)));
    }
}
