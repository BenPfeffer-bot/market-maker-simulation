//! What `infl-cli play` prints.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Plays `input` on the shipped day and returns stdout.
fn play(name: &str, seed: &str, input: &str) -> String {
    play_with(name, seed, &[], input)
}

/// The same, with the flags `with`.
fn play_with(name: &str, seed: &str, with: &[&str], input: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let journal = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut child = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root)
        .args(["play", "2026-03-03", "--seed", seed, "--journal"])
        .arg(&journal)
        .args(with)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success());
    String::from_utf8(o.stdout).unwrap()
}

/// Seed 84 has RFQ #9 open at the flash (see the exploit test of infl-sim). `until` stops at
/// every RFQ, so it is repeated.
#[test]
fn an_rfq_cancelled_by_a_print_says_so() {
    let input = "until 11:00\n".repeat(12) + "q 9 250\nw 1m\nquit\n";
    let out = play("play_cancelled.jsonl", "84", &input);
    let lines: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("#9 ") && l.contains("11:00:00"))
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("#9 cancelled by the client at the print"));
    assert!(lines[1].contains("rejected: RFQ #9 was cancelled by the client"));
}

/// The debrief gives the edge against the IDB mid; another figure would disagree with it,
/// and the latent fair is for the debrief only.
#[test]
fn the_stop_shows_no_edge_against_the_latent_fair() {
    let out = play("play_stop.jsonl", "42", "w 1m\nlift 10y 25\nquit\n");
    assert!(out.contains("trades 1, volume 25mm"), "{out}");
    assert!(!out.contains("latent fair") && !out.contains("preview"));
}

/// EUR after `what` in `out`.
fn eur_after(out: &str, what: &str) -> f64 {
    let from = out
        .find(what)
        .unwrap_or_else(|| panic!("no `{what}`: {out}"))
        + what.len();
    let number = out[from..].split_whitespace().next().unwrap();
    number
        .trim_end_matches(',')
        .replace(',', "")
        .parse()
        .unwrap()
}

#[test]
fn the_stop_shows_the_exit_pnl_next_to_the_pnl() {
    let out = play("play_exit.jsonl", "42", "w 1m\nlift 10y 25\nquit\n");
    let stop = out.lines().find(|l| l.starts_with("trades 1,")).unwrap();
    let (pnl, exit) = (
        eur_after(stop, "volume 25mm, PnL "),
        eur_after(stop, "exit PnL "),
    );
    // The spread on 23k EUR/bp and 0.125 bp of impact on the way out: about 0.6 bp at the
    // widest the 10y shows.
    assert!(exit < pnl - 2_000.0 && exit > pnl - 40_000.0, "{stop}");
    // Closed: the same number.
    let out = play(
        "play_flat.jsonl",
        "42",
        "w 1m\nlift 10y 25\nhit 10y 25\nquit\n",
    );
    let stop = out.lines().find(|l| l.starts_with("trades ")).unwrap();
    let (pnl, exit) = (eur_after(stop, "50mm, PnL "), eur_after(stop, "exit PnL "));
    assert!(pnl < 0.0 && (exit - pnl).abs() < 0.5, "{stop}");
}

/// A day of bonds only: the PnL of the prompt, of the stop and of the replay is the bonds'.
#[test]
fn a_bond_round_trip_shows_in_the_pnl() {
    let input = "lift oatei29 5\nhit oatei29 5\nbr\nquit\n";
    let out = play_with("play_bonds.jsonl", "7", &["--bonds"], input);
    let bonds = eur_after(&out, "bond PnL ");
    assert!(bonds < 0.0, "{out}");
    let prompt = &out[out.rfind("| PnL ").unwrap()..];
    let stop = out.lines().find(|l| l.contains("trades ")).unwrap();
    assert_eq!(eur_after(prompt, "| PnL "), bonds, "{prompt}");
    // The swaps' counters say so; the bonds' are their own, and marked at their screens.
    let counts = "swap trades 0, volume 0mm, bond trades 2, volume 10mm, PnL ";
    assert!(stop.starts_with(counts), "{stop}");
    assert_eq!(eur_after(stop, counts), bonds, "{stop}");
    assert!(!stop.contains("marked at COMPOSITE,"), "{stop}");
    assert!(stop.contains("bonds at the screens' mids"), "{stop}");
    assert!(stop.contains("exit PnL 0 (swaps,"), "{stop}");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let journal = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("play_bonds.jsonl");
    let o = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root)
        .arg("replay")
        .arg(&journal)
        .output()
        .unwrap();
    let replay = String::from_utf8(o.stdout).unwrap();
    assert_eq!(eur_after(&replay, "final PnL "), bonds, "{replay}");
}

/// The title of a scenario tells the prints of its day.
#[test]
fn the_title_of_the_day_is_not_told_before_the_prints() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scenario =
        std::fs::read_to_string(root.join("scenarios/2026-03-03/scenario.toml")).unwrap();
    let title = scenario
        .lines()
        .find_map(|l| l.strip_prefix("title = \"")?.strip_suffix('"'))
        .unwrap();
    let out = play("play_title.jsonl", "84", "w 1m\nquit\n");
    assert!(out.contains("2026-03-03"));
    assert!(!out.contains(title), "{out}");
}

/// A fixing and a roll traded: the debrief passes its check (the attribution sums to the PnL of
/// the swaps, the rate lines' apart, review B2) and says what the rate lines made.
#[test]
fn a_day_with_a_fixing_and_a_roll_debriefs() {
    let input = "w 1m\nlift mar26 25\nlift roll10y 25\nw 1m\nquit\n";
    let with = ["--fixing-swaps", "--rolls"];
    play_with("play_rates.jsonl", "42", &with, input);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let journal = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("play_rates.jsonl");
    let o = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root)
        .arg("debrief")
        .arg(&journal)
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    );
    assert!(o.status.success(), "{err}{out}");
    assert!(out.contains(", fixings and rolls "), "{out}");
}
