//! The hotkeys that start and stop a recording: five to choose from for each kind (the platform's lists), kept in the
//! settings by id. The two lists share no hotkey, so the chosen ones never collide.

use global_hotkey::hotkey::{Code, HotKey, Modifiers};

use crate::Kind;
use crate::platform::{DICTATION_SHORTCUTS, MEETING_SHORTCUTS};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shortcut {
    /// As the settings keep it, as `cmd+shift+d`.
    pub id: &'static str,
    pub modifiers: Modifiers,
    pub code: Code,
    /// As the menu writes it, as `⌘⇧D` or `Ctrl+Alt+D`.
    pub title: &'static str,
}

impl Shortcut {
    pub fn hotkey(self) -> HotKey {
        HotKey::new(Some(self.modifiers), self.code)
    }
}

/// The hotkeys a kind of recording can have, the default first.
pub fn options(kind: Kind) -> &'static [Shortcut] {
    match kind {
        Kind::Dictation => &DICTATION_SHORTCUTS,
        Kind::Meeting => &MEETING_SHORTCUTS,
    }
}

/// The hotkey of `kind` kept as `id`; the default if it is no longer offered.
pub fn find(kind: Kind, id: &str) -> Shortcut {
    let options = options(kind);
    options.iter().find(|s| s.id == id).copied().unwrap_or(options[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_have_five_each_and_share_none() {
        assert_eq!(DICTATION_SHORTCUTS.len(), 5);
        assert_eq!(MEETING_SHORTCUTS.len(), 5);
        for d in &DICTATION_SHORTCUTS {
            assert!(MEETING_SHORTCUTS.iter().all(|m| m.hotkey() != d.hotkey() && m.id != d.id), "{}", d.id);
        }
    }

    #[test]
    fn an_unknown_id_gives_the_default() {
        assert_eq!(find(Kind::Dictation, "cmd+shift+s"), DICTATION_SHORTCUTS[0]);
        assert_eq!(find(Kind::Meeting, MEETING_SHORTCUTS[2].id), MEETING_SHORTCUTS[2]);
    }
}
