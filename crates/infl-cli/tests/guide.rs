//! What `infl-cli guide` prints, and that it changes nothing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Runs `infl-cli <sub> 2026-03-03 --seed 42 <args>` on `input`.
fn run(sub: &str, journal: &str, args: &[&str], input: &str) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let journal = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(journal);
    let mut child = Command::new(env!("CARGO_BIN_EXE_infl-cli"))
        .current_dir(root)
        .args([sub, "2026-03-03", "--seed", "42", "--journal"])
        .arg(&journal)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A refused start may have left already.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn guide(journal: &str, args: &[&str], input: &str) -> String {
    let o = run("guide", journal, args, input);
    assert!(o.status.success());
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn the_brief_comes_before_the_open_and_tells_no_figure_of_the_day() {
    let out = guide("guide_brief.jsonl", &[], "quit\n");
    let at = |what: &str| {
        out.find(what)
            .unwrap_or_else(|| panic!("no `{what}`: {out}"))
    };
    for part in [
        "Ta position",
        "à plat",
        "Calendrier",
        "HICP flash y/y (Feb)",
        "Limites",
        "150 000",
        "Coter juste",
        "Tenir son risque",
        "Gagner par ses prix",
    ] {
        assert!(at(part) < at("[07:00:00 |"), "{part}");
    }
    // The title of the scenario gives the print away.
    assert!(!out.contains("1.9%"), "{out}");
}

#[test]
fn a_guided_session_is_the_unguided_one() {
    let trading = "w 5m\nmine 10y 10\n\nw 10m\nyours 10y 10\nbid 5y 200 10\ncxl all\nw 1h\nquit\n";
    let guided = "lecons\nlecon ecran\nsuite\ns\nw 5m\nmine 10y 10\n\nw 10m\nglossaire cover\n\
                  yours 10y 10\npasser\nlecon flash\nsuite\nbid 5y 200 10\ncxl all\narreter\n\
                  objectifs\nw 1h\nquit\n";
    let out = guide("guide_hash.jsonl", &["--lesson", "risque"], guided);
    let plain = run("play", "play_hash.jsonl", &[], trading);
    let plain = String::from_utf8(plain.stdout).unwrap();
    let hash = |out: &str| {
        let line = out.lines().find(|l| l.starts_with("journal ")).unwrap();
        line.rsplit("(hash ").next().unwrap().to_owned()
    };
    assert_eq!(hash(&out), hash(&plain));
    let file = |name| std::fs::read(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)).unwrap();
    // Not assert_eq: never print a journal.
    assert!(file("guide_hash.jsonl") == file("play_hash.jsonl"));
}

/// Enough of the morning for several tips.
const MORNING: &str = "w 5m\nmine 10y 25\nn\nn\nn\nn\nn\nmine 10y 25\nw 5m\nmine 10y 25\nn\nn\nn\n\
                       n\nn\nyours 10y 25\nw 5m\nn\nn\nquit\n";

/// The ids of the tips shown, in order.
fn tips(out: &str) -> Vec<String> {
    let ids = out.split("── Astuce (").skip(1);
    ids.map(|o| o.split(')').next().unwrap().to_owned())
        .collect()
}

#[test]
fn tips_are_shown_as_they_come_and_can_be_silenced_or_switched_off() {
    let out = guide("tips_on.jsonl", &[], MORNING);
    let shown = tips(&out);
    assert!(shown.len() >= 2, "{shown:?}");
    for part in ["Situation :", "Réflexe :", "Piège :", "`vu`", "`jamais`"] {
        assert!(out.contains(part), "{part}");
    }
    let first = &shown[0];

    let input = format!("jamais {first}\n{MORNING}");
    let silenced = tips(&guide("tips_never.jsonl", &[], &input));
    assert!(
        !silenced.contains(first) && !silenced.is_empty(),
        "{silenced:?}"
    );

    let input = format!("astuces off\n{MORNING}");
    let out = guide("tips_off.jsonl", &[], &input);
    assert_eq!(tips(&out), [""; 0]);
    let input = format!("astuces off\nastuces on\n{MORNING}");
    assert_eq!(tips(&guide("tips_again.jsonl", &[], &input)), shown);
}

#[test]
fn the_commands_of_the_tips_answer() {
    let out = guide(
        "tips_commands.jsonl",
        &[],
        "vu\njamais\njamais xyz\nastuces\nastuces off\nastuces\nquit\n",
    );
    for part in [
        "Aucune astuce affichée",
        "Pas d'astuce « xyz »",
        "Astuces actives",
        "Astuces coupées",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    // One per line typed: read, dismissed, silenced after it was shown.
    let read = MORNING.replace("n\n", "n\nvu\n");
    let out = guide("tips_vu.jsonl", &[], &read);
    assert!(out.contains("(astuce fermée)"), "{out}");
    let silenced = MORNING.replace("n\n", "n\njamais\n");
    // Where two do not come between two lines.
    let out = guide("tips_jamais.jsonl", &["--no-platforms"], &silenced);
    assert!(out.contains("ne reviendra plus"), "{out}");
    let shown = tips(&out);
    let mut once = shown.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), shown.len(), "{shown:?}");
}

#[test]
fn tips_change_no_journal() {
    let file = |name: &str| std::fs::read(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
    run("play", "tips_plain.jsonl", &[], MORNING);
    let plain = file("tips_plain.jsonl").unwrap();
    let variants = [
        ("on", MORNING.to_owned()),
        ("off", format!("astuces off\n{MORNING}")),
        ("read", MORNING.replace("n\n", "n\nvu\n")),
        ("never", MORNING.replace("n\n", "n\njamais\n")),
    ];
    for (name, input) in variants {
        let name = format!("tips_hash_{name}.jsonl");
        guide(&name, &[], &input);
        // Not assert_eq: never print a journal.
        assert!(file(&name).unwrap() == plain, "{name}");
    }
}

#[test]
fn an_unknown_lesson_is_refused_with_the_list() {
    let o = run(
        "guide",
        "guide_unknown.jsonl",
        &["--lesson", "xyz"],
        "quit\n",
    );
    assert!(!o.status.success());
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(err.contains("xyz") && err.contains("ecran"), "{err}");
    // In the session, it is only said.
    let out = guide("guide_unknown2.jsonl", &[], "lecon xyz\nquit\n");
    assert!(out.contains("Pas de leçon « xyz »"), "{out}");
}

#[test]
fn a_lesson_left_says_nothing_more() {
    let out = guide(
        "guide_left.jsonl",
        &["--lesson", "enchere"],
        "suite\narreter\nuntil 09:00\nw 2h\nsuite\npasser\narreter\nquit\n",
    );
    let after = out.split("quittée").nth(1).expect("left");
    assert!(!after.contains("Indice"), "{after}");
    assert!(!after.contains("Étape"), "{after}");
    assert!(after.contains("Aucune leçon en cours"), "{after}");
}

#[test]
fn the_protocol_lesson_is_marked_when_brokers_are_off_and_played_when_on() {
    let lesson = "lecons\nlecon courtiers\nsuite\nw 10m\nquit\n";
    let off = guide("guide_brokers_off.jsonl", &["--no-brokers"], lesson);
    let mark = "quand les courtiers seront actifs";
    assert!(
        off.lines().filter(|l| l.contains(mark)).count() >= 2,
        "{off}"
    );
    assert!(off.contains("pas dans cette séance"), "{off}");
    let on = guide("guide_brokers_on.jsonl", &[], lesson);
    assert!(!on.contains(mark), "{on}");
    assert!(on.contains("Donne un prix à un Broker"), "{on}");
    assert!(!on.contains("pas dans cette séance"), "{on}");
}

#[test]
fn an_idle_day_is_checked_then_reviewed_and_scores_nothing() {
    let out = guide("guide_idle.jsonl", &[], "end\n");
    assert_eq!(out.matches("Point de").count(), 5, "{out}");
    assert!(out.contains("Bilan"), "{out}");
    assert!(out.contains("Note : 0 sur 100"), "{out}");
    assert!(out.contains("Réponds à plus de demandes"), "{out}");
}

#[test]
fn stopped_before_the_close_there_is_no_score() {
    let out = guide("guide_stop.jsonl", &[], "w 1m\nquit\n");
    assert!(out.contains("Bilan") && !out.contains("Note :"), "{out}");
}

#[test]
fn the_glossary_is_reachable_from_every_lesson() {
    for id in [
        "ecran",
        "risque",
        "rfq",
        "couverture",
        "flash",
        "carry",
        "enchere",
        "courtiers",
    ] {
        let out = guide(
            &format!("guide_gloss_{id}.jsonl"),
            &["--lesson", id],
            "glossaire cover\nglossaire xyz\nglossaire\nquit\n",
        );
        assert!(out.contains("Mots : "), "{id}");
        assert!(out.contains("Le deuxième meilleur prix"), "{id}");
        assert!(out.contains("Pas de « xyz »"), "{id}");
    }
}
