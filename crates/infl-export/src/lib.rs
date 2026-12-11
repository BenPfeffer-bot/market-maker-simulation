//! Export of a journal to Parquet, one table per event family.
//!
//! - Family of an event: the first word of its CamelCase variant, lower case (`RfqIn` → `rfq`).
//! - Columns: `seq`, `t_ms` (sim ms since 00:00 local on the scenario date), `event` (the
//!   variant), then the payload fields by name, null where a variant lacks one. Types from the
//!   values serde writes: BOOLEAN, INT64, DOUBLE, STRING, or STRING holding JSON text.
//! - `header`: one row, the header's fields and the trailer's (`trailer_*`).
//! - `SCHEMA.md` beside the files lists what was written.
//!
//! Read from Python (optional, not in CI):
//! `python3 -c "import pyarrow.parquet as pq,sys; t=pq.read_table(sys.argv[1]); print(t.num_rows, t.schema)" <dir>/idb.parquet`

mod table;
mod write;

use std::path::Path;

pub use table::{ColType, Column, Table, column_name, family, schema_md, tables};

pub use write::{ExportError, write_table};

/// Writes a journal as `<table>.parquet` files and `SCHEMA.md` in `dir`, created if needed. A
/// directory that already holds files is refused, so that two exports are never read as one.
/// Returns each table written with its rows, families by name, then `header`.
pub fn write_parquet(
    journal: &infl_journal::Journal,
    dir: &Path,
) -> Result<Vec<(String, usize)>, ExportError> {
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        return Err(ExportError::NotEmpty(dir.to_path_buf()));
    }
    std::fs::create_dir_all(dir)?;
    let tables = tables(journal);
    for t in &tables {
        write_table(t, &dir.join(format!("{}.parquet", t.name)))?;
    }
    std::fs::write(dir.join("SCHEMA.md"), schema_md(&tables))?;
    Ok(tables.iter().map(|t| (t.name.clone(), t.rows())).collect())
}
