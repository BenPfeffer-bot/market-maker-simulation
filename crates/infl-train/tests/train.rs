//! A run is the same, byte for byte, from the same seed, whatever the number of threads.

use std::path::Path;

use infl_agents::policy::Mlp;
use infl_agents::policy::N_KNOBS;
use infl_train::fitness::Setup;
use infl_train::init::rules_params;
use infl_train::mode::Mode;
use infl_train::train::{TrainConfig, train};

fn setup(config: &TrainConfig, name: &str) -> Setup {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        "HLB",
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join(name),
        &config.all_variants(),
    )
    .unwrap()
}

fn small(mode: Mode) -> TrainConfig {
    TrainConfig {
        seed: 4,
        gens: 1,
        pop: 2,
        days: 1,
        hidden: 4,
        sigma: 0.1,
        step: 0.05,
        held_out: 1,
        threads: 8,
        surprises: vec![0],
        brent: false,
        mode,
    }
}

#[test]
fn each_mode_moves_only_its_parameters() {
    let state = Mode::State {
        lambda: 2e6,
        activity_lambda: 2e7,
    };
    for mode in [state, Mode::Bias] {
        let config = small(mode);
        let s = setup(&config, &format!("mode-{}", mode.name()));
        let start = rules_params(4, s.rules_knobs(), 4);
        let out = train(&s, &config, &mut |_, _| {});
        let n = start.len();
        let moved: Vec<bool> = (0..n)
            .map(|i| out.params[i].to_bits() != start[i].to_bits())
            .collect();
        match mode {
            Mode::State { .. } => {
                assert!(moved[n - N_KNOBS..].iter().all(|m| !m), "b2 frozen");
                assert!(moved[..n - N_KNOBS].iter().any(|m| *m));
            }
            _ => {
                assert!(moved[..n - N_KNOBS].iter().all(|m| !m), "only b2");
                assert!(moved[n - N_KNOBS..].iter().any(|m| *m));
            }
        }
        assert!(
            out.to_toml()
                .contains(&format!("mode = \"{}\"", mode.name()))
        );
    }
}

#[test]
fn two_generations_give_the_same_file_on_one_thread_and_on_four() {
    let config = |threads| TrainConfig {
        seed: 3,
        gens: 2,
        pop: 2,
        days: 2,
        hidden: 8,
        sigma: 0.1,
        step: 0.05,
        held_out: 2,
        threads,
        surprises: vec![-2, 0, 2],
        brent: true,
        mode: Mode::State {
            lambda: 2e6,
            activity_lambda: 2e7,
        },
    };
    let setup = setup(&config(1), "train-variants");
    let mut seen = Vec::new();
    let one = train(&setup, &config(1), &mut |g, _| seen.push(g));
    let four = train(&setup, &config(4), &mut |_, _| {});
    assert_eq!(seen, [0, 1]);
    let text = one.to_toml();
    assert_eq!(text, four.to_toml());
    // The weights read back exactly, with their provenance beside them.
    let back = Mlp::from_toml(&text).unwrap();
    assert_eq!(back.params(), one.params);
    for key in [
        "name = \"hlb-state-s3\"",
        "lambda = 2000000.0",
        "activity_lambda = 20000000.0",
        "rfq_share_policy = ",
        "idb_mm_rules = ",
        "seed = 3",
        "gens = 2",
        "train_seeds = [1300000, 1300003]",
        "held_out_seeds = [1, 2]",
        "train_surprises_tenths = [-2, 0, 2]",
        "brent_mirrored = true",
        "[provenance.held_out.down_brent_as_is]",
        "[provenance.held_out.none_brent_as_is]",
        "[provenance.held_out.up_brent_mirrored]",
        "rule = \"value' = 2 * open - value\"",
        "paired_n = 2",
        "lean_policy = ",
        "knobs_policy = [",
        "knobs_rules = [",
        "knobs_sd_policy = [",
        "close_dv01_rules = ",
        "fitness_centre_vs_rules = ",
    ] {
        assert!(text.contains(key), "{key} in\n{text}");
    }
    assert_eq!(one.generations.len(), 2);
    // Generation 0 starts from the net of Rules: on the same days, the same PnL.
    let g0 = &one.generations[0];
    assert!(g0.centre_vs_rules.abs() < 1e-6, "{g0:?}");
    assert_eq!(one.by_kind.len(), 6);
    assert!(
        one.params.iter().any(|p| p.abs() > 0.0),
        "the parameters moved"
    );
}
