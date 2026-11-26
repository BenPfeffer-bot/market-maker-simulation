//! Public-data fetch, cache and vintages.
//!
//! Offline tooling run by hand (`infl-cli fetch`): the simulator, the app and the tests
//! never use the network, so only `infl-cli` may depend on this crate. Parsing is pure and
//! the transport has two adapters, `ureq` and a fixture.

pub mod eurostat;
pub mod transport;
pub mod vintage;

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use infl_core::YearMonth;
use sha2::{Digest, Sha256};

pub use transport::{FixtureTransport, Response, Transport, USER_AGENT, UreqTransport};
pub use vintage::Revision;

/// Errors raised while fetching, parsing or storing public data.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("network: {0}")]
    Network(String),
    #[error("HTTP status {0}")]
    Status(u16),
    #[error("response: {0}")]
    Parse(String),
    #[error("cache: {0}")]
    Cache(String),
    #[error("vintage: {0}")]
    Vintage(String),
}

pub(crate) fn io(path: &Path, source: std::io::Error) -> FetchError {
    FetchError::Io {
        path: path.display().to_string(),
        source,
    }
}

/// What a fetch found and wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// SHA-256 of the raw response, which names it in the cache.
    pub sha256: String,
    /// The dataset's own "last update" stamp.
    pub last_update: String,
    /// The vintage written, or the one already holding these values.
    pub vintage: PathBuf,
    pub written: bool,
    /// The vintage it was compared with.
    pub previous: Option<PathBuf>,
    /// Values of the previous vintage that changed.
    pub revisions: Vec<Revision>,
    pub new_months: Vec<YearMonth>,
}

/// Fetches the euro-area HICPxT, keeps the raw bytes under `cache` and, if a value
/// changed or a month came out since the latest vintage, writes `<retrieved>.csv` in
/// `vintages`. An existing vintage is never touched.
pub fn fetch_hicpxt(
    transport: &mut dyn Transport,
    cache: &Path,
    vintages: &Path,
    retrieved: NaiveDate,
) -> Result<Outcome, FetchError> {
    let url = eurostat::HICPXT_URL;
    let response = transport.get(url)?;
    if response.status != 200 {
        return Err(FetchError::Status(response.status));
    }
    let sha256 = store_raw(&cache.join("eurostat"), &response.body)?;
    let table = eurostat::parse(&response.body)?;

    let mut outcome = Outcome {
        sha256,
        last_update: table.last_update.clone(),
        vintage: vintages.join(format!("{retrieved}.csv")),
        written: false,
        previous: None,
        revisions: Vec::new(),
        new_months: Vec::new(),
    };
    if let Some((day, path)) = vintage::latest(vintages)? {
        let before = vintage::read(&path)?;
        let d = vintage::diff(&before, &table.values);
        if let Some(lost) = d.lost.first() {
            return Err(FetchError::Vintage(format!(
                "{lost} is in {} but not in the response: nothing written",
                path.display()
            )));
        }
        if d.revisions.is_empty() && d.new_months.is_empty() {
            outcome.vintage = path;
            return Ok(outcome);
        }
        if retrieved < day {
            return Err(FetchError::Vintage(format!(
                "{retrieved} is older than the latest vintage, {}",
                path.display()
            )));
        }
        outcome.previous = Some(path);
        outcome.revisions = d.revisions;
        outcome.new_months = d.new_months;
    }
    let header = format!(
        "# HICP all-items excluding tobacco, euro area (changing composition), NSA, index 2015=100.\n\
         # Source: Eurostat, dataset prc_hicp_minr, {url}\n\
         # Retrieved: {retrieved}; dataset last update: {}\n\
         # SHA-256 of the raw response: {}\n",
        table.last_update, outcome.sha256
    );
    vintage::write(&outcome.vintage, &header, &table.values)?;
    outcome.written = true;
    Ok(outcome)
}

/// Keeps `bytes` as `<dir>/<sha256>.raw` unless it is already there; what is there must
/// still be those bytes.
fn store_raw(dir: &Path, bytes: &[u8]) -> Result<String, FetchError> {
    let sha: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let path = dir.join(format!("{sha}.raw"));
    if !path.exists() {
        vintage::write_new(&path, bytes)?;
    } else if std::fs::read(&path).map_err(|e| io(&path, e))? != bytes {
        return Err(FetchError::Cache(format!(
            "{} no longer has the SHA-256 in its name",
            path.display()
        )));
    }
    Ok(sha)
}
