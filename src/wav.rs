//! A track's audio on disk while it is recorded: a 16 kHz, 16-bit mono WAV written by a thread of its own, its header
//! brought up to date every second, so a crash loses at most the last second.

use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use crate::audio::SAMPLE_RATE;
use crate::log;

/// How often the header is brought up to date, in samples: what a crash can leave unreadable at most.
const HEADER_EVERY: u32 = SAMPLE_RATE;
const HEADER_LEN: u64 = 44;

/// What the writer is told.
pub enum Wav {
    Audio(Vec<f32>),
    /// The track is over: complete the file.
    Finish,
    /// The track is over and not worth keeping: remove the file.
    Discard,
}

/// Starts writing a new WAV at `path`; `failed` is told at once, and once, if it can't be written. The thread ends at
/// `Finish` or `Discard`, or when every sender is gone.
pub fn spawn(path: PathBuf, failed: impl FnOnce(String) + Send + 'static) -> (Sender<Wav>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("wav".into())
        .spawn(move || {
            let mut failed = Some(failed);
            let mut fail = |e: io::Error| {
                log::line(&format!("{}: {e}", path.display()));
                if let Some(failed) = failed.take() {
                    failed(e.to_string());
                }
            };
            let mut writer = Writer::create(&path).map_err(&mut fail).ok();
            while let Ok(msg) = rx.recv() {
                match msg {
                    Wav::Audio(pcm) => {
                        if let Some(Err(e)) = writer.as_mut().map(|w| w.add(&pcm)) {
                            fail(e);
                            writer = None;
                        }
                    }
                    Wav::Finish => break,
                    Wav::Discard => {
                        let _ = fs::remove_file(&path);
                        return;
                    }
                }
            }
            if let Some(mut w) = writer {
                log::line(&format!("{}: {:.1} s", path.display(), w.samples as f32 / SAMPLE_RATE as f32));
                if let Err(e) = w.write_header() {
                    fail(e);
                }
            }
        })
        .expect("start a wav thread");
    (tx, thread)
}

/// Reads a WAV this app wrote; one cut short by a crash is read to its end.
pub fn read(path: &Path) -> io::Result<Vec<f32>> {
    let bytes = fs::read(path)?;
    let data = bytes.get(HEADER_LEN as usize..).unwrap_or_default();
    Ok(data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / i16::MAX as f32).collect())
}

struct Writer {
    file: BufWriter<File>,
    samples: u32,
}

impl Writer {
    fn create(path: &Path) -> io::Result<Writer> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&header(0))?;
        Ok(Writer { file, samples: 0 })
    }

    fn add(&mut self, pcm: &[f32]) -> io::Result<()> {
        for &x in pcm {
            self.file.write_all(&((x.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())?;
        }
        let before = self.samples;
        self.samples = self.samples.saturating_add(pcm.len() as u32);
        if before / HEADER_EVERY != self.samples / HEADER_EVERY {
            self.write_header()?;
        }
        Ok(())
    }

    /// Writes out what is buffered and sets the header's sizes to the samples so far.
    fn write_header(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let file = self.file.get_mut();
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header(self.samples))?;
        file.seek(SeekFrom::End(0))?;
        Ok(())
    }
}

/// The 44-byte header of a 16 kHz, 16-bit mono WAV holding `samples` samples. Past the format's 4 GB (37 hours) the
/// sizes stay at their maximum; this app reads its WAVs to their end anyway.
fn header(samples: u32) -> [u8; HEADER_LEN as usize] {
    let data = samples.saturating_mul(2).min(u32::MAX - 36);
    let mut h = [0u8; HEADER_LEN as usize];
    let mut put = |at: usize, bytes: &[u8]| h[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, b"RIFF");
    put(4, &(36 + data).to_le_bytes());
    put(8, b"WAVEfmt ");
    put(16, &16u32.to_le_bytes()); // size of the fmt chunk
    put(20, &1u16.to_le_bytes()); // PCM
    put(22, &1u16.to_le_bytes()); // channels
    put(24, &SAMPLE_RATE.to_le_bytes());
    put(28, &(SAMPLE_RATE * 2).to_le_bytes()); // bytes per second
    put(32, &2u16.to_le_bytes()); // bytes per frame
    put(34, &16u16.to_le_bytes()); // bits per sample
    put(36, b"data");
    put(40, &data.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_describes_16_khz_16_bit_mono() {
        let h = header(16_000);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 36 + 32_000);
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes(h[34..36].try_into().unwrap()), 16);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 32_000);
    }

    #[test]
    fn what_is_written_reads_back() {
        let path = std::env::temp_dir().join(format!("tinydictate-test-{}.wav", std::process::id()));
        let (tx, thread) = spawn(path.clone(), |e| panic!("{e}"));
        tx.send(Wav::Audio(vec![0.5; 20_000])).unwrap();
        tx.send(Wav::Finish).unwrap();
        thread.join().unwrap();
        let back = read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(back.len(), 20_000);
        assert!((back[0] - 0.5).abs() < 1e-3);
    }
}
