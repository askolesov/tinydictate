//! The menu bar item: its icon, which says what the app is doing, and its menu. Top to bottom: what the app is doing;
//! the two recordings; what a recording uses (language, microphone); what was recorded; then Settings and Updates.
//!
//! The menu only shows: a click reports what was asked for (`Action`), and the app, which holds the settings, shows the
//! result through the setters (`set_language`, `set_shortcut`, …), so every group of choices is kept the same way.

use std::path::PathBuf;

use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::Kind;
use crate::files::{Saved, SavedMeeting};
use crate::model::Model;
use crate::platform;
use crate::recognizer::LANGUAGES;
use crate::settings::{Panel, Settings};
use crate::shortcuts::{self, Shortcut};
use crate::update::{self, Channel};

/// How much of a past dictation its menu item shows.
const PREVIEW_CHARS: usize = 50;

/// The icon's colors besides the idle one (the platform's): red while recording, amber while a meeting is transcribed
/// again, blue while the model is downloaded or loaded.
const RECORDING: [u8; 4] = [230, 50, 50, 255];
const TRANSCRIBING: [u8; 4] = [235, 160, 20, 255];
const PREPARING: [u8; 4] = [40, 120, 230, 255];

/// What a click in the menu asks for.
#[derive(Clone)]
pub enum Action {
    Dictation,
    Meeting,
    /// The `i`th of `LANGUAGES`.
    Language(usize),
    /// A microphone by name; none for the system's default.
    Microphone(Option<String>),
    /// Copy the recent dictation of this index.
    Recent(usize),
    /// Open a recent meeting's transcript.
    RecentMeeting(PathBuf),
    ShowDictations,
    ShowMeetings,
    /// A kind of recording's hotkey: the `i`th of its options.
    Shortcut(Kind, usize),
    Panel(Panel),
    /// "Ask to stop when a meeting goes quiet" switched on or off.
    AskToStop(bool),
    /// "Open at login" switched on or off.
    OpenAtLogin(bool),
    /// Ask for Accessibility access again.
    RequestAccess,
    /// Try again to download and load the model.
    RetryModel,
    /// Look for updates now.
    CheckUpdates,
    /// "Check automatically" switched on or off.
    AutoUpdates(bool),
    Channel(Channel),
    /// Install this version, newer or older.
    Install(String),
    /// Open the guide: the README's How to use, of the version running.
    Help,
    Quit,
}

pub struct Tray {
    tray: TrayIcon,
    /// The first line: what the app is doing.
    status_item: MenuItem,
    dictation_item: MenuItem,
    meeting_item: MenuItem,
    language_menu: Submenu,
    language_items: Vec<CheckMenuItem>,
    microphone_menu: Submenu,
    recent_menu: Submenu,
    meetings_menu: Submenu,
    dictation_shortcut_items: Vec<CheckMenuItem>,
    meeting_shortcut_items: Vec<CheckMenuItem>,
    panel_items: Vec<CheckMenuItem>,
    ask_item: CheckMenuItem,
    login_item: CheckMenuItem,
    /// Whether the app may paste (Accessibility access, macOS); a click asks for it when not.
    access_item: MenuItem,
    /// Where the model stands; a click tries again when it failed.
    model_item: MenuItem,
    updates_menu: Submenu,
    /// The items that act, with what they ask for: the fixed ones, and those of the menus rebuilt as things change.
    actions: Vec<(MenuId, Action)>,
    rebuilt: Vec<(MenuId, Action)>,
    /// The parts of `rebuilt` each rebuilt menu owns, to replace only its own.
    owners: Vec<(MenuId, &'static str)>,
    /// What is recording, if anything.
    running: Option<Kind>,
    transcribing: bool,
    /// The model is loaded: dictations and meetings can start.
    model_ready: bool,
    /// The model is being downloaded or loaded.
    preparing: bool,
}

impl Tray {
    /// The menu, showing these settings.
    pub fn new(settings: &Settings) -> Tray {
        let mut actions = Vec::new();
        let mut act = |item: &dyn IsMenuItem, action: Action| actions.push((item.id().clone(), action));

        let status_item = MenuItem::new("Starting…", false, None);
        let dictation_item = MenuItem::new("Start dictation", false, None);
        let meeting_item = MenuItem::new("Start meeting recording", false, None);
        act(&dictation_item, Action::Dictation);
        act(&meeting_item, Action::Meeting);

        let language_menu = Submenu::new("Language", true);
        let language_items: Vec<CheckMenuItem> =
            LANGUAGES.iter().map(|(title, _)| CheckMenuItem::new(*title, true, false, None)).collect();
        for (i, item) in language_items.iter().enumerate() {
            act(item, Action::Language(i));
            language_menu.append(item).expect("menu");
        }
        let microphone_menu = Submenu::new("Microphone", true);
        let recent_menu = Submenu::new("Recent dictations", true);
        let meetings_menu = Submenu::new("Recent meetings", true);

        let shortcut_items = |kind: Kind, act: &mut dyn FnMut(&dyn IsMenuItem, Action)| -> Vec<CheckMenuItem> {
            let items: Vec<CheckMenuItem> =
                shortcuts::options(kind).iter().map(|s| CheckMenuItem::new(s.title, true, false, None)).collect();
            for (i, item) in items.iter().enumerate() {
                act(item, Action::Shortcut(kind, i));
            }
            items
        };
        let dictation_shortcut_items = shortcut_items(Kind::Dictation, &mut act);
        let meeting_shortcut_items = shortcut_items(Kind::Meeting, &mut act);
        let shortcuts_menu = Submenu::new("Shortcuts", true);
        for (title, items) in [("Dictation", &dictation_shortcut_items), ("Meeting", &meeting_shortcut_items)] {
            let menu = Submenu::new(title, true);
            for item in items {
                menu.append(item).expect("menu");
            }
            shortcuts_menu.append(&menu).expect("menu");
        }
        let panel_menu = Submenu::new("Live text", true);
        let panel_items: Vec<CheckMenuItem> =
            Panel::ALL.iter().map(|p| CheckMenuItem::new(p.title(), true, false, None)).collect();
        for (p, item) in Panel::ALL.into_iter().zip(&panel_items) {
            act(item, Action::Panel(p));
            panel_menu.append(item).expect("menu");
        }
        let ask_item =
            CheckMenuItem::new("Ask to stop when a meeting goes quiet", true, settings.ask_to_stop_when_quiet, None);
        let login_item = CheckMenuItem::new("Open at login", true, platform::opens_at_login(), None);
        let access_item = MenuItem::new("Accessibility", false, None);
        let model_item = MenuItem::new("Model", false, None);
        act(&access_item, Action::RequestAccess);
        act(&model_item, Action::RetryModel);
        let settings_menu = Submenu::new("Settings", true);
        settings_menu.append(&shortcuts_menu).expect("menu");
        settings_menu.append(&panel_menu).expect("menu");
        settings_menu.append(&ask_item).expect("menu");
        settings_menu.append(&login_item).expect("menu");
        settings_menu.append(&PredefinedMenuItem::separator()).expect("menu");
        // Only macOS asks the person to let the app paste.
        if platform::PASTE_PERMISSION {
            settings_menu.append(&access_item).expect("menu");
        }
        settings_menu.append(&model_item).expect("menu");

        let updates_menu = Submenu::new("Updates", true);
        let help_item = MenuItem::new("How to use…", true, None);
        act(&help_item, Action::Help);
        let quit_item = MenuItem::new("Quit tinydictate", true, None);
        act(&quit_item, Action::Quit);

        let menu = Menu::new();
        let separator = || PredefinedMenuItem::separator();
        let items: [&dyn IsMenuItem; 16] = [
            &status_item,
            &separator(),
            &dictation_item,
            &meeting_item,
            &separator(),
            &language_menu,
            &microphone_menu,
            &separator(),
            &recent_menu,
            &meetings_menu,
            &separator(),
            &settings_menu,
            &updates_menu,
            &help_item,
            &separator(),
            &quit_item,
        ];
        for item in items {
            menu.append(item).expect("menu");
        }

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(icon(platform::IDLE_ICON))
            .with_tooltip("tinydictate")
            .build()
            .expect("menu bar item");
        let tray = Tray {
            tray,
            status_item,
            dictation_item,
            meeting_item,
            language_menu,
            language_items,
            microphone_menu,
            recent_menu,
            meetings_menu,
            dictation_shortcut_items,
            meeting_shortcut_items,
            panel_items,
            ask_item,
            login_item,
            access_item,
            model_item,
            updates_menu,
            actions,
            rebuilt: Vec::new(),
            owners: Vec::new(),
            running: None,
            transcribing: false,
            model_ready: false,
            preparing: false,
        };
        tray.set_language(settings.language_index());
        tray.set_panel(settings.panel);
        for kind in [Kind::Dictation, Kind::Meeting] {
            let id = match kind {
                Kind::Dictation => &settings.dictation_shortcut,
                Kind::Meeting => &settings.meeting_shortcut,
            };
            tray.set_shortcut(kind, shortcuts::find(kind, id));
        }
        tray.show_icon();
        tray
    }

    /// What a click on the menu item `id` asks for. A check item flips itself when clicked: the settings' own
    /// switches report their new value.
    pub fn action(&self, id: &MenuId) -> Option<Action> {
        if id == self.ask_item.id() {
            return Some(Action::AskToStop(self.ask_item.is_checked()));
        }
        if id == self.login_item.id() {
            return Some(Action::OpenAtLogin(self.login_item.is_checked()));
        }
        self.actions.iter().chain(&self.rebuilt).find(|(item, _)| item == id).map(|(_, action)| action.clone())
    }

    /// The first line: what the app is doing.
    pub fn set_status(&self, text: &str) {
        self.status_item.set_text(text);
    }

    /// Shows whether the app may paste: allowed, or not, with the item that asks for it.
    pub fn set_access(&self, allowed: bool) {
        self.access_item.set_text(if allowed {
            "Accessibility: allowed ✓"
        } else {
            "Accessibility: not allowed — Request…"
        });
        self.access_item.set_enabled(!allowed);
    }

    /// Checks the `i`th of `LANGUAGES`, and only it, and names it in the menu's title.
    pub fn set_language(&self, i: usize) {
        check_one(&self.language_items, i);
        self.language_menu.set_text(format!("Language: {}", LANGUAGES[i].0));
    }

    pub fn set_panel(&self, panel: Panel) {
        check_one(&self.panel_items, Panel::ALL.iter().position(|p| *p == panel).unwrap_or(0));
    }

    pub fn set_open_at_login(&self, on: bool) {
        self.login_item.set_checked(on);
    }

    pub fn set_ask_to_stop(&self, on: bool) {
        self.ask_item.set_checked(on);
    }

    /// Shows a kind of recording's hotkey in use: its check mark, and the key next to its start item.
    pub fn set_shortcut(&self, kind: Kind, shortcut: Shortcut) {
        let (items, item) = match kind {
            Kind::Dictation => (&self.dictation_shortcut_items, &self.dictation_item),
            Kind::Meeting => (&self.meeting_shortcut_items, &self.meeting_item),
        };
        check_one(items, shortcuts::options(kind).iter().position(|s| *s == shortcut).unwrap_or(0));
        let _ = item.set_accelerator(Some(Accelerator::new(shortcut.modifiers, shortcut.code)));
    }

    /// Fills the Microphone menu: the system's default first, then each one connected, the chosen one checked.
    pub fn show_microphones(&mut self, names: &[String], default: Option<&str>, chosen: Option<&str>) {
        // The chosen one, if it isn't connected now, is still listed: the default is used meanwhile.
        let in_use = chosen.filter(|c| names.iter().any(|n| n == c));
        self.microphone_menu.set_text(match in_use.or(default) {
            Some(name) => format!("Microphone: {name}"),
            None => "Microphone".to_owned(),
        });
        let default_title = match default {
            Some(name) => format!("System default ({name})"),
            None => "System default".to_owned(),
        };
        let mut entries = vec![(default_title, None, in_use.is_none())];
        let mut listed: Vec<&str> = names.iter().map(String::as_str).collect();
        if let Some(c) = chosen.filter(|c| !listed.contains(c)) {
            listed.push(c);
        }
        for name in listed {
            let title =
                if names.iter().any(|n| n == name) { name.to_owned() } else { format!("{name} (not connected)") };
            entries.push((title, Some(name.to_owned()), chosen == Some(name)));
        }
        let items: Vec<(Box<dyn IsMenuItem>, Option<Action>)> = entries
            .into_iter()
            .map(|(title, name, checked)| {
                let item: Box<dyn IsMenuItem> = Box::new(CheckMenuItem::new(title, true, checked, None));
                (item, Some(Action::Microphone(name)))
            })
            .collect();
        let menu = self.microphone_menu.clone();
        self.rebuild(&menu, "microphone", items, Vec::new());
    }

    /// Fills the "Recent dictations" menu: each item copies its dictation's text; then Show all.
    pub fn show_recent(&mut self, recent: &[Saved]) {
        let mut items: Vec<(Box<dyn IsMenuItem>, Option<Action>)> = Vec::new();
        if recent.is_empty() {
            items.push((Box::new(MenuItem::new("Nothing yet", false, None)), None));
        }
        for (i, saved) in recent.iter().enumerate() {
            let title = format!("{} · {}", saved.when, preview(&saved.text));
            items.push((Box::new(MenuItem::new(title, true, None)), Some(Action::Recent(i))));
        }
        items.push((Box::new(PredefinedMenuItem::separator()), None));
        items.push((Box::new(MenuItem::new("Show all", true, None)), Some(Action::ShowDictations)));
        let menu = self.recent_menu.clone();
        self.rebuild(&menu, "recent", items, Vec::new());
    }

    /// Fills the "Recent meetings" menu: each item opens its transcript; then Show all.
    pub fn show_meetings(&mut self, meetings: &[SavedMeeting]) {
        let mut items: Vec<(Box<dyn IsMenuItem>, Option<Action>)> = Vec::new();
        if meetings.is_empty() {
            items.push((Box::new(MenuItem::new("Nothing yet", false, None)), None));
        }
        for m in meetings {
            let title = if m.text.trim().is_empty() {
                format!("{} · (no words)", m.when)
            } else {
                format!("{} · {}", m.when, preview(&m.text))
            };
            items.push((Box::new(MenuItem::new(title, true, None)), Some(Action::RecentMeeting(m.open.clone()))));
        }
        items.push((Box::new(PredefinedMenuItem::separator()), None));
        items.push((Box::new(MenuItem::new("Show all", true, None)), Some(Action::ShowMeetings)));
        let menu = self.meetings_menu.clone();
        self.rebuild(&menu, "meetings", items, Vec::new());
    }

    /// Replaces the items of `menu`, one of the rebuilt ones, named `owner`; `nested` are the actions of items in its
    /// submenus.
    fn rebuild(
        &mut self,
        menu: &Submenu,
        owner: &'static str,
        items: Vec<(Box<dyn IsMenuItem>, Option<Action>)>,
        nested: Vec<(MenuId, Action)>,
    ) {
        while menu.remove_at(0).is_some() {}
        let gone: Vec<MenuId> = self.owners.iter().filter(|(_, o)| *o == owner).map(|(id, _)| id.clone()).collect();
        self.rebuilt.retain(|(id, _)| !gone.contains(id));
        self.owners.retain(|(_, o)| *o != owner);
        for (id, action) in nested {
            self.owners.push((id.clone(), owner));
            self.rebuilt.push((id, action));
        }
        for (item, action) in items {
            if let Some(action) = action {
                self.rebuilt.push((item.id().clone(), action));
                self.owners.push((item.id().clone(), owner));
            }
            let _ = menu.append(item.as_ref());
        }
    }

    /// Shows where the model stands: the item in Settings, whether recording can start, and the icon.
    pub fn set_model(&mut self, model: &Model) {
        let failed = matches!(model, Model::Failed(_));
        self.model_item.set_text(if failed {
            "Model: failed — Try again".to_owned()
        } else {
            format!("Model: {}", model.status())
        });
        self.model_item.set_enabled(failed);
        self.model_ready = matches!(model, Model::Ready(_));
        self.preparing = matches!(model, Model::Downloading(_) | Model::Loading);
        self.set_running(self.running);
    }

    /// Shows what runs: the items' titles, which can be used, and the icon.
    pub fn set_running(&mut self, running: Option<Kind>) {
        self.running = running;
        self.dictation_item.set_text(if running == Some(Kind::Dictation) {
            "Stop dictation"
        } else {
            "Start dictation"
        });
        self.meeting_item.set_text(if running == Some(Kind::Meeting) {
            "Stop meeting recording"
        } else {
            "Start meeting recording"
        });
        self.dictation_item.set_enabled(self.model_ready && running != Some(Kind::Meeting));
        self.meeting_item.set_enabled(self.model_ready && running != Some(Kind::Dictation));
        self.show_icon();
    }

    /// Whether a meeting is being transcribed again: the icon turns amber.
    pub fn set_transcribing(&mut self, on: bool) {
        self.transcribing = on;
        self.show_icon();
    }

    /// Fills the "Updates" menu: the version, how the last check went, the settings, and the versions to install.
    pub fn show_updates(&mut self, view: &UpdatesView) {
        let newest = view.listed.first().filter(|t| update::CURRENT.is_some_and(|c| update::newer(t, c)));
        self.updates_menu.set_text(match newest {
            Some(tag) => format!("Updates — {tag} is out"),
            None => "Updates".to_owned(),
        });
        let mut items: Vec<(Box<dyn IsMenuItem>, Option<Action>)> = Vec::new();
        let Some(current) = update::CURRENT else {
            items.push((Box::new(MenuItem::new("Development build: doesn't update", false, None)), None));
            let menu = self.updates_menu.clone();
            return self.rebuild(&menu, "updates", items, Vec::new());
        };
        items.push((Box::new(MenuItem::new(format!("tinydictate {current}"), false, None)), None));
        if !view.status.is_empty() {
            items.push((Box::new(MenuItem::new(&view.status, false, None)), None));
        }
        items.push((Box::new(MenuItem::new("Check for updates now", !view.busy, None)), Some(Action::CheckUpdates)));
        let auto = CheckMenuItem::new("Check automatically every day", true, view.auto, None);
        items.push((Box::new(auto), Some(Action::AutoUpdates(!view.auto))));
        let channels = Submenu::new(format!("Channel: {}", view.channel.title()), true);
        let mut nested = Vec::new();
        for c in Channel::ALL {
            let item = CheckMenuItem::new(c.title(), true, c == view.channel, None);
            nested.push((item.id().clone(), Action::Channel(c)));
            let _ = channels.append(&item);
        }
        items.push((Box::new(channels), None));
        items.push((Box::new(PredefinedMenuItem::separator()), None));
        for tag in &view.listed {
            if tag == current {
                items.push((Box::new(CheckMenuItem::new(format!("{tag} — installed"), false, true, None)), None));
                continue;
            }
            let what = if update::newer(tag, current) { "update and restart" } else { "go back" };
            let item = MenuItem::new(format!("{tag} — {what}"), !view.busy, None);
            items.push((Box::new(item), Some(Action::Install(tag.clone()))));
        }
        for tag in view.kept.iter().filter(|t| !view.listed.contains(t)) {
            let item = MenuItem::new(format!("{tag} (kept here) — go back"), !view.busy, None);
            items.push((Box::new(item), Some(Action::Install(tag.clone()))));
        }
        let menu = self.updates_menu.clone();
        self.rebuild(&menu, "updates", items, nested);
    }

    fn show_icon(&self) {
        let color = if self.running.is_some() {
            RECORDING
        } else if self.transcribing {
            TRANSCRIBING
        } else if self.preparing {
            PREPARING
        } else {
            return platform::set_idle_icon(&self.tray, icon(platform::IDLE_ICON));
        };
        let _ = self.tray.set_icon(Some(icon(color)));
    }
}

/// Checks the `i`th of a group of choices, and only it.
fn check_one(items: &[CheckMenuItem], i: usize) {
    for (j, item) in items.iter().enumerate() {
        item.set_checked(j == i);
    }
}

/// What the "Updates" menu shows.
pub struct UpdatesView {
    pub channel: Channel,
    pub auto: bool,
    /// How the last check or the install going on went, if worth a line.
    pub status: String,
    /// Doing a check or an install: nothing else can start.
    pub busy: bool,
    /// The channel's versions, newest first, the running one among them.
    pub listed: Vec<String>,
    /// The earlier versions kept here.
    pub kept: Vec<String>,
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
