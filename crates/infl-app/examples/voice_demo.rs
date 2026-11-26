//! Demo of the M5 acceptance criterion without the GUI: plays the session at ×1 for
//! N wall seconds with the broker voice, the way the app's frame loop does, and reports
//! which engine spoke each call, its latency, and the slowest frame (the sim must never
//! wait on the voice).
//!
//! `cargo run --release -p infl-app --example voice_demo -- [--seconds 20] [--start 10:59]`
//! - `--eleven`: ElevenLabs may speak (paid for); otherwise the local voice only.
//! - `--offline`: with `--eleven`, it behaves as unreachable.
//! - `--silent`: nothing is played, but each call takes its time: to measure.
//! - `--cold`: Piper is run at each call, as before it was kept loaded.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use infl_app::session::{JournalTo, Session};
use infl_app::voice::{VoicePrefs, VoiceSetup};
use infl_core::SimTime;
use infl_voice::VoiceConfig;
use infl_voice::home::Voices;
use infl_voice::speaker::Audio;

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1).cloned())
}

fn found(voices: &Voices, file: &Path) -> PathBuf {
    voices.find(file).unwrap_or_else(|| file.to_path_buf())
}

fn main() {
    let flag = |name: &str| std::env::args().any(|a| a == name);
    let offline = flag("--offline");
    let seconds: u64 = arg("--seconds").and_then(|s| s.parse().ok()).unwrap_or(20);
    let mut config = VoiceConfig::load(Path::new("config/voice.toml")).unwrap();
    let voices = Voices::standard(None);
    if flag("--cold") {
        // Each file by its own path, and no interpreter next to them.
        config.piper_binary = found(&voices, &config.piper_binary);
        for p in &mut config.personas {
            p.piper_model = p.piper_model.as_ref().map(|m| found(&voices, m));
        }
    }
    let persona = config.persona(&config.default_persona).unwrap().clone();
    let mut s = Session::open(
        Path::new("scenarios"),
        "2026-03-03",
        Path::new("data/fixings/hicpxt_ea_i15.csv"),
        None,
        JournalTo::Off,
        persona,
    )
    .unwrap();
    // Optionally fast-forward (silently) to a time of day, e.g. just before the flash.
    if let Some(hm) = arg("--start") {
        let (h, m) = hm.split_once(':').unwrap();
        let target = SimTime::from_hms(h.parse().unwrap(), m.parse().unwrap(), 0);
        s.submit("x60").unwrap();
        while s.sim().time() < target {
            s.tick(0.25);
        }
        s.submit("x1").unwrap();
    }
    let log = PathBuf::from(format!(
        "target/voice_demo_{}.log",
        if offline { "offline" } else { "online" }
    ));
    let _ = std::fs::remove_file(&log);
    let prefs = VoicePrefs {
        eleven: flag("--eleven"),
        ..VoicePrefs::default()
    };
    let mut setup = VoiceSetup {
        offline,
        log: Some(log.clone()),
        ..VoiceSetup::new(config, &prefs)
    };
    if flag("--cold") {
        setup.voices = Voices::look(None, None, []);
    }
    if flag("--silent") {
        setup.audio = Audio::Paced;
        // Nothing heard before, nothing kept.
        setup.cache_dir = PathBuf::from("target/voice_demo_cache");
        let _ = std::fs::remove_dir_all(&setup.cache_dir);
    }
    s.attach_voice(setup, prefs.key());
    println!("{}", s.voice_status().text());

    let sim0 = s.sim().time();
    let (t0, mut last) = (Instant::now(), Instant::now());
    let mut slowest = Duration::ZERO;
    while t0.elapsed() < Duration::from_secs(seconds) {
        std::thread::sleep(Duration::from_millis(33));
        let now = Instant::now();
        let frame = Instant::now();
        s.tick(now.duration_since(last).as_secs_f64());
        slowest = slowest.max(frame.elapsed());
        last = now;
    }
    // Let the last call finish before reading the log.
    std::thread::sleep(Duration::from_secs(3));
    let advanced = (s.sim().time().0 - sim0.0) as f64 / 1000.0;
    println!(
        "{} sim seconds in {seconds} wall seconds at ×1; slowest frame (tick) {:?}",
        advanced, slowest
    );
    println!("voice stats: {:?}", s.voice_stats());
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    // Third column: from the call to its first audio, behind the calls before it included.
    let of = |l: &str| l.split('\t').nth(2).and_then(|ms| ms.parse::<u64>().ok());
    let mut ms: Vec<u64> = text.lines().filter_map(of).collect();
    ms.sort_unstable();
    if let (Some(median), Some(worst)) = (ms.get(ms.len() / 2), ms.last()) {
        let p95 = ms[ms.len() * 95 / 100];
        println!("call to first audio: median {median} ms, 95% {p95} ms, worst {worst} ms");
    }
    println!(
        "calls spoken ({}): sim time / engine / latency ms / note / text",
        text.lines().count()
    );
    for l in text.lines().take(12) {
        println!("  {l}");
    }
}
