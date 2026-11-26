//! ElevenLabs streaming text-to-speech over HTTP (design: one blocking request per call
//! on the voice thread, keep-alive agent, raw PCM streamed to the speaker).
//!
//! API (https://elevenlabs.io/docs/api-reference/text-to-speech/stream, read 2026-11-22):
//! `POST /v1/text-to-speech/{voice_id}/stream?output_format=pcm_24000`, header
//! `xi-api-key`, body `{text, model_id, language_code}`; PCM is 16-bit little-endian mono.
//! `eleven_flash_v2_5` is the ~100 ms model and does not normalise numbers by default.

use std::io::Read;
use std::time::Duration;

use crate::Lang;
use crate::engine::{Sink, VoiceEngine, VoiceError};

pub const DEFAULT_MODEL: &str = "eleven_flash_v2_5";
/// Output sample rate requested from the API.
pub const RATE: u32 = 24_000;
/// No response within this after sending the request → fall back (PLAN §5.3).
pub const FIRST_AUDIO_TIMEOUT: Duration = Duration::from_millis(600);

pub struct ElevenLabs {
    agent: ureq::Agent,
    key: String,
    voice: String,
    model: String,
    /// Test switch: behave as if the network were down.
    offline: bool,
}

impl ElevenLabs {
    pub fn new(key: String, voice: String, model: Option<String>) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(FIRST_AUDIO_TIMEOUT))
            .timeout_recv_response(Some(FIRST_AUDIO_TIMEOUT))
            .timeout_recv_body(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            key,
            voice,
            model: model.unwrap_or_else(|| DEFAULT_MODEL.to_string()),
            offline: false,
        }
    }

    /// Simulates a network cut (`--simulate-offline`).
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }
}

impl VoiceEngine for ElevenLabs {
    fn name(&self) -> &'static str {
        "eleven"
    }

    fn cache_id(&self) -> String {
        format!("eleven:{}:{}:{RATE}", self.voice, self.model)
    }

    fn speak(&mut self, text: &str, lang: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
        if self.offline {
            return Err(VoiceError::Network("simulated offline".into()));
        }
        let url = format!(
            "https://api.elevenlabs.io/v1/text-to-speech/{}/stream?output_format=pcm_{RATE}",
            self.voice
        );
        let body = serde_json::json!({
            "text": text,
            "model_id": self.model,
            "language_code": lang.code(),
        })
        .to_string();
        let resp = self
            .agent
            .post(&url)
            .header("xi-api-key", &self.key)
            .header("content-type", "application/json")
            .send(body)
            .map_err(|e| match e {
                ureq::Error::Timeout(_) => VoiceError::Timeout,
                // ureq errors never include request headers, so the key is not leaked.
                e => VoiceError::Network(e.to_string()),
            })?;
        let status = resp.status().as_u16();
        let mut reader = resp.into_body().into_reader();
        if status != 200 {
            let mut msg = String::new();
            let _ = reader.by_ref().take(300).read_to_string(&mut msg);
            return Err(VoiceError::Network(format!("HTTP {status}: {msg}")));
        }
        let mut buf = [0u8; 4096];
        let mut carry: Option<u8> = None;
        let mut started = false;
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if started => return Err(VoiceError::Interrupted(e.to_string())),
                Err(e) => return Err(VoiceError::Network(e.to_string())),
            };
            let samples = pcm_from_bytes(&mut carry, &buf[..n]);
            if !samples.is_empty() {
                started = true;
                sink(&samples, RATE);
            }
        }
    }
}

/// Little-endian 16-bit samples; an odd trailing byte is carried to the next chunk.
pub fn pcm_from_bytes(carry: &mut Option<u8>, bytes: &[u8]) -> Vec<i16> {
    let mut out = Vec::with_capacity(bytes.len() / 2 + 1);
    let mut it = bytes.iter().copied();
    if let Some(lo) = carry.take() {
        match it.next() {
            Some(hi) => out.push(i16::from_le_bytes([lo, hi])),
            None => {
                *carry = Some(lo);
                return out;
            }
        }
    }
    loop {
        match (it.next(), it.next()) {
            (Some(lo), Some(hi)) => out.push(i16::from_le_bytes([lo, hi])),
            (Some(lo), None) => {
                *carry = Some(lo);
                break;
            }
            _ => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_chunks_are_reassembled() {
        let mut carry = None;
        // Samples 1 and -2 as LE bytes split 3 + 1.
        let a = pcm_from_bytes(&mut carry, &[0x01, 0x00, 0xFE]);
        assert_eq!(a, [1]);
        let b = pcm_from_bytes(&mut carry, &[0xFF]);
        assert_eq!(b, [-2]);
        assert!(carry.is_none());
    }

    /// Live probe: needs `ELEVENLABS_API_KEY` and network. The first call pays the TLS
    /// handshake; the second reuses the connection (the app warms it up at startup).
    /// `cargo test -p infl-voice -- --ignored live_eleven --nocapture`
    #[test]
    #[ignore]
    fn live_eleven_warm_first_audio_under_a_second() {
        let key = std::env::var("ELEVENLABS_API_KEY").expect("key");
        let mut e = ElevenLabs::new(key, "JBFqnCBsd6RMkjVDRZzb".into(), None);
        let mut probe = |text: &str| {
            let t0 = std::time::Instant::now();
            let mut first = None;
            e.speak(text, Lang::Fr, &mut |_: &[i16], _| {
                first.get_or_insert(t0.elapsed());
            })
            .unwrap();
            first.unwrap()
        };
        let cold = probe("cinq ans");
        let warm = probe("cinq ans, un quatre-vingt-seize trois quarts");
        println!("first audio: cold {cold:?}, warm {warm:?}");
        assert!(warm < Duration::from_secs(1));
    }
}
