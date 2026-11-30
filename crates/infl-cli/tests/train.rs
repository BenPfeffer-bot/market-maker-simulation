//! `infl-cli train`: two generations, twice, give the same weights file byte for byte.

use std::path::Path;
use std::process::Command;

fn train(out: &Path, threads: &str) {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let o = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args([
            "train", "--bank", "HLB", "--seed", "5", "--gens", "2", "--pop", "2",
        ])
        .args([
            "--days",
            "2",
            "--held-out",
            "2",
            "--threads",
            threads,
            "--out",
        ])
        .arg(out)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn two_runs_of_two_generations_give_the_same_file() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("train");
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.toml"), dir.join("b.toml"));
    train(&a, "1");
    train(&b, "3");
    let (a, b) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    assert_eq!(a, b);
    let text = String::from_utf8(a).unwrap();
    assert!(
        text.contains("[provenance]") && text.contains("bank = \"HLB\""),
        "{text}"
    );
}

#[test]
fn an_odd_population_is_refused() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let o = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["train", "--bank", "HLB", "--pop", "3", "--out", "/dev/null"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("even"));
}
