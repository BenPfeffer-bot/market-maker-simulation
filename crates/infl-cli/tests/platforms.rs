//! Auction platforms and axes through the binary: flag, what is printed, replay and debrief.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn cli(args: &[&str], input: &str) -> Output {
    let mut child = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn play(name: &str, extra: &[&str], input: &str) -> (String, PathBuf) {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut args = vec!["play", "2026-03-03", "--seed", "42", "--journal"];
    args.push(path.to_str().unwrap());
    args.extend(extra);
    (text(&cli(&args, input)), path)
}

/// `until` stops at every RFQ and question: said often enough to get there.
fn until(t: &str) -> String {
    format!("until {t}\n").repeat(40)
}

#[test]
fn platforms_are_on_by_default_and_off_on_demand() {
    let input = "platforms\njoin 1\nquit\n";
    for (n, extra) in [&["--no-platforms"][..], &["--no-auctions"]]
        .into_iter()
        .enumerate()
    {
        let (out, path) = play(&format!("no_platforms_{n}.jsonl"), extra, input);
        assert!(out.contains("no platforms in this session"), "{out}");
        let header = infl_journal::read_complete(&path).unwrap().header;
        assert!(!header.platforms);
        // The old auctions, or none.
        assert_eq!(header.auctions, extra == ["--no-platforms"]);
    }
    let (out, path) = play("platforms_on.jsonl", &[], input);
    assert!(!out.contains("no platforms"), "{out}");
    assert!(infl_journal::read_complete(&path).unwrap().header.platforms);
}

/// A scenario of before they were, and of those who write one without.
#[test]
fn a_scenario_without_platforms_plays_the_old_auctions() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no_platforms_scenario");
    let day = dir.join("2026-03-03");
    std::fs::create_dir_all(&day).unwrap();
    for entry in std::fs::read_dir(root().join("scenarios/2026-03-03")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|f| f != "platforms.toml") {
            std::fs::copy(&path, day.join(path.file_name().unwrap())).unwrap();
        }
    }
    let extra = ["--scenarios-dir", dir.to_str().unwrap()];
    let (out, path) = play("old_scenario.jsonl", &extra, "w 1m\nplatforms\nquit\n");
    assert!(out.contains("no platforms in this session"), "{out}");
    let header = infl_journal::read_complete(&path).unwrap().header;
    assert!(!header.platforms && header.auctions);
}

#[test]
fn a_platform_is_joined_traded_replayed_and_debriefed() {
    let input = [
        &until("07:40:30"),
        "join 1\n",
        &until("07:45:10"),
        "platforms\nint 2y buy 25\nint 5y sell 25\naxe 10y buy 25\naxes\n",
        &until("07:50:30"),
        "platforms\nquit\n",
    ]
    .concat();
    let (out, path) = play("platforms.jsonl", &[], &input);
    for want in [
        "platform #1 Swaps (swaps flash, BRK1) 07:45:00 to 07:50:00: join 1 / decline 1",
        "you join #1 Swaps",
        "#1 Swaps open until 07:50:00, mids frozen",
        "#1 Swaps: your interest, buy 2y 25mm",
        "axe #1 on the board: buyer of 25mm 10y",
        "#1 Swaps closed",
        "closed, joined",
    ] {
        assert!(out.contains(want), "{want}\n{out}");
    }
    assert!(infl_journal::read_complete(&path).unwrap().header.platforms);
    let p = path.to_str().unwrap();
    assert!(text(&cli(&["replay", p], "")).contains("replay OK"));
    assert!(!text(&cli(&["debrief", p], "")).is_empty());
}
