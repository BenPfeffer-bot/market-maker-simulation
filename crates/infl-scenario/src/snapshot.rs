//! Rows vendored from a curves snapshot, and the `[[snapshot]]` entries of `provenance.toml`
//! that pin them.
//!
//! A snapshot is a CSV of observations written by the curves repository
//! (`data/snapshots/`), one row per figure:
//! `series_id,ref_period,value,available_at,source_key,vintage,sha256`, `available_at` in UTC
//! with its offset, `sha256` that of the raw inputs. Its `SOURCES.toml` names, per file, the
//! commit that built it and the SHA-256 of the whole file. [`import`] checks that hash, then
//! keeps, for each series asked for, the latest row known at the scenario's open: a vendored
//! file holds only those rows, verbatim. The scenario's `provenance.toml` pins it:
//!
//! ```toml
//! [[snapshot]]
//! file = "snapshots/bund_curve_observations.csv"  # in the scenario's directory
//! repo = "curves repository"
//! commit = "<40 hex>"
//! path = "bund_curve_observations.csv"            # as SOURCES.toml names it, in data/snapshots/
//! sha256 = "<the whole upstream file>"
//! rows_sha256 = "<the vendored file>"
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use chrono::{DateTime, Duration, FixedOffset, NaiveTime};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::Scenario;

/// The header of every snapshot.
pub const HEADER: &str = "series_id,ref_period,value,available_at,source_key,vintage,sha256";

/// Where an upstream file comes from, as its `SOURCES.toml` says.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Upstream {
    pub repo: String,
    pub commit: String,
    pub path: String,
    pub sha256: String,
}

/// A vendored file's entry in `provenance.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    file: String,
    repo: String,
    commit: String,
    path: String,
    sha256: String,
    rows_sha256: String,
}

#[derive(Debug, Deserialize)]
struct File {
    #[serde(default)]
    snapshot: Vec<Entry>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// The scenario's open, the latest a vendored figure may have been available.
pub fn open(s: &Scenario) -> DateTime<FixedOffset> {
    let offset = FixedOffset::east_opt(s.utc_offset_hours * 3600).expect("offset in range");
    let local = s.date.and_time(NaiveTime::MIN) + Duration::milliseconds(s.session_start.0);
    local
        .and_local_timezone(offset)
        .single()
        .expect("a fixed offset is never ambiguous")
}

/// Checks `bytes`, the upstream file `name`, against `sources` (its `SOURCES.toml`) and
/// returns the vendored CSV with where it comes from: per series of `series`, in that order,
/// its latest row available at `cutoff`. Refuses a file whose hash is not the one recorded, a
/// build from uncommitted code, and a series with no row known by then.
pub fn import(
    sources: &str,
    name: &str,
    bytes: &[u8],
    series: &[&str],
    cutoff: DateTime<FixedOffset>,
) -> Result<(String, Upstream), String> {
    let tables: BTreeMap<String, Upstream> =
        toml::from_str(sources).map_err(|e| format!("SOURCES.toml: {e}"))?;
    let up = tables
        .into_values()
        .find(|u| u.path == name)
        .ok_or_else(|| format!("SOURCES.toml has no entry for {name}"))?;
    let actual = sha256_hex(bytes);
    if actual != up.sha256 {
        return Err(format!(
            "{name}: sha256 {actual} is not the {} of SOURCES.toml",
            up.sha256
        ));
    }
    if !hex(&up.commit, 40) {
        return Err(format!("{name}: built at `{}`, not at a commit", up.commit));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{name}: {e}"))?;
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(format!("{name}: the header is not `{HEADER}`"));
    }
    // series -> (ref_period, available_at, line); ISO dates order as text. A revision of the
    // same period, out later, wins.
    let mut latest: BTreeMap<&str, (&str, DateTime<FixedOffset>, &str)> = BTreeMap::new();
    for line in lines {
        let (id, period, at) = row(line).map_err(|e| format!("{name}: {e}"))?;
        if !series.contains(&id) || at > cutoff {
            continue;
        }
        if latest
            .get(id)
            .is_none_or(|(p, a, _)| (*p, *a) < (period, at))
        {
            latest.insert(id, (period, at, line));
        }
    }
    let mut csv = format!("{HEADER}\n");
    for id in series {
        let (_, _, line) = latest
            .get(id)
            .ok_or_else(|| format!("{name}: no row of {id} available at {cutoff}"))?;
        csv.push_str(line);
        csv.push('\n');
    }
    Ok((csv, up))
}

/// Series, reference period and `available_at` of a row.
fn row(line: &str) -> Result<(&str, &str, DateTime<FixedOffset>), String> {
    let f: Vec<&str> = line.split(',').collect();
    let [id, period, _, available, ..] = f[..] else {
        return Err(format!("short row `{line}`"));
    };
    let at = DateTime::parse_from_str(available, "%Y-%m-%d %H:%M:%S%:z")
        .map_err(|e| format!("available_at `{available}`: {e}"))?;
    Ok((id, period, at))
}

/// The `[[snapshot]]` entry of a vendored file.
pub fn entry(file: &str, up: &Upstream, csv: &str) -> String {
    format!(
        "[[snapshot]]\nfile = \"{file}\"\nrepo = \"{}\"\ncommit = \"{}\"\npath = \"{}\"\nsha256 = \"{}\"\nrows_sha256 = \"{}\"\n",
        up.repo,
        up.commit,
        up.path,
        up.sha256,
        sha256_hex(csv.as_bytes())
    )
}

/// The problems of the `[[snapshot]]` entries of `provenance` (the text of the scenario's
/// `provenance.toml`) and of the files of `dir` they pin, whose rows must all be available at
/// the open of `s`.
pub fn check(dir: &Path, provenance: &str, s: &Scenario) -> Vec<String> {
    let file: File = match toml::from_str(provenance) {
        Ok(f) => f,
        Err(e) => return vec![format!("provenance.toml: {e}")],
    };
    let mut out = Vec::new();
    for e in &file.snapshot {
        let mut bad = |why: String| out.push(format!("snapshot {}: {why}", e.file));
        if e.repo.trim().is_empty() || e.path.trim().is_empty() {
            bad("needs its repo and path".into());
        }
        if !hex(&e.commit, 40) {
            bad(format!("commit `{}` is not a full commit hash", e.commit));
        }
        if !hex(&e.sha256, 64) {
            bad("sha256 is not a SHA-256 in lower-case hex".into());
        }
        match std::fs::read(dir.join(&e.file)) {
            Err(err) => bad(err.to_string()),
            Ok(bytes) if sha256_hex(&bytes) != e.rows_sha256 => {
                bad("its rows do not match rows_sha256".into());
            }
            Ok(bytes) if !bytes.starts_with(HEADER.as_bytes()) => {
                bad(format!("the header is not `{HEADER}`"));
            }
            Ok(bytes) => {
                for line in String::from_utf8_lossy(&bytes).lines().skip(1) {
                    match row(line) {
                        Err(err) => bad(err),
                        Ok((id, period, at)) if at > open(s) => {
                            bad(format!("look-ahead: {id} {period} is available at {at}"));
                        }
                        Ok(_) => {}
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSV: &str = "series_id,ref_period,value,available_at,source_key,vintage,sha256
bund_zc_10y,2026-12-08,2.71,2026-12-08 23:00:00+00:00,bund_nominal_de,2026-12-10,aa
bund_zc_10y,2026-12-09,2.72,2026-12-09 23:00:00+00:00,bund_nominal_de,2026-12-10,aa
bund_zc_1y,2026-12-09,2.01,2026-12-09 23:00:00+00:00,bund_nominal_de,2026-12-10,aa
bund_zc_10y,2026-12-10,2.73,2026-12-10 23:00:00+00:00,bund_nominal_de,2026-12-10,aa
spread_es_de_10y,2026-12-07,44.0,2026-12-09 10:00:00+00:00,egb_spreads,2026-12-11,bb
spread_es_de_10y,2026-12-08,44.3,2026-12-10 10:00:00+00:00,egb_spreads,2026-12-11,bb
";
    const COMMIT: &str = "7df1337ca5a65546ed608e3f2ed9ce935b2fb531";

    fn sources(sha: &str, commit: &str) -> String {
        format!(
            "[bund_nominal_de]\nrepo = \"r\"\ncommit = \"{commit}\"\npath = \"b.csv\"\n\
             sha256 = \"{sha}\"\nrows = 6\nbuilt_at = \"2026-12-11T00:13:27+00:00\"\n"
        )
    }

    /// 10 Dec 2026, 07:00 CET.
    fn cutoff() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-12-10T07:00:00+01:00").unwrap()
    }

    fn run(sources: &str, series: &[&str]) -> Result<(String, Upstream), String> {
        import(sources, "b.csv", CSV.as_bytes(), series, cutoff())
    }

    #[test]
    fn keeps_the_latest_row_known_at_the_open() {
        let ok = sources(&sha256_hex(CSV.as_bytes()), COMMIT);
        let (csv, up) = run(&ok, &["bund_zc_10y", "spread_es_de_10y"]).unwrap();
        let rows: Vec<&str> = csv.lines().collect();
        assert_eq!(rows[0], HEADER);
        // The 10 Dec close is not known at 07:00 that day, nor the ES 8 Dec, out on the 10th.
        assert!(rows[1].starts_with("bund_zc_10y,2026-12-09,2.72,"), "{csv}");
        assert!(
            rows[2].starts_with("spread_es_de_10y,2026-12-07,44.0,"),
            "{csv}"
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(up.commit, COMMIT);
    }

    #[test]
    fn a_snapshot_whose_sha256_does_not_match_is_refused() {
        let wrong = sources(&sha256_hex(b"another file"), COMMIT);
        let e = run(&wrong, &["bund_zc_10y"]).unwrap_err();
        assert!(e.contains("sha256"), "{e}");
    }

    #[test]
    fn a_dirty_build_a_missing_series_and_an_unknown_file_are_refused() {
        let sha = sha256_hex(CSV.as_bytes());
        let dirty = sources(&sha, &format!("{COMMIT}-dirty"));
        assert!(
            run(&dirty, &["bund_zc_10y"])
                .unwrap_err()
                .contains("commit")
        );
        let ok = sources(&sha, COMMIT);
        assert!(
            run(&ok, &["bund_zc_30y"])
                .unwrap_err()
                .contains("bund_zc_30y")
        );
        let e = import(&ok, "other.csv", CSV.as_bytes(), &[], cutoff()).unwrap_err();
        assert!(e.contains("no entry"), "{e}");
    }

    #[test]
    fn validate_checks_the_vendored_rows_against_their_hash_and_the_open() {
        let dir = std::env::temp_dir().join(format!("infl-snapshot-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("snapshots")).unwrap();
        let day = Scenario::from_strs(
            "schema_version = 1\nid = \"t\"\ndate = \"2026-12-10\"\ntitle = \"t\"\n\
             utc_offset_hours = 1\ndefault_seed = 1\n[session]\nstart = \"07:00\"\n\
             end = \"18:00\"\nstep_ms = 1000\nsnapshot_every_s = 60\n[curves]\n\
             inflation = [[\"1y\", 2.0]]\ndiscount = [[\"1y\", 2.0]]\n",
            "06:00,brent,70\n19:00,brent,70\n",
        )
        .unwrap();
        let ok = sources(&sha256_hex(CSV.as_bytes()), COMMIT);
        let (csv, up) = run(&ok, &["bund_zc_10y"]).unwrap();
        let write = |text: &str| std::fs::write(dir.join("snapshots/b.csv"), text).unwrap();
        write(&csv);
        let prov = entry("snapshots/b.csv", &up, &csv);
        assert_eq!(check(&dir, &prov, &day), Vec::<String>::new());
        write(&csv.replace("2.72", "2.80"));
        let p = check(&dir, &prov, &day);
        assert!(p.len() == 1 && p[0].contains("rows_sha256"), "{p:?}");
        let p = check(&dir, &prov.replace(COMMIT, "7df1337"), &day);
        assert!(p.iter().any(|p| p.contains("commit")), "{p:?}");
        // A row of the 10 Dec close put in by hand, its hash recomputed: not known at 07:00.
        let late = csv.replace("2026-12-09 23:00", "2026-12-10 23:00");
        write(&late);
        let p = check(&dir, &entry("snapshots/b.csv", &up, &late), &day);
        assert!(p.len() == 1 && p[0].contains("look-ahead"), "{p:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_later_revision_of_the_same_period_wins() {
        let revised = format!(
            "{CSV}bund_zc_1y,2026-12-09,2.05,2026-12-10 05:00:00+00:00,bund_nominal_de,2026-12-10,aa\n"
        );
        let ok = sources(&sha256_hex(revised.as_bytes()), COMMIT);
        let (csv, _) = import(&ok, "b.csv", revised.as_bytes(), &["bund_zc_1y"], cutoff()).unwrap();
        assert!(csv.contains("bund_zc_1y,2026-12-09,2.05,"), "{csv}");
    }

    #[test]
    fn every_shipped_snapshot_matches_its_entry() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scenarios");
        for dir in std::fs::read_dir(shipped).unwrap() {
            let dir = dir.unwrap().path();
            let Ok(text) = std::fs::read_to_string(dir.join("provenance.toml")) else {
                continue; // banks.toml
            };
            let s = Scenario::load(&dir).unwrap();
            assert_eq!(
                check(&dir, &text, &s),
                Vec::<String>::new(),
                "{}",
                dir.display()
            );
        }
    }
}
