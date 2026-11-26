//! `infl-cli replay` of a journal cut short: a crash, or a session still running. The writer is
//! buffered, so the cut falls anywhere, mostly inside a line and inside a step.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn cli(args: &[&str], stdin: &str) -> Output {
    let mut p = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    p.wait_with_output().unwrap()
}

fn tmp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// Two minutes with trades.
fn played(name: &str) -> String {
    let path = tmp(name);
    let args = ["play", "2026-03-03", "--seed", "42", "--journal"];
    let args = [&args[..], &[path.to_str().unwrap()]].concat();
    let o = cli(&args, "w 1m\nlift 10y 25\nw 1m\nhit 10y 25\nquit\n");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::read_to_string(path).unwrap()
}

#[track_caller]
fn replays(name: &str, text: &str) {
    let path = tmp(name);
    std::fs::write(&path, text).unwrap();
    let o = cli(&["replay", path.to_str().unwrap()], "");
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{name}: {err}");
    assert!(out.contains("note: no trailer"), "{out}");
    assert!(out.contains("replay OK"), "{out}");
}

#[test]
fn a_journal_cut_inside_a_line_is_replayed_up_to_there() {
    let text = played("cut_line.jsonl");
    // Half-way through the second trade's command.
    let at = text.rfind("\"PlayerCommand\"").unwrap() + 5;
    replays("cut_line_cut.jsonl", &text[..at]);
}

#[test]
fn a_journal_cut_inside_a_step_is_replayed_up_to_there() {
    let text = played("cut_step.jsonl");
    // Just after that command: its trade is not in the journal.
    let at = text.rfind("\"PlayerCommand\"").unwrap();
    let at = at + text[at..].find('\n').unwrap() + 1;
    replays("cut_step_cut.jsonl", &text[..at]);
}

/// Only the end may be missing: what is there must still be what the engine does.
#[test]
fn a_cut_journal_that_was_edited_is_refused() {
    let text = played("cut_edited.jsonl");
    let at = text.rfind("\"PlayerCommand\"").unwrap() + 5;
    let edited = text[..at].replacen("\"size_mm\":25", "\"size_mm\":24", 1);
    assert_ne!(edited, text[..at]);
    let path = tmp("cut_edited_cut.jsonl");
    std::fs::write(&path, edited).unwrap();
    let o = cli(&["replay", path.to_str().unwrap()], "");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("replay MISMATCH"),
        "{err}"
    );
}
