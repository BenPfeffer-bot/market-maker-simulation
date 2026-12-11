//! Prices given to brokers through the binary: flags, what is printed, replay and debrief.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};

use infl_core::{Bp8, Command, Event, Instrument, Party, Side, SimTime};
use infl_data::ReplaySource;
use infl_sim::{Sim, load_session};

const SEED: u64 = 42;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn journal(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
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
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn play(name: &str, extra: &[&str], input: &str) -> (String, PathBuf) {
    let path = journal(name);
    let seed = SEED.to_string();
    let mut args = vec!["play", "2026-03-03", "--seed", &seed, "--journal"];
    args.push(path.to_str().unwrap());
    args.extend(extra);
    (text(&cli(&args, input)), path)
}

/// The session `play` runs.
fn session() -> Sim<ReplaySource> {
    load_session(
        &root().join("scenarios"),
        "2026-03-03",
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(SEED),
        true,
    )
    .unwrap()
    .2
    .with_spreads(true)
    .with_brokers(true)
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(infl_core::Tenor::years(years).unwrap())
}

/// `until` stops at every RFQ: said often enough to get there.
fn until(t: SimTime) -> String {
    format!("until {t}\n").repeat(40)
}

fn best(sim: &Sim<ReplaySource>, years: u32, side: Side) -> Bp8 {
    let i = sim.pillar_of(zc(years)).unwrap();
    sim.order_book(i).best(side).unwrap().0
}

/// A bid or an offer one eighth inside the screen that is checked: its time and the words.
fn a_check() -> (SimTime, String, u64, Side) {
    let mut sim = session();
    for minute in 0..600 {
        let t = SimTime::from_hms(8, 0, 0).plus(minute * SimTime::MINUTE);
        sim.run_until(t, false);
        for years in [5, 10, 7, 2] {
            for side in [Side::Buy, Side::Sell] {
                let mut sim = session();
                sim.run_until(t, false);
                let px = Bp8(best(&sim, years, side).0 + side.sign());
                let word = if side == Side::Buy { "bid" } else { "offer" };
                let words = format!("{years}y {px} {word} 25");
                sim.command(words.parse().unwrap()).unwrap();
                if let Some(s) = sim.player_shows().first() {
                    return (t, words, s.id, side);
                }
            }
        }
    }
    panic!("no check");
}

/// Orders of the player one eighth inside the screen, and the first check of one of them: the
/// orders, when they are sent, when the check comes, its number.
fn an_ask() -> (Vec<String>, SimTime, SimTime, u64) {
    for hour in 8..17 {
        let mut sim = session();
        let t = SimTime::from_hms(hour, 30, 0);
        sim.run_until(t, false);
        let mut words = Vec::new();
        for years in [2, 3, 4, 5, 7, 10, 12, 15, 20, 30] {
            let side = if years % 2 == 0 {
                Side::Buy
            } else {
                Side::Sell
            };
            let px = Bp8(best(&sim, years, side).0 + side.sign());
            let word = if side == Side::Buy { "bid" } else { "offer" };
            let w = format!("{word} {years}y {px} 5");
            if sim.command(w.parse().unwrap()).is_ok() {
                words.push(w);
            }
        }
        while sim.time() < t.plus(SimTime::HOUR) {
            sim.run_until(sim.time().plus(SimTime::SECOND), false);
            if let Some(c) = sim.player_checks().first() {
                return (words, t, sim.time(), c.id);
            }
        }
    }
    panic!("never asked");
}

// ---------- flags ----------

#[test]
fn brokers_are_on_by_default_and_off_on_demand() {
    let (t, words, ..) = a_check();
    let input = format!("{}{words}\nquit\n", until(t));
    let (out, path) = play("brokers_off.jsonl", &["--no-brokers"], &input);
    assert!(
        out.contains("! rejected: no brokers in this session"),
        "{out}"
    );
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(!j.header.brokers);
    assert!(text(&cli(&["replay", path.to_str().unwrap()], "")).contains("replay OK"));

    let (out, path) = play("brokers_on.jsonl", &[], &input);
    assert!(!out.contains("no brokers"));
    let p = path.to_str().unwrap();
    assert!(infl_journal::read_complete(&path).unwrap().header.brokers);
    assert!(text(&cli(&["replay", p], "")).contains("replay OK"));
    assert!(text(&cli(&["debrief", p], "")).contains("sum check OK"));
    // The flag is part of the session: the wrong one diverges, and none means off.
    let new = std::fs::read_to_string(&path).unwrap();
    for (from, to) in [
        ("\"brokers\":true", "\"brokers\":false"),
        (",\"brokers\":true", ""),
    ] {
        let old = new.replacen(from, to, 1);
        assert_ne!(old, new);
        std::fs::write(&path, &old).unwrap();
        assert!(!cli(&["replay", p], "").status.success());
    }
}

#[test]
fn run_takes_the_flag_too() {
    let hash = |extra: &[&str]| {
        let mut args = vec!["run", "2026-03-03", "--seed", "42", "--every-min", "600"];
        args.extend(extra);
        let out = text(&cli(&args, ""));
        out.lines().last().unwrap().to_string()
    };
    let off = hash(&["--no-brokers"]);
    assert_ne!(hash(&[]), off);
    // The stream of the pinned day with auctions (infl-sim, determinism.rs).
    if cfg!(target_os = "macos") {
        assert_eq!(off, "journal hash 769788249858d5c1");
    }
}

// ---------- what the broker says ----------

#[test]
fn a_show_its_check_and_the_repeat() {
    let (t, words, id, side) = a_check();
    let word = if side == Side::Buy { "bid" } else { "offer" };
    // Until it is told something, or the price is opened.
    let input = format!("{}{words}\nshows\nw 30s\nspin {id}\nquit\n", until(t));
    let (out, path) = play("brokers_show.jsonl", &[], &input);
    let shown = out
        .lines()
        .find(|l| l.contains(&format!("your {word} ")) && l.contains(&format!("show #{id}")))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        shown.contains("BRK1") && shown.contains(" 25mm @ "),
        "{shown}"
    );
    assert!(
        out.lines()
            .any(|l| l.contains(&format!("  #{id} ")) && l.ends_with(": checking")),
        "{out}"
    );
    let j = infl_journal::read_complete(&path).unwrap();
    let told = j
        .events
        .iter()
        .any(|r| matches!(r.event, Event::BrokerRepeat { show_id, by: Party::Player, .. } if show_id == id));
    if told {
        // Within the 30 s: it stopped there.
        let at = j.events.iter().find(|r| {
            matches!(
                r.event,
                Event::BrokerRepeat {
                    by: Party::Player,
                    ..
                }
            )
        });
        let prompt = format!("[{} ", at.unwrap().t);
        let mut after = out
            .lines()
            .skip_while(|l| !l.contains("repeat on your show"));
        let next = after.find(|l| l.starts_with('[') && !l.contains("repeat on"));
        assert!(next.unwrap().starts_with(&prompt), "{out}");
        let say = out
            .lines()
            .find(|l| l.contains("repeat"))
            .filter(|l| l.contains(&format!("private {id} / spin {id}")));
        assert!(say.is_some(), "{out}");
    }
    assert!(out.contains(&format!("show #{id}: ")), "{out}");
    // Nobody is named.
    for l in out.lines().filter(|l| l.contains("BRK")) {
        assert!(!l.contains("DLR"), "{l}");
    }
}

#[test]
fn a_check_of_the_players_order_stops_the_clock_and_is_dealt() {
    let (orders, t, asked_at, id) = an_ask();
    let posts = orders.join("\n");
    let input = format!(
        "{}{posts}\n{}checks\ndeal {id}\nquit\n",
        until(t),
        // Far beyond: it must stop at the check by itself. An RFQ stops it too.
        format!("until {asked_at}\n").repeat(40)
    );
    let (out, path) = play("brokers_ask.jsonl", &["--no-platforms"], &input);
    let line = out
        .lines()
        .find(|l| l.contains("still there?"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains("BRK") && line.contains(&format!("deal {id} / repeat {id}")),
        "{line}"
    );
    assert!(!line.contains("DLR"), "{line}");
    let j = infl_journal::read_complete(&path).unwrap();
    let dealt = j.events.iter().any(|r| {
        matches!(r.event, Event::PlayerCommand { cmd: Command::Deal { check_id } } if check_id == id)
            && r.t == asked_at
    });
    assert!(dealt, "{out}");
    assert!(
        out.contains(&format!("check #{id}: dealt")) && out.contains("IDB   you "),
        "{out}"
    );
    assert!(text(&cli(&["replay", path.to_str().unwrap()], "")).contains("replay OK"));

    // The debrief says who.
    let d = text(&cli(&["debrief", path.to_str().unwrap()], ""));
    let block: Vec<&str> = d
        .lines()
        .skip_while(|l| !l.starts_with("BROKERS"))
        .take_while(|l| !l.is_empty())
        .collect();
    let row = block
        .iter()
        .find(|l| l.contains(&format!("#{id} ")))
        .unwrap_or_else(|| panic!("{d}"));
    assert!(
        row.contains("DLR") && row.contains("YOU") && row.contains("dealt"),
        "{row}"
    );
    // Only the player's unless asked for.
    let all = text(&cli(
        &["debrief", path.to_str().unwrap(), "--all-brokers"],
        "",
    ));
    let rows = |s: &str| s.lines().filter(|l| l.contains(" BRK")).count();
    assert!(rows(&all) > rows(&d), "{} {}", rows(&all), rows(&d));
}

#[test]
fn spreads_and_brokers_are_played_together() {
    // A price being checked, a spread lifted and one shown meanwhile, then the rest of the hour.
    let (t, words, id, _) = a_check();
    let later = t.plus(SimTime::HOUR);
    let input = format!(
        "{}{words}\nlift 5s10s 10\nbid 5s10s 2 5\nyours 10s30s 5\nshows\nw 30s\nspin {id}\n{}r\nquit\n",
        until(t),
        until(later)
    );
    let (out, path) = play("brokers_spreads.jsonl", &[], &input);
    for want in [
        "SPRD  you BUY 5s10s 10mm @ ",
        "SPRD  you SELL 10s30s 5mm @ ",
        "BUY 5s10s 5mm @ 2 bp",
    ] {
        assert!(out.contains(want), "`{want}` not in:\n{out}");
    }
    assert!(out.contains(&format!("show #{id}: ")), "{out}");
    for l in out.lines().filter(|l| l.contains("BRK")) {
        assert!(!l.contains("DLR"), "{l}");
    }
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(j.header.spreads && j.header.brokers);
    let at = |f: &dyn Fn(&Event) -> bool| j.events.iter().position(|r| f(&r.event));
    let check = at(&|e| matches!(e, Event::BrokerCheck { show_id, .. } if *show_id == id));
    let package = at(&|e| {
        matches!(
            e,
            Event::SpreadTrade {
                aggressor: Party::Player,
                ..
            }
        )
    });
    let end = at(&|e| matches!(e, Event::BrokerShowEnd { show_id, .. } if *show_id == id));
    // The spread traded while the price was being checked.
    assert!(check.is_some() && check < package && package < end);
    let p = path.to_str().unwrap();
    assert!(text(&cli(&["replay", p], "")).contains("replay OK"));
    let d = text(&cli(&["debrief", p], ""));
    assert!(d.contains("sum check OK") && d.lines().any(|l| l.starts_with("BROKERS")));
    // Each is part of the session.
    let both = std::fs::read_to_string(&path).unwrap();
    for flag in ["\"spreads\":true", "\"brokers\":true"] {
        let other = both.replacen(flag, &flag.replace("true", "false"), 1);
        assert_ne!(other, both);
        std::fs::write(&path, &other).unwrap();
        assert!(!cli(&["replay", p], "").status.success(), "{flag}");
    }
}

/// A price of the player that ends firm: its time and words, until when it waits for the answer,
/// the show's number, and whether it is told "repeat" (so that it must be spun).
fn a_firm_price() -> (SimTime, String, u64, bool) {
    for minute in 0..600 {
        let t = SimTime::from_hms(8, 0, 0).plus(minute * SimTime::MINUTE);
        for years in [5, 10, 7, 2] {
            let side = Side::Buy;
            let mut sim = session();
            sim.run_until(t, false);
            let px = Bp8(best(&sim, years, side).0 + side.sign());
            let words = format!("{years}y {px} bid 25");
            if sim.command(words.parse().unwrap()).is_err() {
                continue;
            }
            let Some(id) = sim.player_shows().first().map(|s| s.id) else {
                continue;
            };
            for _ in 0..10 {
                sim.run_until(sim.time().plus(SimTime::SECOND), true);
                let told = sim.player_shows().iter().any(|s| s.told.is_some());
                if told {
                    sim.command(Command::Spin { show_id: id }).unwrap();
                }
                let firm = sim
                    .player_orders()
                    .iter()
                    .any(|(_, o)| sim.firm_until(o.id).is_some());
                if firm {
                    return (t, words, id, told);
                }
                if sim.player_shows().is_empty() {
                    break;
                }
            }
        }
    }
    panic!("no firm price");
}

#[test]
fn cxl_all_says_what_is_firm_and_cancels_the_rest() {
    let (t, words, id, told) = a_firm_price();
    let spin = if told {
        format!("spin {id}\n")
    } else {
        String::new()
    };
    let input = format!(
        "{}bid 2y 100 1\n{words}\nw 30s\n{spin}cxl all\nquit\n",
        until(t)
    );
    let (out, path) = play("brokers_firm.jsonl", &[], &input);
    let line = out
        .lines()
        .find(|l| l.contains("not cancelled: order #"))
        .unwrap_or_else(|| panic!("{out}"));
    let firm: u64 = line
        .split("order #")
        .nth(1)
        .and_then(|s| s.split(' ').next()?.parse().ok())
        .unwrap();
    assert!(line.contains("is firm until"), "{line}");
    // The far bid is cancelled, the firm one is not, and nothing says the command is rejected.
    assert!(out.contains("cancelled #"), "{out}");
    assert!(!out.contains(&format!("cancelled #{firm}")), "{out}");
    assert!(!out.contains("! rejected"), "{out}");
    let j = infl_journal::read_complete(&path).unwrap();
    assert!(
        !j.events
            .iter()
            .any(|r| matches!(r.event, Event::IdbCancel { order_id } if order_id == firm))
    );
    assert!(text(&cli(&["replay", path.to_str().unwrap()], "")).contains("replay OK"));
}

#[test]
fn waiting_stops_when_the_player_is_asked() {
    let (orders, t, asked_at, id) = an_ask();
    let posts = orders.join("\n");
    // Every command but the last would run past the check if it did not stop there.
    let mut lines = vec!["until 23:00".to_string(); 1];
    lines.extend(vec!["n".to_string(); 60]);
    let input = format!("{}{posts}\n{}\nquit\n", until(t), lines.join("\n"));
    let (out, _) = play("brokers_stop.jsonl", &["--no-platforms"], &input);
    // The prompt after the question is at its time.
    let mut after = out.lines().skip_while(|l| !l.contains("still there?"));
    let asked = after.next().unwrap();
    assert!(asked.contains(&format!("deal {id}")), "{asked}");
    let prompt = after.find(|l| l.starts_with('[')).unwrap();
    assert!(prompt.starts_with(&format!("[{asked_at} ")), "{prompt}");
}
