//! The microphone: captures the default input and hands it on as 16 kHz mono.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

use crate::log;

const RATE: f64 = 16_000.0;

/// How long the input may be exact zeros before it counts as dead: a live microphone always has some noise, but a
/// Bluetooth headset whose voice link dropped (AirPods do, seconds after a quick re-open) delivers pure zeros.
const DEAD_AFTER: usize = RATE as usize / 2;

/// Starts capturing; `send` gets each piece of 16 kHz mono audio, `dead` is called once if the input, once it has
/// carried sound, turns to pure zeros (a link still coming up may start with zeros). Capture stops when the stream is
/// dropped.
pub fn capture(
    mut send: impl FnMut(Vec<f32>) + Send + 'static,
    dead: impl FnOnce() + Send + 'static,
) -> Result<Stream, String> {
    let device = cpal::default_host().default_input_device().ok_or("no microphone")?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(format!("unsupported sample format {:?}", supported.sample_format()));
    }
    let config = supported.config();
    log::line(&format!(
        "microphone: {}, {:?} Hz, {} ch, {:?}",
        device.description().map(|d| d.name().to_owned()).unwrap_or_default(),
        config.sample_rate,
        config.channels,
        config.buffer_size
    ));
    let channels = config.channels as usize;
    let mut down = Downsampler::new(config.sample_rate as f64 / RATE);
    let mut meter = Meter::default();
    let mut zeros = 0;
    let mut heard = false;
    let mut dead = Some(dead);
    let stream = device
        .build_input_stream(
            config,
            move |data: &[f32], _: &_| {
                let mut out = Vec::with_capacity(data.len() / channels / 2 + 1);
                for frame in data.chunks_exact(channels) {
                    down.push(frame.iter().sum::<f32>() / channels as f32, &mut out);
                }
                meter.add(&out);
                if out.iter().all(|&x| x == 0.0) {
                    zeros += out.len();
                } else {
                    zeros = 0;
                    heard = true;
                }
                if heard && zeros >= DEAD_AFTER {
                    if let Some(dead) = dead.take() {
                        log::line("microphone: input is pure zeros, the device dropped it");
                        dead();
                    }
                }
                if !out.is_empty() {
                    send(out);
                }
            },
            |e| log::line(&format!("microphone error: {e}")),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

/// Lowers the sample rate by averaging the input over each output sample's period.
struct Downsampler {
    ratio: f64,
    time: f64,
    sum: f32,
    count: u32,
}

impl Downsampler {
    fn new(ratio: f64) -> Self {
        Downsampler { ratio, time: 0.0, sum: 0.0, count: 0 }
    }

    fn push(&mut self, x: f32, out: &mut Vec<f32>) {
        self.sum += x;
        self.count += 1;
        self.time += 1.0;
        while self.time >= self.ratio {
            out.push(self.sum / self.count.max(1) as f32);
            self.sum = 0.0;
            self.count = 0;
            self.time -= self.ratio;
        }
    }
}

/// Logs, once a second of audio, how much came and how loud it was (to tell silence from a dead stream).
#[derive(Default)]
struct Meter {
    samples: usize,
    energy: f64,
    peak: f32,
}

impl Meter {
    fn add(&mut self, pcm: &[f32]) {
        for &x in pcm {
            self.energy += (x * x) as f64;
            self.peak = self.peak.max(x.abs());
        }
        self.samples += pcm.len();
        if self.samples >= RATE as usize {
            let rms = (self.energy / self.samples as f64).sqrt();
            log::line(&format!("audio: {} samples, rms {rms:.4}, peak {:.3}", self.samples, self.peak));
            *self = Meter::default();
        }
    }
}
