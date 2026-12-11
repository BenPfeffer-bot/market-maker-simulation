//! Append-only event store (JSON lines), reader for replay, later Parquet export.
//!
//! Layout: one header line, one line per `EventRecord`, one trailer line with the event
//! count, the stream hash and the sim time at which the session stopped. JSON keeps the
//! journal greppable and diffable; `serde_json`'s `float_roundtrip` makes floats exact.
//! ✗ Binary (postcard) for now: size is fine at M3 volumes (~10 MB/day).

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use infl_core::rng::StreamHash;
use infl_core::{EventRecord, SimTime, hash_record};
use serde::{Deserialize, Serialize};

/// Journal format version.
pub const FORMAT: u32 = 1;

/// First line of a journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub format: u32,
    pub scenario_id: String,
    pub seed: u64,
    pub engine_version: String,
    /// The session ran with the broker's auctions. Journals recorded before auctions
    /// existed have no such field: off.
    #[serde(default)]
    pub auctions: bool,
    /// The session ran with the broker's ZC spreads. Journals recorded before spreads existed
    /// have no such field: off.
    #[serde(default)]
    pub spreads: bool,
    /// The session ran with the named banks. Journals recorded before banks existed have no
    /// such field: off.
    #[serde(default)]
    pub banks: bool,
    /// The player's bank, by code; none when `banks` is off.
    #[serde(default)]
    pub bank: Option<String>,
    /// The session ran with prices given to brokers. Journals recorded before that existed
    /// have no such field: off.
    #[serde(default)]
    pub brokers: bool,
    /// The session ran with the brokers' colour and work-ups. Journals recorded before that
    /// existed have no such field: off.
    #[serde(default)]
    pub colour: bool,
    /// The session ran with the auction platforms, instead of the auctions, and the board of
    /// axes. Journals recorded before that existed have no such field: off.
    #[serde(default)]
    pub platforms: bool,
    /// Quotes made the market, without a latent fair. Journals recorded before that existed
    /// have no such field: off.
    #[serde(default)]
    pub quotes: bool,
    /// The traders of the named banks whose entry in `banks.toml` names a policy ran it instead
    /// of their temperament. Journals recorded before policies existed have no such field: off.
    /// Not written when off, so that those journals stay byte for byte what they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub policies: bool,
    /// Fingerprint of the scenario and fixings the session read. It only explains a
    /// divergence; the event stream stays the judge. Journals recorded before it existed
    /// have none.
    #[serde(default)]
    pub inputs: Option<String>,
    /// What the player chose before the game. Journals recorded before the start screen existed
    /// have no such field: nothing.
    #[serde(default)]
    pub game: Game,
    /// The session ran with the broker's ZC flies. Journals recorded before flies existed have
    /// no such field: off. Not written when off, so that those journals stay byte for byte what
    /// they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flies: bool,
    /// The session ran with the FRCPI market: FR ZC swaps and the FR–EA spread (M8). Journals
    /// recorded before it existed have no such field: off. Not written when off, so that those
    /// journals stay byte for byte what they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub frcpi: bool,
    /// The session ran with tradable linkers and cash breakevens (M9). Journals recorded before
    /// bonds existed have no such field: off. Not written when off, so that those journals stay
    /// byte for byte what they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bonds: bool,
    /// The session ran with the macro prints of `macro.toml`: more kinds of print move the curve
    /// (phase 2). `macro` is a Rust keyword, hence the field's name. Journals recorded before it
    /// existed have no such field: off. Not written when off, so that those journals stay byte
    /// for byte what they were.
    #[serde(rename = "macro", default, skip_serializing_if = "is_false")]
    pub macro_prints: bool,
    /// The session ran with the nominal book: the linkers' comparators on screens of their own,
    /// a breakeven's comparator dealt at its mid (needs `bonds`). Journals recorded before it
    /// existed have no such field: off. Not written when off, so that those journals stay byte
    /// for byte what they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub nominals: bool,
    /// The session ran with an iota book per linker (needs `bonds`). Journals recorded before
    /// it existed have no such field: off. Not written when off, so that those journals stay
    /// byte for byte what they were.
    #[serde(default, skip_serializing_if = "is_false")]
    pub iotas: bool,
    /// The fixings had books (`fixings`, iotas spec §2); journals written before they existed
    /// have no such field: off. Not written when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fixings: bool,
    /// The pillars had roll books (`rolls`, iotas spec §3); off in older journals, not written
    /// when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rolls: bool,
    /// The bonds of a family had switches (`switches`, needs `bonds`, iotas spec §4); off in
    /// older journals, not written when off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub switches: bool,
}

/// What the player chose before a game, besides the options of the header. Only the hours reach
/// the sim; the rest says how it was played.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    /// The player's name.
    pub player: Option<String>,
    /// When the player arrived; the market ran without it until then. None: at the start.
    pub from: Option<SimTime>,
    /// When the session closes. None: at the end of the scenario.
    pub to: Option<SimTime>,
    /// Wall-clock length wanted, minutes.
    pub wall_min: Option<u32>,
    /// Acceleration it started with.
    pub accel: Option<u32>,
    /// Which tips were shown.
    pub tips: Option<String>,
}

impl Header {
    /// Header for the current format and engine version (all crates share the
    /// workspace version), auctions, spreads, banks and brokers off.
    pub fn new(scenario_id: impl Into<String>, seed: u64) -> Self {
        Self {
            format: FORMAT,
            scenario_id: scenario_id.into(),
            seed,
            engine_version: env!("CARGO_PKG_VERSION").into(),
            auctions: false,
            spreads: false,
            banks: false,
            bank: None,
            brokers: false,
            platforms: false,
            inputs: None,
            game: Game::default(),
            colour: false,
            quotes: false,
            policies: false,
            flies: false,
            frcpi: false,
            bonds: false,
            macro_prints: false,
            nominals: false,
            iotas: false,
            fixings: false,
            rolls: false,
            switches: false,
        }
    }

    pub fn with_auctions(self, auctions: bool) -> Self {
        Self { auctions, ..self }
    }

    pub fn with_spreads(self, spreads: bool) -> Self {
        Self { spreads, ..self }
    }

    /// The player trades for the bank of that code, against the five others; or no banks.
    pub fn with_bank(self, code: Option<&str>) -> Self {
        Self {
            banks: code.is_some(),
            bank: code.map(str::to_owned),
            ..self
        }
    }

    pub fn with_brokers(self, brokers: bool) -> Self {
        Self { brokers, ..self }
    }

    pub fn with_colour(self, colour: bool) -> Self {
        Self { colour, ..self }
    }

    pub fn with_platforms(self, platforms: bool) -> Self {
        Self { platforms, ..self }
    }

    pub fn with_quotes(self, quotes: bool) -> Self {
        Self { quotes, ..self }
    }

    pub fn with_policies(self, policies: bool) -> Self {
        Self { policies, ..self }
    }

    pub fn with_flies(self, flies: bool) -> Self {
        Self { flies, ..self }
    }

    pub fn with_frcpi(self, frcpi: bool) -> Self {
        Self { frcpi, ..self }
    }

    pub fn with_bonds(self, bonds: bool) -> Self {
        Self { bonds, ..self }
    }

    pub fn with_nominals(self, nominals: bool) -> Self {
        Self { nominals, ..self }
    }

    pub fn with_iotas(self, iotas: bool) -> Self {
        Self { iotas, ..self }
    }

    pub fn with_fixings(self, fixings: bool) -> Self {
        Self { fixings, ..self }
    }

    pub fn with_rolls(self, rolls: bool) -> Self {
        Self { rolls, ..self }
    }

    pub fn with_switches(self, switches: bool) -> Self {
        Self { switches, ..self }
    }

    pub fn with_macro(self, macro_prints: bool) -> Self {
        Self {
            macro_prints,
            ..self
        }
    }

    pub fn with_inputs(self, fingerprint: impl Into<String>) -> Self {
        Self {
            inputs: Some(fingerprint.into()),
            ..self
        }
    }

    pub fn with_game(self, game: Game) -> Self {
        Self { game, ..self }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Default journal location: `runs/<scenario>_seed<seed>_<unix secs><suffix>.jsonl`.
/// Wall clock only names the file; it never reaches the simulation.
pub fn default_journal_path(scenario_id: &str, seed: u64, suffix: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    std::path::PathBuf::from(format!(
        "runs/{scenario_id}_seed{seed}_{stamp}{suffix}.jsonl"
    ))
}

/// Last line of a complete journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trailer {
    pub events: u64,
    /// Hex FNV-1a of the event stream.
    pub hash: String,
    pub end_t: SimTime,
}

#[derive(Serialize, Deserialize)]
enum Line {
    Header(Header),
    Event(EventRecord),
    Trailer(Trailer),
}

/// Journal errors.
#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("line {line}: {source}")]
    Parse {
        line: usize,
        source: serde_json::Error,
    },
    #[error("journal format: {0}")]
    Format(String),
    /// The session that wrote it did not end properly (crash, or a partial copy).
    #[error("truncated journal: it does not end with its trailer line")]
    Truncated,
}

/// Streams events to disk and hashes them on the way.
pub struct JournalWriter {
    w: BufWriter<File>,
    hash: StreamHash,
    events: u64,
}

impl JournalWriter {
    pub fn create(path: &Path, header: Header) -> Result<Self, JournalError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut w = BufWriter::new(File::create(path)?);
        serde_json::to_writer(&mut w, &Line::Header(header)).map_err(std::io::Error::from)?;
        w.write_all(b"\n")?;
        Ok(Self {
            w,
            hash: StreamHash::default(),
            events: 0,
        })
    }

    pub fn write(&mut self, rec: &EventRecord) -> Result<(), JournalError> {
        hash_record(&mut self.hash, rec);
        self.events += 1;
        serde_json::to_writer(&mut self.w, &Line::Event(rec.clone()))
            .map_err(std::io::Error::from)?;
        self.w.write_all(b"\n")?;
        Ok(())
    }

    /// Hash of everything written so far.
    pub fn hash(&self) -> u64 {
        self.hash.finish()
    }

    /// Writes the trailer and flushes. Returns the stream hash.
    pub fn finish(mut self, end_t: SimTime) -> Result<u64, JournalError> {
        let h = self.hash.finish();
        let t = Trailer {
            events: self.events,
            hash: format!("{h:016x}"),
            end_t,
        };
        serde_json::to_writer(&mut self.w, &Line::Trailer(t)).map_err(std::io::Error::from)?;
        self.w.write_all(b"\n")?;
        self.w.flush()?;
        Ok(h)
    }
}

/// A journal read back from disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    pub header: Header,
    pub events: Vec<EventRecord>,
    pub trailer: Option<Trailer>,
}

/// Reads a journal file as it is: the trailer may be missing and is not checked.
pub fn read(path: &Path) -> Result<Journal, JournalError> {
    Ok(parse(BufReader::new(File::open(path)?))?.0)
}

/// Reads what is there of a journal cut short: the cut is mostly inside a line, which is left
/// out. A cut journal has no trailer: one followed by more lines is refused.
pub fn read_cut(path: &Path) -> Result<Journal, JournalError> {
    let bytes = std::fs::read(path)?;
    let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |k| k + 1);
    let (journal, trailers) = parse(&bytes[..whole])?;
    if trailers > 0 {
        return Err(JournalError::Format("lines after the trailer".into()));
    }
    Ok(journal)
}

/// Reads a journal that must be whole: it ends with its only trailer (so the returned
/// `trailer` is always there), whose event count and stream hash match the events. The
/// header and `end_t` are not hashed; only a replay can check them.
pub fn read_complete(path: &Path) -> Result<Journal, JournalError> {
    let bytes = std::fs::read(path)?;
    let last = bytes.trim_ascii_end().split(|b| *b == b'\n').next_back();
    match serde_json::from_slice::<Line>(last.unwrap_or_default()) {
        Ok(Line::Trailer(_)) => {}
        Ok(_) => return Err(JournalError::Truncated),
        Err(e) if e.is_eof() => return Err(JournalError::Truncated),
        // Not a cut: `parse` reports it with its line number.
        Err(_) => {}
    }
    let (journal, trailers) = parse(&bytes[..])?;
    let trailer = journal.trailer.as_ref().ok_or(JournalError::Truncated)?;
    if trailers > 1 {
        return Err(JournalError::Format("lines after the trailer".into()));
    }
    let events = journal.events.len() as u64;
    if trailer.events != events {
        return Err(JournalError::Format(format!(
            "the trailer announces {} events, the journal holds {events}",
            trailer.events
        )));
    }
    let mut hash = StreamHash::default();
    for rec in &journal.events {
        hash_record(&mut hash, rec);
    }
    let hash = format!("{:016x}", hash.finish());
    if trailer.hash != hash {
        return Err(JournalError::Format(format!(
            "the trailer hash {} does not match the events ({hash})",
            trailer.hash
        )));
    }
    Ok(journal)
}

/// The journal and how many trailer lines it has.
fn parse(r: impl BufRead) -> Result<(Journal, usize), JournalError> {
    let mut header = None;
    let mut events = Vec::new();
    let mut trailer = None;
    let mut trailers = 0;
    for (i, line) in r.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Line>(&line).map_err(|source| JournalError::Parse {
            line: i + 1,
            source,
        })? {
            Line::Header(h) if i == 0 => header = Some(h),
            Line::Header(_) => {
                return Err(JournalError::Format("header not on the first line".into()));
            }
            Line::Event(e) => events.push(e),
            Line::Trailer(t) => {
                trailer = Some(t);
                trailers += 1;
            }
        }
    }
    let header = header.ok_or_else(|| JournalError::Format("missing header".into()))?;
    if header.format != FORMAT {
        return Err(JournalError::Format(format!(
            "format {} unsupported",
            header.format
        )));
    }
    let journal = Journal {
        header,
        events,
        trailer,
    };
    Ok((journal, trailers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use infl_core::Event;

    #[test]
    fn write_read_round_trip() {
        let dir = std::env::temp_dir().join(format!("infl-journal-test-{}", std::process::id()));
        let path = dir.join("j.jsonl");
        let header = Header {
            format: FORMAT,
            scenario_id: "x".into(),
            seed: 1,
            engine_version: "t".into(),
            auctions: true,
            spreads: true,
            banks: true,
            bank: Some("KDM".into()),
            brokers: true,
            platforms: true,
            inputs: Some("ab".into()),
            game: Game {
                player: Some("A".into()),
                from: Some(SimTime(1)),
                to: Some(SimTime(2)),
                wall_min: Some(15),
                accel: Some(10),
                tips: Some("all".into()),
            },
            colour: true,
            quotes: true,
            policies: true,
            flies: true,
            frcpi: true,
            bonds: true,
            macro_prints: true,
            nominals: true,
            iotas: true,
            fixings: true,
            rolls: true,
            switches: true,
        };
        let mut w = JournalWriter::create(&path, header.clone()).unwrap();
        let recs = vec![
            EventRecord {
                seq: 0,
                t: SimTime(0),
                event: Event::SessionStart {
                    scenario_id: "x".into(),
                    seed: 1,
                },
            },
            EventRecord {
                seq: 1,
                t: SimTime(5),
                event: Event::HodMessage { text: "hi".into() },
            },
        ];
        for r in &recs {
            w.write(r).unwrap();
        }
        let h = w.finish(SimTime(5)).unwrap();
        let j = read(&path).unwrap();
        assert_eq!(j.header, header);
        assert_eq!(j.events, recs);
        assert_eq!(j.trailer.unwrap().hash, format!("{h:016x}"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_header_recorded_before_policies_reads_as_policies_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","banks":true,"bank":"KDM"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.policies && j.header.banks);
        let off = Header::new("x", 1).with_bank(Some("KDM"));
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("policies"), "{line}");
        let on = off.with_policies(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.contains(r#""policies":true"#), "{line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_recorded_before_frcpi_reads_as_frcpi_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","spreads":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.frcpi && j.header.spreads);
        let off = Header::new("x", 1).with_spreads(true);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("frcpi"), "{line}");
        let on = off.with_frcpi(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.contains(r#""frcpi":true"#), "{line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_recorded_before_bonds_reads_as_bonds_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","spreads":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.bonds && j.header.spreads);
        let off = Header::new("x", 1).with_spreads(true);
        assert!(!off.bonds);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("bonds"), "{line}");
        let on = off.with_bonds(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.ends_with(r#""bonds":true}}"#), "appended last: {line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_without_nominals_is_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","bonds":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.nominals && j.header.bonds);
        let off = Header::new("x", 1).with_bonds(true);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("nominals"), "{line}");
        let on = off.with_nominals(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(
            line.ends_with(r#""nominals":true}}"#),
            "appended last: {line}"
        );
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_without_iotas_is_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","bonds":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.iotas && j.header.bonds);
        let off = Header::new("x", 1).with_bonds(true);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("iotas"), "{line}");
        let on = off.with_iotas(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.ends_with(r#""iotas":true}}"#), "appended last: {line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_without_fixings_is_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.fixings);
        let off = Header::new("x", 1);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("fixings"), "{line}");
        let on = off.with_fixings(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(
            line.ends_with(r#""fixings":true}}"#),
            "appended last: {line}"
        );
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
        assert!(!j.header.rolls);
        let rolls = on.with_rolls(true);
        let line = serde_json::to_string(&Line::Header(rolls.clone())).unwrap();
        assert!(line.ends_with(r#""rolls":true}}"#), "appended last: {line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, rolls);
        assert!(!j.header.switches);
        let switches = rolls.with_switches(true);
        let line = serde_json::to_string(&Line::Header(switches.clone())).unwrap();
        assert!(
            line.ends_with(r#""switches":true}}"#),
            "appended last: {line}"
        );
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, switches);
    }

    #[test]
    fn a_header_without_macro_is_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","bonds":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.macro_prints && j.header.bonds);
        let off = Header::new("x", 1).with_bonds(true);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("macro"), "{line}");
        let on = off.with_macro(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.ends_with(r#""macro":true}}"#), "appended last: {line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }

    #[test]
    fn a_header_recorded_before_auctions_reads_as_auctions_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.auctions);
        assert!(!Header::new("x", 1).auctions);
        assert!(Header::new("x", 1).with_auctions(true).auctions);
    }

    #[test]
    fn a_header_recorded_before_banks_reads_as_banks_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true,"spreads":true,"inputs":"ab"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.banks && j.header.bank.is_none() && j.header.spreads);
        let new = Header::new("x", 1);
        assert!(!new.banks && new.bank.is_none());
        assert_eq!(new.clone().with_bank(None), new);
        let h = new.with_bank(Some("KDM"));
        assert!(h.banks);
        let line = serde_json::to_string(&Line::Header(h.clone())).unwrap();
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, h);
        assert_eq!(h.bank.as_deref(), Some("KDM"));
    }

    #[test]
    fn a_header_recorded_before_spreads_reads_as_spreads_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true,"inputs":"ab"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.spreads && j.header.auctions);
        assert_eq!(FORMAT, 1);
        assert!(!Header::new("x", 1).spreads);
        let h = Header::new("x", 1).with_spreads(true);
        let line = serde_json::to_string(&Line::Header(h.clone())).unwrap();
        assert!(h.spreads);
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, h);
    }

    #[test]
    fn a_header_recorded_before_brokers_reads_as_brokers_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true,"spreads":true,"inputs":"ab"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.brokers && j.header.spreads);
        assert_eq!(FORMAT, 1);
        assert!(!Header::new("x", 1).brokers);
        let h = Header::new("x", 1).with_brokers(true);
        let line = serde_json::to_string(&Line::Header(h.clone())).unwrap();
        assert!(h.brokers);
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, h);
    }

    #[test]
    fn a_header_recorded_before_colour_reads_as_colour_off() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true,"spreads":true,"brokers":true,"inputs":"ab"}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.colour && j.header.brokers);
        assert!(!Header::new("x", 1).colour);
        let h = Header::new("x", 1).with_brokers(true).with_colour(true);
        let line = serde_json::to_string(&Line::Header(h.clone())).unwrap();
        assert!(h.colour);
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, h);
    }

    #[test]
    fn a_header_recorded_before_platforms_existed_has_none() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true,"brokers":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.platforms && j.header.brokers);
        assert!(!Header::new("x", 1).platforms);
        let h = Header::new("x", 1).with_platforms(true);
        let line = serde_json::to_string(&Line::Header(h.clone())).unwrap();
        assert!(h.platforms);
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, h);
    }

    #[test]
    fn a_header_recorded_before_pinned_inputs_still_reads() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","auctions":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert_eq!(j.header.inputs, None);
        assert_eq!(FORMAT, 1);
        assert_eq!(Header::new("x", 1).inputs, None);
        let h = Header::new("x", 1).with_inputs("ab");
        assert_eq!(h.inputs.as_deref(), Some("ab"));
    }

    /// A complete three-event journal in its own directory: the path and its lines.
    fn sample(name: &str) -> (std::path::PathBuf, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("infl-journal-{name}-{}", std::process::id()));
        let path = dir.join("j.jsonl");
        let mut w = JournalWriter::create(&path, Header::new("x", 1)).unwrap();
        for (seq, text) in ["open", "décalé", "close"].into_iter().enumerate() {
            w.write(&EventRecord {
                seq: seq as u64,
                t: SimTime(seq as i64),
                event: Event::HodMessage { text: text.into() },
            })
            .unwrap();
        }
        w.finish(SimTime(5)).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        (path, text.lines().map(str::to_string).collect())
    }

    fn rewrite(path: &Path, lines: &[String]) {
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    fn remove(path: &Path) {
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_complete_journal_reads_the_same_both_ways() {
        let (path, _) = sample("complete");
        let j = read_complete(&path).unwrap();
        assert_eq!(j, read(&path).unwrap());
        assert_eq!(j.trailer.as_ref().unwrap().end_t, SimTime(5));
        // Blank lines at the end are not a cut.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend(b"\n\n");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read_complete(&path).unwrap(), j);
        remove(&path);
    }

    #[test]
    fn a_journal_cut_at_any_byte_is_truncated() {
        let (path, _) = sample("cut");
        let bytes = std::fs::read(&path).unwrap();
        // Cutting only the last newline loses nothing.
        let whole = bytes.len() - 1;
        for cut in 0..whole {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            match read_complete(&path) {
                Err(JournalError::Truncated) => {}
                other => panic!("cut at byte {cut}: {other:?}"),
            }
        }
        std::fs::write(&path, &bytes[..whole]).unwrap();
        assert!(read_complete(&path).is_ok());
        remove(&path);
    }

    #[test]
    fn a_journal_without_trailer_is_truncated_but_still_readable() {
        let (path, mut lines) = sample("no-trailer");
        lines.pop();
        rewrite(&path, &lines);
        assert!(matches!(read_complete(&path), Err(JournalError::Truncated)));
        let j = read(&path).unwrap();
        assert_eq!((j.events.len(), j.trailer), (3, None));
        remove(&path);
    }

    #[test]
    fn read_still_reports_a_cut_line_as_a_parse_error() {
        let (path, _) = sample("read-cut");
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
        assert!(matches!(
            read(&path),
            Err(JournalError::Parse { line: 5, .. })
        ));
        remove(&path);
    }

    /// The message of a journal refused for what it contains.
    fn refusal(path: &Path) -> String {
        match read_complete(path) {
            Err(JournalError::Format(m)) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_wrong_event_count_is_refused() {
        let (path, mut lines) = sample("count");
        lines[4] = lines[4].replace("\"events\":3", "\"events\":4");
        rewrite(&path, &lines);
        let m = refusal(&path);
        assert!(m.contains("4 events") && m.contains("holds 3"), "{m}");
        assert!(read(&path).is_ok(), "read does not check the trailer");
        remove(&path);
    }

    #[test]
    fn a_missing_event_is_refused() {
        let (path, mut lines) = sample("missing");
        lines.remove(2);
        rewrite(&path, &lines);
        assert!(refusal(&path).contains("holds 2"));
        remove(&path);
    }

    #[test]
    fn a_changed_event_is_refused() {
        let (path, mut lines) = sample("changed");
        lines[1] = lines[1].replace("open", "opem");
        rewrite(&path, &lines);
        let m = refusal(&path);
        assert!(m.contains("hash"), "{m}");
        assert!(read(&path).is_ok(), "read does not check the trailer");
        remove(&path);
    }

    #[test]
    fn a_wrong_hash_is_refused() {
        let (path, mut lines) = sample("hash");
        let hash = read(&path).unwrap().trailer.unwrap().hash;
        lines[4] = lines[4].replace(&hash, "0000000000000000");
        rewrite(&path, &lines);
        let m = refusal(&path);
        assert!(m.contains("0000000000000000") && m.contains(&hash), "{m}");
        remove(&path);
    }

    #[test]
    fn lines_after_the_trailer_are_refused() {
        // Two sessions appended to one file: the first trailer is not the end.
        let (path, mut lines) = sample("after");
        let trailer = lines.remove(4);
        lines.insert(3, trailer);
        rewrite(&path, &lines);
        assert!(matches!(read_complete(&path), Err(JournalError::Truncated)));
        assert!(
            matches!(read_cut(&path), Err(JournalError::Format(m)) if m.contains("after the trailer"))
        );
        remove(&path);
        let (path, mut lines) = sample("two");
        lines.push(lines[4].clone());
        rewrite(&path, &lines);
        assert!(refusal(&path).contains("after the trailer"));
        remove(&path);
    }

    #[test]
    fn a_broken_line_in_the_middle_is_a_parse_error() {
        let (path, mut lines) = sample("middle");
        lines[2] = lines[2].replace("HodMessage", "Nonsense");
        rewrite(&path, &lines);
        assert!(matches!(
            read_complete(&path),
            Err(JournalError::Parse { line: 3, .. })
        ));
        remove(&path);
    }
    #[test]
    fn a_header_recorded_before_flies_reads_as_flies_off_and_off_is_not_written() {
        let old = r#"{"Header":{"format":1,"scenario_id":"x","seed":1,"engine_version":"0.1.0","spreads":true}}"#;
        let (j, _) = parse(old.as_bytes()).unwrap();
        assert!(!j.header.flies && j.header.spreads);
        let off = Header::new("x", 1).with_spreads(true);
        let line = serde_json::to_string(&Line::Header(off.clone())).unwrap();
        assert!(!line.contains("flies"), "{line}");
        let on = off.with_flies(true);
        let line = serde_json::to_string(&Line::Header(on.clone())).unwrap();
        assert!(line.contains(r#""flies":true"#), "{line}");
        assert_eq!(parse(line.as_bytes()).unwrap().0.header, on);
    }
}
