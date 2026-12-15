//! The menu bar item: its icon, which says what the app is doing, and its menu.

use global_hotkey::hotkey::Code;
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::Kind;
use crate::files::Saved;
use crate::languages::{self, LANGUAGES};
use crate::model::Model;
use crate::platform::{self, MODIFIERS, MODIFIERS_TITLE};
use crate::settings::{Settings, Shortcut};
use crate::update::{self, Channel};

/// ⌘⇧M (Ctrl+Alt+M on Windows) starts and stops a meeting recording.
pub const MEETING_KEY: Code = Code::KeyM;
/// How much of a past dictation its menu item shows.
const PREVIEW_CHARS: usize = 50;

/// The icon's colors besides the idle one (the platform's): red while recording, amber while a meeting is transcribed
/// again, blue while the model is downloaded or loaded.
const RECORDING: [u8; 4] = [230, 50, 50, 255];
const TRANSCRIBING: [u8; 4] = [235, 160, 20, 255];
const PREPARING: [u8; 4] = [40, 120, 230, 255];

/// What a click in the menu asks for.
pub enum Action {
    Dictation,
    Meeting,
    /// "Show live text" switched on or off.
    LiveText(bool),
    /// "Compact live text" switched on or off.
    Compact(bool),
    /// "Ask to stop when a meeting goes quiet" switched on or off.
    AskToStop(bool),
    /// A dictation shortcut chosen; shown once `set_shortcut` says it is in use.
    Shortcut(Shortcut),
    /// Ask for Accessibility access again.
    RequestAccess,
    /// Try again to download and load the model.
    RetryModel,
    /// Look for updates now.
    CheckUpdates,
    /// "Check automatically" switched on or off.
    AutoUpdates(bool),
    /// An update channel chosen; shown once the updates are shown again.
    Channel(Channel),
    /// Install this version, newer or older.
    Install(String),
    /// The `i`th of `LANGUAGES` chosen; shown by `set_language`.
    Language(usize),
    /// Copy the recent dictation of this index.
    Recent(usize),
    OpenFolder,
    Quit,
}

pub struct Tray {
    tray: TrayIcon,
    menu: Menu,
    /// The menu's first line while meetings are transcribed again: how far it has got.
    status_item: MenuItem,
    dictation_item: MenuItem,
    meeting_item: MenuItem,
    shortcut_items: Vec<CheckMenuItem>,
    /// Whether the app may paste (Accessibility access); a click asks for it when not.
    access_item: MenuItem,
    /// Where the model stands; a click tries again when it failed.
    model_item: MenuItem,
    live_item: CheckMenuItem,
    compact_item: CheckMenuItem,
    ask_item: CheckMenuItem,
    /// The languages: those on this computer, then all of them; rebuilt as the model's status changes.
    language_menu: Submenu,
    language_ids: Vec<(MenuId, usize)>,
    recent_menu: Submenu,
    recent_ids: Vec<MenuId>,
    updates_menu: Submenu,
    /// The items of the updates menu that act, rebuilt with it.
    update_ids: Vec<(MenuId, Action)>,
    folder_item: MenuItem,
    quit_item: MenuItem,
    /// What is recording, if anything.
    running: Option<Kind>,
    transcribing: bool,
    /// The model is loaded: dictations and meetings can start.
    model_ready: bool,
    /// The model is being downloaded or loaded.
    preparing: bool,
}

impl Tray {
    /// The menu, showing these settings. The clicks report the settings' new values, but the app holds them.
    pub fn new(settings: &Settings) -> Tray {
        let shortcut = settings.dictation_shortcut;
        let dictation_item = MenuItem::new("Start dictation", true, Some(Accelerator::new(MODIFIERS, shortcut.code())));
        let meeting_item =
            MenuItem::new("Start meeting recording", true, Some(Accelerator::new(MODIFIERS, MEETING_KEY)));
        let shortcut_items: Vec<CheckMenuItem> =
            Shortcut::ALL.iter().map(|s| CheckMenuItem::new(s.title(), true, *s == shortcut, None)).collect();
        let live_item = CheckMenuItem::new("Show live text", true, settings.live_text, None);
        let compact_item = CheckMenuItem::new("Compact live text", true, settings.compact, None);
        let ask_item =
            CheckMenuItem::new("Ask to stop when a meeting goes quiet", true, settings.ask_to_stop_when_quiet, None);
        let language_menu = Submenu::new("Language", true);
        let recent_menu = Submenu::new("Recent dictations", true);
        let updates_menu = Submenu::new("Updates", true);
        let folder_item = MenuItem::new("Open tinydictate folder", true, None);
        let quit_item = MenuItem::new("Quit", true, None);
        let shortcut_menu = Submenu::new("Dictation shortcut", true);
        for item in &shortcut_items {
            shortcut_menu.append(item).expect("menu");
        }
        let access_item = MenuItem::new("Accessibility", false, None);
        let model_item = MenuItem::new("Model", false, None);
        let settings_menu = Submenu::new("Settings", true);
        settings_menu.append(&model_item).expect("menu");
        // Only macOS asks the person to let the app paste.
        if platform::PASTE_PERMISSION {
            settings_menu.append(&access_item).expect("menu");
        }
        settings_menu.append(&PredefinedMenuItem::separator()).expect("menu");
        settings_menu.append(&shortcut_menu).expect("menu");
        settings_menu.append(&PredefinedMenuItem::separator()).expect("menu");
        settings_menu.append(&live_item).expect("menu");
        settings_menu.append(&compact_item).expect("menu");
        settings_menu.append(&ask_item).expect("menu");

        let menu = Menu::new();
        menu.append(&dictation_item).expect("menu");
        menu.append(&meeting_item).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&language_menu).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&recent_menu).expect("menu");
        menu.append(&folder_item).expect("menu");
        menu.append(&settings_menu).expect("menu");
        menu.append(&updates_menu).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&quit_item).expect("menu");

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_icon(icon(platform::IDLE_ICON))
            .with_tooltip(tooltip(shortcut))
            .build()
            .expect("menu bar item");
        let tray = Tray {
            tray,
            menu,
            status_item: MenuItem::new("", false, None),
            dictation_item,
            meeting_item,
            shortcut_items,
            access_item,
            model_item,
            live_item,
            compact_item,
            ask_item,
            language_menu,
            language_ids: Vec::new(),
            recent_menu,
            recent_ids: Vec::new(),
            updates_menu,
            update_ids: Vec::new(),
            folder_item,
            quit_item,
            running: None,
            transcribing: false,
            model_ready: false,
            preparing: false,
        };
        tray.show_icon();
        tray
    }

    /// What a click on the menu item `id` asks for.
    pub fn action(&self, id: &MenuId) -> Option<Action> {
        if id == self.dictation_item.id() {
            Some(Action::Dictation)
        } else if id == self.meeting_item.id() {
            Some(Action::Meeting)
        } else if id == self.live_item.id() {
            Some(Action::LiveText(self.live_item.is_checked()))
        } else if id == self.compact_item.id() {
            Some(Action::Compact(self.compact_item.is_checked()))
        } else if id == self.ask_item.id() {
            Some(Action::AskToStop(self.ask_item.is_checked()))
        } else if id == self.access_item.id() {
            Some(Action::RequestAccess)
        } else if id == self.model_item.id() {
            Some(Action::RetryModel)
        } else if let Some(i) = self.shortcut_items.iter().position(|item| item.id() == id) {
            Some(Action::Shortcut(Shortcut::ALL[i]))
        } else if id == self.folder_item.id() {
            Some(Action::OpenFolder)
        } else if id == self.quit_item.id() {
            Some(Action::Quit)
        } else if let Some((_, i)) = self.language_ids.iter().find(|(item, _)| item == id) {
            Some(Action::Language(*i))
        } else {
            self.recent_ids.iter().position(|item| item == id).map(Action::Recent).or_else(|| {
                let (_, action) = self.update_ids.iter().find(|(item, _)| item == id)?;
                Some(match action {
                    Action::AutoUpdates(on) => Action::AutoUpdates(!on),
                    Action::Channel(c) => Action::Channel(*c),
                    Action::Install(tag) => Action::Install(tag.clone()),
                    _ => Action::CheckUpdates,
                })
            })
        }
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

    /// Fills the Language menu: the languages whose model is on this computer, the chosen one checked; then All
    /// languages, alphabetical, each with its model's state. `loaded` is the model in use and `state` how it stands
    /// (ready, loading…, downloading… 37%); `downloaded` says whether another model is on this computer.
    pub fn show_languages(&mut self, selected: usize, loaded: &str, state: &str, downloaded: &dyn Fn(&str) -> bool) {
        while self.language_menu.remove_at(0).is_some() {}
        self.language_ids.clear();
        self.language_menu.set_text(format!("Language: {}", LANGUAGES[selected].name));
        let status = |i: usize| -> String {
            let l = &LANGUAGES[i];
            if l.model == loaded {
                state.to_owned()
            } else if downloaded(l.model) {
                "downloaded".to_owned()
            } else {
                let mb = languages::model(l.model).map_or(0, |m| m.gz_size) as f64 / 1_048_576.0;
                format!("{mb:.0} MB")
            }
        };
        let here: Vec<usize> =
            (0..LANGUAGES.len()).filter(|&i| LANGUAGES[i].model == loaded || downloaded(LANGUAGES[i].model)).collect();
        for &i in &here {
            let item = CheckMenuItem::new(LANGUAGES[i].name, true, i == selected, None);
            self.language_ids.push((item.id().clone(), i));
            let _ = self.language_menu.append(&item);
        }
        let _ = self.language_menu.append(&PredefinedMenuItem::separator());
        let all = Submenu::new("All languages", true);
        let mut order: Vec<usize> = (0..LANGUAGES.len()).collect();
        order.sort_by_key(|&i| LANGUAGES[i].name);
        for i in order {
            let item =
                CheckMenuItem::new(format!("{}  ·  {}", LANGUAGES[i].name, status(i)), true, i == selected, None);
            self.language_ids.push((item.id().clone(), i));
            let _ = all.append(&item);
        }
        let _ = self.language_menu.append(&all);
    }

    /// Shows the dictation shortcut in use: its check mark, the dictation item's key and the tooltip.
    pub fn set_shortcut(&self, shortcut: Shortcut) {
        for (item, s) in self.shortcut_items.iter().zip(Shortcut::ALL) {
            item.set_checked(s == shortcut);
        }
        let _ = self.dictation_item.set_accelerator(Some(Accelerator::new(MODIFIERS, shortcut.code())));
        let _ = self.tray.set_tooltip(Some(tooltip(shortcut)));
    }

    /// Shows what runs: the items' titles, which can be used, and the icon.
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

    /// Fills the "Updates" menu: the version, how the last check went, the settings, and the versions to install.
    pub fn show_updates(&mut self, view: &UpdatesView) {
        while self.updates_menu.remove_at(0).is_some() {}
        self.update_ids.clear();
        let newest = view.listed.first().filter(|t| update::CURRENT.is_some_and(|c| update::newer(t, c)));
        self.updates_menu.set_text(match newest {
            Some(tag) => format!("Updates — {tag} is out"),
            None => "Updates".to_owned(),
        });
        let Some(current) = update::CURRENT else {
            let _ = self.updates_menu.append(&MenuItem::new("Development build: doesn't update", false, None));
            return;
        };
        let _ = self.updates_menu.append(&MenuItem::new(format!("tinydictate {current}"), false, None));
        if !view.status.is_empty() {
            let _ = self.updates_menu.append(&MenuItem::new(&view.status, false, None));
        }
        let check = MenuItem::new("Check for updates now", !view.busy, None);
        self.add_update_item(&check, Action::CheckUpdates);
        let auto = CheckMenuItem::new("Check automatically every day", true, view.auto, None);
        self.add_update_item(&auto, Action::AutoUpdates(view.auto));
        let channels = Submenu::new(format!("Channel: {}", view.channel.title()), true);
        for c in Channel::ALL {
            let item = CheckMenuItem::new(c.title(), true, c == view.channel, None);
            self.update_ids.push((item.id().clone(), Action::Channel(c)));
            let _ = channels.append(&item);
        }
        let _ = self.updates_menu.append(&channels);
        let _ = self.updates_menu.append(&PredefinedMenuItem::separator());
        for tag in &view.listed {
            if tag == current {
                let _ = self.updates_menu.append(&CheckMenuItem::new(format!("{tag} — installed"), false, true, None));
                continue;
            }
            let what = if update::newer(tag, current) { "update and restart" } else { "go back" };
            let item = MenuItem::new(format!("{tag} — {what}"), !view.busy, None);
            self.add_update_item(&item, Action::Install(tag.clone()));
        }
        for tag in view.kept.iter().filter(|t| !view.listed.contains(t)) {
            let item = MenuItem::new(format!("{tag} (kept here) — go back"), !view.busy, None);
            self.add_update_item(&item, Action::Install(tag.clone()));
        }
    }

    fn add_update_item(&mut self, item: &dyn tray_icon::menu::IsMenuItem, action: Action) {
        self.update_ids.push((item.id().clone(), action));
        let _ = self.updates_menu.append(item);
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

fn tooltip(shortcut: Shortcut) -> String {
    format!("tinydictate: {} dictation, {MODIFIERS_TITLE}M meeting", shortcut.title())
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
