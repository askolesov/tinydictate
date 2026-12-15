//! A plain log file, ~/Library/Logs/tinydictate.log, to see what happened in a dictation or a meeting; and the local
//! time the app stamps it and names its files by.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

pub fn line(msg: &str) {
    let file = FILE.get_or_init(|| {
        let path = crate::files::home().join("Library/Logs/tinydictate.log");
        OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    });
    let t = local_time();
    let stamp =
        format!("{}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", t.year, t.month, t.day, t.hour, t.minute, t.second, t.ms);
    eprintln!("{stamp} {msg}");
    if let Some(Ok(mut f)) = file.as_ref().map(Mutex::lock) {
        let _ = writeln!(f, "{stamp} {msg}");
    }
}

/// A moment in local time.
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub ms: u32,
}

impl LocalTime {
    /// As `2026-12-14 18-05-49`, for file names: they sort by time.
    pub fn file_name(&self) -> String {
        format!(
            "{}-{:02}-{:02} {:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
    /// As `18:05`.
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

pub fn local_time() -> LocalTime {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    // SAFETY: localtime_r only reads `secs` and writes the struct we pass.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut t);
        t
    };
    LocalTime {
        year: t.tm_year + 1900,
        month: t.tm_mon as u32 + 1,
        day: t.tm_mday as u32,
        hour: t.tm_hour as u32,
        minute: t.tm_min as u32,
        second: t.tm_sec as u32,
        ms: now.subsec_millis(),
    }
}
