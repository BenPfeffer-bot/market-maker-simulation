//! Auctions through the binary: `play`, `replay`, `debrief`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};
use std::sync::OnceLock;

use infl_core::{Event, Party};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn cli(args: &[&str], stdin: &str) -> Output {
    let mut p = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .current_dir(root())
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

/// A morning through the first auction of seed 42: buys and sells on every instrument as
/// time goes by, so that whatever the dealers post, some trade.
fn script() -> String {
    let mut s = String::from("int 10y buy 25\nuntil 08:44\n");
    let tenors = [
        "1y", "2y", "3y", "5y", "7y", "10y", "12y", "15y", "20y", "25y", "30y",
    ];
    // Enough `until` lines to get past the RFQs, which stop the clock.
    let until = |t: &str| format!("until {t}\n").repeat(9);
    s += &until("08:45");
    for t in tenors {
        s += &format!("int {t} buy 10\n");
    }
    s += &until("08:46");
    s += "pull 7y\npull all\n";
    for t in tenors {
        s += &format!("int {t} sell 10\n");
    }
    s += &until("08:52");
    s += "quit\n";
    s
}

/// The played morning: what the terminal showed, and its journal.
fn morning() -> &'static (String, PathBuf) {
    static PLAYED: OnceLock<(String, PathBuf)> = OnceLock::new();
    PLAYED.get_or_init(|| {
        let path = journal("auction_morning.jsonl");
        let out = text(&cli(
            &[
                "play",
                "2026-03-03",
                "--seed",
                "42",
                // The old ones.
                "--no-platforms",
                "--journal",
                path.to_str().unwrap(),
            ],
            &script(),
        ));
        (out, path)
    })
}

#[test]
fn play_shows_the_opening_the_flashes_the_fills_and_the_close() {
    let (out, _) = morning();
    for want in [
        "! rejected: no auction now",
        "08:45:00  AUCT  swaps open until 08:50:00",
        "AUCT  10y flashes",
        "AUCT  your interest BUY 10y 10mm",
        "AUCT  pulled 7y",
        "AUCT  5y stops flashing",
        "AUCT  you ",
        "08:50:00  AUCT  closed",
    ] {
        assert!(out.contains(want), "`{want}` not in:\n{out}");
    }
}

#[test]
fn play_shows_neither_names_nor_others_sides() {
    let (out, path) = morning();
    let lines: Vec<&str> = out.lines().filter(|l| l.contains("AUCT")).collect();
    for l in &lines {
        assert!(!l.contains("DLR"), "{l}");
        let side = l.contains("BUY") || l.contains("SELL");
        assert!(
            !side || l.contains("your interest") || l.contains("you "),
            "{l}"
        );
    }
    assert!(!out.contains("testing") && !out.contains("inventory"));
    // As many of the player's lines as the player posted, traded and pulled.
    let j = infl_journal::read_complete(path).unwrap();
    let count = |of: fn(&Event) -> bool| j.events.iter().filter(|r| of(&r.event)).count();
    let shown = |what: &str| lines.iter().filter(|l| l.contains(what)).count();
    let mine = count(|e| {
        matches!(
            e,
            Event::AuctionInterest {
                by: Party::Player,
                ..
            }
        )
    });
    assert_eq!(shown("your interest"), mine);
    let others = count(|e| {
        matches!(
            e,
            Event::AuctionInterest {
                by: Party::Dealer(_),
                ..
            }
        )
    });
    assert!(
        others > 0,
        "dealers must be there for this to mean anything"
    );
    let fills = count(|e| {
        matches!(e, Event::AuctionTrade { buyer, seller, .. }
            if *buyer == Party::Player || *seller == Party::Player)
    });
    assert!(fills > 0 && shown("AUCT  you ") == fills, "{fills}");
    // Instrument, price and size of the others' trades go to the tape.
    let away = count(|e| matches!(e, Event::AuctionTrade { .. })) - fills;
    assert_eq!(shown("AUCT  tape"), away);
}

#[test]
fn the_journal_says_auctions_and_replays_and_debriefs() {
    let (_, path) = morning();
    let j = infl_journal::read_complete(path).unwrap();
    assert!(j.header.auctions);
    let path = path.to_str().unwrap();
    assert!(text(&cli(&["replay", path], "")).contains("replay OK"));
    let d = text(&cli(&["debrief", path], ""));
    assert!(d.contains("sum check OK"));
    let head = d.lines().find(|l| l.starts_with("ATTRIBUTION")).unwrap();
    assert!(head.contains("auction"), "{head}");
    // The counterparties come out here, with what each interest became.
    let fills = j
        .events
        .iter()
        .filter(|r| {
            matches!(r.event, Event::AuctionTrade { buyer, seller, .. }
                if buyer == Party::Player || seller == Party::Player)
        })
        .count();
    let words = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
    let trades = d.lines().filter(|l| words(l).contains(" auction DLR"));
    assert_eq!(trades.count(), fills, "{d}");
    // The interests that never traded are listed on request, counted otherwise.
    let all = text(&cli(&["debrief", path, "--all-auctions"], ""));
    assert!(all.contains("auction: no trade"), "{all}");
    assert!(!d.contains("auction: no trade"), "{d}");
    let title = d.lines().find(|l| l.starts_with("FLOWS")).unwrap();
    assert!(
        title.contains(" auction lines without a trade hidden"),
        "{title}"
    );
    assert!(d.contains("auction 10mm @ "), "{d}");
}

#[test]
fn a_session_without_auctions_and_an_old_header_replay() {
    let path = journal("no_auctions.jsonl");
    let p = path.to_str().unwrap();
    let args = [
        "play",
        "2026-03-03",
        "--seed",
        "42",
        "--no-auctions",
        "--journal",
        p,
    ];
    let out = text(&cli(&args, &script()));
    assert!(!out.contains("AUCT"));
    assert!(text(&cli(&["replay", p], "")).contains("replay OK"));
    // As recorded before the flag existed.
    let new = std::fs::read_to_string(&path).unwrap();
    let old = new.replacen(",\"auctions\":false", "", 1);
    assert_ne!(old, new);
    std::fs::write(&path, &old).unwrap();
    assert!(text(&cli(&["replay", p], "")).contains("replay OK"));
    assert!(text(&cli(&["debrief", p], "")).contains("sum check OK"));
    // The flag is part of the session: the wrong one diverges.
    std::fs::write(
        &path,
        new.replacen("\"auctions\":false", "\"auctions\":true", 1),
    )
    .unwrap();
    assert!(!cli(&["replay", p], "").status.success());
}

#[test]
fn run_takes_the_flag_too() {
    let hash = |extra: &[&str]| {
        let mut args = vec!["run", "2026-03-03", "--seed", "42", "--every-min", "600"];
        args.extend(extra);
        let out = text(&cli(&args, ""));
        out.lines().last().unwrap().to_string()
    };
    assert_ne!(hash(&[]), hash(&["--no-auctions"]));
}
