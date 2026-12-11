//! ZC spreads through the binary: `play`, `replay`, `debrief`, `run`. Without brokers: what
//! trades by 08:00 and on the tape is that of the day these tests were written on.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

use infl_core::{Event, Party};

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
    p.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    p.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn journal(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn play(name: &str, extra: &[&str], input: &str) -> (String, PathBuf) {
    let path = journal(name);
    let mut args = vec![
        "play",
        "2026-03-03",
        "--seed",
        "42",
        "--no-brokers",
        "--journal",
    ];
    args.push(path.to_str().unwrap());
    args.extend(extra);
    (text(&cli(&args, input)), path)
}

#[test]
fn play_shows_spreads_and_trades_them_and_the_journal_replays() {
    let until = "until 08:00\n".repeat(9);
    let input = format!(
        "{until}s\nlift 5s10s 10\nyours 10s30s 5\nbid 5s10s 2 25\n2s5s -40/-10.5 5\norders\n\
         bid 5s30s 1 5\nbid 5s10s 8.1 5\nbid 5s10s 60 5\n\
         bid 5s10s 1000000000000000.000 25\nbid 10y 24487.5 25\nlift 10y 10001\ncxl all\nr\nquit\n"
    );
    let (out, path) = play("spreads_play.jsonl", &[], &input);
    for s in ["2s5s", "2s10s", "5s10s", "10s30s"] {
        let line = out.lines().find(|l| l.trim_start().starts_with(s));
        let line = line.unwrap_or_else(|| panic!("no {s} line:\n{out}"));
        let px: Vec<f64> = line
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        assert!(line.contains(" / ") && line.ends_with("bp"), "{line}");
        assert!(
            px.len() == 2 && px[0] < px[1] && px[1].abs() < 60.0,
            "{line}"
        );
    }
    for want in [
        "SPRD  you BUY 5s10s 10mm @ ",
        "SPRD  you SELL 10s30s 5mm @ ",
        " vs DLR",
        "BUY 5s10s 25mm @ 2 bp",
        "SELL 2s5s 5mm @ -10.5 bp",
        "! rejected: 5s30s is not a listed spread (2s5s, 2s10s, 5s10s, 10s30s)",
        "! bad spread price `8.1`",
        "! rejected: fat finger: BUY 5s10s at 60 bp",
        "! price 1000000000000000 bp is beyond ±1000 bp",
        "! price 24487.500 bp is beyond ±2000.000 bp",
        "! size 10001mm is beyond 10000mm",
        "cancelled #",
    ] {
        assert!(out.contains(want), "`{want}` not in:\n{out}");
    }
    // Package on one line, its legs after it.
    let package = out.lines().find(|l| l.contains("you BUY 5s10s")).unwrap();
    assert!(
        package.contains("(SELL 5y ") && package.contains(", BUY 10y 10mm @ "),
        "{package}"
    );
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.spreads);
    let packages = j.events.iter().filter(|r| {
        matches!(
            r.event,
            Event::SpreadTrade {
                aggressor: Party::Player,
                ..
            }
        )
    });
    assert_eq!(packages.count(), 2);
    let cancels = j.events.iter().filter(|r| {
        matches!(r.event, Event::SpreadCancel { order_id } if out.contains(&format!("cancelled #{order_id}")))
    });
    assert_eq!(cancels.count(), 3);
    let out = text(&cli(&["replay", path.to_str().unwrap()], ""));
    assert!(out.contains("replay OK"), "{out}");
    let out = text(&cli(&["debrief", path.to_str().unwrap()], ""));
    assert!(out.contains("sum check OK"), "{out}");
}

#[test]
fn the_tape_of_others_has_no_names_and_play_shows_no_hidden_state() {
    let (out, path) = play("spreads_tape.jsonl", &[], &"until 17:00\n".repeat(60));
    let j = infl_journal::read_complete(&path).unwrap();
    let others = j.events.iter().filter(|r| {
        matches!(r.event, Event::SpreadTrade { aggressor, passive, .. }
            if aggressor != Party::Player && passive != Party::Player)
    });
    let tape: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("tape") && l.contains("2s10s"))
        .collect();
    assert_eq!(others.count(), tape.len());
    assert!(!tape.is_empty());
    for l in tape {
        assert!(!l.contains("DLR") && !l.contains("CLI"), "{l}");
        assert!(l.contains("taken") || l.contains("given"), "{l}");
    }
    assert!(!out.contains("fading") && !out.contains("better than its legs"));
}

#[test]
fn without_spreads_they_are_refused_and_not_shown() {
    let (out, path) = play(
        "spreads_off.jsonl",
        &["--no-spreads"],
        "w 10s\ns\nlift 5s10s\nquit\n",
    );
    assert!(
        out.contains("! rejected: no spreads in this session"),
        "{out}"
    );
    assert!(!out.lines().any(|l| l.trim_start().starts_with("5s10s")));
    assert!(!infl_journal::read_complete(&path).unwrap().header.spreads);
    let out = text(&cli(&["replay", path.to_str().unwrap()], ""));
    assert!(out.contains("replay OK"), "{out}");
}

#[test]
fn run_prints_nothing_of_spreads() {
    let out = text(&cli(
        &[
            "run",
            "2026-03-03",
            "--seed",
            "42",
            "--every-min",
            "600",
            "--no-brokers",
        ],
        "",
    ));
    assert!(!out.contains("spread") && !out.contains("5s10s"), "{out}");
    // The stream of the pinned day with auctions, no spreads, no brokers (infl-sim, determinism.rs).
    if cfg!(target_os = "macos") {
        assert!(out.contains("journal hash 769788249858d5c1"), "{out}");
    }
}
