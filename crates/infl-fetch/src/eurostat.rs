//! Eurostat SDMX-CSV: the HICPxT euro-area index.
//!
//! Dataset `prc_hicp_minr` (HICP, ECOICOP ver.2, monthly), key `M.I15.TOT_X_TBC.EA`:
//! all-items excluding tobacco, euro area (changing composition), not seasonally adjusted,
//! 2015=100. API: <https://ec.europa.eu/eurostat/web/user-guides/data-browser/api-data-access/api-detailed-guidelines/sdmx2-1>.
//! The API serves current values only, hence the vintages.

use std::collections::BTreeMap;

use infl_core::YearMonth;

use crate::FetchError;

pub const HICPXT_URL: &str = "https://ec.europa.eu/eurostat/api/dissemination/sdmx/2.1/data/prc_hicp_minr/M.I15.TOT_X_TBC.EA?format=SDMX-CSV&startPeriod=1996-01";

/// Columns and the value the rows we want have there.
const KEY: [(&str, &str); 4] = [
    ("freq", "M"),
    ("unit", "I15"),
    ("coicop18", "TOT_X_TBC"),
    ("geo", "EA"),
];

/// Largest distance of the 2015 average from 100: monthly levels are rounded to 0.01.
const BASE_TOLERANCE: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub values: BTreeMap<YearMonth, f64>,
    /// The dataset's "last update" stamp, as written by Eurostat.
    pub last_update: String,
}

fn bad(why: impl Into<String>) -> FetchError {
    FetchError::Parse(why.into())
}

/// Fields of a CSV line; a quoted field may hold commas.
fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(String::new()),
            c => {
                if let Some(f) = out.last_mut() {
                    f.push(c);
                }
            }
        }
    }
    out
}

/// Parses an SDMX-CSV response. Columns are found by name; rows of another series are
/// left out; a month without a value is not a fixing, but the months must be contiguous.
pub fn parse(bytes: &[u8]) -> Result<Table, FetchError> {
    let text = std::str::from_utf8(bytes).map_err(|e| bad(e.to_string()))?;
    if text.is_empty() {
        return Err(bad("empty body"));
    }
    if !text.ends_with('\n') {
        return Err(bad("truncated: the last line has no end"));
    }
    let mut lines = text.lines();
    let header = fields(lines.next().unwrap_or_default());
    let column = |name: &str| {
        header
            .iter()
            .position(|h| h == name)
            .ok_or_else(|| bad(format!("no `{name}` column")))
    };
    let mut key = Vec::new();
    for (name, want) in KEY {
        key.push((column(name)?, want));
    }
    let (period, value) = (column("TIME_PERIOD")?, column("OBS_VALUE")?);
    let updated = column("LAST UPDATE")?;

    let mut values = BTreeMap::new();
    let mut last_update = String::new();
    for (i, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let f = fields(line);
        if f.len() != header.len() {
            return Err(bad(format!("line {}: {} fields", i + 2, f.len())));
        }
        if key.iter().any(|(at, want)| f[*at] != *want) || f[value].is_empty() {
            continue;
        }
        let month: YearMonth = f[period]
            .parse()
            .map_err(|_| bad(format!("line {}: bad month `{}`", i + 2, f[period])))?;
        let level = f[value]
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or_else(|| bad(format!("{month}: bad level `{}`", f[value])))?;
        if values.insert(month, level).is_some() {
            return Err(bad(format!("{month} is there twice")));
        }
        last_update.clone_from(&f[updated]);
    }

    let (Some(first), Some(last)) = (
        values.first_key_value().map(|(m, _)| *m),
        values.last_key_value().map(|(m, _)| *m),
    ) else {
        return Err(bad("no value for the series"));
    };
    let mut month = first;
    while month < last {
        if !values.contains_key(&month) {
            return Err(bad(format!("no value for {month}, inside the series")));
        }
        month = month.add_months(1);
    }
    let base: Vec<f64> = values
        .iter()
        .filter(|(m, _)| m.year() == 2015)
        .map(|(_, v)| *v)
        .collect();
    if base.len() == 12 {
        let mean = base.iter().sum::<f64>() / 12.0;
        if (mean - 100.0).abs() > BASE_TOLERANCE {
            return Err(bad(format!("not 2015=100: 2015 averages {mean:.3}")));
        }
    }
    Ok(Table {
        values,
        last_update,
    })
}
