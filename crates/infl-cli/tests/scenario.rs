//! `infl-cli scenario validate`, through the binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const DAY: &str = "2026-03-03";

fn shipped() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios")
}

/// A scenarios directory holding a private copy of the day.
fn copy(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(DAY)).unwrap();
    for f in fs::read_dir(shipped().join(DAY)).unwrap() {
        let f = f.unwrap();
        fs::copy(f.path(), dir.join(DAY).join(f.file_name())).unwrap();
    }
    dir
}

fn validate(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["scenario", "validate"])
        .args(args)
        .arg("--scenarios-dir")
        .arg(dir)
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[track_caller]
fn refused(dir: &Path, args: &[&str], why: &str) {
    let o = validate(dir, args);
    let all = text(&o.stdout) + &text(&o.stderr);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains(why), "`{all}` should mention `{why}`");
}

#[test]
fn the_shipped_scenarios_are_valid() {
    for args in [&["--all"][..], &[DAY]] {
        let o = validate(&shipped(), args);
        assert!(o.status.success(), "{}", text(&o.stderr));
        assert!(text(&o.stdout).contains("2026-03-03: OK"));
    }
    let o = validate(&shipped(), &["2026-03-03-training"]);
    assert!(
        text(&o.stdout).contains("2026-03-03-training: OK"),
        "{}",
        text(&o.stderr)
    );
}

#[test]
fn a_removed_item_is_named() {
    let dir = copy("validate_removed");
    let p = dir.join(DAY).join("provenance.toml");
    let t = fs::read_to_string(&p).unwrap();
    fs::write(&p, t.replace("headlines[15:00]", "headlines[16:00]")).unwrap();
    for args in [&["--all"][..], &[DAY]] {
        refused(&dir, args, "headlines[15:00]: no item");
    }
}

#[test]
fn a_scenario_without_provenance_is_refused() {
    let dir = copy("validate_none");
    fs::remove_file(dir.join(DAY).join("provenance.toml")).unwrap();
    refused(&dir, &[DAY], "provenance.toml");
}

#[test]
fn a_broken_scenario_calendar_or_id_is_refused() {
    let dir = copy("validate_scenario");
    fs::write(dir.join(DAY).join("drivers.csv"), "07:00,brent,nan\n").unwrap();
    refused(&dir, &["--all"], "finite");
    let dir = copy("validate_calendar");
    fs::write(dir.join(DAY).join("calendar.toml"), "nonsense = 1\n").unwrap();
    refused(&dir, &["--all"], "calendar.toml");
    let dir = copy("validate_id");
    fs::rename(dir.join(DAY), dir.join("other")).unwrap();
    refused(&dir, &["--all"], "other");
}

#[test]
fn one_bad_scenario_does_not_hide_another() {
    let dir = copy("validate_two");
    fs::create_dir_all(dir.join("1999-01-01")).unwrap();
    let o = validate(&dir, &["--all"]);
    assert!(!o.status.success());
    assert!(text(&o.stdout).contains("2026-03-03: OK"));
    assert!((text(&o.stdout) + &text(&o.stderr)).contains("1999-01-01"));
}

#[test]
fn a_target_is_needed_and_must_exist() {
    refused(&shipped(), &[], "<ID>");
    refused(&shipped(), &[DAY, "--all"], "--all");
    refused(&shipped(), &["1999-01-01"], "1999-01-01");
    let empty = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("validate_empty");
    fs::create_dir_all(&empty).unwrap();
    refused(&empty, &["--all"], "no scenario");
}
