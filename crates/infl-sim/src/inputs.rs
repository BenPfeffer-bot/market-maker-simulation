//! What a session reads from disk, and its fingerprint for the journal header.

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::SimTime;
use infl_curves::FixingSeries;
use infl_data::ReplaySource;
use infl_market::MarketParams;
use infl_scenario::banks::{BankFile, bank_file_from_str, read_banks};
use infl_scenario::platforms::{PlatformSpec, platforms_from_str, read_platforms};
use infl_scenario::{Scenario, ScenarioText};
use sha2::{Digest, Sha256};

use crate::{Sim, build_session};

/// The inputs of a session. The fingerprint is taken from the very text that was parsed.
#[derive(Clone, Debug)]
pub struct Inputs {
    scenario: Scenario,
    fixings: FixingSeries,
    fingerprint: String,
    /// The banks and the code of the player's, if they have names.
    banks: Option<(BankFile, String)>,
    /// When the player arrives and when the session closes, if not as the scenario says.
    hours: [Option<SimTime>; 2],
    /// The auction platforms, if there are some instead of the auctions.
    platforms: Option<Vec<PlatformSpec>>,
    /// With policies on, the texts of the policy files the banks name, by path.
    policies: Option<BTreeMap<String, String>>,
}

impl Inputs {
    /// Reads scenario `id` under `dir` and the fixings file.
    pub fn load(dir: &Path, id: &str, fixings: &Path) -> Result<Self, String> {
        let text = ScenarioText::read(&dir.join(id)).map_err(|e| e.to_string())?;
        let scenario =
            Scenario::from_strs(&text.scenario, &text.drivers).map_err(|e| e.to_string())?;
        let csv =
            std::fs::read_to_string(fixings).map_err(|e| format!("{}: {e}", fixings.display()))?;
        let fixings = FixingSeries::from_csv_str(&csv).map_err(|e| e.to_string())?;
        let fingerprint = fingerprint(&text, &fixings.known_as_of(scenario.date));
        Ok(Self {
            scenario,
            fixings,
            fingerprint,
            banks: None,
            hours: [None; 2],
            platforms: None,
            policies: None,
        })
    }

    /// The player trades for the bank of that code, read from `banks.toml` of `dir`, which the
    /// fingerprint then covers; none: no named banks.
    pub fn with_bank(mut self, dir: &Path, code: Option<&str>) -> Result<Self, String> {
        let Some(code) = code else {
            return Ok(self);
        };
        let text = read_banks(dir).map_err(|e| e.to_string())?;
        let file = bank_file_from_str(&text).map_err(|e| e.to_string())?;
        // Any seed tells an unknown code.
        file.seated(code, 0).map_err(|e| e.to_string())?;
        self.fingerprint = sha256(&[&self.fingerprint, &text]);
        self.banks = Some((file, code.to_owned()));
        Ok(self)
    }

    /// With `on`, the traders of the banks whose entry in `banks.toml` names a policy file
    /// (under `dir`) run it, and the fingerprint covers those files. Off: nothing is read and
    /// nothing changes. After [`Inputs::with_bank`]; without banks there is nothing to run.
    /// A missing or malformed file is an error naming the bank and the path.
    pub fn with_policies(mut self, dir: &Path, on: bool) -> Result<Self, String> {
        if !on {
            self.policies = None;
            return Ok(self);
        }
        let texts = match &self.banks {
            Some((file, _)) => crate::read_policies(dir, &file.banks)?,
            None => BTreeMap::new(),
        };
        let mut parts: Vec<&str> = vec![&self.fingerprint];
        for (path, text) in &texts {
            parts.extend([path.as_str(), text.as_str()]);
        }
        if !texts.is_empty() {
            self.fingerprint = sha256(&parts);
        }
        self.policies = Some(texts);
        Ok(self)
    }

    /// When the day of the scenario ends, whatever the hours played.
    pub fn day_end(&self) -> SimTime {
        self.scenario.session_end
    }

    /// The player plays from `from` to `to`; none: from the start, to the end. The market starts
    /// with the scenario all the same and is run without the player until `from`, so this is the
    /// same day; `to` is a real close. The scenario of [`Inputs::session`] has these hours.
    pub fn with_hours(
        mut self,
        from: Option<SimTime>,
        to: Option<SimTime>,
    ) -> Result<Self, String> {
        let (open, close) = (self.scenario.session_start, self.scenario.session_end);
        let (start, end) = (from.unwrap_or(open), to.unwrap_or(close));
        if start < open || end > close || start >= end {
            return Err(format!(
                "cannot play from {start} to {end}: the day goes from {open} to {close}"
            ));
        }
        let step = self.scenario.step_ms;
        if (start.0 - open.0) % step != 0 || (end.0 - open.0) % step != 0 {
            return Err(format!("{start} to {end}: not on a step of the market"));
        }
        self.hours = [from, to];
        Ok(self)
    }

    /// The scenario has platforms: a `platforms.toml` in its directory under `dir`.
    pub fn has_platforms(&self, dir: &Path) -> bool {
        dir.join(&self.scenario.id).join("platforms.toml").exists()
    }

    /// The broker holds the platforms of `platforms.toml`, in the scenario's directory under
    /// `dir`, which the fingerprint then covers; or not.
    pub fn with_platforms(mut self, dir: &Path, on: bool) -> Result<Self, String> {
        if on {
            let text = read_platforms(&dir.join(&self.scenario.id)).map_err(|e| e.to_string())?;
            let specs = platforms_from_str(&text, &self.scenario).map_err(|e| e.to_string())?;
            self.fingerprint = sha256(&[&self.fingerprint, &text]);
            self.platforms = Some(specs);
        }
        Ok(self)
    }

    /// [`Inputs::load`] for a recorded session: they loaded then, so a failure now means
    /// that they changed.
    pub fn load_recorded(dir: &Path, id: &str, fixings: &Path) -> Result<Self, String> {
        Self::load(dir, id, fixings)
            .map_err(|e| format!("the inputs changed since recording and no longer load: {e}"))
    }

    /// SHA-256 (hex) of `scenario.toml`, `drivers.csv` and the fixings visible at the
    /// scenario date: a month published later does not change it.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Builds the session: the scenario, the seed (the scenario's by default), the sim.
    pub fn session(
        mut self,
        seed: Option<u64>,
        auctions: bool,
    ) -> Result<(Scenario, u64, Sim<ReplaySource>), String> {
        let seed = seed.unwrap_or(self.scenario.default_seed);
        let sim = build_session(
            &self.scenario,
            seed,
            &self.fixings,
            MarketParams::default(),
            auctions,
        )?;
        let sim = match &self.banks {
            Some((file, code)) => {
                let banks = file.seated(code, seed).map_err(|e| e.to_string())?;
                sim.with_banks(&banks, code)?
            }
            None => sim,
        };
        let sim = match &self.policies {
            Some(texts) => sim.with_policies(true).with_policy_texts(texts)?,
            None => sim,
        };
        let [from, to] = self.hours;
        let sim = match to {
            Some(to) => sim.with_close(to),
            None => sim,
        };
        // Only now: the market is that of the whole day.
        let s = &mut self.scenario;
        s.session_start = from.unwrap_or(s.session_start);
        s.session_end = to.unwrap_or(s.session_end);
        let sim = match self.platforms {
            Some(specs) => sim.with_platforms(specs),
            None => sim,
        };
        Ok((self.scenario, seed, sim))
    }
}

fn fingerprint(text: &ScenarioText, visible: &FixingSeries) -> String {
    let mut fixings = String::new();
    for (month, level) in visible.iter() {
        fixings.push_str(&format!("{month},{level}\n"));
    }
    sha256(&[&text.scenario, &text.drivers, &fixings])
}

fn sha256(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    // Lengths keep the parts apart.
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Why a re-run differs from what was recorded, from the fingerprint in the header and
/// the one of the inputs on disk. Only for streams that differ: equal streams need none.
pub fn diverged(recorded: Option<&str>, current: &str) -> String {
    let short = |f: &str| f.chars().take(12).collect::<String>();
    match recorded {
        Some(r) if r == current => "the inputs are the ones recorded, so the engine changed \
             since recording (or the journal was edited)"
            .into(),
        Some(r) => format!(
            "the inputs changed since recording (scenario.toml, drivers.csv or the visible \
             fixings: recorded {}, now {})",
            short(r),
            short(current)
        ),
        None => "the journal's inputs are not pinned (recorded before they were): the \
             scenario, the fixings or the engine changed since recording"
            .into(),
    }
}
