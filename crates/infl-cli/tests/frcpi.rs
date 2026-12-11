//! The FRCPI market through the binary (M8): `price frzcis`, `play --frcpi`, `replay`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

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

#[test]
fn price_frzcis_prices_an_interpolated_fr_swap() {
    let out = text(&cli(&["price", "frzcis", "10y", "177", "25mm"], ""));
    for want in [
        "FRCPIxT ZCIS 10y 177.000 bp",
        "effective 2026-03-05  maturity 2036-03-05",
        "daily interpolated",
        // 119.76 + 4/31 · (119.30468 − 119.76), rounded: tests/golden_frzcis.rs.
        "I(base)             119.70125",
        "infl PV01",
    ] {
        assert!(out.contains(want), "no `{want}` in:\n{out}");
    }
}

#[test]
fn play_frcpi_shows_fr_lines_trades_them_shows_risk_per_index_and_replays() {
    let path = journal("frcpi_play.jsonl");
    let input = "until 09:30\ns\nlift fr10y 10\nlift frea5y 10\norders\nr\nquit\n";
    let out = text(&cli(
        &[
            "play",
            "2026-03-03",
            "--seed",
            "42",
            "--frcpi",
            "--journal",
            path.to_str().unwrap(),
        ],
        input,
    ));
    for line in ["fr10y", "frea10y", "fr2y", "frea30y"] {
        let found = out.lines().find(|l| l.trim_start().starts_with(line));
        let found = found.unwrap_or_else(|| panic!("no {line} line:\n{out}"));
        assert!(found.contains(" / "), "{found}");
    }
    for want in [
        "FR    you BUY fr10y 10mm @ ",
        "FR    you BUY frea5y 10mm @ ",
        "(BUY fr5y 10mm @ ",
        "SELL 5y 10mm @ ",
        "DV01 by index",
        "HICPxT",
        "FRCPIxT",
    ] {
        assert!(out.contains(want), "no `{want}` in:\n{out}");
    }
    let header = std::fs::read_to_string(&path).unwrap();
    assert!(header.lines().next().unwrap().contains(r#""frcpi":true"#));
    let replay = text(&cli(&["replay", path.to_str().unwrap()], ""));
    assert!(replay.contains("replay OK"), "{replay}");
}

#[test]
fn without_frcpi_the_fr_lines_are_refused() {
    let path = journal("frcpi_off.jsonl");
    let out = text(&cli(
        &[
            "play",
            "2026-03-03",
            "--seed",
            "42",
            "--journal",
            path.to_str().unwrap(),
        ],
        "until 08:00\nlift fr10y 10\nquit\n",
    ));
    assert!(out.contains("no FRCPI market in this session"), "{out}");
    let header = std::fs::read_to_string(&path).unwrap();
    assert!(!header.lines().next().unwrap().contains("frcpi"));
}

#[test]
fn play_frcpi_confirms_a_resting_fr_order_and_its_cancel() {
    let path = journal("frcpi_orders.jsonl");
    let out = text(&cli(
        &[
            "play",
            "2026-03-03",
            "--seed",
            "42",
            "--frcpi",
            "--journal",
            path.to_str().unwrap(),
        ],
        "until 09:30\nbid fr10y 150 10\ncxl all\nquit\n",
    ));
    for want in ["order #", "BUY fr10y 10mm @ 150", "cancelled #"] {
        assert!(out.contains(want), "no `{want}` in:\n{out}");
    }
}

#[test]
fn a_session_on_its_own_fr_fixings_replays_and_debriefs_on_them() {
    let shipped = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .join("data/fixings/frcpixt_fr_i15.csv");
    // The last month visible on 2026-03-03 moved: another curve, another fingerprint.
    let csv = std::fs::read_to_string(shipped)
        .unwrap()
        .replace("2026-01,119.30468", "2026-01,119.50468");
    let fixings = journal("frcpixt_custom.csv");
    std::fs::write(&fixings, csv).unwrap();
    let path = journal("frcpi_custom_fixings.jsonl");
    let (fx, j) = (fixings.to_str().unwrap(), path.to_str().unwrap());
    let args = [
        "play",
        "2026-03-03",
        "--seed",
        "42",
        "--frcpi",
        "--fr-fixings",
        fx,
        "--journal",
        j,
    ];
    text(&cli(&args, "until 09:30\nlift fr10y 10\nquit\n"));
    let replay = text(&cli(&["replay", j, "--fr-fixings", fx], ""));
    assert!(replay.contains("replay OK"), "{replay}");
    let o = cli(&["debrief", j, "--fr-fixings", fx], "");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // Each reads the file it is given: one that is not there is named.
    let gone = journal("frcpixt_gone.csv");
    let gone = gone.to_str().unwrap();
    for command in ["replay", "debrief"] {
        let o = cli(&[command, j, "--fr-fixings", gone], "");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            !o.status.success() && err.contains(gone),
            "{command}: {err}"
        );
    }
}
