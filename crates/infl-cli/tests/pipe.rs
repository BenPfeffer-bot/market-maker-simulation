//! `infl-cli run | head`: the reader may leave first.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn a_closed_pipe_ends_the_run_quietly() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mut p = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root)
        .args(["run", "2026-03-03"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Read one line, then close the pipe with some 600 lines still to come.
    let mut out = BufReader::with_capacity(16, p.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert!(line.starts_with("scenario"), "{line}");
    drop(out);
    let mut err = String::new();
    p.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    assert!(p.wait().unwrap().success(), "{err}");
    assert_eq!(err, "");
}
