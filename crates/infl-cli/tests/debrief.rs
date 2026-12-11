//! `infl-cli debrief`, and what `play` and `replay` do with journals, through the binary.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use infl_core::{Bp8, Command, Event, Instrument, LimitState, Side, SimTime, Tenor};
use infl_data::ReplaySource;
use infl_journal::{Header, Journal, JournalWriter, Trailer};
use infl_sim::{Sim, Stop, load_session};

const SCENARIO: &str = "2026-03-03";
const SEED: u64 = 42;

// ---------- fixtures ----------

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

fn session() -> Sim<ReplaySource> {
    load_session(
        &root().join("scenarios"),
        SCENARIO,
        &root().join("data/fixings/hicpxt_ea_i15.csv"),
        Some(SEED),
        false,
    )
    .unwrap()
    .2
}

fn zc(years: u32) -> Instrument {
    Instrument::HicpZc(Tenor::years(years).unwrap())
}

/// A journal in a directory of its own, removed when dropped.
struct TempJournal(PathBuf);

impl TempJournal {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("infl-cli-{name}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.join("j.jsonl"))
    }

    /// With the given text.
    fn with(name: &str, text: &str) -> Self {
        let j = Self::new(name);
        std::fs::write(&j.0, text).unwrap();
        j
    }

    /// `journal` written again, so that its trailer is right.
    fn rewritten(name: &str, journal: &Journal) -> Self {
        let j = Self::new(name);
        let mut w = JournalWriter::create(&j.0, journal.header.clone()).unwrap();
        for r in &journal.events {
            w.write(r).unwrap();
        }
        w.finish(journal.trailer.as_ref().unwrap().end_t).unwrap();
        j
    }
}

impl Drop for TempJournal {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

/// A scripted session: its journal and its final PnL.
struct Played {
    journal: Journal,
    pnl: f64,
    exit_pnl: f64,
    trades: usize,
}

/// Plays until `end`: answers every RFQ 1/4 bp through the mark, lifts the 10y and shows
/// a 5y two-way on every fourth one.
fn play_script(end: SimTime) -> Played {
    let mut sim = session();
    let mut rfqs = 0;
    while let Stop::PlayerRfq(id) = sim.run_until(end, true) {
        let rfq = sim.rfq(id).unwrap().clone();
        let mark = sim.mark_bp(rfq.instr);
        let px = match rfq.client_side {
            Side::Buy => Bp8(((mark + 0.25) * 8.0).ceil() as i64),
            Side::Sell => Bp8(((mark - 0.25) * 8.0).floor() as i64),
        };
        let mut batch = vec![Command::QuoteRfq { rfq_id: id, px }];
        if rfqs % 4 == 1 {
            let five = sim.mark_bp(zc(5));
            batch.push(Command::Aggress {
                instr: zc(10),
                side: Side::Buy,
                size_mm: 25,
            });
            batch.push(Command::TwoWay {
                instr: zc(5),
                bid: Bp8(((five - 0.25) * 8.0).floor() as i64),
                offer: Bp8(((five + 0.25) * 8.0).ceil() as i64),
                size_mm: 25,
            });
        }
        rfqs += 1;
        for cmd in batch {
            let _ = sim.command(cmd);
        }
    }
    let end_t = sim.time();
    let (pnl, exit_pnl) = (sim.player_pnl(), sim.player_exit_pnl());
    let trades = sim.player_book().trades().len();
    assert!(trades > 3, "the script must trade ({trades})");
    let events = sim.take_events();
    let journal = Journal {
        header: Header::new(SCENARIO, SEED),
        trailer: Some(Trailer {
            events: events.len() as u64,
            hash: String::new(),
            end_t,
        }),
        events,
    };
    Played {
        journal,
        pnl,
        exit_pnl,
        trades,
    }
}

/// The scripted full day, played once.
fn full_day() -> &'static Played {
    static DAY: OnceLock<Played> = OnceLock::new();
    DAY.get_or_init(|| play_script(SimTime::from_hms(47, 0, 0)))
}

/// Same script, stopped before the close.
fn mid_day() -> &'static Played {
    static DAY: OnceLock<Played> = OnceLock::new();
    DAY.get_or_init(|| play_script(SimTime::from_hms(11, 30, 0)))
}

fn text_of(journal: &Journal) -> String {
    let j = TempJournal::rewritten("text", journal);
    std::fs::read_to_string(&j.0).unwrap()
}

fn cli(args: &[&str]) -> Process {
    let mut p = Process::new(env!("CARGO_BIN_EXE_infl-cli"));
    p.args(args).current_dir(root()).stdin(Stdio::null());
    p
}

fn run(command: &str, journal: &Path, extra: &[&str]) -> Output {
    let mut args = vec![command, journal.to_str().unwrap()];
    args.extend(extra);
    cli(&args).output().unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

/// The output of a debrief that succeeds.
fn debrief(journal: &Path, extra: &[&str]) -> String {
    let o = run("debrief", journal, extra);
    assert!(o.status.success(), "{}", stderr(&o));
    stdout(&o)
}

/// The message of a debrief that is refused: non-zero exit, nothing shown.
fn refused(journal: &Path) -> String {
    let o = run("debrief", journal, &[]);
    assert!(!o.status.success(), "accepted: {}", stdout(&o));
    assert_eq!(stdout(&o), "", "nothing is shown for a refused journal");
    let e = stderr(&o);
    assert!(
        e.starts_with("error: ") && !e.contains("panicked"),
        "a message, not a panic: {e}"
    );
    e
}

/// `1,234` / `-1,234` to a number.
fn number(s: &str) -> f64 {
    s.replace(',', "").parse().unwrap_or_else(|_| panic!("{s}"))
}

/// The rows of the table titled `title` (up to the next blank line): label and the 10
/// columns of the PnL split, the last one being the total.
fn table(out: &str, title: &str) -> Vec<(String, Vec<f64>)> {
    out.lines()
        .skip_while(|l| !l.starts_with(title))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            let (label, cols) = words.split_at(words.len() - 10);
            (label.join(" "), cols.iter().map(|c| number(c)).collect())
        })
        .collect()
}

/// The lines of the section titled `title` up to the next blank line, title excluded.
fn section<'a>(out: &'a str, title: &str) -> Vec<&'a str> {
    out.lines()
        .skip_while(|l| !l.starts_with(title))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .collect()
}

// ---------- what it shows ----------

#[test]
fn the_attribution_total_is_the_session_pnl() {
    let day = full_day();
    let j = TempJournal::rewritten("total", &day.journal);
    let out = debrief(&j.0, &[]);
    // Every number is rounded to 1 EUR, so a sum of n of them is right within n / 2.
    let total = &table(&out, "ATTRIBUTION")[0];
    assert_eq!(total.0, "total");
    assert!((total.1[9] - day.pnl).abs() <= 0.5, "{total:?} {}", day.pnl);
    let sum: f64 = total.1[..9].iter().sum();
    assert!((sum - day.pnl).abs() <= 5.0, "{total:?}");
    assert!(out.contains("sum check OK"), "{out}");
    for title in ["BY INSTRUMENT", "BY GROUP"] {
        let rows = table(&out, title);
        assert!(!rows.is_empty(), "{title}");
        for column in 0..10 {
            let sum: f64 = rows.iter().map(|r| r.1[column]).sum();
            let tolerance = 0.5 * (rows.len() + 1) as f64;
            assert!(
                (sum - total.1[column]).abs() <= tolerance,
                "{title} column {column}: {sum} vs {total:?}"
            );
        }
    }
}

#[test]
fn the_exit_pnl_is_next_to_the_pnl() {
    for day in [full_day(), mid_day()] {
        assert!(
            day.exit_pnl < day.pnl - 1.0,
            "the script ends with a position"
        );
        let j = TempJournal::rewritten("exit", &day.journal);
        let out = debrief(&j.0, &[]);
        let line = out
            .lines()
            .find(|l| l.contains("marked at IDB mid"))
            .unwrap();
        let shown = line.split("exit PnL ").nth(1).expect(line);
        let shown = number(shown.split_whitespace().next().unwrap());
        assert!(
            (shown - day.exit_pnl).abs() <= 0.5,
            "{line}: {}",
            day.exit_pnl
        );
    }
}

#[test]
fn every_trade_is_listed_with_its_markouts() {
    let day = full_day();
    let j = TempJournal::rewritten("trades", &day.journal);
    let out = debrief(&j.0, &[]);
    let rows = section(&out, "TRADES");
    // Column titles, then one line per trade.
    for h in ["1m", "5m", "15m", "30m", "Close"] {
        assert!(rows[0].contains(h), "{}", rows[0]);
    }
    assert_eq!(rows.len() - 1, day.trades);
}

#[test]
fn a_horizon_past_the_end_is_empty_not_zero() {
    let day = mid_day();
    let j = TempJournal::rewritten("horizon", &day.journal);
    let out = debrief(&j.0, &[]);
    assert!(out.contains("before the close"), "{out}");
    let rows = section(&out, "TRADES");
    assert_eq!(rows.len() - 1, day.trades);
    let last = rows.last().unwrap();
    assert!(last.split_whitespace().any(|w| w == "-"), "{last}");
    // The first trade is hours before the end: all its horizons are defined.
    let first = rows[1];
    assert!(!first.split_whitespace().any(|w| w == "-"), "{first}");
}

#[test]
fn every_intent_is_revealed_and_informed_narrows_to_the_informed() {
    let day = full_day();
    let intents: Vec<bool> = day
        .journal
        .events
        .iter()
        .filter_map(|r| match &r.event {
            Event::AgentIntent { informed, .. } => Some(*informed),
            _ => None,
        })
        .collect();
    let informed = intents.iter().filter(|i| **i).count();
    assert!(informed > 0 && informed < intents.len());
    let j = TempJournal::rewritten("flows", &day.journal);
    let all = debrief(&j.0, &[]);
    assert_eq!(section(&all, "FLOWS").len() - 1, intents.len());
    let out = debrief(&j.0, &["--informed"]);
    let rows = section(&out, "FLOWS");
    assert_eq!(rows.len() - 1, informed);
    assert!(rows[1..].iter().all(|r| r.contains("INFORMED")), "{rows:?}");
    // Only the flows are filtered.
    assert_eq!(table(&out, "ATTRIBUTION"), table(&all, "ATTRIBUTION"));
    assert_eq!(section(&out, "TRADES"), section(&all, "TRADES"));
}

#[test]
fn the_limits_block_is_shown_without_raw_keys() {
    let j = TempJournal::rewritten("limits", &full_day().journal);
    let out = debrief(&j.0, &[]);
    let rows = section(&out, "LIMITS AND HOD");
    assert_eq!(rows.len(), 8 + 2 + 2 + 1, "{rows:?}");
    let events = &full_day().journal.events;
    let breaches = |key: &str| {
        let hits = events.iter().filter(|r| {
            matches!(&r.event, Event::LimitStatus { limit, state, .. }
                if limit == key && *state == LimitState::Breach)
        });
        hits.count().to_string()
    };
    let of = |k: usize| rows[k].split_whitespace().nth(3).unwrap();
    assert_eq!(of(5), breaches("dv01_30y"));
    assert_eq!(of(6), breaches("dv01_total"));
    assert!(
        rows[9]
            .trim_start()
            .starts_with("11:00:00  flash HICP + core")
    );
    assert!(
        !out.contains("dv01_") && !out.contains("stop_loss"),
        "{out}"
    );
}

#[test]
fn flows_limits_the_list_and_says_so() {
    let j = TempJournal::rewritten("limit", &full_day().journal);
    let all = debrief(&j.0, &[]);
    let out = debrief(&j.0, &["--flows", "3"]);
    let rows = section(&out, "FLOWS");
    assert_eq!(rows[..], section(&all, "FLOWS")[..4]);
    let n = section(&all, "FLOWS").len() - 1;
    let title = out.lines().find(|l| l.starts_with("FLOWS")).unwrap();
    assert!(title.contains(&format!("3 of {n}")), "{title}");
    let none = debrief(&j.0, &["--flows", "0"]);
    assert!(none.contains(&format!("0 of {n}")), "{none}");
}

/// On the training day the EA flash is made up: its line against the open says so, and does not
/// say it printed (brief of the lesson `macro`: no synthetic figure passes for a published one).
#[test]
fn on_the_training_day_the_flash_against_the_open_is_said_synthetic() {
    let j = TempJournal::new("training");
    let args = [
        "play",
        "2026-03-03-training",
        "--macro",
        "--seed",
        "7",
        "--journal",
    ];
    let mut child = cli(&args)
        .arg(&j.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"end\n").unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    let out = debrief(&j.0, &[]);
    let lines = section(&out, "PRICED AT THE OPEN");
    assert_eq!(lines.len(), 1, "{out}");
    assert!(
        lines[0].contains("synthetic HICP all items"),
        "{}",
        lines[0]
    );
    assert!(!lines[0].contains("printed"), "{}", lines[0]);
}

#[test]
fn a_session_without_trades_has_zeros_and_empty_tables() {
    let j = TempJournal::new("idle");
    let mut child = cli(&["play", SCENARIO, "--seed", "42", "--journal"])
        .arg(&j.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"end\n").unwrap();
    let played = child.wait_with_output().unwrap();
    assert!(played.status.success());
    let hint = format!("infl-cli debrief {}", j.0.display());
    assert!(
        stdout(&played).contains(&hint),
        "play says how to open the debrief"
    );

    let out = debrief(&j.0, &[]);
    let total = &table(&out, "ATTRIBUTION")[0];
    assert!(total.1.iter().all(|x| x.abs() < 0.5), "{total:?}");
    let row = section(&out, "ATTRIBUTION")[0];
    assert!(!row.contains('-'), "no negative zero: {row}");
    for title in ["BY INSTRUMENT", "BY GROUP", "TRADES"] {
        assert_eq!(section(&out, title), ["  none"], "{title}");
    }
    assert!(section(&out, "FLOWS").len() > 1, "the others traded");
}

#[test]
fn the_scenario_and_fixings_locations_are_options() {
    let j = TempJournal::rewritten("options", &mid_day().journal);
    let o = cli(&["debrief", "--scenarios-dir"])
        .arg(root().join("scenarios"))
        .arg("--fixings")
        .arg(root().join("data/fixings/hicpxt_ea_i15.csv"))
        .arg(&j.0)
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let o = run("debrief", &j.0, &["--scenarios-dir", "nowhere"]);
    assert!(!o.status.success() && stderr(&o).contains("nowhere"));
}

// ---------- refusals ----------

#[test]
fn a_cut_last_line_is_refused() {
    let text = text_of(&mid_day().journal);
    let j = TempJournal::with("cut", &text[..text.len() - 20]);
    assert!(refused(&j.0).contains("truncated"));
}

#[test]
fn a_journal_without_trailer_is_refused() {
    let text = text_of(&mid_day().journal);
    let last = text.trim_end().rfind('\n').unwrap();
    let j = TempJournal::with("no-trailer", &text[..=last]);
    assert!(refused(&j.0).contains("truncated"));
}

#[test]
fn a_wrong_event_count_is_refused() {
    let day = mid_day();
    let n = day.journal.events.len();
    let text = text_of(&day.journal);
    let wrong = text.replace(
        &format!("{{\"Trailer\":{{\"events\":{n},"),
        &format!("{{\"Trailer\":{{\"events\":{},", n + 1),
    );
    assert_ne!(wrong, text);
    let j = TempJournal::with("count", &wrong);
    assert!(refused(&j.0).contains(&format!("{} events", n + 1)));
}

#[test]
fn a_wrong_hash_is_refused() {
    let text = text_of(&mid_day().journal);
    let at = text.rfind("\"hash\":\"").unwrap() + "\"hash\":\"".len();
    let mut wrong = text.clone();
    wrong.replace_range(at..at + 16, "0123456789abcdef");
    let j = TempJournal::with("hash", &wrong);
    let e = refused(&j.0);
    assert!(e.contains("hash") && e.contains("0123456789abcdef"), "{e}");
}

/// The scripted morning with its first player quote 1/8 bp higher.
fn with_changed_quote() -> Journal {
    let mut journal = mid_day().journal.clone();
    let quote = journal
        .events
        .iter_mut()
        .find_map(|r| match &mut r.event {
            Event::RfqQuote {
                by: infl_core::Party::Player,
                px,
                ..
            } => Some(px),
            _ => None,
        })
        .unwrap();
    quote.0 += 1;
    journal
}

#[test]
fn a_changed_event_is_refused_by_the_hash() {
    let good = text_of(&mid_day().journal);
    let changed = text_of(&with_changed_quote());
    // The changed events under the original trailer.
    let cut = |t: &str| t.trim_end().rfind('\n').unwrap() + 1;
    let text = format!("{}{}", &changed[..cut(&changed)], &good[cut(&good)..]);
    let j = TempJournal::with("changed", &text);
    assert!(refused(&j.0).contains("hash"));
}

#[test]
fn a_changed_event_with_a_right_hash_is_refused_by_the_replay() {
    let j = TempJournal::rewritten("diverging", &with_changed_quote());
    assert!(refused(&j.0).contains("diverges"));
}

#[test]
fn a_command_the_replay_cannot_reach_is_refused() {
    let mut journal = mid_day().journal.clone();
    let cmd = journal
        .events
        .iter_mut()
        .find(|r| matches!(r.event, Event::PlayerCommand { .. }))
        .unwrap();
    cmd.t = cmd.t.plus(1);
    let j = TempJournal::rewritten("off-grid", &journal);
    assert!(refused(&j.0).contains("diverges"));
}

#[test]
fn a_changed_end_time_is_refused() {
    // The trailer's end time is not hashed. Only a shift to another step of the grid
    // without any event in between goes unseen.
    for (name, by) in [("off", 1), ("far", SimTime::HOUR)] {
        let mut journal = mid_day().journal.clone();
        let end = &mut journal.trailer.as_mut().unwrap().end_t;
        *end = end.plus(by);
        let j = TempJournal::rewritten(name, &journal);
        assert!(refused(&j.0).contains("diverges"), "{name}");
    }
}

#[test]
fn a_changed_header_is_refused() {
    let mut journal = mid_day().journal.clone();
    journal.header.seed += 1;
    let j = TempJournal::rewritten("seed", &journal);
    assert!(refused(&j.0).contains("diverges"));
    journal.header.scenario_id = "1999-01-01".into();
    let j = TempJournal::rewritten("scenario", &journal);
    assert!(refused(&j.0).contains("1999-01-01"));
}

#[test]
fn a_missing_file_is_refused() {
    let j = TempJournal::new("missing");
    assert!(refused(&j.0).contains("j.jsonl"));
}

// ---------- replay ----------

#[test]
fn replay_accepts_whole_and_mid_day_journals() {
    let j = TempJournal::rewritten("replay", &mid_day().journal);
    let o = run("replay", &j.0, &[]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("replay OK"));
    assert!(!stdout(&o).contains("no trailer"));
}

#[test]
fn replay_still_accepts_a_journal_without_trailer() {
    let text = text_of(&mid_day().journal);
    let last = text.trim_end().rfind('\n').unwrap();
    let j = TempJournal::with("replay-no-trailer", &text[..=last]);
    let o = run("replay", &j.0, &[]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("replay OK"));
    assert!(stdout(&o).contains("no trailer"), "and says so");
}

#[test]
fn replay_refuses_a_wrong_hash() {
    let text = text_of(&mid_day().journal);
    let at = text.rfind("\"hash\":\"").unwrap() + "\"hash\":\"".len();
    let mut wrong = text.clone();
    wrong.replace_range(at..at + 16, "0123456789abcdef");
    let j = TempJournal::with("replay-hash", &wrong);
    let o = run("replay", &j.0, &[]);
    assert!(!o.status.success() && stderr(&o).contains("0123456789abcdef"));
}

#[test]
fn play_shows_limits_by_their_desk_names() {
    let j = TempJournal::new("names");
    let mut child = cli(&["play", SCENARIO, "--seed", "42", "--journal"])
        .arg(&j.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut script = "until 08:00\n".to_string();
    for _ in 0..20 {
        script += "lift 30y 10\nwait 2m\n";
    }
    script += "quit\n";
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(script.as_bytes()).unwrap();
    drop(stdin);
    let out = stdout(&child.wait_with_output().unwrap());
    assert!(out.contains("LIMIT 30y DV01 Warn"), "{out}");
    assert!(out.contains("HoD   30y DV01 at "), "{out}");
    assert!(!out.contains("dv01_"), "{out}");
}
