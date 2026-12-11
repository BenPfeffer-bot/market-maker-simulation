//! A journal as tables, against a fixture journal counted by hand.
//!
//! Fixture: `crates/infl-cli/tests/fixtures/before_inputs.jsonl`, 89 events, of which
//! IdbOrder 76, IdbTrade 1, IdbCancel 1 (family `idb`: 78), DriverTick 6 (`driver`),
//! PlayerCommand 2 (`player`), SessionStart 1 (`session`), Headline 1 (`headline`),
//! FairCurveSnapshot 1 (`fair`); trailer: 89 events, hash 5b629b44f3a5f14d, end 25230000 ms.

use std::path::{Path, PathBuf};

use infl_export::{ColType, Table, family, tables};
use serde_json::{Value, json};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../infl-cli/tests/fixtures/before_inputs.jsonl")
}

fn all() -> Vec<Table> {
    tables(&infl_journal::read_complete(&fixture()).unwrap())
}

fn table<'a>(ts: &'a [Table], name: &str) -> &'a Table {
    ts.iter().find(|t| t.name == name).unwrap()
}

#[test]
fn the_family_is_the_first_word_of_the_variant() {
    for (kind, fam) in [
        ("RfqIn", "rfq"),
        ("IdbTrade", "idb"),
        ("SessionEnd", "session"),
        ("Headline", "headline"),
        ("MacroRelease", "macro"),
        ("FairCurveSnapshot", "fair"),
        ("HodMessage", "hod"),
        ("WorkupTrade", "workup"),
    ] {
        assert_eq!(family(kind), fam, "{kind}");
    }
}

#[test]
fn one_table_per_family_by_name_then_the_header() {
    let names: Vec<String> = all().into_iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        [
            "driver", "fair", "headline", "idb", "player", "session", "header"
        ]
    );
}

#[test]
fn rows_per_family_add_up_to_the_journal() {
    let ts = all();
    let rows = |n| table(&ts, n).rows();
    assert_eq!(
        [
            rows("idb"),
            rows("driver"),
            rows("player"),
            rows("session"),
            rows("headline"),
            rows("fair")
        ],
        [78, 6, 2, 1, 1, 1]
    );
    let events: usize = ts
        .iter()
        .filter(|t| t.name != "header")
        .map(Table::rows)
        .sum();
    assert_eq!(events, 89);
}

#[test]
fn columns_are_the_keys_then_the_fields_by_name() {
    let ts = all();
    let idb = table(&ts, "idb");
    let cols: Vec<(&str, ColType, bool)> = idb
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.ty, c.required))
        .collect();
    use ColType::*;
    assert_eq!(
        cols,
        [
            ("seq", Int64, true),
            ("t_ms", Int64, true),
            ("event", Str, true),
            ("aggressor", Str, false),
            ("aggressor_side", Str, false),
            ("by", Json, false),
            ("instr", Json, false),
            ("order_id", Int64, false),
            ("passive", Json, false),
            ("passive_order", Int64, false),
            ("px", Int64, false),
            ("side", Str, false),
            ("size_mm", Int64, false),
            ("trade_id", Int64, false),
        ]
    );
}

fn row(t: &Table, seq: u64) -> Vec<(String, Option<Value>)> {
    let k = t
        .column("seq")
        .unwrap()
        .values
        .iter()
        .position(|v| v == &Some(json!(seq)))
        .unwrap();
    t.columns
        .iter()
        .map(|c| (c.name.clone(), c.values[k].clone()))
        .collect()
}

#[test]
fn a_trade_row_holds_its_fields_and_nulls_elsewhere() {
    // seq 84: IdbTrade{trade_id 1, instr 10y, aggressor Player, Buy, passive Dealer 1,
    // passive_order 14, px 1676, size 25} at t 25220000.
    let ts = all();
    let r = row(table(&ts, "idb"), 84);
    let get = |n: &str| r.iter().find(|(c, _)| c == n).unwrap().1.clone();
    assert_eq!(get("t_ms"), Some(json!(25_220_000)));
    assert_eq!(get("event"), Some(json!("IdbTrade")));
    assert_eq!(get("order_id"), None);
    assert_eq!(get("instr"), Some(json!({"HicpZc": {"years": 10}})));
    assert_eq!(get("px"), Some(json!(1676)));
    assert_eq!(get("aggressor"), Some(json!("Player")));
    assert_eq!(get("passive"), Some(json!({"Dealer": 1})));
    assert_eq!(get("passive_order"), Some(json!(14)));
}

#[test]
fn floats_are_doubles_and_arrays_json() {
    let ts = all();
    assert_eq!(
        table(&ts, "driver").column("value").unwrap().ty,
        ColType::Double
    );
    let tags = table(&ts, "headline").column("tags").unwrap();
    assert_eq!(tags.ty, ColType::Json);
    assert_eq!(tags.values[0], Some(json!(["oil", "geopolitics"])));
}

#[test]
fn the_header_table_is_one_row_with_the_trailer() {
    let ts = all();
    let h = table(&ts, "header");
    assert_eq!(h.rows(), 1);
    let get = |n: &str| h.column(n).unwrap().values[0].clone();
    assert_eq!(get("scenario_id"), Some(json!("2026-03-03")));
    assert_eq!(get("seed"), Some(json!(7)));
    assert_eq!(get("trailer_events"), Some(json!(89)));
    assert_eq!(get("trailer_hash"), Some(json!("5b629b44f3a5f14d")));
    assert_eq!(get("trailer_end_t_ms"), Some(json!(25_230_000)));
    assert_eq!(h.column("seed").unwrap().ty, ColType::Int64);
}

#[test]
fn a_field_named_like_a_key_column_is_renamed() {
    // PlatformInvite has a field `kind`; were a variant to have `seq`, `t_ms` or `event`, the
    // field would become `seq_field`, ... A synthetic one: SessionStart gets `event`.
    let mut j = infl_journal::read_complete(&fixture()).unwrap();
    j.events.truncate(1);
    let ts = tables(&j);
    let session = table(&ts, "session");
    let names: Vec<&str> = session.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["seq", "t_ms", "event", "scenario_id", "seed"]);
    assert!(infl_export::column_name("event") == "event_field");
    assert!(infl_export::column_name("seq") == "seq_field");
    assert!(infl_export::column_name("kind") == "kind");
}

#[test]
fn the_schema_lists_every_table_and_column_with_its_type() {
    let md = infl_export::schema_md(&all());
    assert!(md.contains("## driver (6 rows)"), "{md}");
    assert!(md.contains("| `seq` | INT64 | required |"), "{md}");
    assert!(md.contains("| `value` | DOUBLE | optional |"), "{md}");
    assert!(
        md.contains("| `tags` | STRING (JSON text) | optional |"),
        "{md}"
    );
    assert!(md.contains("| `side` | STRING | optional |"), "{md}");
    assert!(md.contains("## header (1 row)"), "{md}");
}
