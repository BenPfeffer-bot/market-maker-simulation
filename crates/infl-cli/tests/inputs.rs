//! Pinned inputs through the binary: what `play` records, and what `replay` and `debrief`
//! say when the re-run diverges.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use infl_journal::{Journal, JournalWriter};
use infl_sim::Inputs;

const DAY: &str = "2026-03-03";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixings() -> PathBuf {
    root().join("data/fixings/hicpxt_ea_i15.csv")
}

fn tmp(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A scenarios directory holding a private copy of the day.
fn scenarios_copy(dir: &Path) -> PathBuf {
    let to = dir.join("scenarios");
    fs::create_dir_all(to.join(DAY)).unwrap();
    for f in ["scenario.toml", "drivers.csv"] {
        fs::copy(
            root().join("scenarios").join(DAY).join(f),
            to.join(DAY).join(f),
        )
        .unwrap();
    }
    to
}

fn cli(args: &[&str], scenarios: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .arg("--scenarios-dir")
        .arg(scenarios)
        .arg("--fixings")
        .arg(fixings())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// One minute played on `scenarios`: the journal.
fn play(dir: &Path, scenarios: &Path) -> PathBuf {
    let path = dir.join("j.jsonl");
    let args = ["play", DAY, "--seed", "7", "--no-platforms", "--journal"];
    let args = [&args[..], &[path.to_str().unwrap()]].concat();
    let o = cli(&args, scenarios, "w 1m\nquit\n");
    assert!(o.status.success());
    path
}

fn rewrite(path: &Path, j: &Journal) {
    let mut w = JournalWriter::create(path, j.header.clone()).unwrap();
    for r in &j.events {
        w.write(r).unwrap();
    }
    w.finish(j.trailer.as_ref().unwrap().end_t).unwrap();
}

/// What `replay` and `debrief` say of a journal they must refuse.
fn refusals(path: &Path, scenarios: &Path) -> [String; 2] {
    ["replay", "debrief"].map(|verb| {
        let o = cli(&[verb, path.to_str().unwrap()], scenarios, "");
        assert!(!o.status.success(), "{verb}");
        String::from_utf8(o.stderr).unwrap()
    })
}

fn accepted(path: &Path, scenarios: &Path) {
    for verb in ["replay", "debrief"] {
        let o = cli(&[verb, path.to_str().unwrap()], scenarios, "");
        assert!(o.status.success(), "{verb}: {:?}", o.stderr);
    }
}

#[test]
fn play_pins_its_inputs_in_the_header() {
    let dir = tmp("inputs_pin");
    let path = play(&dir, &root().join("scenarios"));
    let want = Inputs::load(&root().join("scenarios"), DAY, &fixings()).unwrap();
    let j = infl_journal::read_complete(&path).unwrap();
    assert_eq!(j.header.inputs.as_deref(), Some(want.fingerprint()));
    accepted(&path, &root().join("scenarios"));
}

#[test]
fn an_edited_anchor_is_reported_as_changed_inputs() {
    let dir = tmp("inputs_anchor");
    let scenarios = scenarios_copy(&dir);
    let path = play(&dir, &scenarios);
    let drivers = scenarios.join(DAY).join("drivers.csv");
    let text = fs::read_to_string(&drivers).unwrap();
    fs::write(
        &drivers,
        text.replace("08:00,brent,79.40", "08:00,brent,79.90"),
    )
    .unwrap();
    for e in refusals(&path, &scenarios) {
        assert!(e.contains("inputs changed"), "{e}");
    }
}

#[test]
fn inputs_that_no_longer_load_are_reported_as_changed_inputs() {
    for (name, file, from, to) in [
        (
            "inputs_bad_driver",
            "drivers.csv",
            "08:00,brent,79.40",
            "08:00,brent,oops",
        ),
        (
            "inputs_bad_toml",
            "scenario.toml",
            "schema_version = 1",
            "schema_version = [",
        ),
    ] {
        let dir = tmp(name);
        let scenarios = scenarios_copy(&dir);
        let path = play(&dir, &scenarios);
        let edited = scenarios.join(DAY).join(file);
        let text = fs::read_to_string(&edited).unwrap();
        assert!(text.contains(from), "{file}");
        fs::write(&edited, text.replace(from, to)).unwrap();
        let loader = Inputs::load(&scenarios, DAY, &fixings()).unwrap_err();
        for e in refusals(&path, &scenarios) {
            assert!(e.contains("inputs changed"), "{e}");
            assert!(e.contains(&loader), "{e}: no {loader}");
        }
    }
}

#[test]
fn with_the_same_inputs_a_divergence_is_reported_as_a_changed_engine() {
    let dir = tmp("inputs_engine");
    let scenarios = root().join("scenarios");
    let path = play(&dir, &scenarios);
    // Another engine: the same header, another stream.
    let mut j = infl_journal::read_complete(&path).unwrap();
    let last = j.events.last_mut().unwrap();
    last.event = infl_core::Event::HodMessage {
        text: "other engine".into(),
    };
    rewrite(&path, &j);
    for e in refusals(&path, &scenarios) {
        assert!(e.contains("engine changed"), "{e}");
        assert!(!e.contains("inputs changed"), "{e}");
    }
}

#[test]
fn equal_streams_win_over_a_different_fingerprint() {
    let dir = tmp("inputs_equal");
    let scenarios = scenarios_copy(&dir);
    let path = play(&dir, &scenarios);
    // A comment: other bytes, the same session.
    let drivers = scenarios.join(DAY).join("drivers.csv");
    let text = fs::read_to_string(&drivers).unwrap();
    fs::write(&drivers, format!("# edited\n{text}")).unwrap();
    accepted(&path, &scenarios);
}

/// Recorded by the binary built before inputs were pinned: seed 7, auctions off, 30 s with
/// a two-way and a lift. Floats come from the platform's libm.
#[cfg(target_os = "macos")]
#[test]
fn a_journal_recorded_before_pinned_inputs_still_replays() {
    let path = root().join("crates/infl-cli/tests/fixtures/before_inputs.jsonl");
    let j = infl_journal::read_complete(&path).unwrap();
    assert_eq!(j.header.inputs, None);
    accepted(&path, &root().join("scenarios"));
}
