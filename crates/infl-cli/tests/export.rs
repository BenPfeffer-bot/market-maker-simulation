//! `infl-cli export --parquet`: a journal as Parquet files, one per event family.
//!
//! Fixture `tests/fixtures/before_inputs.jsonl`: 89 events in the families driver (6), fair (1),
//! headline (1), idb (78), player (2), session (1).

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};

fn root() -> PathBuf {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).to_path_buf()
}

#[test]
fn a_journal_exports_to_one_parquet_file_per_family() {
    let fixture = root().join("crates/infl-cli/tests/fixtures/before_inputs.jsonl");
    let out = std::env::temp_dir().join(format!("infl-cli-export-{}", std::process::id()));
    let o = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["export", "--parquet"])
        .arg(&fixture)
        .arg("--out")
        .arg(&out)
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(o.status.success(), "{said}");
    for (table, rows) in [
        ("driver", 6),
        ("fair", 1),
        ("headline", 1),
        ("idb", 78),
        ("player", 2),
        ("session", 1),
        ("header", 1),
    ] {
        let bytes = std::fs::read(out.join(format!("{table}.parquet"))).unwrap();
        // A Parquet file starts and ends with its magic number.
        assert_eq!(&bytes[..4], b"PAR1", "{table}");
        assert_eq!(&bytes[bytes.len() - 4..], b"PAR1", "{table}");
        assert!(said.contains(&format!("{table}: {rows} rows")), "{said}");
    }
    assert!(said.contains("89 events"), "{said}");
    let schema = std::fs::read_to_string(out.join("SCHEMA.md")).unwrap();
    assert!(schema.contains("## idb (78 rows)"));
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn an_event_after_the_trailer_is_refused_not_exported() {
    // The fixture with its last event appended after the trailer: the trailer certifies 89
    // events, the file holds 90. Not a cut journal, so no recovery.
    let fixture = root().join("crates/infl-cli/tests/fixtures/before_inputs.jsonl");
    let text = std::fs::read_to_string(&fixture).unwrap();
    let last_event = text.lines().rev().nth(1).unwrap();
    let id = std::process::id();
    let journal = std::env::temp_dir().join(format!("infl-cli-export-after-{id}.jsonl"));
    std::fs::write(&journal, format!("{text}{last_event}\n")).unwrap();
    let out = std::env::temp_dir().join(format!("infl-cli-export-after-{id}"));
    let o = Process::new(env!("CARGO_BIN_EXE_infl-cli"))
        .args(["export", "--parquet"])
        .arg(&journal)
        .arg("--out")
        .arg(&out)
        .current_dir(root())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let written = out.exists();
    let _ = std::fs::remove_dir_all(&out);
    std::fs::remove_file(&journal).unwrap();
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("after the trailer"), "{said}");
    assert!(!written, "{said}");
}
