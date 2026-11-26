//! The named banks through the binary: `play --bank`, `replay`, `debrief`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

fn cli(args: &[&str], stdin: &str) -> Output {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut p = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may leave before reading, on a refused argument.
    let _ = p.stdin.take().unwrap().write_all(stdin.as_bytes());
    p.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn play(name: &str, extra: &[&str], input: &str) -> (Output, PathBuf) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut args = vec!["play", "2026-03-03", "--seed", "42", "--journal"];
    args.push(path.to_str().unwrap());
    args.extend(extra);
    (cli(&args, input), path)
}

#[test]
fn play_for_a_bank_has_its_limits_and_names_and_replays() {
    let input = "until 07:45\nlift 10y 25\nr\nquit\n";
    let (out, path) = play("banks_play.jsonl", &["--bank", "btv"], input);
    let out = text(&out);
    assert!(out.contains("Banca Torvello (BTV)"), "{out}");
    assert!(out.contains("% of 250,000"), "its bucket limit: {out}");
    let codes = ["ORS", "KDM", "HLB", "NRV", "CLG"];
    let trade = out
        .lines()
        .find(|l| l.contains("you BUY 10y"))
        .expect("a trade");
    assert!(
        codes.iter().any(|c| trade.ends_with(&format!("vs {c}"))),
        "{trade}"
    );
    assert!(!out.contains("DLR"), "{out}");

    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.banks);
    assert_eq!(j.header.bank.as_deref(), Some("BTV"));
    let path = path.to_str().unwrap();
    assert!(text(&cli(&["replay", path], "")).contains("replay OK"));
    assert!(text(&cli(&["debrief", path], "")).contains("sum check OK"));
}

/// A real name plays, replays and is told in the debrief like any other.
#[test]
fn play_for_a_real_name_replays() {
    let (out, path) = play(
        "banks_real.jsonl",
        &["--bank", "bnp"],
        "until 07:45\nlift 10y 25\nquit\n",
    );
    let out = text(&out);
    assert!(out.contains("BNP Paribas (BNP)"), "{out}");
    let j = infl_journal::read_complete(&path).unwrap();
    assert_eq!(j.header.bank.as_deref(), Some("BNP"));
    let path = path.to_str().unwrap();
    assert!(text(&cli(&["replay", path], "")).contains("replay OK"));
    let debrief = text(&cli(&["debrief", path], ""));
    assert!(
        debrief.starts_with("banks: you BNP Paribas (BNP), DLR1 "),
        "{debrief}"
    );
    assert!(debrief.contains("sum check OK"));
}

#[test]
fn without_the_option_banks_are_off() {
    let (out, path) = play("banks_off.jsonl", &[], "until 07:31\nquit\n");
    text(&out);
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(!j.header.banks && j.header.bank.is_none());
}

#[test]
fn an_unknown_bank_is_refused_with_the_list() {
    let (out, _) = play("banks_unknown.jsonl", &["--bank", "XXX"], "quit\n");
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ORS, KDM, HLB, BTV, NRV, CLG"), "{err}");
}
