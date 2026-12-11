//! A journal as tables: what each Parquet file holds, before any encoding.

use std::collections::{BTreeMap, BTreeSet};

use infl_journal::Journal;
use serde_json::{Map, Value};

/// The type of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColType {
    Bool,
    Int64,
    Double,
    Str,
    /// The field's JSON text.
    Json,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: ColType,
    /// The key columns (`seq`, `t_ms`, `kind`) are never null.
    pub required: bool,
    /// One per row; null where the row lacks the field.
    pub values: Vec<Option<Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
}

impl Table {
    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, |c| c.values.len())
    }

    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// The family of an event variant: the first word of its CamelCase name, in lower case.
pub fn family(kind: &str) -> String {
    let end = kind
        .char_indices()
        .skip(1)
        .find(|(_, c)| c.is_ascii_uppercase())
        .map_or(kind.len(), |(k, _)| k);
    kind[..end].to_ascii_lowercase()
}

/// The key columns of a family table.
const KEYS: [&str; 3] = ["seq", "t_ms", "event"];

/// The column of a payload field: its name, unless a key column has it (then `<name>_field`).
pub fn column_name(field: &str) -> String {
    match KEYS.contains(&field) {
        true => format!("{field}_field"),
        false => field.to_owned(),
    }
}

/// A variant as serde writes it, externally tagged: its name and its fields. A payload that is
/// not an object is one field, `value`; a unit variant has none.
fn variant(event: Value) -> (String, Map<String, Value>) {
    match event {
        Value::String(kind) => (kind, Map::new()),
        Value::Object(outer) => {
            let (kind, payload) = outer.into_iter().next().expect("a tagged variant");
            let fields = match payload {
                Value::Object(fields) => fields,
                Value::Null => Map::new(),
                value => Map::from_iter([("value".to_owned(), value)]),
            };
            (kind, fields)
        }
        other => panic!("not an event variant: {other}"),
    }
}

/// The type that holds every non-null value of a column.
fn col_type<'a>(values: impl Iterator<Item = &'a Value>) -> ColType {
    let (mut bools, mut ints, mut floats, mut strs, mut other) = (0, 0, 0, 0, 0);
    for v in values {
        match v {
            Value::Bool(_) => bools += 1,
            Value::Number(n) if n.is_i64() => ints += 1,
            Value::Number(n) if n.is_f64() => floats += 1,
            Value::String(_) => strs += 1,
            _ => other += 1,
        }
    }
    let n = bools + ints + floats + strs + other;
    match () {
        _ if n == 0 => ColType::Str,
        _ if bools == n => ColType::Bool,
        _ if ints == n => ColType::Int64,
        _ if ints + floats == n => ColType::Double,
        _ if strs == n => ColType::Str,
        _ => ColType::Json,
    }
}

fn key(name: &str, ty: ColType, values: Vec<Option<Value>>) -> Column {
    Column {
        name: name.into(),
        ty,
        required: true,
        values,
    }
}

/// A table of rows of fields: the key columns given, then every field by name.
fn build(name: &str, keys: Vec<Column>, rows: &[Map<String, Value>]) -> Table {
    let names: BTreeSet<&String> = rows.iter().flat_map(|r| r.keys()).collect();
    let mut columns = keys;
    for field in names {
        let values: Vec<Option<Value>> = rows
            .iter()
            .map(|r| r.get(field).filter(|v| !v.is_null()).cloned())
            .collect();
        columns.push(Column {
            name: column_name(field),
            ty: col_type(values.iter().flatten()),
            required: false,
            values,
        });
    }
    Table {
        name: name.into(),
        columns,
    }
}

/// The family tables of a journal, by name, then `header`.
pub fn tables(journal: &Journal) -> Vec<Table> {
    // seq, t_ms, variant, fields, by family.
    type Rows = Vec<(u64, i64, String, Map<String, Value>)>;
    let mut families: BTreeMap<String, Rows> = BTreeMap::new();
    for r in &journal.events {
        let event = serde_json::to_value(&r.event).expect("events serialize");
        let (kind, fields) = variant(event);
        families
            .entry(family(&kind))
            .or_default()
            .push((r.seq, r.t.0, kind, fields));
    }
    let mut out: Vec<Table> = families
        .into_iter()
        .map(|(name, rows)| {
            let keys = vec![
                key(
                    "seq",
                    ColType::Int64,
                    rows.iter().map(|r| Some(r.0.into())).collect(),
                ),
                key(
                    "t_ms",
                    ColType::Int64,
                    rows.iter().map(|r| Some(r.1.into())).collect(),
                ),
                key(
                    "event",
                    ColType::Str,
                    rows.iter().map(|r| Some(r.2.clone().into())).collect(),
                ),
            ];
            let fields: Vec<Map<String, Value>> = rows.into_iter().map(|r| r.3).collect();
            build(&name, keys, &fields)
        })
        .collect();
    let Value::Object(mut header) = serde_json::to_value(&journal.header).expect("header") else {
        unreachable!("a header is an object");
    };
    let trailer = journal.trailer.as_ref();
    header.insert("trailer_events".into(), trailer.map(|t| t.events).into());
    header.insert(
        "trailer_hash".into(),
        trailer.map(|t| t.hash.clone()).into(),
    );
    header.insert("trailer_end_t_ms".into(), trailer.map(|t| t.end_t.0).into());
    out.push(build("header", Vec::new(), &[header]));
    out
}

impl ColType {
    /// Its Parquet type, as the schema shows it.
    pub fn parquet_name(self) -> &'static str {
        match self {
            ColType::Bool => "BOOLEAN",
            ColType::Int64 => "INT64",
            ColType::Double => "DOUBLE",
            ColType::Str => "STRING",
            ColType::Json => "STRING (JSON text)",
        }
    }
}

/// The schema of the tables written, in Markdown: `SCHEMA.md` beside them.
pub fn schema_md(tables: &[Table]) -> String {
    let mut out = String::from(
        "# Journal export schema\n\n\
         One Parquet file per event family (the first CamelCase word of the variant, lower \
         case), plus `header`. `seq`: order in the journal; `t_ms`: sim time, ms since 00:00 \
         local time on the scenario date; `event`: the variant. Prices in Bp8 ticks (1/8 bp), \
         sizes EUR mm, PnL EUR. A payload field named like a key column is `<name>_field`.\n",
    );
    for t in tables {
        let rows = t.rows();
        let s = if rows == 1 { "" } else { "s" };
        out.push_str(&format!(
            "\n## {} ({rows} row{s})\n\n| column | type | |\n|---|---|---|\n",
            t.name
        ));
        for c in &t.columns {
            let req = if c.required { "required" } else { "optional" };
            out.push_str(&format!(
                "| `{}` | {} | {req} |\n",
                c.name,
                c.ty.parquet_name()
            ));
        }
    }
    out
}
