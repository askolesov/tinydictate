//! Every dictation on disk while it is spoken, so a crash or a lost paste loses nothing: its audio as a WAV and its
//! text, in ~/Library/Application Support/tinydictate/recordings; the last `KEEP` dictations stay. A thread of its own
//! writes them, fed straight from the microphone, so the disk keeps pace with speech however far recognition lags.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use crate::audio::SAMPLE_RATE;
use crate::log;

/// How many dictations are kept.
const KEEP: usize = 20;
/// How often the WAV header is brought up to date, in samples: what a crash can leave unreadable at most.
const HEADER_EVERY: u32 = SAMPLE_RATE;
/// A dictation shorter than this with no text is a mis-pressed key, not worth a place among the `KEEP`.
const TOO_SHORT: u32 = SAMPLE_RATE;

/// What the app asks of the writer.
pub enum Save {
    /// A dictation starts; its number goes with a report of its failure.
    Start(u64),
    /// 16 kHz mono audio of the dictation.
    Audio(Vec<f32>),
    /// The dictation's text so far, replacing the saved one.
    Text(String),
    /// The dictation is over.
    Finish,
    /// The app quits: the thread finishes what it saves and ends.
    Exit,
}

/// A saved dictation's text and when it started.
pub struct Saved {
    /// The start, as `14.12 18:05`.
    pub when: String,
    pub text: String,
}

/// The folder of the saved dictations.
pub fn dir() -> PathBuf {
    log::home().join("Library/Application Support/tinydictate/recordings")
}

/// Starts the writer thread; `failed` is told when a dictation can't be saved: its number and why (once per dictation).
pub fn spawn(failed: impl Fn(u64, String) + Send + 'static) -> (Sender<Save>, JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("recordings".into())
        .spawn(move || {
            let mut current: Option<Recording> = None;
            let mut dictation = 0;
            let fail = |e: io::Error, current: &mut Option<Recording>, dictation: u64| {
                *current = None;
                log::line(&format!("saving the dictation: {e}"));
                failed(dictation, e.to_string());
            };
            while let Ok(save) = rx.recv() {
                match save {
                    Save::Start(number) => match Recording::start() {
                        Ok(r) => {
                            current = Some(r);
                            dictation = number;
                        }
                        Err(e) => fail(e, &mut current, number),
                    },
                    Save::Audio(pcm) => {
                        if let Some(Err(e)) = current.as_mut().map(|r| r.add_audio(&pcm)) {
                            fail(e, &mut current, dictation);
                        }
                    }
                    Save::Text(text) => {
                        if let Some(Err(e)) = current.as_mut().map(|r| r.save_text(&text)) {
                            fail(e, &mut current, dictation);
                        }
                    }
                    Save::Finish | Save::Exit => {
                        let exit = matches!(save, Save::Exit);
                        if let Some(Err(e)) = current.take().map(Recording::finish) {
                            fail(e, &mut current, dictation);
                        }
                        if exit {
                            return;
                        }
                    }
                }
            }
        })
        .expect("start the recordings thread");
    (tx, thread)
}

/// The last `n` saved dictations with text, newest first.
pub fn recent(n: usize) -> Vec<Saved> {
    let dir = dir();
    let mut names = names(&dir).unwrap_or_default();
    names.reverse();
    names
        .into_iter()
        .filter_map(|name| {
            let text = fs::read_to_string(dir.join(format!("{name}.txt"))).ok()?;
            // `2026-12-14 18-05-49` → `14.12 18:05`
            let when = format!("{}.{} {}:{}", name.get(8..10)?, name.get(5..7)?, name.get(11..13)?, name.get(14..16)?);
            (!text.trim().is_empty()).then_some(Saved { when, text })
        })
        .take(n)
        .collect()
}

/// One dictation being saved: `<time>.wav` (16 kHz, 16-bit mono) and `<time>.txt`.
struct Recording {
    wav: BufWriter<File>,
    wav_path: PathBuf,
    samples: u32,
    text: PathBuf,
    has_text: bool,
}

impl Recording {
    /// Starts saving a new dictation, removing the oldest ones beyond `KEEP`.
    fn start() -> io::Result<Recording> {
        let dir = dir();
        fs::create_dir_all(&dir)?;
        prune(&dir)?;
        let (name, file) = create_new(&dir, &log::local_time().file_name())?;
        let mut wav = BufWriter::new(file);
        wav.write_all(&header(0))?;
        log::line(&format!("saving to {name}.wav"));
        Ok(Recording {
            wav,
            wav_path: dir.join(format!("{name}.wav")),
            samples: 0,
            text: dir.join(format!("{name}.txt")),
            has_text: false,
        })
    }

    fn add_audio(&mut self, pcm: &[f32]) -> io::Result<()> {
        for &x in pcm {
            self.wav.write_all(&((x.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())?;
        }
        let before = self.samples;
        self.samples += pcm.len() as u32;
        if before / HEADER_EVERY != self.samples / HEADER_EVERY {
            self.write_header()?;
        }
        Ok(())
    }

    /// Replaces the saved text; written to a temporary file first, so a crash never leaves it half written.
    fn save_text(&mut self, text: &str) -> io::Result<()> {
        self.has_text = !text.trim().is_empty();
        let tmp = self.text.with_extension("txt.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, &self.text)
    }

    /// Completes the files, or removes them if the dictation was a mis-pressed key.
    fn finish(mut self) -> io::Result<()> {
        if self.samples < TOO_SHORT && !self.has_text {
            drop(self.wav);
            let _ = fs::remove_file(&self.text);
            return fs::remove_file(&self.wav_path);
        }
        self.write_header()
    }

    /// Writes out what is buffered and sets the header's sizes to the samples so far.
    fn write_header(&mut self) -> io::Result<()> {
        self.wav.flush()?;
        let file = self.wav.get_mut();
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&header(self.samples))?;
        file.seek(SeekFrom::End(0))?;
        Ok(())
    }
}

/// Creates `<name>.wav`, or `<name> 2.wav`, … if a dictation already started in the same second.
fn create_new(dir: &Path, name: &str) -> io::Result<(String, File)> {
    let mut candidate = name.to_owned();
    for n in 2.. {
        match OpenOptions::new().write(true).create_new(true).open(dir.join(format!("{candidate}.wav"))) {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => candidate = format!("{name} {n}"),
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// The 44-byte header of a 16 kHz, 16-bit mono WAV holding `samples` samples.
fn header(samples: u32) -> [u8; 44] {
    let data = samples * 2;
    let mut h = [0u8; 44];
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

/// The saved dictations' names, oldest first: names are times, so they sort.
fn names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".wav").map(str::to_owned))
        .collect();
    names.sort();
    Ok(names)
}

/// Removes the oldest dictations so that, with the one about to start, `KEEP` remain.
fn prune(dir: &Path) -> io::Result<()> {
    let names = names(dir)?;
    let extra = (names.len() + 1).saturating_sub(KEEP);
    for name in &names[..extra] {
        let _ = fs::remove_file(dir.join(format!("{name}.wav")));
        let _ = fs::remove_file(dir.join(format!("{name}.txt")));
    }
    Ok(())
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
}
