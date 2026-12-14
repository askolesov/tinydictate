//! Every dictation on disk while it is spoken, so a crash or a lost paste loses nothing: its audio as a WAV and its
//! text, in ~/Library/Application Support/tinydictate/recordings; the last `KEEP` dictations stay.

use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;

use crate::log;

/// How many dictations are kept.
const KEEP: usize = 20;
const RATE: u32 = 16_000;
/// How often the WAV header is brought up to date, in samples: what a crash can leave unreadable at most.
const HEADER_EVERY: u32 = RATE;

/// The folder of the saved dictations.
pub fn dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/tinydictate/recordings")
}

/// One dictation being saved: `<time>.wav` (16 kHz, 16-bit mono) and `<time>.txt`.
pub struct Recording {
    wav: BufWriter<File>,
    samples: u32,
    since_header: u32,
    text: PathBuf,
}

impl Recording {
    /// Starts saving a new dictation, removing the oldest ones beyond `KEEP`.
    pub fn start() -> io::Result<Recording> {
        let dir = dir();
        fs::create_dir_all(&dir)?;
        prune(&dir)?;
        let name = local_time();
        let mut wav = BufWriter::new(File::create(dir.join(format!("{name}.wav")))?);
        wav.write_all(&header(0))?;
        log::line(&format!("saving to {name}.wav"));
        Ok(Recording { wav, samples: 0, since_header: 0, text: dir.join(format!("{name}.txt")) })
    }

    pub fn add_audio(&mut self, pcm: &[f32]) -> io::Result<()> {
        for &x in pcm {
            self.wav.write_all(&((x.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())?;
        }
        self.samples += pcm.len() as u32;
        self.since_header += pcm.len() as u32;
        if self.since_header >= HEADER_EVERY {
            self.since_header = 0;
            self.write_header()?;
        }
        Ok(())
    }

    /// Replaces the saved text; written to a temporary file first, so a crash never leaves it half written.
    pub fn save_text(&self, text: &str) -> io::Result<()> {
        let tmp = self.text.with_extension("txt.tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, &self.text)
    }

    pub fn finish(mut self) -> io::Result<()> {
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
    put(24, &RATE.to_le_bytes());
    put(28, &(RATE * 2).to_le_bytes()); // bytes per second
    put(32, &2u16.to_le_bytes()); // bytes per frame
    put(34, &16u16.to_le_bytes()); // bits per sample
    put(36, b"data");
    put(40, &data.to_le_bytes());
    h
}

/// Removes the oldest dictations so that, with the one about to start, `KEEP` remain. Names are times, so they sort
/// oldest first.
fn prune(dir: &PathBuf) -> io::Result<()> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".wav").map(str::to_owned))
        .collect();
    names.sort();
    let extra = (names.len() + 1).saturating_sub(KEEP);
    for name in &names[..extra] {
        let _ = fs::remove_file(dir.join(format!("{name}.wav")));
        let _ = fs::remove_file(dir.join(format!("{name}.txt")));
    }
    Ok(())
}

/// The local time as `2026-12-14 18-05-49`, for file names.
fn local_time() -> String {
    // SAFETY: time and localtime_r only write the struct we pass.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        )
    }
}
