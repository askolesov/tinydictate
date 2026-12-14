//! A plain log file, ~/Library/Logs/tinydictate.log, to see what happened in a dictation.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

pub fn line(msg: &str) {
    let file = FILE.get_or_init(|| {
        let path = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Library/Logs/tinydictate.log"))?;
        OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    });
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let (secs, ms) = (now.as_secs(), now.subsec_millis());
    let stamp = format!("{:02}:{:02}:{:02}.{ms:03}", secs / 3600 % 24, secs / 60 % 60, secs % 60);
    eprintln!("{stamp} {msg}");
    if let Some(Ok(mut f)) = file.as_ref().map(Mutex::lock) {
        let _ = writeln!(f, "{stamp} {msg}");
    }
}
