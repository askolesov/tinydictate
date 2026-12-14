//! The microphone: captures the default input and hands it on as 16 kHz mono.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};

const RATE: f64 = 16_000.0;

/// Starts capturing; `send` gets each piece of 16 kHz mono audio. Capture stops when the stream is dropped.
pub fn capture(mut send: impl FnMut(Vec<f32>) + Send + 'static) -> Result<Stream, String> {
    let device = cpal::default_host().default_input_device().ok_or("no microphone")?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(format!("unsupported sample format {:?}", supported.sample_format()));
    }
    let config = supported.config();
    let channels = config.channels as usize;
    let mut down = Downsampler::new(config.sample_rate as f64 / RATE);
    let stream = device
        .build_input_stream(
            config,
            move |data: &[f32], _: &_| {
                let mut out = Vec::with_capacity(data.len() / channels / 2 + 1);
                for frame in data.chunks_exact(channels) {
                    down.push(frame.iter().sum::<f32>() / channels as f32, &mut out);
                }
                if !out.is_empty() {
                    send(out);
                }
            },
            |e| eprintln!("microphone: {e}"),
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
