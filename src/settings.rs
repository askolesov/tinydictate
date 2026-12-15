//! The settings chosen in the menu, kept in `~/.tinydictate/settings.json` so that they outlive a restart.

use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use crate::platform::{DICTATION_SHORTCUTS, MEETING_SHORTCUTS};
use crate::recognizer::{AUTO, LANGUAGES};
use crate::update::Channel;
use crate::{files, log};

/// How the panel shows the text as it is recognized.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Panel {
    #[serde(rename = "full")]
    Full,
    /// Narrow and one line high: enough to see that recognition runs.
    #[serde(rename = "compact")]
    Compact,
    /// No live text; messages still show.
    #[serde(rename = "off")]
    Off,
}

impl Panel {
    pub const ALL: [Panel; 3] = [Panel::Full, Panel::Compact, Panel::Off];

    pub fn title(self) -> &'static str {
        match self {
            Panel::Full => "Full",
            Panel::Compact => "Compact",
            Panel::Off => "Off",
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The chosen hotkeys' ids (`shortcuts`).
    pub dictation_shortcut: String,
    pub meeting_shortcut: String,
    pub panel: Panel,
    pub ask_to_stop_when_quiet: bool,
    /// The model's language codes of one of `LANGUAGES`, as `["ru", "en"]`.
    pub language: Vec<String>,
    /// The microphone's name; none for the system's default one.
    pub microphone: Option<String>,
    pub update_channel: Channel,
    /// Look for a newer release at each start and once a day; going back to an earlier version turns it off.
    pub check_updates: bool,
    /// The first start's hint (the shortcuts, and where the guide is) has been shown.
    pub welcomed: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            dictation_shortcut: DICTATION_SHORTCUTS[0].id.to_owned(),
            meeting_shortcut: MEETING_SHORTCUTS[0].id.to_owned(),
            panel: Panel::Full,
            ask_to_stop_when_quiet: true,
            language: codes(AUTO),
            microphone: None,
            update_channel: Channel::Stable,
            check_updates: true,
            welcomed: false,
        }
    }
}

impl Settings {
    /// The saved settings; the defaults where there are none or the file can't be read.
    pub fn load() -> Settings {
        let read = match fs::read_to_string(files::settings()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Settings::default(),
            read => read.and_then(|text| serde_json::from_str(&text).map_err(io::Error::other)),
        };
        read.unwrap_or_else(|e| {
            log::line(&format!("settings: {e}"));
            Settings::default()
        })
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(files::root())?;
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        files::write_text(&files::settings(), &(text + "\n"))
    }

    /// The language's index in `LANGUAGES`; the automatic choice if it is no longer there.
    pub fn language_index(&self) -> usize {
        (0..LANGUAGES.len()).find(|&i| codes(i) == self.language).unwrap_or(AUTO)
    }
}

/// The codes of the `i`th of `LANGUAGES`.
pub fn codes(i: usize) -> Vec<String> {
    LANGUAGES[i].1.iter().map(|c| (*c).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let settings = Settings {
            dictation_shortcut: DICTATION_SHORTCUTS[2].id.to_owned(),
            meeting_shortcut: MEETING_SHORTCUTS[1].id.to_owned(),
            panel: Panel::Compact,
            ask_to_stop_when_quiet: false,
            language: vec!["en".to_owned()],
            microphone: Some("USB Mic".to_owned()),
            update_channel: Channel::ReleaseCandidate,
            check_updates: false,
            welcomed: true,
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains("\"compact\""));
        assert!(text.contains("\"rc\""));
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), settings);
        assert_eq!(settings.language_index(), 1);
    }

    /// A file from before: its old fields are left out, the rest kept.
    #[test]
    fn an_older_file_keeps_what_it_can() {
        let old = r#"{"dictation_shortcut": "cmd+shift+s", "compact": true, "live_text": false, "language": ["en"]}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.language, ["en"]);
        assert_eq!(settings.panel, Panel::Full);
        assert_eq!(settings.meeting_shortcut, MEETING_SHORTCUTS[0].id);
    }

    #[test]
    fn the_default_language_is_automatic() {
        assert_eq!(Settings::default().language, ["ru", "en"]);
        let settings = Settings { language: vec!["tlh".to_owned()], ..Settings::default() };
        assert_eq!(settings.language_index(), AUTO);
    }
}
