//! A meeting's transcript file, and the full-context pass that makes it final.

use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tinyasr::{Models, Word};

use crate::audio::SAMPLE_RATE;
use crate::files::{self, Meeting};
use crate::languages::LANGUAGES;
use crate::recognizer;
use crate::{log, transcript, wav};

/// The speakers of a meeting's tracks, in the order of `Meeting::wavs`.
pub const SPEAKERS: [&str; 2] = ["Me", "Them"];
/// The transcript's state while recording.
pub const LIVE: &str = "live";
/// The transcript's state from the end of the meeting until the full-context pass replaces it. Found at startup, it
/// means the pass didn't finish (the app quit), as `LIVE` means the recording didn't: the pass is run.
pub const REDOING: &str = "live (being redone with full context)";
/// The full-context pass failed: the live transcript stays, and the pass isn't tried again at each start.
const FAILED: &str = "live (the full-context pass failed; see the log)";
const FINAL: &str = "final";

/// What a meeting's transcript says about it.
pub struct Header {
    pub name: String,
    pub duration: Duration,
    pub langs: &'static [&'static str],
}

impl Header {
    /// The transcript file: what it is, then its lines.
    pub fn markdown(&self, state: &str, body: &str) -> String {
        format!(
            "# Meeting {}\n\n- Duration: {}\n- Languages: {}\n- Audio: me.wav (microphone), them.wav (what the \
             computer played)\n- Transcript: {state}\n\n{body}",
            self.name,
            transcript::clock(self.duration.as_secs()),
            self.langs.join(", ")
        )
    }

    /// The header of a transcript file this app wrote, for a meeting in `files`.
    pub fn read(files: &Meeting, text: &str) -> Header {
        let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(&format!("- {key}: ")).map(str::to_owned));
        let duration = field("Duration")
            .and_then(|d| {
                let p: Vec<u64> = d.split(':').filter_map(|n| n.parse().ok()).collect();
                (p.len() == 3).then(|| Duration::from_secs(p[0] * 3600 + p[1] * 60 + p[2]))
            })
            .unwrap_or_default();
        let langs = field("Languages")
            .and_then(|l| LANGUAGES.iter().find(|lang| lang.codes.join(", ") == l).map(|lang| lang.codes))
            .unwrap_or(LANGUAGES[0].codes);
        let name = files.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Header { name, duration, langs }
    }
}

/// Recognizes a meeting's tracks again, whole, once `writers` have completed their files, and replaces the transcript;
/// on a thread of its own. `progress` is told how far it has got, in percent; `done`, the meeting's folder, or why the
/// live transcript stays.
pub fn final_pass(
    files: Meeting,
    header: Header,
    models: Arc<Models>,
    writers: Vec<JoinHandle<()>>,
    progress: impl Fn(u32) + Send + 'static,
    done: impl FnOnce(Result<PathBuf, String>) + Send + 'static,
) {
    thread::Builder::new()
        .name("final pass".into())
        .spawn(move || {
            for w in writers {
                let _ = w.join();
            }
            let pass = panic::catch_unwind(AssertUnwindSafe(|| redo(&files, &header, &models, &progress)));
            let result = match pass {
                Ok(Ok(())) => Ok(files.dir.clone()),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("recognition broke down".to_owned()),
            };
            if let Err(e) = &result {
                log::line(&format!("{}: final pass: {e}", files.dir.display()));
                set_state(&files, FAILED);
            }
            done(result);
        })
        .expect("start the final pass");
}

/// The pass itself: one track at a time, so only one is in memory. A track that can't be read is left out, and the
/// live transcript, the only text of it, is kept beside the final one.
fn redo(files: &Meeting, header: &Header, models: &Models, progress: &impl Fn(u32)) -> Result<(), String> {
    let seconds = |p: &PathBuf| std::fs::metadata(p).map_or(0.0, |m| m.len() as f32 / 2.0 / SAMPLE_RATE as f32);
    let total = files.wavs.iter().map(seconds).sum::<f32>().max(1.0);
    let mut done = 0.0;
    let mut shown = 0;
    let mut tracks: Vec<(&str, Vec<Word>)> = Vec::new();
    let mut left_out = false;
    for (speaker, path) in SPEAKERS.into_iter().zip(&files.wavs) {
        let audio = match wav::read(path) {
            Ok(audio) => audio,
            Err(e) => {
                log::line(&format!("{}: {e}", path.display()));
                left_out = true;
                continue;
            }
        };
        let words = recognizer::transcribe(models, &audio, header.langs, |at| {
            let percent = ((done + at) / total * 100.0) as u32;
            if percent != shown {
                shown = percent;
                progress(percent);
            }
        });
        done += audio.len() as f32 / SAMPLE_RATE as f32;
        tracks.push((speaker, words));
    }
    if tracks.is_empty() {
        return Err("no track could be read".to_owned());
    }
    if left_out {
        std::fs::copy(&files.transcript, &files.live_transcript).map_err(|e| format!("keeping the live text: {e}"))?;
    }
    let text = transcript::merge(tracks.iter().map(|(speaker, words)| (*speaker, words)));
    files::write_text(&files.transcript, &header.markdown(FINAL, &text)).map_err(|e| e.to_string())
}

/// Rewrites the state line of a meeting's transcript, keeping its lines.
fn set_state(files: &Meeting, state: &str) {
    let Ok(text) = std::fs::read_to_string(&files.transcript) else { return };
    let text: String = text
        .lines()
        .map(|l| if l.starts_with("- Transcript: ") { format!("- Transcript: {state}\n") } else { format!("{l}\n") })
        .collect();
    if let Err(e) = files::write_text(&files.transcript, &text) {
        log::line(&format!("{}: {e}", files.transcript.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_reads_back() {
        let files = Meeting {
            dir: PathBuf::from("/m/2026-12-14 18-05-49"),
            transcript: PathBuf::new(),
            live_transcript: PathBuf::new(),
            wavs: [PathBuf::new(), PathBuf::new()],
        };
        let header =
            Header { name: "2026-12-14 18-05-49".into(), duration: Duration::from_secs(3725), langs: &["ru", "en"] };
        let back = Header::read(&files, &header.markdown(REDOING, "[00:00:01] Me: hi\n"));
        assert_eq!(back.name, header.name);
        assert_eq!(back.duration, header.duration);
        assert_eq!(back.langs, header.langs);
    }
}
