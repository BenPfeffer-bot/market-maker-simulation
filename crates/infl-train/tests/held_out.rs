//! The shipped policies against `Rules` on held-out days (seeds 1 to 20, never trained on), on
//! each kind of day (down, none, up × Brent as is, mirrored): they beat Rules, trade within 10 %
//! of Rules' activity and move a knob within a day (`train::refusals`). Their control (the best
//! constant temperament, `scenarios/policies/controls/<code>-bias.toml`) is printed beside them
//! as a reference: it wins by trading less, which is refused. Long: `cargo test --release -p infl-train --test held_out --
//! --include-ignored`.

use std::path::Path;

use infl_agents::policy::Mlp;
use infl_train::fitness::Setup;
use infl_train::mode::Mode;
use infl_train::train::{TrainConfig, held_out, refusals};

fn load(path: &Path) -> Mlp {
    Mlp::from_toml(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn check(code: &str) {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let lower = code.to_lowercase();
    let file = root.join(format!("scenarios/policies/{lower}.toml"));
    if !file.exists() {
        // None ships yet (crate docs: no run passed); nothing to hold to.
        println!("{code}: no {}, skipped", file.display());
        return;
    }
    let mlp = load(&file);
    let control = load(&root.join(format!("scenarios/policies/controls/{lower}-bias.toml")));
    let config = TrainConfig {
        seed: 0,
        gens: 0,
        pop: 2,
        days: 1,
        hidden: mlp.hidden(),
        sigma: 0.0,
        step: 0.0,
        held_out: 20,
        threads: std::thread::available_parallelism().map_or(4, usize::from),
        surprises: vec![0],
        brent: true,
        mode: Mode::Free,
    };
    let setup = Setup::load(
        &root.join("scenarios"),
        "2026-03-03",
        &root.join("data/fixings/hicpxt_ea_i15.csv"),
        code,
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("held-out-{code}")),
        &config.all_variants(),
    )
    .unwrap();
    let c = control.params();
    let cells = held_out(
        &setup,
        mlp.hidden(),
        &mlp.params(),
        Some((control.hidden(), &c)),
        &config,
    );
    assert_eq!(cells.len(), 6);
    for c in &cells {
        let (p, v) = (c.paired, c.vs_control.unwrap());
        println!(
            "{code} {:<20} vs Rules {:+.0} (sd {:.0}, n {}, wins {:.0} %), vs control {:+.0} (sd {:.0}); \
             RFQ share {:.2} vs {:.2}, IDB {:.0} vs {:.0} mm; knobs {:.2?} vs {:.2?}, sd {:.3?} vs control {:.3?}",
            c.kind,
            p.mean,
            p.sd,
            p.n,
            100.0 * p.wins,
            v.mean,
            v.sd,
            c.rfq_share_policy,
            c.rfq_share_rules,
            c.idb_mm_policy,
            c.idb_mm_rules,
            c.knobs_policy,
            c.knobs_rules,
            c.knobs_sd_policy,
            c.knobs_sd_control.unwrap()
        );
    }
    assert!(cells.iter().all(|c| c.paired.n >= 10));
    let refused = refusals(&cells, 0.1, 0.05);
    assert!(refused.is_empty(), "{code}: {refused:#?}");
}

#[test]
#[ignore = "three hundred and sixty days: release only"]
fn kestrel_dunmore_follows_conditions_and_beats_its_rules() {
    check("KDM");
}

#[test]
#[ignore = "three hundred and sixty days: release only"]
fn halbrecht_follows_conditions_and_beats_its_rules() {
    check("HLB");
}
