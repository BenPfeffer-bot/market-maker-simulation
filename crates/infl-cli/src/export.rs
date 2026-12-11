//! `infl-cli export --parquet`: a journal as Parquet files (`infl-export`).

use std::path::Path;

use crate::AnyResult;

pub fn parquet(journal: &Path, out: Option<&Path>) -> AnyResult<()> {
    let j = match infl_journal::read_complete(journal) {
        Ok(j) => j,
        // Cut short: what is there.
        Err(infl_journal::JournalError::Truncated) => {
            println!("note: no trailer, exporting up to the last whole event");
            infl_journal::read_cut(journal)?
        }
        Err(e) => return Err(format!("{}: {e}", journal.display()).into()),
    };
    let dir = out.map_or_else(|| journal.with_extension("parquet"), Path::to_path_buf);
    let written = infl_export::write_parquet(&j, &dir)?;
    println!(
        "{}: {} events -> {}",
        journal.display(),
        j.events.len(),
        dir.display()
    );
    for (table, rows) in &written {
        println!("  {table}: {rows} rows");
    }
    println!("schema: {}", dir.join("SCHEMA.md").display());
    Ok(())
}
