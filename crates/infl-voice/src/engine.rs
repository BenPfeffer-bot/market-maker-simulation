//! Speaking one call: cache → primary engine (ElevenLabs) → fallback (Piper) → text only.
//!
//! The primary engine is skipped when it has no key, failed recently (30 s back-off),
//! or the character budget is spent. Time is injected so the policy is testable.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::Lang;

/// After a primary-engine failure, use the fallback for this long.
pub const BACKOFF: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceError {
    /// Not configured (no key, no binary, no model).
    Unavailable(String),
    Network(String),
    /// No audio within the first-chunk deadline.
    Timeout,
    /// Audio started then failed; the call is abandoned.
    Interrupted(String),
}

impl std::fmt::Display for VoiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VoiceError::Unavailable(m) => write!(f, "unavailable: {m}"),
            VoiceError::Network(m) => write!(f, "network: {m}"),
            VoiceError::Timeout => write!(f, "first audio too slow"),
            VoiceError::Interrupted(m) => write!(f, "interrupted: {m}"),
        }
    }
}

/// Receives PCM chunks: mono i16 samples at the given rate.
pub type Sink<'a> = dyn FnMut(&[i16], u32) + 'a;

/// A text-to-speech engine.
pub trait VoiceEngine: Send {
    /// Short name for the status line and logs: "eleven", "piper".
    fn name(&self) -> &'static str;
    /// Identifies the voice for the cache key (engine, voice, model).
    fn cache_id(&self) -> String;
    /// Speaks `text`, streaming PCM into `sink` as it arrives.
    fn speak(&mut self, text: &str, lang: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError>;
}

/// On-disk PCM cache of whole calls (prices repeat). File: rate (u32 LE) + samples (i16 LE).
pub struct PcmCache {
    dir: PathBuf,
}

impl PcmCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, id: &str, lang: Lang, text: &str) -> PathBuf {
        let mut h = Sha256::new();
        for part in [id, &format!("{lang:?}"), text] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(format!("{hex}.pcm"))
    }

    pub fn get(&self, id: &str, lang: Lang, text: &str) -> Option<(u32, Vec<i16>)> {
        let bytes = std::fs::read(self.path(id, lang, text)).ok()?;
        let (head, body) = bytes.split_at_checked(4)?;
        let rate = u32::from_le_bytes(head.try_into().ok()?);
        let samples = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        Some((rate, samples))
    }

    /// Best effort: a cache that cannot be written only costs a future miss.
    pub fn put(&self, id: &str, lang: Lang, text: &str, rate: u32, samples: &[i16]) {
        let mut bytes = Vec::with_capacity(4 + samples.len() * 2);
        bytes.extend_from_slice(&rate.to_le_bytes());
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        // Write then rename, so a crash never leaves a truncated clip under the final name.
        let path = self.path(id, lang, text);
        let tmp = path.with_extension("pcm.tmp");
        let _ = std::fs::create_dir_all(&self.dir)
            .and_then(|()| std::fs::write(&tmp, bytes))
            .and_then(|()| std::fs::rename(&tmp, &path));
    }
}

/// Character budget: a token bucket per minute plus a session cap (cache hits are free).
#[derive(Clone, Debug)]
pub struct Budget {
    pub per_min: u32,
    pub session: u32,
    used: u32,
    tokens: f64,
    last: Option<Instant>,
}

impl Budget {
    pub fn new(per_min: u32, session: u32) -> Self {
        Self {
            per_min,
            session,
            used: 0,
            tokens: f64::from(per_min),
            last: None,
        }
    }

    /// Consumes `chars` if both limits allow it.
    pub fn take(&mut self, chars: u32, now: Instant) -> bool {
        let cap = f64::from(self.per_min);
        if let Some(last) = self.last {
            let dt = now.saturating_duration_since(last).as_secs_f64();
            self.tokens = (self.tokens + dt * cap / 60.0).min(cap);
        }
        self.last = Some(now);
        let need = f64::from(chars);
        if self.used.saturating_add(chars) > self.session || self.tokens < need {
            return false;
        }
        self.tokens -= need;
        self.used += chars;
        true
    }

    /// Gives back characters taken for a request that produced no audio.
    pub fn refund(&mut self, chars: u32) {
        self.used = self.used.saturating_sub(chars);
        self.tokens = (self.tokens + f64::from(chars)).min(f64::from(self.per_min));
    }

    pub fn used(&self) -> u32 {
        self.used
    }
}

/// How a call was played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spoken {
    /// "cache", a primary or fallback engine name, or "text".
    pub engine: &'static str,
    /// Time from the start of `speak` to the first audio chunk.
    pub first_audio: Option<Duration>,
    /// Why the primary engine was not used, if it was skipped or failed.
    pub note: Option<String>,
}

pub struct Chain {
    pub primary: Option<Box<dyn VoiceEngine>>,
    pub fallback: Option<Box<dyn VoiceEngine>>,
    pub cache: Option<PcmCache>,
    pub budget: Budget,
    backoff_until: Option<Instant>,
}

impl Chain {
    pub fn new(
        primary: Option<Box<dyn VoiceEngine>>,
        fallback: Option<Box<dyn VoiceEngine>>,
        cache: Option<PcmCache>,
        budget: Budget,
    ) -> Self {
        Self {
            primary,
            fallback,
            cache,
            budget,
            backoff_until: None,
        }
    }

    /// Opens the primary engine's connection with a short silent call (the first HTTPS
    /// request pays the TLS handshake). A failure starts the back-off, so a dead network
    /// is detected before the first real call.
    pub fn warm_up(&mut self, text: &str, lang: Lang) {
        let Some(p) = self.primary.as_mut() else {
            return;
        };
        let chars = text.chars().count() as u32;
        if self.budget.take(chars, Instant::now())
            && p.speak(text, lang, &mut |_: &[i16], _: u32| {}).is_err()
        {
            self.budget.refund(chars);
            self.backoff_until = Some(Instant::now() + BACKOFF);
        }
    }

    /// Plays `text` through the first engine that works. `clock` gives the current time.
    pub fn speak(
        &mut self,
        text: &str,
        lang: Lang,
        clock: &dyn Fn() -> Instant,
        sink: &mut Sink<'_>,
    ) -> Spoken {
        let start = clock();
        let elapsed = || Some(clock().saturating_duration_since(start));
        let cache = self.cache.as_ref();
        if let Some(p) = self.primary.as_deref()
            && play_cached(cache, p, text, lang, sink)
        {
            return Spoken::new("cache", elapsed(), None);
        }
        let mut note = None;
        if let Some(p) = self.primary.as_deref_mut() {
            let now = clock();
            let chars = text.chars().count() as u32;
            if self.backoff_until.is_some_and(|until| now < until) {
                note = Some("backing off after an error".to_string());
            } else if !self.budget.take(chars, now) {
                note = Some("character budget spent".to_string());
            } else {
                let (first, res) = run_engine(p, cache, text, lang, &elapsed, sink);
                match res {
                    Ok(()) => return Spoken::new(p.name(), first, None),
                    Err(e) => {
                        self.backoff_until = Some(clock() + BACKOFF);
                        if first.is_some() {
                            // Audio already started: abandon this call rather than repeat it.
                            return Spoken::new(p.name(), first, Some(e.to_string()));
                        }
                        self.budget.refund(chars); // nothing was synthesized
                        note = Some(e.to_string());
                    }
                }
            }
        }
        if let Some(f) = self.fallback.as_deref_mut() {
            if play_cached(cache, f, text, lang, sink) {
                return Spoken::new(f.name(), elapsed(), note);
            }
            let (first, res) = run_engine(f, cache, text, lang, &elapsed, sink);
            match res {
                Ok(()) => return Spoken::new(f.name(), first, note),
                Err(e) => note = note.or(Some(e.to_string())),
            }
        }
        Spoken::new("text", None, note)
    }
}

impl Spoken {
    fn new(engine: &'static str, first_audio: Option<Duration>, note: Option<String>) -> Self {
        Self {
            engine,
            first_audio,
            note,
        }
    }
}

/// Plays `engine`'s cached audio for `text`, if the cache holds it.
fn play_cached(
    cache: Option<&PcmCache>,
    engine: &dyn VoiceEngine,
    text: &str,
    lang: Lang,
    sink: &mut Sink<'_>,
) -> bool {
    match cache.and_then(|c| c.get(&engine.cache_id(), lang, text)) {
        Some((rate, pcm)) => {
            sink(&pcm, rate);
            true
        }
        None => false,
    }
}

/// Streams `engine`'s audio to `sink` and caches it once complete. Returns the time to
/// the first chunk (from `elapsed`) and the engine's result.
fn run_engine(
    engine: &mut dyn VoiceEngine,
    cache: Option<&PcmCache>,
    text: &str,
    lang: Lang,
    elapsed: &dyn Fn() -> Option<Duration>,
    sink: &mut Sink<'_>,
) -> (Option<Duration>, Result<(), VoiceError>) {
    let (mut first, mut buf, mut rate) = (None, Vec::new(), 0);
    let res = engine.speak(text, lang, &mut |chunk: &[i16], r: u32| {
        if first.is_none() {
            first = elapsed();
        }
        rate = r;
        buf.extend_from_slice(chunk);
        sink(chunk, r);
    });
    // Cache only real, complete audio (an empty 200 must not silence a call forever).
    if let Some(c) = cache.filter(|_| res.is_ok() && first.is_some() && rate > 0) {
        c.put(&engine.cache_id(), lang, text, rate, &buf);
    }
    (first, res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Fake {
        name: &'static str,
        fail: Option<VoiceError>,
        calls: Arc<AtomicU32>,
    }

    impl VoiceEngine for Fake {
        fn name(&self) -> &'static str {
            self.name
        }
        fn cache_id(&self) -> String {
            format!("fake:{}", self.name)
        }
        fn speak(
            &mut self,
            _text: &str,
            _lang: Lang,
            sink: &mut Sink<'_>,
        ) -> Result<(), VoiceError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.fail {
                Some(e) => Err(e.clone()),
                None => {
                    sink(&[1, 2, 3], 24_000);
                    sink(&[4], 24_000);
                    Ok(())
                }
            }
        }
    }

    fn fake(
        name: &'static str,
        fail: Option<VoiceError>,
    ) -> (Box<dyn VoiceEngine>, Arc<AtomicU32>) {
        let calls = Arc::new(AtomicU32::new(0));
        (
            Box::new(Fake {
                name,
                fail,
                calls: calls.clone(),
            }),
            calls,
        )
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("infl-voice-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Speaks once and returns (how, samples played).
    fn say(chain: &mut Chain, text: &str, now: Instant) -> (Spoken, Vec<i16>) {
        let mut got = Vec::new();
        let spoken = chain.speak(text, Lang::Fr, &|| now, &mut |s: &[i16], _| {
            got.extend_from_slice(s)
        });
        (spoken, got)
    }

    #[test]
    fn cache_round_trip() {
        let c = PcmCache::new(temp_dir("cache"));
        assert!(c.get("eleven:v:m", Lang::Fr, "cinq ans").is_none());
        c.put("eleven:v:m", Lang::Fr, "cinq ans", 24_000, &[1, -2, 3]);
        assert_eq!(
            c.get("eleven:v:m", Lang::Fr, "cinq ans"),
            Some((24_000, vec![1, -2, 3]))
        );
        assert!(
            c.get("eleven:v:m", Lang::En, "cinq ans").is_none(),
            "language is part of the key"
        );
    }

    #[test]
    fn primary_then_cache() {
        let (p, calls) = fake("eleven", None);
        let mut chain = Chain::new(
            Some(p),
            None,
            Some(PcmCache::new(temp_dir("primary"))),
            Budget::new(1500, 20_000),
        );
        let now = Instant::now();
        let (s, got) = say(&mut chain, "cinq ans", now);
        assert_eq!(s.engine, "eleven");
        assert_eq!(got, [1, 2, 3, 4]);
        assert_eq!(s.first_audio, Some(Duration::ZERO));
        let (s, got) = say(&mut chain, "cinq ans", now);
        assert_eq!(s.engine, "cache");
        assert_eq!(got, [1, 2, 3, 4]);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a cache hit does not call the engine"
        );
        assert_eq!(chain.budget.used(), 8, "only the miss is billed");
    }

    #[test]
    fn fallback_audio_is_cached_too() {
        let (p, _) = fake("eleven", Some(VoiceError::Network("down".into())));
        let (f, calls) = fake("piper", None);
        let mut chain = Chain::new(
            Some(p),
            Some(f),
            Some(PcmCache::new(temp_dir("fallback"))),
            Budget::new(1500, 20_000),
        );
        let now = Instant::now();
        let (s, got) = say(&mut chain, "dix ans", now);
        assert_eq!((s.engine, got), ("piper", vec![1, 2, 3, 4]));
        let (s, got) = say(&mut chain, "dix ans", now);
        assert_eq!((s.engine, got), ("piper", vec![1, 2, 3, 4]));
        assert!(s.note.is_some(), "still says why the primary was skipped");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "second call from the cache"
        );
    }

    #[test]
    fn empty_audio_is_not_cached() {
        struct Mute;
        impl VoiceEngine for Mute {
            fn name(&self) -> &'static str {
                "eleven"
            }
            fn cache_id(&self) -> String {
                "mute".into()
            }
            fn speak(&mut self, _: &str, _: Lang, _: &mut Sink<'_>) -> Result<(), VoiceError> {
                Ok(())
            }
        }
        let dir = temp_dir("empty");
        let mut chain = Chain::new(
            Some(Box::new(Mute)),
            None,
            Some(PcmCache::new(&dir)),
            Budget::new(1500, 20_000),
        );
        say(&mut chain, "cinq ans", Instant::now());
        assert!(
            PcmCache::new(&dir)
                .get("mute", Lang::Fr, "cinq ans")
                .is_none()
        );
    }

    #[test]
    fn failure_falls_back_and_backs_off() {
        let (p, pcalls) = fake("eleven", Some(VoiceError::Network("down".into())));
        let (f, fcalls) = fake("piper", None);
        let mut chain = Chain::new(Some(p), Some(f), None, Budget::new(1500, 20_000));
        let t0 = Instant::now();
        let (s, got) = say(&mut chain, "dix ans", t0);
        assert_eq!(s.engine, "piper");
        assert_eq!(got, [1, 2, 3, 4]);
        assert!(s.note.unwrap().contains("network"));
        assert_eq!(chain.budget.used(), 0, "a failed request is not billed");
        // Within the back-off, the primary is not tried.
        let (s, _) = say(&mut chain, "dix ans", t0 + Duration::from_secs(10));
        assert_eq!(s.engine, "piper");
        assert_eq!(pcalls.load(Ordering::SeqCst), 1);
        // After it, the primary is tried again.
        say(&mut chain, "dix ans", t0 + BACKOFF + Duration::from_secs(1));
        assert_eq!(pcalls.load(Ordering::SeqCst), 2);
        assert_eq!(fcalls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn timeout_falls_back() {
        let (p, _) = fake("eleven", Some(VoiceError::Timeout));
        let (f, _) = fake("piper", None);
        let mut chain = Chain::new(Some(p), Some(f), None, Budget::new(1500, 20_000));
        assert_eq!(say(&mut chain, "x", Instant::now()).0.engine, "piper");
    }

    #[test]
    fn budget_exhaustion_uses_the_fallback() {
        let (p, pcalls) = fake("eleven", None);
        let (f, _) = fake("piper", None);
        let mut chain = Chain::new(Some(p), Some(f), None, Budget::new(1500, 10));
        let now = Instant::now();
        assert_eq!(say(&mut chain, "huit ans", now).0.engine, "eleven"); // 8 chars
        let (s, _) = say(&mut chain, "neuf ans", now); // 8 more > 10
        assert_eq!(s.engine, "piper");
        assert!(s.note.unwrap().contains("budget"));
        assert_eq!(pcalls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn nothing_available_is_text_only() {
        let (f, _) = fake("piper", Some(VoiceError::Unavailable("no binary".into())));
        let mut chain = Chain::new(None, Some(f), None, Budget::new(1500, 20_000));
        let (s, got) = say(&mut chain, "x", Instant::now());
        assert_eq!(s.engine, "text");
        assert!(got.is_empty());
    }

    #[test]
    fn token_bucket_refills_per_minute() {
        let mut b = Budget::new(60, 1000);
        let t0 = Instant::now();
        assert!(b.take(60, t0));
        assert!(!b.take(1, t0));
        assert!(
            b.take(10, t0 + Duration::from_secs(10)),
            "one char per second"
        );
        assert!(!b.take(5, t0 + Duration::from_secs(10)));
        assert_eq!(b.used(), 70);
    }
}
