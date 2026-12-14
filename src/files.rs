//! Where things are kept, in ~/.tinydictate: `dictations/` (each one's `<date time>.wav` and `.txt`, the last `KEEP`)
//! and `meetings/<date time>/` (never removed).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::log;

/// How many dictations are kept.
const KEEP: usize = 500;

/// A saved dictation's text and when it started.
pub struct Saved {
    /// The start, as `14.12 18:05`.
    pub when: String,
    pub text: String,
}

pub fn root() -> PathBuf {
    log::home().join(".tinydictate")
}

/// Makes room for a new dictation and returns its path without the extension, e.g. `…/dictations/2026-12-14 18-05-49`.
pub fn new_dictation(name: &str) -> io::Result<PathBuf> {
    let dir = root().join("dictations");
    fs::create_dir_all(&dir)?;
    let names = dictation_names(&dir)?;
    for old in &names[..(names.len() + 1).saturating_sub(KEEP)] {
        let _ = fs::remove_file(dir.join(format!("{old}.wav")));
        let _ = fs::remove_file(dir.join(format!("{old}.txt")));
    }
    Ok(unused(&dir, name, |p| p.with_extension("wav").exists()))
}

/// Creates a new meeting's folder.
pub fn new_meeting(name: &str) -> io::Result<PathBuf> {
    let dir = root().join("meetings");
    fs::create_dir_all(&dir)?;
    let path = unused(&dir, name, |p| p.exists());
    fs::create_dir(&path)?;
    Ok(path)
}

/// Replaces a text file; written to a temporary file first, so a crash never leaves it half written.
pub fn write_text(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(tmp, path)
}

/// The last `n` saved dictations with text, newest first.
pub fn recent_dictations(n: usize) -> Vec<Saved> {
    let dir = root().join("dictations");
    let mut names = dictation_names(&dir).unwrap_or_default();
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
