//! The starting point of a run: a net that gives the knobs of `Rules`, whatever it sees.
//!
//! `w2 = 0`, so every knob is its output bias through the squashing of `Mlp`
//! (`lo + (hi - lo)(1 + tanh b2)/2`): `b2 = atanh(2 (k - lo)/(hi - lo) - 1)`, the argument
//! clamped to ±tanh(3) for a knob at the edge of its range. `w1` is drawn from the seed (normal,
//! sd 1/√features) and `b1 = 0`, so the hidden units already see the features and a step on
//! `w2` changes the knobs from the first generation.

use crate::es::SplitMix64;
use infl_agents::policy::{
    FADE_RANGE, Knobs, LEAN_RANGE, Mlp, N_FEATURES, N_KNOBS, REQUOTE_RANGE, TAKE_RANGE, WIDTH_RANGE,
};

/// The flat parameters of a `hidden`-wide net that gives `rules`.
pub fn rules_params(hidden: usize, rules: &Knobs, seed: u64) -> Vec<f64> {
    let mut rng = SplitMix64::new(seed ^ 0x0000_696e_6974);
    let sd = 1.0 / (N_FEATURES as f64).sqrt();
    let w1 = (0..hidden * N_FEATURES).map(|_| sd * rng.normal());
    let b1 = std::iter::repeat_n(0.0, hidden);
    let w2 = std::iter::repeat_n(0.0, N_KNOBS * hidden);
    let edge = 3.0_f64.tanh();
    let bias = |k: f64, (lo, hi): (f64, f64)| {
        (2.0 * (k - lo) / (hi - lo) - 1.0)
            .clamp(-edge, edge)
            .atanh()
    };
    let b2 = rules
        .lean
        .iter()
        .map(|k| bias(*k, LEAN_RANGE))
        .chain(rules.fade.iter().map(|k| bias(*k, FADE_RANGE)))
        .chain([
            bias(rules.take_margin, TAKE_RANGE),
            bias(rules.width, WIDTH_RANGE),
            bias(rules.requote, REQUOTE_RANGE),
        ]);
    let p: Vec<f64> = w1.chain(b1).chain(w2).chain(b2).collect();
    debug_assert_eq!(p.len(), Mlp::n_params(hidden));
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::es::SplitMix64;
    use infl_agents::Temperament;
    use infl_agents::policy::{Features, Policy, Rules};

    fn temperament(width: f64, requote_s: i64, aggressiveness: f64, lean: f64) -> Temperament {
        Temperament {
            width,
            requote_ms: requote_s * 1000,
            reaction_ms: 1000,
            aggressiveness,
            lean,
        }
    }

    #[test]
    fn the_starting_net_gives_the_knobs_of_rules_whatever_it_sees() {
        // KDM and HLB of scenarios/banks.toml.
        for t in [
            temperament(1.0, 6, 0.9, 0.7),
            temperament(1.1, 12, 0.2, 0.3),
        ] {
            let rules = Rules::new(&t).knobs(&Features::default());
            let p = rules_params(8, &rules, 7);
            assert_eq!(p.len(), Mlp::n_params(8));
            let mlp = Mlp::from_params(8, &p);
            let mut rng = SplitMix64::new(1);
            for _ in 0..20 {
                let f = Features(std::array::from_fn(|_| 2.0 * rng.next_f64() - 1.0));
                let k = mlp.knobs(&f);
                let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
                assert!(
                    k.lean.iter().zip(rules.lean).all(|(a, b)| close(*a, b)),
                    "{k:?}"
                );
                assert!(
                    k.fade.iter().zip(rules.fade).all(|(a, b)| close(*a, b)),
                    "{k:?}"
                );
                assert!(close(k.take_margin, rules.take_margin), "{k:?}");
                assert!(
                    close(k.width, rules.width) && close(k.requote, rules.requote),
                    "{k:?}"
                );
            }
            // w1 drawn, w2 zero.
            let w1 = &p[..8 * N_FEATURES];
            assert!(w1.iter().filter(|x| x.abs() > 0.0).count() == w1.len());
            let w2 = &p[8 * N_FEATURES + 8..][..N_KNOBS * 8];
            assert!(w2.iter().all(|x| x.abs() < 1e-300));
        }
    }

    #[test]
    fn a_knob_at_the_edge_of_its_range_stays_finite() {
        let rules = Rules::new(&temperament(1.0, 10, 0.0, 0.0)).knobs(&Features::default());
        let p = rules_params(4, &rules, 1);
        assert!(p.iter().all(|x| x.is_finite()));
        let k = Mlp::from_params(4, &p).knobs(&Features::default());
        // tanh(3) of the way: (1 - tanh 3)/2 = 0.0025 of the range from the edge.
        assert!(k.lean[0] < 0.003, "{k:?}");
    }
}
