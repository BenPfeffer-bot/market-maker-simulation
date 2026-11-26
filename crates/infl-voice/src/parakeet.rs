//! Local speech recognition: Parakeet TDT 0.6b v3 (NVIDIA, CC-BY-4.0, 25 European languages
//! without being told which) through sherpa-onnx (https://github.com/k2-fsa/sherpa-onnx). No
//! network. Setup: reference/voice.md.

use std::path::Path;

use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

use crate::listen::{RATE, Recogniser};

/// Files of the model in its folder.
pub const FILES: [&str; 4] = [
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "joiner.int8.onnx",
    "tokens.txt",
];
const THREADS: i32 = 4;

pub struct Parakeet(OfflineRecognizer);

impl Parakeet {
    /// Loads the model of folder `dir`: about a second, and 700 MB of memory.
    pub fn load(dir: &Path) -> Result<Self, String> {
        for f in FILES {
            if !dir.join(f).is_file() {
                return Err(format!("{} is missing", dir.join(f).display()));
            }
        }
        let path = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: path(FILES[0]),
            decoder: path(FILES[1]),
            joiner: path(FILES[2]),
        };
        config.model_config.tokens = path(FILES[3]);
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = THREADS;
        OfflineRecognizer::create(&config)
            .map(Self)
            .ok_or_else(|| format!("{}: the model does not load", dir.display()))
    }
}

impl Recogniser for Parakeet {
    fn text(&mut self, samples: &[f32]) -> Option<String> {
        let stream = self.0.create_stream();
        stream.accept_waveform(RATE as i32, samples);
        self.0.decode(&stream);
        stream.get_result().map(|r| r.text)
    }
}
