//! Wiring the broker voice for a session: engines from `config/voice.toml`, the models where
//! `infl_voice::home` finds them, the cache under `data/cache/voice`.
//!
//! The local voice (Piper) needs no key. ElevenLabs, which is paid for, is used only if the
//! player turned it on in the settings; until then its key is not even read. The key comes from
//! the environment (or the git-ignored `.env`) and is never logged.

use std::path::{Path, PathBuf};

use infl_voice::eleven::ElevenLabs;
use infl_voice::engine::{Budget, Chain, PcmCache, VoiceEngine};
use infl_voice::home::Voices;
use infl_voice::piper::{Piper, PiperWorker};
use infl_voice::speaker::Audio;
use infl_voice::{Lang, Persona, VoiceConfig, VoiceHandle, VoiceStats, speaker};
use serde::{Deserialize, Serialize};

/// What the player chooses, kept between sessions; never in the journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoicePrefs {
    /// Folder of the models; empty: where they usually are.
    pub folder: String,
    /// ElevenLabs may speak. It is paid for: off by default.
    pub eleven: bool,
    /// Push to talk.
    pub talk: bool,
    /// Its key, by name.
    pub talk_key: String,
}

impl Default for VoicePrefs {
    fn default() -> Self {
        Self {
            folder: String::new(),
            eleven: false,
            talk: true,
            talk_key: "F4".into(),
        }
    }
}

impl VoicePrefs {
    pub fn voices(&self) -> Voices {
        let folder = self.folder.trim();
        Voices::standard((!folder.is_empty()).then(|| Path::new(folder)))
    }

    /// The key of ElevenLabs, if it may be used.
    pub fn key(&self) -> Option<String> {
        self.eleven.then(|| api_key(Path::new(".env"))).flatten()
    }
}

/// Everything needed to (re)start the voice thread, e.g. when the persona changes.
#[derive(Clone, Debug)]
pub struct VoiceSetup {
    pub config: VoiceConfig,
    /// Where the models are.
    pub voices: Voices,
    /// The player turned ElevenLabs on: without it a key is not used.
    pub eleven: bool,
    /// `--simulate-offline`: ElevenLabs behaves as if the network were down.
    pub offline: bool,
    pub cache_dir: PathBuf,
    /// Per-call latency log.
    pub log: Option<PathBuf>,
    pub audio: Audio,
}

impl VoiceSetup {
    pub fn new(config: VoiceConfig, prefs: &VoicePrefs) -> Self {
        Self {
            config,
            voices: prefs.voices(),
            eleven: prefs.eleven,
            offline: false,
            cache_dir: PathBuf::from("data/cache/voice"),
            log: None,
            audio: Audio::Device,
        }
    }
}

/// Who speaks, in the status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// `--voice off`.
    Off,
    Local,
    Eleven,
    NoModel,
}

impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Status::Off => "voice: off",
            Status::Local => "voice: local",
            Status::Eleven => "voice: ElevenLabs",
            Status::NoModel => "voice: no model, see reference/voice.md",
        }
    }
}

/// Who would speak for `persona`.
pub fn status(setup: Option<&VoiceSetup>, persona: &Persona, key: Option<&String>) -> Status {
    let Some(setup) = setup else {
        return Status::Off;
    };
    if setup.eleven && key.is_some() && persona.eleven_voice_id.is_some() {
        Status::Eleven
    } else if model(setup, persona).is_some() {
        Status::Local
    } else {
        Status::NoModel
    }
}

/// What the status line adds to it: the last call.
pub fn detail(stats: &VoiceStats) -> String {
    if stats.muted {
        return "MUTED".into();
    }
    let latency = stats.last_latency_ms.map(|ms| format!("{ms} ms"));
    let mut parts: Vec<String> = latency.into_iter().collect();
    if stats.chars_used > 0 {
        parts.push(format!("{} chars", stats.chars_used));
    }
    parts.join(" · ")
}

/// `ELEVENLABS_API_KEY` from the environment, else from `.env` (KEY=VALUE lines).
/// The value is never logged.
pub fn api_key(dotenv: &Path) -> Option<String> {
    if let Ok(k) = std::env::var("ELEVENLABS_API_KEY")
        && !k.trim().is_empty()
    {
        return Some(k.trim().to_string());
    }
    let text = std::fs::read_to_string(dotenv).ok()?;
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("ELEVENLABS_API_KEY="))
        .map(|v| v.trim().trim_matches(['"', '\'']).to_string())
        .find(|v| !v.is_empty())
}

type Engine = Option<Box<dyn VoiceEngine>>;

/// The local voice of `persona`.
fn model(setup: &VoiceSetup, persona: &Persona) -> Option<PathBuf> {
    setup.voices.find(persona.piper_model.as_ref()?)
}

/// Piper, loaded once and for all if its interpreter is there, else run at each call.
fn piper(setup: &VoiceSetup, model: &Path) -> Engine {
    let python = setup.voices.find("venv/bin/python");
    let worker = python.and_then(|p| PiperWorker::new(p, model).ok());
    if let Some(w) = worker {
        return Some(Box::new(w));
    }
    let binary = &setup.config.piper_binary;
    let binary = setup.voices.find(binary).unwrap_or_else(|| binary.clone());
    Piper::new(binary, model)
        .ok()
        .map(|p| Box::new(p) as Box<dyn VoiceEngine>)
}

/// Engines for `persona`: ElevenLabs if it is turned on and a key and a voice id are set, Piper
/// if its model is there.
fn engines(setup: &VoiceSetup, persona: &Persona, key: Option<String>) -> (Engine, Engine) {
    let primary = match (key.filter(|_| setup.eleven), &persona.eleven_voice_id) {
        (Some(key), Some(voice)) => {
            let mut e = ElevenLabs::new(key, voice.clone(), setup.config.eleven_model.clone());
            e.set_offline(setup.offline);
            Some(Box::new(e) as Box<dyn VoiceEngine>)
        }
        _ => None,
    };
    let fallback = model(setup, persona).and_then(|m| piper(setup, &m));
    (primary, fallback)
}

/// A short phrase sent silently at start-up / on a switch to open the connection.
fn warm_up(persona: &Persona) -> Option<(String, Lang)> {
    let five = infl_core::Tenor::years(5)?;
    Some((infl_voice::words::tenor(five, persona.lang), persona.lang))
}

/// Starts the voice thread for `persona` (text only if no engine is available).
pub fn start(setup: &VoiceSetup, persona: &Persona, key: Option<String>) -> VoiceHandle {
    let (primary, fallback) = engines(setup, persona, key);
    let chain = Chain::new(
        primary,
        fallback,
        Some(PcmCache::new(&setup.cache_dir)),
        Budget::new(setup.config.chars_per_min, setup.config.chars_per_session),
    );
    speaker::spawn(chain, setup.log.clone(), setup.audio, warm_up(persona))
}

/// Switches a running voice to `persona`, keeping its budget and cache.
pub fn switch(handle: &VoiceHandle, setup: &VoiceSetup, persona: &Persona, key: Option<String>) {
    let (primary, fallback) = engines(setup, persona, key);
    handle.set_engines(primary, fallback, warm_up(persona));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_from_dotenv_when_env_is_empty() {
        if std::env::var("ELEVENLABS_API_KEY").is_ok_and(|k| !k.is_empty()) {
            return; // the env wins; nothing to check here
        }
        let p = std::env::temp_dir().join(format!("infl-dotenv-{}", std::process::id()));
        // Put together here: an assignment in the source would look like a secret.
        let line = format!("ELEVENLABS_API_KEY={:?}", "not a key");
        std::fs::write(&p, format!("# comment\nOTHER=1\n{line}\n")).unwrap();
        assert_eq!(api_key(&p).as_deref(), Some("not a key"));
        std::fs::write(&p, "ELEVENLABS_API_KEY=\n").unwrap();
        assert_eq!(api_key(&p), None);
        assert_eq!(api_key(Path::new("/nonexistent/.env")), None);
    }

    fn setup(voices: Voices, prefs: &VoicePrefs) -> VoiceSetup {
        VoiceSetup {
            voices,
            ..VoiceSetup::new(VoiceConfig::builtin(), prefs)
        }
    }

    #[test]
    fn a_key_is_not_used_unless_the_player_turned_it_on() {
        let off = VoicePrefs::default();
        assert!(!off.eleven && off.key().is_none());
        let key = || Some("sk_test".to_string());
        for persona in &VoiceConfig::builtin().personas {
            let s = setup(Voices::default(), &off);
            assert!(engines(&s, persona, key()).0.is_none());
            assert_eq!(status(Some(&s), persona, key().as_ref()), Status::NoModel);
            let on = VoicePrefs {
                eleven: true,
                ..off.clone()
            };
            let s = setup(Voices::default(), &on);
            assert!(engines(&s, persona, key()).0.is_some());
            assert!(engines(&s, persona, None).0.is_none());
            assert_eq!(status(Some(&s), persona, key().as_ref()), Status::Eleven);
            assert_eq!(status(Some(&s), persona, None), Status::NoModel);
        }
    }

    #[test]
    fn the_local_voice_needs_its_model_only_and_says_so() {
        let dir = std::env::temp_dir().join(format!("infl-voices-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data/voices")).unwrap();
        let look = || Voices::look(None, None, [dir.join("target/release")]);
        let config = VoiceConfig::builtin();
        let persona = config.persona(&config.default_persona).unwrap();
        let prefs = VoicePrefs::default();
        let before = setup(look(), &prefs);
        assert_eq!(status(Some(&before), persona, None), Status::NoModel);
        assert_eq!(
            Status::NoModel.text(),
            "voice: no model, see reference/voice.md"
        );
        assert!(engines(&before, persona, None).1.is_none());

        let model = persona.piper_model.clone().unwrap();
        assert!(model.is_relative(), "found wherever the voices are");
        let model = dir.join("data/voices").join(model);
        std::fs::write(&model, "x").unwrap();
        let config = format!("{}.json", model.display());
        std::fs::write(config, r#"{"audio":{"sample_rate":22050}}"#).unwrap();
        let after = setup(look(), &prefs);
        assert_eq!(status(Some(&after), persona, None), Status::Local);
        assert_eq!(Status::Local.text(), "voice: local");
        assert!(engines(&after, persona, None).1.is_some());
        assert_eq!(status(None, persona, None), Status::Off);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_was_saved_before_these_settings_reads_as_the_default() {
        let p: VoicePrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(p, VoicePrefs::default());
        assert!(!p.eleven);
    }
}
