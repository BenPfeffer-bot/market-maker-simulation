//! `w` with a duration no clock has.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn play(name: &str, input: &[u8]) -> Output {
    let journal = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut p = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["play", "2026-03-03", "--seed", "42", "--journal"])
        .arg(&journal)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(input).unwrap();
    p.wait_with_output().unwrap()
}

/// The number of ms overflows: refused, not wrapped into the past nor a crash.
#[test]
fn a_wait_beyond_any_clock_is_refused() {
    let o = play("play_wait.jsonl", b"w 9223372036854775807h\nw 1m\nquit\n");
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{err}");
    assert!(out.contains("! duration like 30s, 5m, 1h"), "{out}");
    assert!(out.contains("session stopped at 07:01:00"), "{out}");
}
