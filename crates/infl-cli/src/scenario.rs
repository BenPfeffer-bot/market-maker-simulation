//! `infl-cli scenario validate` and `infl-cli scenario import`.

use std::path::{Path, PathBuf};

use infl_scenario::calendar::MacroCalendar;
use infl_scenario::{Scenario, macro_prints, provenance, snapshot};

use crate::{AnyResult, read};

/// Validates one scenario, or all of them when `id` is absent.
pub fn validate(id: Option<&str>, dir: &Path) -> AnyResult<()> {
    let dirs = match id {
        Some(id) => vec![dir.join(id)],
        None => subdirectories(dir)?,
    };
    if dirs.is_empty() {
        return Err(format!("no scenario in {}", dir.display()).into());
    }
    let mut bad = 0;
    for d in &dirs {
        let name = d.file_name().unwrap_or_default().to_string_lossy();
        let problems = problems(d, &name);
        if problems.is_empty() {
            println!("{name}: OK");
            continue;
        }
        bad += 1;
        for p in problems {
            println!("{name}: {p}");
        }
    }
    match bad {
        0 => Ok(()),
        n => Err(format!("{n} of {} scenarios invalid", dirs.len()).into()),
    }
}

/// Vendors the rows `series` of the snapshot `from/file` into the scenario `dir`.
pub fn import(dir: &Path, from: &Path, file: &str, series: &[String]) -> AnyResult<()> {
    let s = Scenario::load(dir)?;
    let sources = read(&from.join("SOURCES.toml"))?;
    let path = from.join(file);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let series: Vec<&str> = series.iter().map(String::as_str).collect();
    let (csv, up) = snapshot::import(&sources, file, &bytes, &series, snapshot::open(&s))?;
    let vendored = format!("snapshots/{file}");
    std::fs::create_dir_all(dir.join("snapshots"))?;
    std::fs::write(dir.join(&vendored), &csv)?;
    print!("{}", snapshot::entry(&vendored, &up, &csv));
    Ok(())
}

fn subdirectories(dir: &Path) -> AnyResult<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = e?.path();
        if path.is_dir() {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn problems(dir: &Path, name: &str) -> Vec<String> {
    let s = match Scenario::load(dir) {
        Ok(s) => s,
        Err(e) => return vec![e.to_string()],
    };
    let mut out = Vec::new();
    if s.id != name {
        out.push(format!("its id is `{}`, not its directory's name", s.id));
    }
    if let Err(e) = MacroCalendar::load(dir) {
        out.push(e.to_string());
    }
    out.extend(macro_prints::check_day(dir, &s));
    match read(&dir.join("provenance.toml")) {
        Ok(text) => {
            out.extend(provenance::check(&s, &text));
            out.extend(snapshot::check(dir, &text, &s));
        }
        Err(e) => out.push(e.to_string()),
    }
    out
}
