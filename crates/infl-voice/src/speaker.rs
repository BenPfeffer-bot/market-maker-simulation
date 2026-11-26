//! The voice thread: queue → chain → speakers. The UI only holds a [`VoiceHandle`], whose
//! methods never block (an unbounded channel), so a slow or dead network never touches
//! the frame loop or the sim.

use std::io::Write;
use std::num::NonZero;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Lang;
use crate::announcer::{Call, CallKey};
use crate::engine::{Chain, VoiceEngine};
use crate::queue::{Queue, rank};

/// What the status line shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceStats {
    /// Engine of the last call: "eleven", "cache", "piper", "text".
    pub engine: String,
    /// From `say` to the first audio of the last spoken call.
    pub last_latency_ms: Option<u64>,
    pub chars_used: u32,
    pub dropped: u64,
    pub muted: bool,
    /// Why the primary engine was skipped or failed on the last call.
    pub note: Option<String>,
    /// False when no audio device could be opened (calls stay text-only).
    pub audio_device: bool,
    pub spoken: u64,
    /// A call is being said.
    pub speaking: bool,
    /// The thread has started.
    pub alive: bool,
}

/// Engines for a new persona: (primary, fallback, warm-up text).
type Engines = (
    Option<Box<dyn VoiceEngine>>,
    Option<Box<dyn VoiceEngine>>,
    Option<(String, Lang)>,
);

enum Msg {
    Say(Call, Instant),
    Mute(bool),
    /// The player speaks: nothing is said meanwhile.
    Hush(bool),
    /// Switch engines (persona change) keeping the budget and the cache.
    Engines(Engines),
    Shutdown,
}

/// Cheap, non-blocking handle to the voice thread. Dropping it stops the thread.
pub struct VoiceHandle {
    tx: Sender<Msg>,
    stats: Arc<Mutex<VoiceStats>>,
}

impl VoiceHandle {
    pub fn say(&self, call: Call) {
        let _ = self.tx.send(Msg::Say(call, Instant::now()));
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.tx.send(Msg::Mute(muted));
    }

    /// Nothing is said while the player speaks; what waits gets old.
    pub fn hush(&self, on: bool) {
        let _ = self.tx.send(Msg::Hush(on));
    }

    /// Replaces the engines (new persona). The character budget, back-off and cache are
    /// kept, so switching voices never resets the spending limits; the call being played
    /// is cut and pending calls are dropped.
    pub fn set_engines(
        &self,
        primary: Option<Box<dyn VoiceEngine>>,
        fallback: Option<Box<dyn VoiceEngine>>,
        warm_up: Option<(String, Lang)>,
    ) {
        let _ = self.tx.send(Msg::Engines((primary, fallback, warm_up)));
    }

    pub fn stats(&self) -> VoiceStats {
        self.stats.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for VoiceHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// Where PCM goes. The real one plays through the default output device.
trait Output {
    fn play(&mut self, samples: &[i16], rate: u32);
    /// Still playing something handed to `play`.
    fn busy(&self) -> bool;
    /// Cuts what is playing (mute, voice switch, shutdown).
    fn interrupt(&mut self);
}

struct Speakers {
    _device: rodio::MixerDeviceSink,
    player: rodio::Player,
}

impl Speakers {
    fn open() -> Option<Self> {
        let mut device = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
        device.log_on_drop(false);
        let player = rodio::Player::connect_new(device.mixer());
        Some(Self {
            _device: device,
            player,
        })
    }
}

impl Output for Speakers {
    fn play(&mut self, samples: &[i16], rate: u32) {
        let Some(rate) = NonZero::new(rate) else {
            return;
        };
        let data: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32_768.0).collect();
        self.player.append(rodio::buffer::SamplesBuffer::new(
            NonZero::<u16>::MIN,
            rate,
            data,
        ));
    }
    fn busy(&self) -> bool {
        !self.player.empty()
    }
    fn interrupt(&mut self) {
        // `clear` empties the queue and pauses; resume for the next call.
        self.player.clear();
        self.player.play();
    }
}

/// No device (headless, CI): engines still run, audio is discarded.
struct Silent;

impl Output for Silent {
    fn play(&mut self, _: &[i16], _: u32) {}
    fn busy(&self) -> bool {
        false
    }
    fn interrupt(&mut self) {}
}

/// Nothing is heard, but a call takes the time it takes to say: to measure latencies.
#[derive(Default)]
struct Paced {
    until: Option<Instant>,
}

impl Output for Paced {
    fn play(&mut self, samples: &[i16], rate: u32) {
        let now = Instant::now();
        let from = self.until.filter(|t| *t > now).unwrap_or(now);
        let said = samples.len() as f64 / f64::from(rate.max(1));
        self.until = Some(from + Duration::from_secs_f64(said));
    }
    fn busy(&self) -> bool {
        self.until.is_some_and(|t| t > Instant::now())
    }
    fn interrupt(&mut self) {
        self.until = None;
    }
}

/// Where the voice goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Audio {
    #[default]
    Device,
    /// Nothing is played, nothing waits.
    Off,
    /// Nothing is played, but each call takes its time.
    Paced,
}

/// Starts the voice thread. `log`: append one line per call (engine, latency, text).
/// `warm_up`: a short text sent silently first to open the primary engine's connection.
pub fn spawn(
    mut chain: Chain,
    log: Option<PathBuf>,
    audio: Audio,
    warm_up: Option<(String, Lang)>,
) -> VoiceHandle {
    let (tx, rx) = mpsc::channel();
    let stats = Arc::new(Mutex::new(VoiceStats::default()));
    let shared = stats.clone();
    std::thread::Builder::new()
        .name("voice".into())
        .spawn(move || {
            // The audio device must be opened on this thread (it is not Send on all hosts).
            let device = match audio {
                Audio::Device => Speakers::open(),
                Audio::Off | Audio::Paced => None,
            };
            let unheard = audio == Audio::Device && device.is_none();
            let out: Box<dyn Output> = match (device, audio) {
                (Some(s), _) => Box::new(s),
                (None, Audio::Paced) => Box::new(Paced::default()),
                (None, _) => Box::new(Silent),
            };
            update(&shared, |s| {
                s.audio_device = !unheard && audio != Audio::Off;
                s.alive = true;
            });
            if unheard {
                // Nobody would hear it: do not spend the paid engine's budget.
                chain.primary = None;
            }
            if let Some((text, lang)) = warm_up {
                chain.warm_up(&text, lang);
            }
            run(rx, chain, out, shared, log, unheard);
        })
        .expect("spawn voice thread");
    VoiceHandle { tx, stats }
}

fn run(
    rx: Receiver<Msg>,
    mut chain: Chain,
    mut out: Box<dyn Output>,
    stats: Arc<Mutex<VoiceStats>>,
    log: Option<PathBuf>,
    unheard: bool,
) {
    let mut st = State {
        queue: Queue::default(),
        muted: false,
        hushed: false,
        saying: None,
        unheard,
    };
    let mut log = log.and_then(|p| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .ok()
    });
    loop {
        // Wait for work only when idle; otherwise just drain what arrived meanwhile.
        let first = if st.queue.is_empty() || st.hushed {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            None
        };
        for msg in first.into_iter().chain(rx.try_iter()) {
            if st.handle(msg, &mut chain, out.as_mut()) == Flow::Stop {
                return;
            }
        }
        // While the player speaks, what waits is not even taken.
        let next = match st.hushed {
            true => None,
            false => st.queue.pop(Instant::now()),
        };
        let Some((call, said_at)) = next else {
            update(&stats, |s| {
                s.muted = st.muted;
                s.dropped = st.queue.dropped();
            });
            continue;
        };
        let start = Instant::now();
        st.saying = Some(call.key);
        update(&stats, |s| s.speaking = true);
        let spoken = chain.speak(&call.text, call.lang, &Instant::now, &mut |pcm, rate| {
            out.play(pcm, rate)
        });
        // While the call plays, keep listening: mute, a voice switch or shutdown cut it.
        while out.busy() {
            match rx.recv_timeout(Duration::from_millis(30)) {
                Ok(msg) => {
                    if st.handle(msg, &mut chain, out.as_mut()) == Flow::Stop {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    out.interrupt();
                    return;
                }
            }
        }
        st.saying = None;
        let latency = spoken
            .first_audio
            .map(|d| (start.saturating_duration_since(said_at) + d).as_millis() as u64);
        if let Some(f) = log.as_mut() {
            let _ = writeln!(
                f,
                "{}\t{}\t{}\t{}\t{}",
                call.t,
                spoken.engine,
                latency.map(|l| l.to_string()).unwrap_or_else(|| "-".into()),
                spoken.note.as_deref().unwrap_or(""),
                call.text
            );
        }
        update(&stats, |s| {
            s.engine = spoken.engine.to_string();
            s.last_latency_ms = latency;
            s.chars_used = chain.budget.used();
            s.dropped = st.queue.dropped();
            s.muted = st.muted;
            s.note = spoken.note.clone();
            s.spoken += 1;
            s.speaking = false;
        });
    }
}

#[derive(PartialEq, Eq)]
enum Flow {
    Go,
    Stop,
}

struct State {
    queue: Queue,
    muted: bool,
    hushed: bool,
    /// The call being said.
    saying: Option<CallKey>,
    /// No audio device, though one was wanted.
    unheard: bool,
}

impl State {
    fn handle(&mut self, msg: Msg, chain: &mut Chain, out: &mut dyn Output) -> Flow {
        match msg {
            Msg::Say(call, at) if !self.muted => {
                // The player is answered at once, and a trade does not wait behind a price.
                if self.saying.is_some_and(|k| rank(&call.key) < rank(&k))
                    || call.key == CallKey::Reply
                {
                    out.interrupt();
                }
                self.queue.push(call, at);
            }
            Msg::Say(..) => {}
            Msg::Mute(m) => {
                self.muted = m;
                if m {
                    out.interrupt();
                    self.queue.clear();
                }
            }
            Msg::Hush(on) => {
                self.hushed = on;
                if on {
                    out.interrupt();
                }
            }
            Msg::Engines((primary, fallback, warm)) => {
                out.interrupt();
                self.queue.clear();
                chain.primary = primary.filter(|_| !self.unheard);
                chain.fallback = fallback;
                if let Some((text, lang)) = warm {
                    chain.warm_up(&text, lang);
                }
            }
            Msg::Shutdown => {
                out.interrupt();
                return Flow::Stop;
            }
        }
        Flow::Go
    }
}

fn update(stats: &Mutex<VoiceStats>, f: impl FnOnce(&mut VoiceStats)) {
    if let Ok(mut s) = stats.lock() {
        f(&mut s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Budget, Sink, VoiceEngine, VoiceError};
    use infl_core::{Instrument, SimTime, Tenor};

    struct Slow;
    impl VoiceEngine for Slow {
        fn name(&self) -> &'static str {
            "slow"
        }
        fn cache_id(&self) -> String {
            "slow".into()
        }
        fn speak(&mut self, _: &str, _: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
            std::thread::sleep(Duration::from_millis(300));
            sink(&[0; 10], 24_000);
            Ok(())
        }
    }

    fn call(y: u32) -> Call {
        Call {
            key: CallKey::Quote(Instrument::HicpZc(Tenor::years(y).unwrap())),
            t: SimTime(0),
            lang: Lang::Fr,
            screen: String::new(),
            text: format!("{y} ans"),
            mine: false,
        }
    }

    #[test]
    fn say_never_blocks_and_stale_calls_are_dropped() {
        let chain = Chain::new(
            Some(Box::new(Slow)),
            None,
            None,
            Budget::new(100_000, 100_000),
        );
        let h = spawn(chain, None, Audio::Off, None);
        let t0 = Instant::now();
        for k in 0..200 {
            h.say(call(1 + k % 30));
        }
        assert!(
            t0.elapsed() < Duration::from_millis(50),
            "say blocked: {:?}",
            t0.elapsed()
        );
        std::thread::sleep(Duration::from_millis(1_200));
        let s = h.stats();
        assert_eq!(s.engine, "slow");
        assert!(s.spoken >= 2, "{s:?}");
        assert!(s.dropped >= 100, "superseded or stale calls dropped: {s:?}");
        assert!(s.last_latency_ms.is_some());
    }

    #[test]
    fn switching_engines_keeps_the_budget() {
        let chain = Chain::new(
            Some(Box::new(Slow)),
            None,
            None,
            Budget::new(100_000, 100_000),
        );
        let h = spawn(chain, None, Audio::Off, None);
        h.say(call(5));
        std::thread::sleep(Duration::from_millis(500));
        let before = h.stats().chars_used;
        assert!(before > 0);
        h.set_engines(Some(Box::new(Slow)), None, None);
        h.say(call(10));
        std::thread::sleep(Duration::from_millis(500));
        assert!(h.stats().chars_used > before, "{:?}", h.stats());
    }

    #[test]
    fn muted_speaks_nothing() {
        let chain = Chain::new(
            Some(Box::new(Slow)),
            None,
            None,
            Budget::new(100_000, 100_000),
        );
        let h = spawn(chain, None, Audio::Off, None);
        h.set_muted(true);
        h.say(call(5));
        std::thread::sleep(Duration::from_millis(400));
        let s = h.stats();
        assert_eq!(s.spoken, 0);
        assert!(s.muted);
    }

    /// Speaks at once, for as long as a call of a second.
    struct Second;
    impl VoiceEngine for Second {
        fn name(&self) -> &'static str {
            "second"
        }
        fn cache_id(&self) -> String {
            "second".into()
        }
        fn speak(&mut self, _: &str, _: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
            sink(&[0; 8_000], 8_000);
            Ok(())
        }
    }

    fn wait(mut done: impl FnMut() -> bool, max: Duration) -> bool {
        let end = Instant::now() + max;
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn the_player_is_answered_over_a_call_that_is_being_said() {
        let budget = Budget::new(100_000, 100_000);
        let chain = Chain::new(None, Some(Box::new(Second)), None, budget);
        let h = spawn(chain, None, Audio::Paced, None);
        h.say(call(5));
        assert!(wait(|| h.stats().speaking, Duration::from_secs(5)));
        let t0 = Instant::now();
        h.say(Call {
            key: CallKey::Reply,
            ..call(10)
        });
        // The first is cut, the answer takes its second.
        assert!(wait(|| h.stats().spoken == 2, Duration::from_secs(5)));
        let took = t0.elapsed();
        assert!(took < Duration::from_millis(1_700), "{took:?}");
        let latency = h.stats().last_latency_ms.unwrap();
        assert!(latency < 500, "{latency} ms");
    }

    #[test]
    fn a_trade_cuts_a_price_and_not_the_other_way_round() {
        let budget = Budget::new(100_000, 100_000);
        let chain = Chain::new(None, Some(Box::new(Second)), None, budget);
        let h = spawn(chain, None, Audio::Paced, None);
        h.say(call(5));
        assert!(wait(|| h.stats().speaking, Duration::from_secs(5)));
        let t0 = Instant::now();
        h.say(Call {
            key: CallKey::Trade(1),
            ..call(5)
        });
        // A price that comes while the trade is said waits for its end.
        assert!(wait(|| h.stats().spoken == 1, Duration::from_secs(5)));
        assert!(t0.elapsed() < Duration::from_millis(700), "cut");
        h.say(call(10));
        assert!(wait(|| h.stats().spoken == 2, Duration::from_secs(5)));
        assert!(t0.elapsed() > Duration::from_millis(900), "not cut");
    }

    #[test]
    fn nothing_is_said_while_the_player_speaks() {
        let budget = Budget::new(100_000, 100_000);
        let chain = Chain::new(None, Some(Box::new(Second)), None, budget);
        let h = spawn(chain, None, Audio::Paced, None);
        h.hush(true);
        h.say(call(5));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!((h.stats().spoken, h.stats().speaking), (0, false));
        h.hush(false);
        assert!(wait(|| h.stats().speaking, Duration::from_secs(5)));
        // And the one being said stops.
        h.hush(true);
        assert!(wait(|| h.stats().spoken == 1, Duration::from_millis(700)));
    }

    /// Nobody hears a paid engine without an audio device, whatever the persona.
    #[test]
    fn switching_voices_without_an_audio_device_keeps_the_paid_engine_off() {
        let mut chain = Chain::new(None, None, None, Budget::new(100_000, 100_000));
        let mut st = State {
            queue: Queue::default(),
            muted: false,
            hushed: false,
            saying: None,
            unheard: true,
        };
        let warm = Some(("cinq ans".to_string(), Lang::Fr));
        let engines = (
            Some(Box::new(Slow) as Box<dyn VoiceEngine>),
            Some(Box::new(Slow) as Box<dyn VoiceEngine>),
            warm,
        );
        st.handle(Msg::Engines(engines), &mut chain, &mut Silent);
        assert!(chain.primary.is_none(), "the paid engine is back");
        assert!(chain.fallback.is_some());
        assert_eq!(chain.budget.used(), 0, "the warm-up was paid for");
    }
}
