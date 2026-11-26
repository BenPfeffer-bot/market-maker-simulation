//! Piper offline text-to-speech (https://github.com/OHF-Voice/piper1-gpl), in its own process.
//!
//! [`PiperWorker`] keeps the voice loaded (`piper_worker.py`, run by the interpreter of the
//! voices folder); [`Piper`] runs the `piper` executable once per call, for an install that has
//! no interpreter next to it. Both give raw 16-bit mono PCM at the model's rate
//! (`audio.sample_rate` in the `<model>.onnx.json` next to the model).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use crate::Lang;
use crate::eleven::pcm_from_bytes;
use crate::engine::{Sink, VoiceEngine, VoiceError};

pub struct Piper {
    binary: PathBuf,
    model: PathBuf,
    rate: u32,
}

impl Piper {
    /// Checks the model and its config; the binary is checked on first use.
    pub fn new(binary: impl Into<PathBuf>, model: &Path) -> Result<Self, VoiceError> {
        Ok(Self {
            binary: binary.into(),
            model: model.to_path_buf(),
            rate: sample_rate(model)?,
        })
    }
}

/// Of the audio of `model`, from the config next to it.
fn sample_rate(model: &Path) -> Result<u32, VoiceError> {
    let path = PathBuf::from(format!("{}.json", model.display()));
    let unreadable = |e: String| VoiceError::Unavailable(format!("{}: {e}", path.display()));
    let cfg = std::fs::read_to_string(&path).map_err(|e| unreadable(e.to_string()))?;
    let v: serde_json::Value = serde_json::from_str(&cfg).map_err(|e| unreadable(e.to_string()))?;
    let rate = v["audio"]["sample_rate"].as_u64();
    rate.and_then(|r| u32::try_from(r).ok())
        .ok_or_else(|| unreadable("no audio.sample_rate".into()))
}

/// Of the voice, wherever its folder is.
fn cache_id(model: &Path) -> String {
    let name = model.file_stem().unwrap_or(model.as_os_str());
    format!("piper:{}", name.to_string_lossy())
}

/// The French voice mispronounces the English desk words; respell them phonetically.
pub fn respell(text: &str, lang: Lang) -> String {
    if lang != Lang::Fr {
        return text.to_string();
    }
    text.split(' ')
        .map(|w| {
            let (core, tail) = w.split_at(w.trim_end_matches([',', '?', '.']).len());
            let (article, word) = core.split_at(core.find('\'').map_or(0, |i| i + 1));
            let word = match word {
                "bid" => "bide",
                "offer" => "offeur",
                "deal" => "dile",
                "spin" => "spine",
                "repeat" => "ripite",
                "private" => "praïvète",
                w => w,
            };
            format!("{article}{word}{tail}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl VoiceEngine for Piper {
    fn name(&self) -> &'static str {
        "piper"
    }

    fn cache_id(&self) -> String {
        cache_id(&self.model)
    }

    fn speak(&mut self, text: &str, lang: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
        let mut child = Command::new(&self.binary)
            .arg("--model")
            .arg(&self.model)
            .arg("--output-raw")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| VoiceError::Unavailable(format!("{}: {e}", self.binary.display())))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(format!("{}\n", respell(text, lang)).as_bytes())
                .map_err(|e| VoiceError::Network(format!("piper stdin: {e}")))?;
        }
        let mut out = child.stdout.take().expect("piped stdout");
        let (mut buf, mut carry, mut started) = ([0u8; 8192], None, false);
        loop {
            match out.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let s = pcm_from_bytes(&mut carry, &buf[..n]);
                    if !s.is_empty() {
                        started = true;
                        sink(&s, self.rate);
                    }
                }
                Err(e) if started => return Err(VoiceError::Interrupted(e.to_string())),
                Err(e) => return Err(VoiceError::Unavailable(e.to_string())),
            }
        }
        let status = child
            .wait()
            .map_err(|e| VoiceError::Unavailable(e.to_string()))?;
        match (status.success(), started) {
            (_, true) => Ok(()),
            (false, false) => Err(VoiceError::Unavailable(format!(
                "piper exited with {status}"
            ))),
            (true, false) => Err(VoiceError::Unavailable("piper produced no audio".into())),
        }
    }
}

const WORKER: &str = include_str!("piper_worker.py");
/// To load the voice.
const READY: Duration = Duration::from_secs(20);
/// Between two pieces of the audio of a call.
const PIECE: Duration = Duration::from_secs(5);
const FAILED: u32 = u32::MAX;

enum Frame {
    Audio(Vec<u8>),
    End,
    Failed,
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    frames: Receiver<Frame>,
    /// The voice is loaded.
    ready: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Piper with its voice kept loaded.
pub struct PiperWorker {
    python: PathBuf,
    model: PathBuf,
    rate: u32,
    running: Option<Running>,
}

impl PiperWorker {
    /// Starts loading the voice, without waiting for it.
    pub fn new(python: impl Into<PathBuf>, model: &Path) -> Result<Self, VoiceError> {
        let mut w = Self {
            python: python.into(),
            model: model.to_path_buf(),
            rate: sample_rate(model)?,
            running: None,
        };
        w.running = Some(w.start()?);
        Ok(w)
    }

    fn start(&self) -> Result<Running, VoiceError> {
        let unavailable =
            |e: std::io::Error| VoiceError::Unavailable(format!("{}: {e}", self.python.display()));
        let mut child = Command::new(&self.python)
            // -I: nothing is imported from the folder it is started in.
            .args(["-I", "-c", WORKER])
            .arg(&self.model)
            .arg("a")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(unavailable)?;
        let stdin = child.stdin.take().expect("piped stdin");
        let mut out = child.stdout.take().expect("piped stdout");
        let (tx, frames) = mpsc::channel();
        std::thread::Builder::new()
            .name("piper".into())
            .spawn(move || {
                // Ends with the process, or with the one who reads.
                while let Ok(f) = read_frame(&mut out) {
                    if tx.send(f).is_err() {
                        return;
                    }
                }
            })
            .map_err(unavailable)?;
        Ok(Running {
            child,
            stdin,
            frames,
            ready: false,
        })
    }
}

fn read_frame(out: &mut impl Read) -> std::io::Result<Frame> {
    let mut len = [0; 4];
    out.read_exact(&mut len)?;
    match u32::from_le_bytes(len) {
        0 => Ok(Frame::End),
        FAILED => Ok(Frame::Failed),
        n => {
            let mut data = vec![0; n as usize];
            out.read_exact(&mut data)?;
            Ok(Frame::Audio(data))
        }
    }
}

impl Running {
    fn next(&self, wait: Duration) -> Result<Frame, VoiceError> {
        self.frames.recv_timeout(wait).map_err(|e| match e {
            RecvTimeoutError::Timeout => VoiceError::Timeout,
            RecvTimeoutError::Disconnected => VoiceError::Unavailable("piper stopped".into()),
        })
    }

    fn speak(&mut self, text: &str, rate: u32, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
        if !self.ready {
            self.next(READY)?;
            self.ready = true;
        }
        // One line is one text.
        let line = text.replace(['\n', '\r'], " ");
        writeln!(self.stdin, "{line}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| VoiceError::Unavailable(format!("piper stdin: {e}")))?;
        let (mut carry, mut started) = (None, false);
        loop {
            match self.next(PIECE) {
                Ok(Frame::Audio(data)) => {
                    let s = pcm_from_bytes(&mut carry, &data);
                    if !s.is_empty() {
                        started = true;
                        sink(&s, rate);
                    }
                }
                Ok(Frame::End) if started => return Ok(()),
                Ok(Frame::End | Frame::Failed) => {
                    return Err(VoiceError::Unavailable("piper produced no audio".into()));
                }
                Err(e) if started => return Err(VoiceError::Interrupted(e.to_string())),
                Err(e) => return Err(e),
            }
        }
    }
}

impl VoiceEngine for PiperWorker {
    fn name(&self) -> &'static str {
        "piper"
    }

    fn cache_id(&self) -> String {
        cache_id(&self.model)
    }

    fn speak(&mut self, text: &str, lang: Lang, sink: &mut Sink<'_>) -> Result<(), VoiceError> {
        let mut running = match self.running.take() {
            Some(r) => r,
            None => self.start()?,
        };
        let done = running.speak(&respell(text, lang), self.rate, sink);
        // What an error leaves in the pipe would be taken for the next call's: start again.
        self.running = done.is_ok().then_some(running);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_desk_words_are_respelled() {
        assert_eq!(
            respell(
                "cinq ans, un quatre-vingt-seize bid, plus d'offre",
                Lang::Fr
            ),
            "cinq ans, un quatre-vingt-seize bide, plus d'offre"
        );
        assert_eq!(
            respell("dix ans, deux zéro cinq offer", Lang::Fr),
            "dix ans, deux zéro cinq offeur"
        );
        assert_eq!(
            respell("tu lèves l'offer, dix ans, repeat, spin", Lang::Fr),
            "tu lèves l'offeur, dix ans, ripite, spine"
        );
        assert_eq!(
            respell("five year, one ninety-six bid", Lang::En),
            "five year, one ninety-six bid"
        );
    }

    #[test]
    fn missing_model_is_unavailable() {
        let e = Piper::new("piper", Path::new("/nonexistent/voice.onnx"));
        assert!(matches!(e, Err(VoiceError::Unavailable(_))));
    }

    #[test]
    fn a_worker_that_dies_is_an_error_and_not_a_hang() {
        let dir = std::env::temp_dir().join(format!("infl-piper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("voice.onnx");
        std::fs::write(
            dir.join("voice.onnx.json"),
            r#"{"audio":{"sample_rate":22050}}"#,
        )
        .unwrap();
        // It stops at once, whatever it is given.
        let mut w = PiperWorker::new("/usr/bin/true", &model).unwrap();
        let e = w.speak("cinq ans", Lang::Fr, &mut |_: &[i16], _| {});
        assert!(matches!(e, Err(VoiceError::Unavailable(_))), "{e:?}");
        assert!(PiperWorker::new("/nonexistent/python", &model).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn frames_are_read_back() {
        let mut bytes: &[u8] = &[2, 0, 0, 0, 7, 8, 0, 0, 0, 0, 255, 255, 255, 255, 9];
        assert!(matches!(read_frame(&mut bytes), Ok(Frame::Audio(d)) if d == [7, 8]));
        assert!(matches!(read_frame(&mut bytes), Ok(Frame::End)));
        assert!(matches!(read_frame(&mut bytes), Ok(Frame::Failed)));
        assert!(read_frame(&mut bytes).is_err(), "cut");
    }

    /// Needs the voices (reference/voice.md). `cargo test -p infl-voice -- --ignored live_piper`
    #[test]
    #[ignore]
    fn live_piper_speaks_french() {
        let voices = crate::home::Voices::standard(None);
        let find = |f: &str| voices.find(f).unwrap_or_else(|| panic!("no {f}"));
        let model = find("fr_FR-siwis-medium.onnx");
        let engines: [Box<dyn VoiceEngine>; 2] = [
            Box::new(Piper::new(find("venv/bin/piper"), &model).unwrap()),
            Box::new(PiperWorker::new(find("venv/bin/python"), &model).unwrap()),
        ];
        for mut e in engines {
            // Twice: the worker goes on.
            for text in ["cinq ans, un quatre-vingt-seize bid", "dix ans"] {
                let mut n = 0;
                e.speak(text, Lang::Fr, &mut |s: &[i16], _| n += s.len())
                    .unwrap();
                assert!(n > 1000, "{n} samples");
            }
        }
    }
}
