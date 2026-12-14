//! The menu bar item: its icon, which says what the app is doing, and its menu.

use global_hotkey::hotkey::{Code, Modifiers};
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::files::Saved;
use crate::recognizer::LANGUAGES;

/// The hotkeys' modifiers, ⌘⇧.
pub const MODIFIERS: Modifiers = Modifiers::META.union(Modifiers::SHIFT);
/// ⌘⇧S starts and stops a dictation.
pub const DICTATION_KEY: Code = Code::KeyS;
/// ⌘⇧M starts and stops a meeting recording.
pub const MEETING_KEY: Code = Code::KeyM;
/// How much of a past dictation its menu item shows.
const PREVIEW_CHARS: usize = 50;

/// The icon's colors: black for the menu bar to tint (a template), red while recording, amber while a meeting is
/// transcribed again.
const IDLE: [u8; 4] = [0, 0, 0, 255];
const RECORDING: [u8; 4] = [230, 50, 50, 255];
const TRANSCRIBING: [u8; 4] = [235, 160, 20, 255];

/// What a click in the menu asks for.
pub enum Action {
    Dictation,
    Meeting,
    /// The "show live text in meetings" setting changed.
    LiveText,
    Language(usize),
    /// Copy the recent dictation of this index.
    Recent(usize),
    OpenFolder,
    Quit,
}

/// What is running, for the menu: a dictation, a meeting, or nothing.
#[derive(Clone, Copy, PartialEq)]
pub enum Running {
    Nothing,
    Dictation,
    Meeting,
}

pub struct Tray {
    tray: TrayIcon,
    menu: Menu,
    /// The menu's first line while meetings are transcribed again: how far it has got.
    status_item: MenuItem,
    dictation_item: MenuItem,
    meeting_item: MenuItem,
    live_item: CheckMenuItem,
    ask_item: CheckMenuItem,
    language_items: Vec<CheckMenuItem>,
    recent_menu: Submenu,
    recent_ids: Vec<MenuId>,
    folder_item: MenuItem,
    quit_item: MenuItem,
    running: Running,
    transcribing: bool,
}

impl Tray {
    pub fn new() -> Tray {
        let dictation_item = MenuItem::new("Start dictation", true, Some(Accelerator::new(MODIFIERS, DICTATION_KEY)));
        let meeting_item =
            MenuItem::new("Start meeting recording", true, Some(Accelerator::new(MODIFIERS, MEETING_KEY)));
        let live_item = CheckMenuItem::new("Show live text in meetings", true, true, None);
        let ask_item = CheckMenuItem::new("Ask to stop when a meeting goes quiet", true, true, None);
        let language_items: Vec<CheckMenuItem> = LANGUAGES
            .iter()
            .enumerate()
            .map(|(i, (title, _))| CheckMenuItem::new(*title, true, i == 0, None))
            .collect();
        let recent_menu = Submenu::new("Recent dictations", true);
        let folder_item = MenuItem::new("Open tinydictate folder", true, None);
        let quit_item = MenuItem::new("Quit", true, None);
        let settings = Submenu::new("Settings", true);
        settings.append(&live_item).expect("menu");
        settings.append(&ask_item).expect("menu");

        let menu = Menu::new();
        menu.append(&dictation_item).expect("menu");
        menu.append(&meeting_item).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        for item in &language_items {
            menu.append(item).expect("menu");
        }
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&recent_menu).expect("menu");
        menu.append(&folder_item).expect("menu");
        menu.append(&settings).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&quit_item).expect("menu");

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_icon_templated(icon(IDLE))
            .with_tooltip("tinydictate: ⌘⇧S dictation, ⌘⇧M meeting")
            .build()
            .expect("menu bar item");
        Tray {
            tray,
            menu,
            status_item: MenuItem::new("", false, None),
            dictation_item,
            meeting_item,
            live_item,
            ask_item,
            language_items,
            recent_menu,
            recent_ids: Vec::new(),
            folder_item,
            quit_item,
            running: Running::Nothing,
            transcribing: false,
        }
    }

    /// What a click on the menu item `id` asks for; a language click also checks that language.
    pub fn action(&self, id: &MenuId) -> Option<Action> {
        if id == self.dictation_item.id() {
            Some(Action::Dictation)
        } else if id == self.meeting_item.id() {
            Some(Action::Meeting)
        } else if id == self.live_item.id() {
            Some(Action::LiveText)
        } else if id == self.folder_item.id() {
            Some(Action::OpenFolder)
        } else if id == self.quit_item.id() {
            Some(Action::Quit)
        } else if let Some(i) = self.language_items.iter().position(|item| item.id() == id) {
            for (j, item) in self.language_items.iter().enumerate() {
                item.set_checked(j == i);
            }
            Some(Action::Language(i))
        } else {
            self.recent_ids.iter().position(|item| item == id).map(Action::Recent)
        }
    }

    pub fn shows_live_text(&self) -> bool {
        self.live_item.is_checked()
    }

    pub fn asks_to_stop(&self) -> bool {
        self.ask_item.is_checked()
    }

    /// Shows what runs: the items' titles, which can be used, and the icon.
    pub fn set_running(&mut self, running: Running) {
        self.running = running;
        self.dictation_item.set_text(if running == Running::Dictation { "Stop dictation" } else { "Start dictation" });
        self.meeting_item.set_text(if running == Running::Meeting {
            "Stop meeting recording"
        } else {
            "Start meeting recording"
        });
        self.dictation_item.set_enabled(running != Running::Meeting);
        self.meeting_item.set_enabled(running != Running::Dictation);
        self.show_icon();
    }

    /// Shows how far the transcription of meetings has got, or, with `None`, that none is being transcribed.
    pub fn set_transcribing(&mut self, percent: Option<u32>) {
        match (percent, self.transcribing) {
            (Some(p), _) => self.status_item.set_text(format!("Transcribing the meeting… {p}%")),
            (None, true) => {
                let _ = self.menu.remove(&self.status_item);
            }
            (None, false) => {}
        }
        if percent.is_some() && !self.transcribing {
            let _ = self.menu.insert(&self.status_item, 0);
        }
        self.transcribing = percent.is_some();
        self.show_icon();
    }

    /// Fills the "Recent dictations" menu: each item copies its dictation's text.
    pub fn show_recent(&mut self, recent: &[Saved]) {
        while self.recent_menu.remove_at(0).is_some() {}
        self.recent_ids.clear();
        if recent.is_empty() {
            let _ = self.recent_menu.append(&MenuItem::new("Nothing yet", false, None));
        }
        for saved in recent {
            let item = MenuItem::new(format!("{} · {}", saved.when, preview(&saved.text)), true, None);
            self.recent_ids.push(item.id().clone());
            let _ = self.recent_menu.append(&item);
        }
    }

    fn show_icon(&self) {
        let _ = if self.running != Running::Nothing {
            self.tray.set_icon(Some(icon(RECORDING)))
        } else if self.transcribing {
            self.tray.set_icon(Some(icon(TRANSCRIBING)))
        } else {
            self.tray.set_icon_templated(Some(icon(IDLE)))
        };
    }
}

/// The start of a text on one line, for a menu item.
fn preview(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > PREVIEW_CHARS {
        format!("{}…", line.chars().take(PREVIEW_CHARS).collect::<String>())
    } else {
        line
    }
}

/// The icon: five bars of a sound wave.
fn icon(color: [u8; 4]) -> Icon {
    const SIZE: usize = 36;
    const BARS: [f32; 5] = [0.35, 0.7, 1.0, 0.7, 0.35];
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for (i, h) in BARS.iter().enumerate() {
        let x0 = 4 + i * 6;
        let height = (h * 26.0) as usize;
        let y0 = (SIZE - height) / 2;
        for y in y0..y0 + height {
            for x in x0..x0 + 4 {
                rgba[(y * SIZE + x) * 4..][..4].copy_from_slice(&color);
            }
        }
    }
    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).expect("icon")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_one_line_and_cut() {
        assert_eq!(preview("Hello,\n  world"), "Hello, world");
        let long = "word ".repeat(20);
        let p = preview(&long);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
    }
}
