//! Broker personas (CONTEXT.md "Persona"): language and word habits, plus which
//! synthesized voices speak them. Loaded from `config/voice.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Lang;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Persona {
    pub id: String,
    pub lang: Lang,
    /// ElevenLabs voice id (not a secret).
    #[serde(default)]
    pub eleven_voice_id: Option<String>,
    /// Piper `.onnx` voice model: in the folder of the voices (reference/voice.md), or a path.
    #[serde(default)]
    pub piper_model: Option<PathBuf>,
    /// French only: probability of « acheteur / vendeur » instead of “bid / offer” when a
    /// new single-sided price is called (user: both are used on Paris desks).
    #[serde(default)]
    pub french_side_words: f64,
}

impl Persona {
    /// A text-only persona for tests and `--voice off`.
    pub fn plain(lang: Lang) -> Self {
        Self {
            id: format!("plain-{lang:?}").to_lowercase(),
            lang,
            eleven_voice_id: None,
            piper_model: None,
            french_side_words: 0.0,
        }
    }
}

/// `config/voice.toml`: personas and limits (no secrets; the key comes from the env).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct VoiceConfig {
    pub default_persona: String,
    /// Character budget for ElevenLabs (cache hits are free).
    pub chars_per_min: u32,
    pub chars_per_session: u32,
    /// Piper executable (in the folder of the voices, a path, or a name on PATH), for an
    /// install without `venv/bin/python` in that folder.
    pub piper_binary: PathBuf,
    /// ElevenLabs model id (default: `eleven_flash_v2_5`).
    #[serde(default)]
    pub eleven_model: Option<String>,
    pub personas: Vec<Persona>,
}

impl VoiceConfig {
    /// `config/voice.toml` as it was when the program was built, for a run from elsewhere.
    pub fn builtin() -> Self {
        toml::from_str(include_str!("../../../config/voice.toml")).expect("config/voice.toml")
    }

    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn persona(&self, id: &str) -> Option<&Persona> {
        self.personas.iter().find(|p| p.id == id)
    }

    /// The first persona speaking `lang`.
    pub fn persona_for(&self, lang: Lang) -> Option<&Persona> {
        self.personas.iter().find(|p| p.lang == lang)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_config_loads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/voice.toml");
        let c = VoiceConfig::load(&path).unwrap();
        let p = c
            .persona(&c.default_persona)
            .expect("default persona exists");
        assert_eq!(p.lang, Lang::Fr);
        assert!(c.persona_for(Lang::En).is_some());
        assert_eq!(c, VoiceConfig::builtin());
        assert!(c.chars_per_min > 0 && c.chars_per_session >= c.chars_per_min);
    }
}
