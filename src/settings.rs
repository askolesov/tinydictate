//! The settings chosen in the menu, kept in `~/.tinydictate/settings.json` so that they outlive a restart.

use std::fs;
use std::io;

use global_hotkey::hotkey::Code;
use serde::{Deserialize, Serialize};

use crate::languages::LANGUAGES;
use crate::update::Channel;
use crate::{files, log};

/// The key that, with ⌘⇧, starts and stops a dictation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shortcut {
    #[serde(rename = "cmd+shift+d")]
    D,
    #[serde(rename = "cmd+shift+s")]
    S,
}

impl Shortcut {
    /// The choices, in the menu's order.
    pub const ALL: [Shortcut; 2] = [Shortcut::D, Shortcut::S];

    pub fn code(self) -> Code {
        match self {
            Shortcut::D => Code::KeyD,
            Shortcut::S => Code::KeyS,
        }
    }

    /// As the menu writes it: ⌘⇧D on macOS, Ctrl+Alt+D on Windows.
    pub fn title(self) -> String {
        let key = match self {
            Shortcut::D => 'D',
            Shortcut::S => 'S',
        };
        format!("{}{key}", crate::platform::MODIFIERS_TITLE)
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dictation_shortcut: Shortcut,
    /// The panel narrow and one line high.
    pub compact: bool,
    /// The panel with the text as it is recognized, in dictations and meetings.
    pub live_text: bool,
    pub ask_to_stop_when_quiet: bool,
    /// The model's language codes of one of `LANGUAGES`, as `["ru", "en"]`.
    pub language: Vec<String>,
    pub update_channel: Channel,
    /// Look for a newer release at each start and once a day; going back to an earlier version turns it off.
    pub check_updates: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            dictation_shortcut: Shortcut::D,
            compact: false,
            live_text: true,
            ask_to_stop_when_quiet: true,
            language: codes(0),
            update_channel: Channel::Stable,
            check_updates: true,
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

    /// The language's index in `LANGUAGES`; the first one if it is no longer there.
    pub fn language_index(&self) -> usize {
        (0..LANGUAGES.len()).find(|&i| codes(i) == self.language).unwrap_or(0)
    }
}

/// The codes of the `i`th of `LANGUAGES`.
pub fn codes(i: usize) -> Vec<String> {
    LANGUAGES[i].codes.iter().map(|c| (*c).to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let settings = Settings {
            dictation_shortcut: Shortcut::S,
            compact: true,
            live_text: false,
            ask_to_stop_when_quiet: false,
            language: vec!["en".to_owned()],
            update_channel: Channel::ReleaseCandidate,
            check_updates: false,
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains("\"cmd+shift+s\""));
        assert!(text.contains("\"rc\""));
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), settings);
        assert_eq!(settings.language_index(), 1);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"compact": true}"#).unwrap();
        assert!(settings.compact);
        assert_eq!(settings.dictation_shortcut, Shortcut::D);
        assert!(settings.live_text);
    }

    #[test]
    fn unknown_language_falls_back_to_the_first() {
        let settings = Settings { language: vec!["tlh".to_owned()], ..Settings::default() };
        assert_eq!(settings.language_index(), 0);
    }
}
