//! A package counts as one at the stop of `infl-cli play` (CONTEXT.md): its legs are neither
//! trades nor volume of their own, as in the debrief and the app.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn the_stop_counts_a_package_once() {
    let journal = Path::new(env!("CARGO_TARGET_TMPDIR")).join("play_packages.jsonl");
    let mut p = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["play", "2026-03-03", "--seed", "42", "--journal"])
        .arg(&journal)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = "w 1m\nlift 5s10s 10\nlift 10y 25\nquit\n";
    p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let o = p.wait_with_output().unwrap();
    assert!(o.status.success());
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains("SPRD  you BUY 5s10s 10mm"), "{out}");
    let stop = out.lines().find(|l| l.starts_with("trades ")).unwrap();
    assert!(
        stop.starts_with("trades 1, volume 25mm, packages 1, size 10mm, PnL "),
        "{stop}"
    );
}
