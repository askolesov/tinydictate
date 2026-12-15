//! Audio in: the microphone, or what the computer plays (the other side of a call), as 16 kHz mono on a track's
//! timeline; and the microphones there are to choose from.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

use crate::log;

/// The sample rate of everything after capture: what tinyasr takes and the recordings keep.
pub const SAMPLE_RATE: u32 = 16_000;

/// How long the microphone's input may be exact zeros before it counts as dead: a live microphone always has some
/// noise, but a Bluetooth headset whose voice link dropped (AirPods do, seconds after a quick re-open) delivers pure
/// zeros. Not for what the computer plays: that is pure zeros whenever nothing plays.
const DEAD_AFTER: usize = SAMPLE_RATE as usize / 2;
/// The same for a microphone opened again: its link may take a while to come up, but if it never carries sound, it is
/// dead too.
const DEAD_AFTER_REOPEN: usize = SAMPLE_RATE as usize * 3;
/// How far audio may arrive behind the clock before the gap counts as lost audio, filled with silence.
const LATE_BY: u64 = SAMPLE_RATE as u64 / 4;

/// Where audio comes from.
#[derive(Clone, Copy)]
pub enum Source {
    Microphone,
    /// Everything the computer plays: on macOS through a Core Audio process tap (14.2+; asks for "system audio"
    /// access), on Windows through WASAPI loopback.
    System,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Microphone => "microphone",
            Source::System => "system audio",
        }
    }
}

/// A track's place in time: how many samples it holds against the time since it started. Audio lost on the way (a
/// device dropped and reopened) is made up with silence, so a track stays in step with the clock, and two tracks of a
/// meeting with each other.
pub struct Timeline {
    start: Instant,
    samples: AtomicU64,
}

impl Timeline {
    pub fn new(start: Instant) -> Arc<Timeline> {
        Arc::new(Timeline { start, samples: AtomicU64::new(0) })
    }

    /// The silence to put before `n` samples that arrive now: the gap since the last ones, if it is more than lateness.
    fn gap_before(&self, n: usize) -> usize {
        let due = (self.start.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as u64;
        let have = self.samples.load(Ordering::Relaxed) + n as u64;
        let gap = due.saturating_sub(have);
        if gap > LATE_BY { gap as usize } else { 0 }
    }

    fn add(&self, n: usize) {
        self.samples.fetch_add(n as u64, Ordering::Relaxed);
    }
}

/// Starts capturing from `source`; `send` gets each piece of 16 kHz mono audio, gaps filled in on `timeline`;
/// `started` is called when the first sound comes, not just samples: a Bluetooth headset delivers zeros for a moment
/// while its link comes up, and speech then would be lost. `dead`
/// is called if the device reports an error, or if the microphone's input turns to pure zeros: once it has carried
/// sound (a link still coming up may start with zeros), or, when `reopened`, for longer than a link takes to come up.
/// It may be called more than once. Capture stops when the stream is dropped.
pub fn capture(
    source: Source,
    microphone: Option<&str>,
    reopened: bool,
    timeline: Arc<Timeline>,
    mut send: impl FnMut(Vec<f32>) + Send + 'static,
    started: impl FnOnce() + Send + 'static,
    dead: impl Fn() + Clone + Send + 'static,
) -> Result<Stream, String> {
    let host = cpal::default_host();
    let (device, supported) = match source {
        // The microphone chosen, while it is connected; else the system's default one.
        Source::Microphone => {
            let chosen = microphone
                .and_then(|name| host.input_devices().ok()?.find(|d| device_name(d).as_deref() == Some(name)));
            let device = chosen.or_else(|| host.default_input_device()).ok_or("no microphone")?;
            let config = device.default_input_config().map_err(|e| e.to_string())?;
            (device, config)
        }
        // An input stream on an output device is cpal's loopback: a process tap on macOS, WASAPI loopback on Windows.
        Source::System => {
            let device = host.default_output_device().ok_or("no audio output")?;
            let config = device.default_output_config().map_err(|e| e.to_string())?;
            (device, config)
        }
    };
    if supported.sample_format() != SampleFormat::F32 {
        return Err(format!("unsupported sample format {:?}", supported.sample_format()));
    }
    let config = supported.config();
    log::line(&format!(
        "{}: {}, {} Hz, {} ch",
        source.name(),
        device.description().map(|d| d.name().to_owned()).unwrap_or_default(),
        config.sample_rate,
        config.channels,
    ));
    let channels = config.channels as usize;
    let mut down = Downsampler::new(config.sample_rate as f64 / SAMPLE_RATE as f64);
    let watch_zeros = matches!(source, Source::Microphone);
    let mut zeros = 0;
    let mut heard = reopened;
    let dead_after = if reopened { DEAD_AFTER_REOPEN } else { DEAD_AFTER };
    let on_error = dead.clone();
    let mut started = Some(started);
    // The data callback runs on the audio thread: it must not block, so it only computes and hands on.
    let stream = device
        .build_input_stream(
            config,
            move |data: &[f32], _: &_| {
                let mut out = Vec::with_capacity(data.len() / channels / 2 + 1);
                for frame in data.chunks_exact(channels) {
                    down.push(frame.iter().sum::<f32>() / channels as f32, &mut out);
                }
                if out.is_empty() {
                    return;
                }
                if started.is_some() && out.iter().any(|&x| x != 0.0) {
                    log::line(&format!("{}: audio is coming", source.name()));
                    started.take().expect("checked")();
                }
                if watch_zeros {
                    if out.iter().all(|&x| x == 0.0) {
                        zeros += out.len();
                    } else {
                        zeros = 0;
                        heard = true;
                    }
                    if heard && zeros >= dead_after {
                        heard = false; // once per stretch of zeros
                        dead();
                    }
                }
                let gap = timeline.gap_before(out.len());
                if gap > 0 {
                    send(vec![0.0; gap]);
                }
                timeline.add(gap + out.len());
                send(out);
            },
            move |e| {
                log::line(&format!("audio error: {e}"));
                on_error();
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

/// The microphones connected now, by name, and which of them is the system's default.
pub fn microphones() -> (Vec<String>, Option<String>) {
    let host = cpal::default_host();
    let mut names: Vec<String> =
        host.input_devices().map(|ds| ds.filter_map(|d| device_name(&d)).collect()).unwrap_or_default();
    names.dedup();
    (names, host.default_input_device().and_then(|d| device_name(&d)))
}

fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsampler_keeps_the_duration() {
        for rate in [24_000.0, 44_100.0, 48_000.0] {
            let mut down = Downsampler::new(rate / SAMPLE_RATE as f64);
            let mut out = Vec::new();
            for _ in 0..rate as usize {
                down.push(0.5, &mut out);
            }
            assert!(out.len().abs_diff(SAMPLE_RATE as usize) <= 1, "{rate}: {}", out.len());
            assert!(out.iter().all(|&x| (x - 0.5).abs() < 1e-6));
        }
    }

    #[test]
    fn timeline_fills_only_real_gaps() {
        let timeline = Timeline::new(Instant::now() - std::time::Duration::from_secs(2));
        assert!(timeline.gap_before(1000).abs_diff(32_000 - 1000) < 200);
        timeline.add(32_000);
        assert_eq!(timeline.gap_before(1000), 0);
    }
}
