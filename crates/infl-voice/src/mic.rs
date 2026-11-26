//! The default microphone, through cpal.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Error, ErrorKind, SampleFormat};

use crate::listen::{MAX_HOLD, Mic, Problem};

/// What came since it was opened.
#[derive(Default)]
struct Heard {
    /// Mono.
    samples: Vec<f32>,
    /// Since the last look.
    peak: f32,
    failed: Option<Problem>,
}

#[derive(Default)]
pub struct Microphone {
    open: Option<(cpal::Stream, u32)>,
    heard: Arc<Mutex<Heard>>,
}

fn problem(e: &Error) -> Problem {
    match e.kind() {
        ErrorKind::PermissionDenied => Problem::Permission,
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => Problem::NoMicrophone,
        _ => Problem::Microphone(e.to_string()),
    }
}

/// Adds interleaved samples as mono.
fn add<T: Copy>(heard: &Mutex<Heard>, data: &[T], channels: usize, max: usize, f: fn(T) -> f32) {
    let Ok(mut h) = heard.lock() else { return };
    for frame in data.chunks(channels.max(1)) {
        if h.samples.len() >= max {
            return;
        }
        let s = frame.iter().map(|x| f(*x)).sum::<f32>() / frame.len() as f32;
        h.peak = h.peak.max(s.abs());
        h.samples.push(s);
    }
}

impl Mic for Microphone {
    fn open(&mut self) -> Result<(), Problem> {
        self.open = None;
        self.heard = Arc::default();
        let device = cpal::default_host()
            .default_input_device()
            .ok_or(Problem::NoMicrophone)?;
        let config = device.default_input_config().map_err(|e| problem(&e))?;
        let (rate, channels) = (config.sample_rate(), usize::from(config.channels()));
        let max = (MAX_HOLD.as_secs() as usize + 1) * rate as usize;
        let heard = || self.heard.clone();
        let failed = {
            let h = heard();
            move |e: Error| {
                let passing = matches!(
                    e.kind(),
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
                );
                if !passing && let Ok(mut h) = h.lock() {
                    h.failed = Some(problem(&e));
                }
            }
        };
        let format = config.sample_format();
        let config = config.into();
        let stream = match format {
            SampleFormat::F32 => {
                let h = heard();
                device.build_input_stream(
                    config,
                    move |d: &[f32], _| add(&h, d, channels, max, |x| x),
                    failed,
                    None,
                )
            }
            SampleFormat::I16 => {
                let h = heard();
                let of = |x| f32::from(x) / 32_768.0;
                device.build_input_stream(
                    config,
                    move |d: &[i16], _| add(&h, d, channels, max, of),
                    failed,
                    None,
                )
            }
            SampleFormat::I32 => {
                let h = heard();
                let of = |x| x as f32 / 2_147_483_648.0;
                device.build_input_stream(
                    config,
                    move |d: &[i32], _| add(&h, d, channels, max, of),
                    failed,
                    None,
                )
            }
            other => {
                return Err(Problem::Microphone(format!("samples of {other}")));
            }
        };
        let stream = stream.map_err(|e| problem(&e))?;
        stream.play().map_err(|e| problem(&e))?;
        self.open = Some((stream, rate));
        Ok(())
    }

    fn level(&mut self) -> Option<f32> {
        let mut h = self.heard.lock().ok()?;
        let level = (!h.samples.is_empty()).then_some(h.peak);
        h.peak = 0.0;
        level
    }

    fn close(&mut self) -> Result<(Vec<f32>, u32), Problem> {
        let rate = self.open.take().map_or(0, |(_, rate)| rate);
        let heard = self.heard.lock().map(|mut h| std::mem::take(&mut *h));
        let heard = heard.unwrap_or_default();
        match heard.failed {
            Some(p) => Err(p),
            None => Ok((heard.samples, rate)),
        }
    }
}
