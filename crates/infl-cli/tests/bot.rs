//! `infl-cli bot`: the example market maker plays the day headless; its journal replays and
//! debriefs like a player's.

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

use infl_core::Event;

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn cli(args: &[&str]) -> Output {
    Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(args)
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("infl-cli-bot-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("j.jsonl")
}

#[test]
fn the_bot_plays_a_day_that_replays_and_debriefs() {
    let journal = temp("day");
    let path = journal.to_str().unwrap();
    let out = cli(&["bot", "2026-03-03", "--seed", "42", "--journal", path]);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    assert!(said.contains("exit PnL"), "{said}");

    let j = infl_journal::read_complete(&journal).unwrap();
    assert_eq!(j.header.game.player.as_deref(), Some("bot:mm"));
    assert_eq!(j.header.seed, 42);
    let commands = j
        .events
        .iter()
        .filter(|r| matches!(r.event, Event::PlayerCommand { .. }))
        .count();
    assert!(commands > 100, "the bot hardly played: {commands} commands");
    let trades = j.events.iter().any(|r| match &r.event {
        Event::IdbTrade {
            aggressor, passive, ..
        } => *aggressor == infl_core::Party::Player || *passive == infl_core::Party::Player,
        Event::RfqDone { winner, .. } => *winner == infl_core::Party::Player,
        _ => false,
    });
    assert!(trades, "the bot never traded");

    let replay = cli(&["replay", path]);
    assert!(text(&replay).contains("replay OK"), "{}", text(&replay));

    let debrief = cli(&["debrief", path, "--flows", "0"]);
    assert!(debrief.status.success(), "{}", text(&debrief));
    let d = text(&debrief);
    assert!(d.contains("played by bot:mm"), "{d}");
    assert!(d.contains("exit PnL"), "{d}");
    std::fs::remove_dir_all(journal.parent().unwrap()).unwrap();
}

#[test]
fn the_same_seed_gives_the_same_journal() {
    let (a, b) = (temp("a"), temp("b"));
    for j in [&a, &b] {
        let out = cli(&[
            "bot",
            "2026-03-03",
            "--seed",
            "7",
            "--journal",
            j.to_str().unwrap(),
        ]);
        assert!(out.status.success(), "{}", text(&out));
    }
    let (a_j, b_j) = (
        infl_journal::read_complete(&a).unwrap(),
        infl_journal::read_complete(&b).unwrap(),
    );
    assert_eq!(a_j.trailer, b_j.trailer);
    assert_eq!(a_j.events, b_j.events);
    for j in [a, b] {
        std::fs::remove_dir_all(j.parent().unwrap()).unwrap();
    }
}
