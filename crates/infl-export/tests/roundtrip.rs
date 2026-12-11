//! Parquet written and read back: the same rows, `seq` in the journal's order.
//!
//! Fixture `crates/infl-cli/tests/fixtures/before_inputs.jsonl` (89 events, see `tables.rs`).

use std::path::Path;

use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::RowAccessor;

#[test]
fn every_table_reads_back_with_its_rows_and_seq() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../infl-cli/tests/fixtures/before_inputs.jsonl");
    let journal = infl_journal::read_complete(&fixture).unwrap();
    let out = std::env::temp_dir().join(format!("infl-export-rt-{}", std::process::id()));
    let written = infl_export::write_parquet(&journal, &out).unwrap();
    let mut seqs = Vec::new();
    for (name, rows) in &written {
        let file = std::fs::File::open(out.join(format!("{name}.parquet"))).unwrap();
        let reader = SerializedFileReader::new(file).unwrap();
        assert_eq!(
            reader.metadata().file_metadata().num_rows(),
            *rows as i64,
            "{name}"
        );
        if name != "header" {
            for row in reader.get_row_iter(None).unwrap() {
                seqs.push(row.unwrap().get_long(0).unwrap() as u64);
            }
        }
    }
    let total: usize = written
        .iter()
        .filter(|(n, _)| n != "header")
        .map(|(_, r)| r)
        .sum();
    assert_eq!(total, journal.events.len());
    seqs.sort_unstable();
    let journal_seqs: Vec<u64> = journal.events.iter().map(|r| r.seq).collect();
    assert_eq!(seqs, journal_seqs);

    // A typed value: the 10y trade at seq 84, px 1676 ticks, aggressor "Player".
    let file = std::fs::File::open(out.join("idb.parquet")).unwrap();
    let reader = SerializedFileReader::new(file).unwrap();
    let trade = reader
        .get_row_iter(None)
        .unwrap()
        .map(Result::unwrap)
        .find(|r| r.get_long(0).unwrap() == 84)
        .unwrap();
    let text = trade.to_string();
    assert!(text.contains("px: 1676"), "{text}");
    assert!(text.contains("aggressor: \"Player\""), "{text}");
    assert!(text.contains("order_id: null"), "{text}");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn a_json_column_holds_json_text_even_for_its_strings() {
    // `aggressor` is "Player" in one row and {"Dealer":3} in another: JSON text in both,
    // so that json.loads reads every value back: "\"Player\"" and "{\"Dealer\":3}".
    use infl_export::{ColType, Column, Table};
    use serde_json::json;
    let table = Table {
        name: "t".into(),
        columns: vec![Column {
            name: "aggressor".into(),
            ty: ColType::Json,
            required: false,
            values: vec![Some(json!("Player")), Some(json!({"Dealer": 3})), None],
        }],
    };
    let out = std::env::temp_dir().join(format!("infl-export-json-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let path = out.join("t.parquet");
    infl_export::write_table(&table, &path).unwrap();
    let reader = SerializedFileReader::new(std::fs::File::open(&path).unwrap()).unwrap();
    let rows: Vec<Option<String>> = reader
        .get_row_iter(None)
        .unwrap()
        .map(|r| r.unwrap().get_string(0).ok().cloned())
        .collect();
    assert_eq!(
        rows,
        [
            Some(r#""Player""#.to_owned()),
            Some(r#"{"Dealer":3}"#.to_owned()),
            None
        ]
    );
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn an_export_never_mixes_with_files_already_in_its_directory() {
    // Review L3: writing into a directory that already held another export kept its other
    // tables, so two days could be read as one.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../infl-cli/tests/fixtures/before_inputs.jsonl");
    let journal = infl_journal::read_complete(&fixture).unwrap();
    let out = std::env::temp_dir().join(format!("infl-export-mix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("stale.parquet"), b"from another day").unwrap();
    let err = infl_export::write_parquet(&journal, &out).unwrap_err();
    assert!(err.to_string().contains("not empty"), "{err}");
    std::fs::remove_dir_all(&out).unwrap();
    // A new or empty directory is fine.
    infl_export::write_parquet(&journal, &out).unwrap();
    std::fs::remove_dir_all(&out).unwrap();
}
