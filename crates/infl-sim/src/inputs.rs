//! What a session reads from disk, and its fingerprint for the journal header.

use std::collections::BTreeMap;
use std::path::Path;

use infl_core::{PrintKind, SimTime};
use infl_curves::FixingSeries;
use infl_data::ReplaySource;
use infl_market::MarketParams;
use infl_scenario::banks::{BankFile, bank_file_from_str, read_banks};
use infl_scenario::frcpi::{FrcpiSpec, frcpi_from_str, read_frcpi};
use infl_scenario::macro_prints::{MacroSpec, check_platforms, macro_from_str, read_macro};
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
    /// The FRCPI market and the FRCPIxT fixings, if it is on.
    frcpi: Option<(FrcpiSpec, FixingSeries)>,
    /// With bonds on, the sheet of the scenario's bonds.
    bonds: Option<infl_pricing::sheet::BondMarket>,
    /// The nominals have books of their own (needs the bonds).
    nominals: bool,
    /// Each linker has an iota book (needs the bonds).
    iotas: bool,
    /// The bonds of a family have switches (needs the bonds).
    switches: bool,
    /// The next twelve HICPxT prints have books.
    fixing_swaps: bool,
    /// Each pillar has a roll book.
    rolls: bool,
    /// With macro on, the prints of the scenario's `macro.toml`.
    macro_prints: Option<Vec<MacroSpec>>,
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
            frcpi: None,
            bonds: None,
            nominals: false,
            iotas: false,
            switches: false,
            fixing_swaps: false,
            rolls: false,
            macro_prints: None,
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

    /// With `on`, the FRCPI market of `frcpi.toml` (in the scenario's directory under `dir`) on the
    /// FRCPIxT fixings of `fr_fixings`, which the fingerprint then covers: the file, and the
    /// fixings known by INSEE's rule at the scenario date. Off: nothing is read and nothing
    /// changes.
    pub fn with_frcpi(mut self, dir: &Path, fr_fixings: &Path, on: bool) -> Result<Self, String> {
        if !on {
            self.frcpi = None;
            return Ok(self);
        }
        let text = read_frcpi(&dir.join(&self.scenario.id)).map_err(|e| e.to_string())?;
        let spec = frcpi_from_str(&text).map_err(|e| e.to_string())?;
        let csv = std::fs::read_to_string(fr_fixings)
            .map_err(|e| format!("{}: {e}", fr_fixings.display()))?;
        let fixings = FixingSeries::from_csv_str(&csv).map_err(|e| e.to_string())?;
        let mut visible = String::new();
        for (month, level) in fixings.known_by_m_plus_2(self.scenario.date).iter() {
            visible.push_str(&format!("{month},{level}\n"));
        }
        self.fingerprint = sha256(&[&self.fingerprint, &text, &visible]);
        self.frcpi = Some((spec, fixings));
        Ok(self)
    }

    /// With `on`, linkers and cash breakevens are tradable: reads `bonds.toml` of the scenario
    /// under `dir`, the euro-area fixings of `fixings` and the French ones of `fr_fixings`, which
    /// the fingerprint then covers. Off: nothing is read and nothing changes. A scenario without
    /// bonds is an error when on.
    pub fn with_bonds(
        mut self,
        dir: &Path,
        fixings: &Path,
        fr_fixings: &Path,
        on: bool,
    ) -> Result<Self, String> {
        if !on {
            self.bonds = None;
            return Ok(self);
        }
        let (market, texts) = crate::bonds::load_market(dir, &self.scenario, fixings, fr_fixings)?
            .ok_or_else(|| format!("scenario {} has no bonds.toml", self.scenario.id))?;
        let mut parts: Vec<&str> = vec![&self.fingerprint];
        parts.extend(texts.iter().map(String::as_str));
        self.fingerprint = sha256(&parts);
        self.bonds = Some(market);
        Ok(self)
    }

    /// With `on`, the nominals have books of their own and a breakeven's comparator is dealt
    /// at its book's mid (nominal book design); needs the bonds, read from the same files.
    pub fn with_nominals(mut self, on: bool) -> Result<Self, String> {
        if on && self.bonds.is_none() {
            return Err("the nominal book needs the bonds".into());
        }
        self.nominals = on;
        Ok(self)
    }

    /// With `on`, each linker has an iota book (iotas spec §1); needs the bonds.
    pub fn with_iotas(mut self, on: bool) -> Result<Self, String> {
        if on && self.bonds.is_none() {
            return Err("the iotas need the bonds".into());
        }
        self.iotas = on;
        Ok(self)
    }

    /// With `on`, the bonds of a family have switches (iotas spec §4), the nominals' with the
    /// nominal book; needs the bonds.
    pub fn with_switches(mut self, on: bool) -> Result<Self, String> {
        if on && self.bonds.is_none() {
            return Err("the switches need the bonds".into());
        }
        self.switches = on;
        Ok(self)
    }

    /// With `on`, the next twelve HICPxT prints have books (iotas spec §2), priced on the same
    /// fixings as the swaps.
    pub fn with_fixing_swaps(mut self, on: bool) -> Self {
        self.fixing_swaps = on;
        self
    }

    /// With `on`, each pillar has a ZC roll book (iotas spec §3), priced on the same curve.
    pub fn with_rolls(mut self, on: bool) -> Self {
        self.rolls = on;
        self
    }

    /// With `on`, the macro prints of `macro.toml` (in the scenario's directory under `dir`), which
    /// the fingerprint then covers. Off: nothing is read and nothing changes. A scenario without
    /// the file, or with a platform inside the window of one of its prints, is an error when on.
    /// After [`Inputs::with_platforms`].
    pub fn with_macro(mut self, dir: &Path, on: bool) -> Result<Self, String> {
        if !on {
            self.macro_prints = None;
            return Ok(self);
        }
        let text = read_macro(&dir.join(&self.scenario.id))?;
        let prints = macro_from_str(&text, &self.scenario)?;
        if let Some(platforms) = &self.platforms {
            check_platforms(&prints, platforms)?;
        }
        self.fingerprint = sha256(&[&self.fingerprint, &text]);
        self.macro_prints = Some(prints);
        Ok(self)
    }

    /// Whether the macro prints are on.
    pub fn macro_on(&self) -> bool {
        self.macro_prints.is_some()
    }

    /// The day a session plays for `seed`: the scenario, with its macro prints when they are on
    /// (synthetic actuals drawn for `seed`), national flashes before the EA flash of their second.
    pub fn day(&self, seed: u64) -> Scenario {
        let mut s = self.scenario.clone();
        if let Some(prints) = &self.macro_prints {
            let params = infl_market::MacroParams::default();
            // The EA flash first (from scenario.toml, or drawn given the fixed flashes), then the
            // flashes that read across into it, drawn jointly given its surprise and the fixed
            // ones, each given the ones drawn before.
            let (across, rest): (Vec<_>, Vec<_>) =
                prints.iter().partition(|p| p.kind.reads_across());
            let kinds = || across.iter().map(|p| p.kind);
            // Every fixed flash first, whatever its time: each draw is conditioned on all of them.
            let fixed: Vec<_> = across
                .iter()
                .filter(|p| p.actual.is_some())
                .map(|p| (p.kind, p.scheduled(seed, 0.0, 0.0).print.surprise()))
                .collect();
            let given_fixed = |mut g: infl_market::AcrossDraw| {
                for (kind, s) in &fixed {
                    g.took(&params, *kind, *s);
                }
                g
            };
            // A synthetic EA flash is drawn given the fixed flashes.
            let ea_draw = given_fixed(params.across_draw(0.0, kinds())).ea_draw();
            s.prints.extend(rest.iter().map(|p| match p.kind {
                PrintKind::HicpFlashHeadline => p.scheduled(seed, ea_draw.0, ea_draw.1),
                k => p.scheduled(seed, 0.0, params.sd(k)),
            }));
            let ea = s
                .prints
                .iter()
                .find(|p| p.print.kind == PrintKind::HicpFlashHeadline);
            let mut given =
                ea.map(|p| given_fixed(params.across_draw(p.print.surprise(), kinds())));
            for p in across {
                let (shift, sd) = params.synthetic_draw(p.kind, given.as_ref());
                let print = p.scheduled(seed, shift, sd);
                if let (Some(g), None) = (&mut given, p.actual) {
                    g.took(&params, p.kind, print.print.surprise());
                }
                s.prints.push(print);
            }
            // Stable: the read-across order within a second.
            s.prints
                .sort_by_key(|p| (p.time, !p.print.kind.reads_across()));
        }
        s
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
    /// scenario date (a month published later does not change it), and of the files the
    /// options read: `platforms.toml`, `banks.toml`, the bonds, the FRCPI or `macro.toml`.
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
        self.scenario = self.day(seed);
        let macro_on = self.macro_on();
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
        let sim = match &self.frcpi {
            Some((spec, fixings)) => sim.with_frcpi(spec, &self.scenario, fixings)?,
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
        let sim = sim.with_bonds(self.bonds)?.with_nominals(self.nominals)?;
        let sim = sim.with_iotas(self.iotas)?.with_switches(self.switches)?;
        let rates = (self.fixing_swaps, self.rolls);
        let sim = sim.with_rate_books(&self.scenario, &self.fixings, rates)?;
        let sim = sim.with_macro(macro_on);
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
            "the inputs changed since recording (scenario.toml, drivers.csv, the visible \
             fixings or a file an option reads, such as platforms.toml: recorded {}, now {})",
            short(r),
            short(current)
        ),
        None => "the journal's inputs are not pinned (recorded before they were): the \
             scenario, the fixings or the engine changed since recording"
            .into(),
    }
}
