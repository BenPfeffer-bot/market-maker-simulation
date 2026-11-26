//! Append-only vintages: one `YYYY-MM-DD.csv` per retrieval that brought something new.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use infl_core::YearMonth;

use crate::{FetchError, io};

/// Values closer than this are the same one.
const SAME: f64 = 1e-9;

/// A published value that changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Revision {
    pub month: YearMonth,
    pub old: f64,
    pub new: f64,
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} -> {}", self.month, self.old, self.new)
    }
}

/// What changed from one vintage to the next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    pub revisions: Vec<Revision>,
    pub new_months: Vec<YearMonth>,
    pub lost: Vec<YearMonth>,
}

pub fn diff(old: &BTreeMap<YearMonth, f64>, new: &BTreeMap<YearMonth, f64>) -> Diff {
    let mut d = Diff::default();
    for (month, o) in old {
        match new.get(month) {
            None => d.lost.push(*month),
            Some(n) if (n - o).abs() > SAME => d.revisions.push(Revision {
                month: *month,
                old: *o,
                new: *n,
            }),
            Some(_) => {}
        }
    }
    d.new_months = new
        .keys()
        .filter(|m| !old.contains_key(m))
        .copied()
        .collect();
    d
}

/// Latest vintage in `dir`, by the date in its name; other files are not vintages.
pub fn latest(dir: &Path) -> Result<Option<(NaiveDate, PathBuf)>, FetchError> {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(dir, e)),
    };
    let mut out = None;
    for entry in entries {
        let path = entry.map_err(|e| io(dir, e))?.path();
        let day = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".csv"))
            .and_then(|n| n.parse::<NaiveDate>().ok());
        if let Some(day) = day {
            out = out.max(Some((day, path)));
        }
    }
    Ok(out)
}

/// Reads a vintage: `#` comments, a `month,index` header, one row per month.
pub fn read(path: &Path) -> Result<BTreeMap<YearMonth, f64>, FetchError> {
    let text = fs::read_to_string(path).map_err(|e| io(path, e))?;
    let mut out = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line == "month,index" {
            continue;
        }
        let row = line
            .split_once(',')
            .and_then(|(m, v)| Some((m.parse().ok()?, v.parse().ok()?)))
            .filter(|(_, level): &(YearMonth, f64)| level.is_finite());
        let Some((month, level)) = row else {
            return Err(FetchError::Vintage(format!(
                "{}: bad line `{line}`",
                path.display()
            )));
        };
        out.insert(month, level);
    }
    Ok(out)
}

/// `level` as published: two decimals, more if it has more.
fn decimals(level: f64) -> String {
    let exact = level.to_string();
    match exact.split_once('.') {
        Some((_, d)) if d.len() > 2 => exact,
        _ => format!("{level:.2}"),
    }
}

/// Writes a new vintage, refusing to replace one.
pub fn write(
    path: &Path,
    header: &str,
    values: &BTreeMap<YearMonth, f64>,
) -> Result<(), FetchError> {
    let mut text = format!("{header}month,index\n");
    for (month, level) in values {
        text.push_str(&format!("{month},{}\n", decimals(*level)));
    }
    write_new(path, text.as_bytes())
}

/// Writes a file that must not exist, whole or not at all.
pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), FetchError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    }
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    fs::write(&partial, bytes).map_err(|e| io(&partial, e))?;
    // Unlike a rename, a link fails if the target exists.
    let linked = fs::hard_link(&partial, path);
    fs::remove_file(&partial).map_err(|e| io(&partial, e))?;
    linked.map_err(|e| io(path, e))
}
