//! Trader policies through the binary: `play --bank X --policies`, `replay`, `debrief`.
//!
//! No trained weights ship yet: each test copies `scenarios/` and gives two dealers' banks a
//! weights file of seeded random numbers (the format of `infl_agents::policy::Mlp::to_toml`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn cli(args: &[&str], stdin: &str) -> Output {
    let mut p = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .current_dir(root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = p.stdin.take().unwrap().write_all(stdin.as_bytes());
    p.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout.clone()).unwrap()
}

/// A weights file of `hidden` tanh units, numbers from a fixed LCG in [-1.5, 1.5].
fn random_policy(name: &str, hidden: usize, seed: u64) -> String {
    let mut s = seed;
    let mut next = || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((s >> 11) as f64 / (1u64 << 53) as f64) * 3.0 - 1.5
    };
    let mut row = |n: usize| {
        let xs: Vec<String> = (0..n).map(|_| format!("{:?}", next())).collect();
        format!("[{}]", xs.join(", "))
    };
    let (w1, b1, w2, b2) = (row(hidden * 35), row(hidden), row(15 * hidden), row(15));
    format!(
        "name = {name:?}\nfeatures = 35\nknobs = 15\nhidden = {hidden}\n\
         w1 = {w1}\nb1 = {b1}\nw2 = {w2}\nb2 = {b2}\n"
    )
}

/// A copy of `scenarios/` where KDM and HLB name a random policy each.
fn scenarios_with_policies(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&root().join("scenarios"), &dir);
    let banks = std::fs::read_to_string(dir.join("banks.toml")).unwrap();
    let banks = banks
        .replace(
            "code = \"KDM\"\n",
            "code = \"KDM\"\npolicy = \"policies/kdm.toml\"\n",
        )
        .replace(
            "code = \"HLB\"\n",
            "code = \"HLB\"\npolicy = \"policies/hlb.toml\"\n",
        );
    std::fs::write(dir.join("banks.toml"), banks).unwrap();
    std::fs::create_dir_all(dir.join("policies")).unwrap();
    std::fs::write(
        dir.join("policies/kdm.toml"),
        random_policy("rand-kdm", 4, 7),
    )
    .unwrap();
    std::fs::write(
        dir.join("policies/hlb.toml"),
        random_policy("rand-hlb", 3, 11),
    )
    .unwrap();
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

const INPUT: &str = "until 07:45\nlift 10y 25\nquit\n";

#[test]
fn play_with_policies_writes_the_flag_and_replays() {
    let dir = scenarios_with_policies("policies_play");
    let path = dir.join("on.jsonl");
    let (d, p) = (dir.to_str().unwrap(), path.to_str().unwrap());
    let args = [
        "play",
        "2026-03-03",
        "--seed",
        "42",
        "--bank",
        "btv",
        "--policies",
        "--scenarios-dir",
        d,
        "--journal",
        p,
    ];
    let live = text(&cli(&args, "until 07:45\nlift 10y 25\nuntil 12:00\nquit\n"));
    assert!(
        !live.contains("policy rand-"),
        "hidden during the day: {live}"
    );
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.policies);
    let replay = text(&cli(&["replay", p, "--scenarios-dir", d], ""));
    assert!(replay.contains("replay OK"), "{replay}");

    let debrief = text(&cli(&["debrief", p, "--scenarios-dir", d], ""));
    assert!(debrief.contains("sum check OK"), "{debrief}");
    let at = debrief.find("TRADER POLICIES").expect("a policies section");
    let section = &debrief[at..];
    for (bank, name) in [("KDM", "rand-kdm"), ("HLB", "rand-hlb")] {
        let head = format!("  {bank} runs {name}");
        assert!(section.contains(&head), "{bank}: {section}");
    }
    assert!(
        !debrief.contains("KDM policy rand-kdm"),
        "not among the flows"
    );
}

#[test]
fn policies_change_the_day() {
    let dir = scenarios_with_policies("policies_differ");
    let d = dir.to_str().unwrap();
    let run = |name: &str, on: bool| {
        let path = dir.join(name);
        let p = path.to_str().unwrap();
        let mut args = vec!["play", "2026-03-03", "--seed", "42", "--bank", "btv"];
        if on {
            args.push("--policies");
        }
        args.extend(["--scenarios-dir", d, "--journal", p]);
        text(&cli(&args, INPUT));
        infl_journal::read_complete(&path).unwrap()
    };
    let (off, on) = (run("off.jsonl", false), run("on.jsonl", true));
    assert!(!off.header.policies);
    assert_ne!(off.events, on.events, "the random policies moved nothing");
}

#[test]
fn without_the_flag_the_header_does_not_name_policies() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("policies_off.jsonl");
    let p = path.to_str().unwrap();
    let args = [
        "play",
        "2026-03-03",
        "--seed",
        "42",
        "--bank",
        "btv",
        "--journal",
        p,
    ];
    text(&cli(&args, INPUT));
    let first = std::fs::read_to_string(&path).unwrap();
    let header = first.lines().next().unwrap();
    assert!(!header.contains("policies"), "{header}");
}

#[test]
fn policies_need_a_bank() {
    let out = cli(&["play", "2026-03-03", "--policies"], "quit\n");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--bank"), "{err}");
}
