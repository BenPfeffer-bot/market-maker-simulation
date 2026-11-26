//! A line of input in another encoding.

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

/// A key typed in another encoding must not cost the end of the journal.
#[test]
fn a_line_that_is_not_utf8_is_refused_and_the_session_goes_on() {
    let o = play("play_latin1.jsonl", b"w 1m\nl\xe9ve 10y\nw 1m\nquit\n");
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{err}");
    assert!(out.contains("session stopped at 07:02:00"), "{out}");
}
