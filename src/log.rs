//! A plain log file (`platform::log_path`: ~/Library/Logs/tinydictate.log on macOS) to see what happened in a dictation
//! or a meeting; and the local time the app stamps it and names its files by.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

pub fn line(msg: &str) {
    let file = FILE.get_or_init(|| {
        let path = crate::platform::log_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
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
    crate::platform::local_time()
}
