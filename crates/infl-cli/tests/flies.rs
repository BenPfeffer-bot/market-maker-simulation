//! ZC flies through the binary: `play --flies`, `replay`, `debrief`; off by default.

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

fn play(name: &str, extra: &[&str], input: &str) -> (String, PathBuf) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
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
fn play_shows_flies_and_trades_them_and_the_journal_replays() {
    let until = "until 09:00\n".repeat(12);
    let input = format!(
        "{until}s\nlift 2s5s10s 10\nhit 5s10s30s 10\nlift 5s10s30s 5\nbid 2s5s10s -60 10\n\
         orders\nbid 2s10s30s 1 5\nbid 2s5s10s -3.1 5\ncxl all\nr\nquit\n"
    );
    let (out, path) = play("flies_play.jsonl", &["--flies"], &input);
    for f in ["2s5s10s", "5s10s30s"] {
        let line = out.lines().find(|l| l.trim_start().starts_with(f));
        let line = line.unwrap_or_else(|| panic!("no {f} line:\n{out}"));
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
        "FLY   you BUY 2s5s10s 10mm @ ",
        "FLY   you SELL 5s10s30s 10mm @ ",
        "! rejected: a fly trades in lots of 10mm of the belly",
        "BUY 2s5s10s 10mm @ -60 bp",
        "! rejected: 2s10s30s is not a listed fly (2s5s10s, 5s10s30s)",
        "! bad spread price `-3.1`",
        "cancelled #",
    ] {
        assert!(out.contains(want), "`{want}` not in:\n{out}");
    }
    // One line per package, its three legs after it: long the belly, short both wings.
    let package = out.lines().find(|l| l.contains("you BUY 2s5s10s")).unwrap();
    assert!(
        package.contains("(SELL 2y ")
            && package.contains(", BUY 5y 10mm @ ")
            && package.contains(", SELL 10y "),
        "{package}"
    );
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.flies);
    let flies = j.events.iter().filter(|r| {
        matches!(
            r.event,
            Event::FlyTrade {
                aggressor: Party::Player,
                ..
            }
        )
    });
    assert_eq!(flies.count(), 2);
    let out = text(&cli(&["replay", path.to_str().unwrap()], ""));
    assert!(out.contains("replay OK"), "{out}");
    let out = text(&cli(&["debrief", path.to_str().unwrap()], ""));
    assert!(
        out.contains("sum check OK") && out.contains("2s5s10s"),
        "{out}"
    );
}

#[test]
fn without_the_flag_flies_are_refused_and_not_shown() {
    let (out, path) = play("flies_off.jsonl", &[], "w 10s\ns\nlift 2s5s10s\nquit\n");
    assert!(out.contains("no flies in this session"), "{out}");
    assert!(!out.lines().any(|l| l.trim_start().starts_with("2s5s10s")));
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(!j.header.flies);
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(
        !raw.lines().next().unwrap().contains("flies"),
        "off is not written"
    );
}
