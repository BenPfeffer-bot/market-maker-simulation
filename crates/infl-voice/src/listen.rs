//! Push to talk: the microphone while the key is held, then recognition, on a thread of its own.
//!
//! The microphone is opened when the key goes down and closed when it comes up: never otherwise.
//! What it hears stays in memory until it is recognised, and goes with it: nothing is written.
//! The real microphone and the recogniser need the feature `listen`; everything else is here,
//! so that it is tested without either.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Samples per second the recogniser takes.
pub const RATE: u32 = 16_000;
/// The microphone closes by itself after that.
pub const MAX_HOLD: Duration = Duration::from_secs(10);
/// Less than that is a key touched by mistake.
const MIN_SPEECH: Duration = Duration::from_millis(250);
/// Below that nothing was said, of 1.
const MIN_PEAK: f32 = 0.004;
/// How often the level is looked at while the key is held.
const LOOK: Duration = Duration::from_millis(40);

/// Why nothing was heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// macOS gives silence, not an error, to a program that may not listen.
    Permission,
    NoMicrophone,
    Microphone(String),
    /// Touched, not held.
    TooShort,
    /// Held, and nothing was said.
    Quiet,
}

/// A microphone.
pub trait Mic {
    fn open(&mut self) -> Result<(), Problem>;
    /// Loudest of what came since the last look, of 1; `None` before the first samples.
    fn level(&mut self) -> Option<f32>;
    /// Closes it: what it heard, mono, and its rate.
    fn close(&mut self) -> Result<(Vec<f32>, u32), Problem>;
}

/// Turns speech into text.
pub trait Recogniser {
    /// Of mono samples at [`RATE`].
    fn text(&mut self, samples: &[f32]) -> Option<String>;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum EarState {
    #[default]
    Loading,
    Ready,
    /// The key is down; the microphone is not there yet.
    Opening,
    /// Open: the level, of 1.
    Listening(f32),
    Thinking,
    /// It will not listen, and why.
    Off(String),
}

/// What came of one press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// What was recognised, once per take of the same audio, and how long it took.
    Texts(Vec<String>, Duration),
    Problem(Problem),
}

enum Msg {
    Press,
    Release,
    /// Released, and what was said is not wanted.
    Drop,
    Stop,
}

/// Handle to the listening thread. Dropping it closes the microphone and stops the thread.
pub struct Ear {
    tx: Sender<Msg>,
    rx: Receiver<Outcome>,
    state: Arc<Mutex<EarState>>,
}

impl Ear {
    /// `load` runs on the thread: it takes a second or so. So does `mic`, since a microphone
    /// may have to stay on one thread.
    pub fn spawn<L, M>(load: L, mic: M) -> Self
    where
        L: FnOnce() -> Result<Box<dyn Recogniser>, String> + Send + 'static,
        M: FnOnce() -> Box<dyn Mic> + Send + 'static,
    {
        let (tx, orders) = mpsc::channel();
        let (out, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(EarState::Loading));
        let shared = state.clone();
        let spawned = std::thread::Builder::new()
            .name("ear".into())
            .spawn(move || match load() {
                Ok(recogniser) => run(&orders, &out, &shared, recogniser, mic()),
                Err(e) => set(&shared, EarState::Off(e)),
            });
        if let Err(e) = spawned {
            set(&state, EarState::Off(e.to_string()));
        }
        Self { tx, rx, state }
    }

    /// The key goes down.
    pub fn press(&self) {
        let _ = self.tx.send(Msg::Press);
    }

    /// It comes up.
    pub fn release(&self) {
        let _ = self.tx.send(Msg::Release);
    }

    /// It comes up, and nothing was meant.
    pub fn abandon(&self) {
        let _ = self.tx.send(Msg::Drop);
    }

    pub fn state(&self) -> EarState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// What came of a press, once.
    pub fn outcome(&self) -> Option<Outcome> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

fn set(state: &Mutex<EarState>, s: EarState) {
    if let Ok(mut state) = state.lock() {
        *state = s;
    }
}

fn run(
    orders: &Receiver<Msg>,
    out: &Sender<Outcome>,
    state: &Mutex<EarState>,
    mut recogniser: Box<dyn Recogniser>,
    mut mic: Box<dyn Mic>,
) {
    loop {
        set(state, EarState::Ready);
        match orders.recv() {
            Ok(Msg::Press) => {}
            Ok(Msg::Release | Msg::Drop) => continue,
            Ok(Msg::Stop) | Err(_) => return,
        }
        set(state, EarState::Opening);
        if let Err(p) = mic.open() {
            let _ = out.send(Outcome::Problem(p));
            continue;
        }
        let end = Instant::now() + MAX_HOLD;
        // Until the key comes up, or too long.
        let (mut wanted, mut stop) = (true, false);
        loop {
            match orders.recv_timeout(LOOK) {
                Ok(Msg::Release) => break,
                Ok(Msg::Drop) => {
                    wanted = false;
                    break;
                }
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    (wanted, stop) = (false, true);
                    break;
                }
                Ok(Msg::Press) => {}
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(level) = mic.level() {
                        set(state, EarState::Listening(level));
                    }
                }
            }
            if Instant::now() >= end {
                break;
            }
        }
        let closed = mic.close();
        if stop {
            return;
        }
        if !wanted {
            let _ = out.send(Outcome::Problem(Problem::TooShort));
            continue;
        }
        set(state, EarState::Thinking);
        let heard = closed.and_then(|(x, rate)| audible(&x, rate).map(|()| (x, rate)));
        let outcome = match heard {
            Err(p) => Outcome::Problem(p),
            Ok((samples, rate)) => {
                let start = Instant::now();
                let samples = to_rate(&samples, rate, RATE);
                let takes = [samples.clone(), second_take(&samples)];
                let texts = takes.iter().filter_map(|t| recogniser.text(t)).collect();
                Outcome::Texts(texts, start.elapsed())
            }
        };
        let _ = out.send(outcome);
    }
}

/// Whether something was said.
fn audible(samples: &[f32], rate: u32) -> Result<(), Problem> {
    let at_least = MIN_SPEECH.as_secs_f64() * f64::from(rate);
    if rate == 0 || (samples.len() as f64) < at_least {
        return Err(Problem::TooShort);
    }
    let peak = samples.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    // A live microphone is never exactly silent.
    if peak <= 0.0 {
        return Err(Problem::Permission);
    }
    if peak < MIN_PEAK {
        return Err(Problem::Quiet);
    }
    Ok(())
}

/// `x` at another number of samples per second (linear interpolation: speech, not music).
pub fn to_rate(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() || from == 0 {
        return x.to_vec();
    }
    let n = x.len() as u64 * u64::from(to) / u64::from(from);
    let last = x.len() - 1;
    (0..n)
        .map(|i| {
            let p = i as f64 * f64::from(from) / f64::from(to);
            let (k, f) = (p as usize, p.fract() as f32);
            let (a, b) = (x[k.min(last)], x[(k + 1).min(last)]);
            a + (b - a) * f
        })
        .collect()
}

/// Silence put on each side of the second take, samples at [`RATE`].
const PAUSE: usize = RATE as usize / 4;

/// The same audio with a pause around it, which the recogniser hears a little otherwise: what
/// comes out the same is more certain.
pub fn second_take(x: &[f32]) -> Vec<f32> {
    let pause = [0.0; PAUSE];
    [&pause, x, &pause].concat()
}

/// Listens with the model of folder `dir`.
#[cfg(feature = "listen")]
pub fn start(dir: &Path) -> Result<Ear, String> {
    use crate::mic::Microphone;
    use crate::parakeet::Parakeet;
    let dir = dir.to_path_buf();
    Ok(Ear::spawn(
        move || Parakeet::load(&dir).map(|p| Box::new(p) as Box<dyn Recogniser>),
        || Box::new(Microphone::default()),
    ))
}

/// Not built to listen.
#[cfg(not(feature = "listen"))]
pub fn start(_: &Path) -> Result<Ear, String> {
    Err("not built with the feature `listen`".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[derive(Default)]
    struct Uses {
        opened: AtomicU32,
        closed: AtomicU32,
    }

    /// Hears `samples` as soon as it opens.
    struct Fake {
        uses: Arc<Uses>,
        samples: Result<Vec<f32>, Problem>,
    }
    impl Mic for Fake {
        fn open(&mut self) -> Result<(), Problem> {
            let ok = self.samples.clone().map(|_| ());
            if ok.is_ok() {
                self.uses.opened.fetch_add(1, Ordering::SeqCst);
            }
            ok
        }
        fn level(&mut self) -> Option<f32> {
            Some(0.5)
        }
        fn close(&mut self) -> Result<(Vec<f32>, u32), Problem> {
            self.uses.closed.fetch_add(1, Ordering::SeqCst);
            self.samples.clone().map(|s| (s, 2 * RATE))
        }
    }
    struct Length;
    impl Recogniser for Length {
        fn text(&mut self, x: &[f32]) -> Option<String> {
            Some(format!("{} samples", x.len()))
        }
    }

    fn ear(samples: Result<Vec<f32>, Problem>) -> (Ear, Arc<Uses>) {
        let uses = Arc::new(Uses::default());
        let mic = Fake {
            uses: uses.clone(),
            samples,
        };
        let e = Ear::spawn(|| Ok(Box::new(Length)), move || Box::new(mic));
        (e, uses)
    }
    fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(x) = f() {
                return x;
            }
            assert!(Instant::now() < end, "too long");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn until(e: &Ear, ok: impl Fn(&EarState) -> bool) {
        wait(|| ok(&e.state()).then_some(()));
    }

    #[test]
    fn the_microphone_is_open_only_while_the_key_is_held() {
        let (e, uses) = ear(Ok(vec![0.1; 2 * RATE as usize]));
        until(&e, |s| *s == EarState::Ready);
        let count = |u: &AtomicU32| u.load(Ordering::SeqCst);
        assert_eq!(count(&uses.opened), 0, "nobody speaks");
        e.press();
        until(&e, |s| matches!(s, EarState::Listening(_)));
        assert_eq!((count(&uses.opened), count(&uses.closed)), (1, 0));
        // A key that repeats does not open it again.
        e.press();
        e.release();
        let Outcome::Texts(texts, _) = wait(|| e.outcome()) else {
            panic!("no text")
        };
        // One second, at the recogniser's rate, then the same with a pause around it.
        assert_eq!(texts, ["16000 samples", "24000 samples"]);
        until(&e, |s| *s == EarState::Ready);
        assert_eq!((count(&uses.opened), count(&uses.closed)), (1, 1));
        assert_eq!(e.outcome(), None, "once");
        // Held when the desk closes.
        e.press();
        until(&e, |s| matches!(s, EarState::Listening(_)));
        drop(e);
        wait(|| (count(&uses.closed) == 2).then_some(()));
    }

    #[test]
    fn a_key_abandoned_is_not_recognised() {
        let (e, uses) = ear(Ok(vec![0.1; 2 * RATE as usize]));
        e.press();
        until(&e, |s| matches!(s, EarState::Listening(_)));
        e.abandon();
        assert_eq!(wait(|| e.outcome()), Outcome::Problem(Problem::TooShort));
        assert_eq!(uses.closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn what_cannot_be_heard_says_why() {
        let cases = [
            (Ok(vec![0.1; 1_000]), Problem::TooShort),
            (Ok(vec![0.0; 64_000]), Problem::Permission),
            (Ok(vec![0.001; 64_000]), Problem::Quiet),
            (Err(Problem::NoMicrophone), Problem::NoMicrophone),
            (Err(Problem::Permission), Problem::Permission),
        ];
        for (samples, want) in cases {
            let (e, _) = ear(samples);
            e.press();
            e.release();
            assert_eq!(wait(|| e.outcome()), Outcome::Problem(want));
            // And it is ready again.
            until(&e, |s| *s == EarState::Ready);
        }
    }

    #[test]
    fn a_model_that_does_not_load_is_told_and_nothing_opens() {
        let uses = Arc::new(Uses::default());
        let mic = Fake {
            uses: uses.clone(),
            samples: Ok(Vec::new()),
        };
        let e = Ear::spawn(|| Err("no model".into()), move || Box::new(mic));
        until(&e, |s| *s == EarState::Off("no model".into()));
        e.press();
        e.release();
        assert_eq!(uses.opened.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn samples_change_rate_and_keep_their_shape() {
        let x: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let y = to_rate(&x, 2, 1);
        assert_eq!(y.len(), 50);
        for (i, v) in y.iter().enumerate() {
            assert!((v - 2.0 * i as f32).abs() < 1e-3);
        }
        assert_eq!(to_rate(&x, 1, 1).len(), 100);
        assert!(to_rate(&[], 3, 2).is_empty());
    }
}
