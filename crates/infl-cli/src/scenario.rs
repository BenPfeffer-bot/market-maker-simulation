//! `infl-cli scenario validate`.

use std::path::{Path, PathBuf};

use infl_scenario::calendar::MacroCalendar;
use infl_scenario::{Scenario, macro_prints, provenance};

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
        Ok(text) => out.extend(provenance::check(&s, &text)),
        Err(e) => out.push(e.to_string()),
    }
    out
}
