//! Where things are kept, in ~/.tinydictate: `dictations/` (each one's `<date time>.wav` and `.txt`, the last `KEEP`),
//! `meetings/<date time>/` (`me.wav`, `them.wav`, `transcript.md`; never removed), `models/` (downloaded at the first
//! start), `versions/` (kept to go back to), `update/` (an update on its way in) and `settings.json`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// How many dictations are kept.
const KEEP: usize = 500;

/// A saved dictation's text and when it started.
pub struct Saved {
    /// The start, as `14.12 18:05`.
    pub when: String,
    pub text: String,
}

/// A past meeting, for the menu as a dictation is: when it started, its words, and what opens it.
pub struct SavedMeeting {
    /// The start, as `14.12 18:05`.
    pub when: String,
    /// The transcript's words, without times and speakers.
    pub text: String,
    /// Its transcript, or its folder if it has none.
    pub open: PathBuf,
}

/// A dictation's files.
pub struct Dictation {
    pub wav: PathBuf,
    pub text: PathBuf,
}

/// A meeting's files.
pub struct Meeting {
    pub dir: PathBuf,
    pub transcript: PathBuf,
    /// The live transcript, kept when the final one has to leave a track out.
    pub live_transcript: PathBuf,
    /// The microphone's track, then what the computer played.
    pub wavs: [PathBuf; 2],
}

impl Meeting {
    fn at(dir: PathBuf) -> Meeting {
        Meeting {
            transcript: dir.join("transcript.md"),
            live_transcript: dir.join("transcript-live.md"),
            wavs: [dir.join("me.wav"), dir.join("them.wav")],
            dir,
        }
    }
}

pub fn root() -> PathBuf {
    crate::platform::home().join(".tinydictate")
}

pub fn dictations() -> PathBuf {
    root().join("dictations")
}

pub fn meetings() -> PathBuf {
    root().join("meetings")
}

/// The versions kept to go back to, one folder each.
pub fn versions() -> PathBuf {
    root().join("versions")
}

/// Where an update is downloaded and unpacked before it replaces the app.
pub fn update_staging() -> PathBuf {
    root().join("update")
}

pub fn models() -> PathBuf {
    root().join("models")
}

pub fn settings() -> PathBuf {
    root().join("settings.json")
}

/// Makes room for a new dictation named `name` (a start time, as `2026-12-14 18-05-49`) and returns its files.
pub fn new_dictation(name: &str) -> io::Result<Dictation> {
    let dir = dictations();
    fs::create_dir_all(&dir)?;
    let names = dictation_names(&dir)?;
    for old in &names[..(names.len() + 1).saturating_sub(KEEP)] {
        let _ = fs::remove_file(dir.join(format!("{old}.wav")));
        let _ = fs::remove_file(dir.join(format!("{old}.txt")));
    }
    let base = unused(&dir, name, |p| p.with_extension("wav").exists());
    Ok(Dictation { wav: base.with_extension("wav"), text: base.with_extension("txt") })
}

/// Creates a new meeting's folder, named `name`, and returns its files.
pub fn new_meeting(name: &str) -> io::Result<Meeting> {
    let dir = meetings();
    fs::create_dir_all(&dir)?;
    let path = unused(&dir, name, Path::exists);
    fs::create_dir(&path)?;
    Ok(Meeting::at(path))
}

/// The meetings whose transcript has one of `lines`, whole.
pub fn meetings_marked(lines: &[String]) -> Vec<Meeting> {
    let Ok(entries) = fs::read_dir(meetings()) else { return Vec::new() };
    entries
        .filter_map(|e| Some(Meeting::at(e.ok()?.path())))
        .filter(|m| fs::read_to_string(&m.transcript).is_ok_and(|t| t.lines().any(|l| lines.iter().any(|m| m == l))))
        .collect()
}

/// The command that downloads `url` to `to`. It gives up on a connection that stalls (under 1 KB/s for a minute)
/// rather than waiting forever, and tries again on passing errors.
pub fn download(url: &str, to: &Path) -> std::process::Command {
    let mut curl = crate::platform::curl();
    curl.args(["--fail", "--silent", "--show-error", "--location", "--retry", "3", "--connect-timeout", "20"])
        .args(["--speed-limit", "1024", "--speed-time", "60", "--output"])
        .arg(to)
        .arg(url);
    curl
}

/// A file's SHA-256, in hex.
pub fn sha256(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0; 1 << 16];
    loop {
        match io::Read::read(&mut file, &mut buf)? {
            0 => break,
            n => hasher.update(&buf[..n]),
        }
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Replaces a text file: written to a temporary file and flushed to disk first, so a crash leaves the old text or the
/// new, never half of one.
pub fn write_text(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(tmp, path)
}

/// The last `n` saved dictations with text, newest first.
pub fn recent_dictations(n: usize) -> Vec<Saved> {
    let dir = dictations();
    let mut names = dictation_names(&dir).unwrap_or_default();
    names.reverse();
    names
        .into_iter()
        .filter_map(|name| {
            let text = fs::read_to_string(dir.join(format!("{name}.txt"))).ok()?;
            (!text.trim().is_empty()).then_some(Saved { when: when(&name)?, text })
        })
        .take(n)
        .collect()
}

/// The last `n` meetings, newest first.
pub fn recent_meetings(n: usize) -> Vec<SavedMeeting> {
    let Ok(entries) = fs::read_dir(meetings()) else { return Vec::new() };
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    names.sort();
    names
        .into_iter()
        .rev()
        .filter_map(|name| {
            let m = Meeting::at(meetings().join(&name));
            let transcript = fs::read_to_string(&m.transcript).ok();
            let text = transcript.as_deref().map(meeting_words).unwrap_or_default();
            let open = if transcript.is_some() { m.transcript } else { m.dir };
            Some(SavedMeeting { when: when(&name)?, text, open })
        })
        .take(n)
        .collect()
}

/// The words of a meeting's transcript: its `[00:12:31] Me: …` lines, without the time and the speaker.
fn meeting_words(transcript: &str) -> String {
    transcript
        .lines()
        .filter_map(|l| l.strip_prefix('[')?.split_once("] ")?.1.split_once(": ").map(|(_, words)| words))
        .collect::<Vec<_>>()
        .join(" ")
}

/// When something named by its start time started, as `14.12 18:05`: `2026-12-14 18-05-49` → `14.12 18:05`.
pub fn when(name: &str) -> Option<String> {
    Some(format!("{}.{} {}:{}", name.get(8..10)?, name.get(5..7)?, name.get(11..13)?, name.get(14..16)?))
}

/// `dir/name`, or `dir/name 2`, … if that is taken (two starts in one second).
fn unused(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut path = dir.join(name);
    for n in 2.. {
        if !taken(&path) {
            break;
        }
        path = dir.join(format!("{name} {n}"));
    }
    path
}

/// The saved dictations' names, oldest first: names are times, so they sort.
fn dictation_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok()?.strip_suffix(".wav").map(str::to_owned))
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meetings_words_leave_out_the_header_times_and_speakers() {
        let t = "# Meeting x\n\n- Duration: 00:01:00\n\n[00:00:01] Me: Hello there.\n[00:00:04] Them: Hi!\n";
        assert_eq!(meeting_words(t), "Hello there. Hi!");
    }

    #[test]
    fn when_reads_a_start_time_name() {
        assert_eq!(when("2026-12-14 18-05-49").as_deref(), Some("14.12 18:05"));
        assert_eq!(when("2026-12-14 18-05-49 2").as_deref(), Some("14.12 18:05"));
        assert_eq!(when("junk"), None);
    }
}
