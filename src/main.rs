//! tinydictate: dictation in the menu bar. ⌘⇧S starts and stops it, Esc drops it; the text is pasted where the cursor is.

mod audio;
mod engine;
mod log;
mod overlay;
mod paste;
mod recordings;

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2::MainThreadMarker;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use engine::{Command, Update};
use overlay::Overlay;
use recordings::{Save, Saved};

/// The shortcut that starts and stops a dictation: ⌘⇧S.
const TOGGLE_MODIFIERS: Modifiers = Modifiers::META.union(Modifiers::SHIFT);
const TOGGLE_KEY: Code = Code::KeyS;
/// The languages one can dictate in: menu title and the model's codes.
const LANGUAGES: [(&str, &[&str]); 3] =
    [("Русский", &["ru"]), ("English", &["en"]), ("Русский + English", &["ru", "en"])];
/// How long the pasted text stays on the clipboard before the old content comes back.
const RESTORE_AFTER: Duration = Duration::from_millis(500);
/// How long a message stays on screen.
const NOTICE_FOR: Duration = Duration::from_secs(5);
/// How many past dictations the menu offers to copy.
const RECENT: usize = 10;
/// How much of a past dictation its menu item shows.
const PREVIEW_CHARS: usize = 50;

enum UserEvent {
    HotKey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    Engine(Update),
    /// The dictation of this number can't be saved, and why.
    SaveFailed(u64, String),
    RestoreClipboard,
    /// The microphone opened as this number went dead.
    MicDead(u64),
    /// The message shown as this number has had its time.
    HideNotice(u64),
}

enum State {
    Idle,
    /// The microphone runs while its stream is held.
    Listening {
        _mic: cpal::Stream,
    },
    /// Stopped; waiting for the recognizer's final text.
    Finishing,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    engine: Sender<Command>,
    saver: Sender<Save>,
    /// The recordings thread, waited for on quit so the last second of audio reaches the disk.
    saver_thread: Option<std::thread::JoinHandle<()>>,
    hotkeys: GlobalHotKeyManager,
    toggle_key: HotKey,
    cancel_key: HotKey,
    state: State,
    /// Counts the dictations: a late report about an ended one is told from the running one's by it.
    dictation: u64,
    /// When the running dictation started, as `14.12 18:05`, for the menu.
    started: String,
    /// Counts the microphones opened, so that a dead one's late report is told from the current one's.
    mic_number: u64,
    /// Counts the messages shown, so that an old one's timer doesn't hide a newer one.
    notice_number: u64,
    language: usize,
    /// Why no dictation can run, if the models didn't load.
    unavailable: Option<String>,
    /// The running dictation's text so far.
    text: String,
    /// Set when the running dictation can't be saved: the panel says so.
    unsaved: Option<String>,
    /// What the clipboard held before the last paste, until it is put back.
    clipboard: Option<paste::Before>,
    recent: Vec<Saved>,
    recent_ids: Vec<MenuId>,
    overlay: Overlay,
    tray: TrayIcon,
    toggle_item: MenuItem,
    language_items: Vec<CheckMenuItem>,
    recent_menu: Submenu,
    folder_item: MenuItem,
    quit_item: MenuItem,
}

fn main() {
    std::panic::set_hook(Box::new(|info| log::line(&format!("panic: {info}"))));
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    let proxy = event_loop.create_proxy();

    let p = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e| {
        let _ = p.send_event(UserEvent::HotKey(e));
    }));
    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
        let _ = p.send_event(UserEvent::Menu(e));
    })));
    let p = proxy.clone();
    let engine = engine::spawn(&models_dir(), move |u| {
        let _ = p.send_event(UserEvent::Engine(u));
    });
    let p = proxy.clone();
    let (saver, saver_thread) = recordings::spawn(move |dictation, e| {
        let _ = p.send_event(UserEvent::SaveFailed(dictation, e));
    });
    let mut saver_thread = Some(saver_thread);

    let mut app = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // The menu bar item can only be made once the app is running.
            Event::NewEvents(StartCause::Init) => {
                app = Some(App::new(proxy.clone(), engine.clone(), saver.clone(), saver_thread.take()))
            }
            Event::UserEvent(e) => {
                if let Some(app) = app.as_mut() {
                    app.handle(e, control_flow);
                }
            }
            _ => {}
        }
    });
}

/// The models: in the app bundle's Resources, or ./models when run from the repo.
fn models_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let bundled = exe.parent().map(|d| d.join("../Resources/models"));
    match bundled {
        Some(dir) if dir.is_dir() => dir,
        _ => PathBuf::from("models"),
    }
}

impl App {
    fn new(
        proxy: EventLoopProxy<UserEvent>,
        engine: Sender<Command>,
        saver: Sender<Save>,
        saver_thread: Option<std::thread::JoinHandle<()>>,
    ) -> App {
        let mtm = MainThreadMarker::new().expect("on the main thread");
        let toggle_key = HotKey::new(Some(TOGGLE_MODIFIERS), TOGGLE_KEY);
        let cancel_key = HotKey::new(None, Code::Escape);
        let hotkeys = GlobalHotKeyManager::new().expect("global hotkeys");
        if let Err(e) = hotkeys.register(toggle_key) {
            log::line(&format!("toggle hotkey: {e}"));
        }

        let toggle_item = MenuItem::new("Начать диктовку", true, Some(Accelerator::new(TOGGLE_MODIFIERS, TOGGLE_KEY)));
        let language_items: Vec<CheckMenuItem> = LANGUAGES
            .iter()
            .enumerate()
            .map(|(i, (title, _))| CheckMenuItem::new(*title, true, i == 0, None))
            .collect();
        let recent_menu = Submenu::new("Последние диктовки", true);
        let folder_item = MenuItem::new("Открыть папку записей", true, None);
        let quit_item = MenuItem::new("Выйти", true, None);
        let menu = Menu::new();
        menu.append(&toggle_item).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        for item in &language_items {
            menu.append(item).expect("menu");
        }
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&recent_menu).expect("menu");
        menu.append(&folder_item).expect("menu");
        menu.append(&PredefinedMenuItem::separator()).expect("menu");
        menu.append(&quit_item).expect("menu");

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon(false))
            .with_tooltip("tinydictate — ⌘⇧S")
            .build()
            .expect("menu bar item");

        if !paste::allowed(true) {
            log::line("no Accessibility access yet: the text will be left on the clipboard");
        }
        let mut app = App {
            proxy,
            engine,
            saver,
            saver_thread,
            hotkeys,
            toggle_key,
            cancel_key,
            state: State::Idle,
            dictation: 0,
            started: String::new(),
            mic_number: 0,
            notice_number: 0,
            language: 0,
            unavailable: None,
            text: String::new(),
            unsaved: None,
            clipboard: None,
            recent: recordings::recent(RECENT),
            recent_ids: Vec::new(),
            overlay: Overlay::new(mtm),
            tray,
            toggle_item,
            language_items,
            recent_menu,
            folder_item,
            quit_item,
        };
        app.show_recent();
        app
    }

    fn handle(&mut self, event: UserEvent, control_flow: &mut ControlFlow) {
        match event {
            UserEvent::HotKey(e) if e.state == HotKeyState::Pressed => {
                if e.id == self.toggle_key.id() {
                    self.toggle();
                } else if e.id == self.cancel_key.id() {
                    self.cancel();
                }
            }
            UserEvent::HotKey(_) => {}
            UserEvent::Menu(e) => self.menu(e.id, control_flow),
            UserEvent::Engine(Update::Text(dictation, text)) => {
                if self.is_running(dictation) {
                    let _ = self.saver.send(Save::Text(text.clone()));
                    self.text = text;
                    self.show_text();
                }
            }
            UserEvent::Engine(Update::Final(dictation, text)) => {
                if self.is_running(dictation) && matches!(self.state, State::Finishing) {
                    log::line(&format!("final: {} chars", text.chars().count()));
                    let _ = self.saver.send(Save::Text(text.clone()));
                    self.text = text.clone();
                    self.end_dictation();
                    if !text.is_empty() {
                        self.paste(&text);
                    }
                }
            }
            UserEvent::Engine(Update::Unavailable(e)) => {
                log::line(&format!("recognizer: {e}"));
                self.unavailable = Some(e);
            }
            UserEvent::Engine(Update::Failed(dictation)) => {
                if self.is_running(dictation) {
                    self.end_dictation();
                    self.notify("Распознавание сломалось. Запись и текст сохранены: меню → «Последние диктовки».");
                }
            }
            UserEvent::SaveFailed(dictation, e) => {
                if self.is_running(dictation) {
                    self.unsaved = Some(e);
                    self.show_text();
                } else {
                    self.notify(&format!("Последняя диктовка не сохранилась до конца: {e}"));
                }
            }
            UserEvent::RestoreClipboard => {
                if let Some(before) = self.clipboard.take() {
                    paste::restore(before);
                }
            }
            UserEvent::MicDead(number) => {
                if number == self.mic_number && matches!(self.state, State::Listening { .. }) {
                    log::line("microphone: input went dead, reopening");
                    // The old stream goes first: the device takes a fresh start better than a second client.
                    self.state = State::Finishing;
                    match self.open_mic() {
                        Ok(mic) => self.state = State::Listening { _mic: mic },
                        Err(e) => {
                            log::line(&format!("microphone: {e}"));
                            self.stop(); // what was said is still pasted
                        }
                    }
                }
            }
            UserEvent::HideNotice(number) => {
                if number == self.notice_number && matches!(self.state, State::Idle) {
                    self.overlay.hide();
                }
            }
        }
    }

    fn menu(&mut self, id: MenuId, control_flow: &mut ControlFlow) {
        if id == *self.toggle_item.id() {
            self.toggle();
        } else if id == *self.folder_item.id() {
            let dir = recordings::dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::process::Command::new("open").arg(dir).spawn();
        } else if id == *self.quit_item.id() {
            self.quit();
            *control_flow = ControlFlow::Exit;
        } else if let Some(i) = self.language_items.iter().position(|item| item.id() == &id) {
            self.language = i;
            for (j, item) in self.language_items.iter().enumerate() {
                item.set_checked(j == i);
            }
        } else if let Some(i) = self.recent_ids.iter().position(|item| item == &id) {
            paste::copy(&self.recent[i].text);
        }
    }

    fn toggle(&mut self) {
        match self.state {
            State::Idle => self.start(),
            State::Listening { .. } => self.stop(),
            State::Finishing => {}
        }
    }

    fn start(&mut self) {
        if let Some(e) = &self.unavailable {
            let msg = format!("Модель не загрузилась: {e}");
            return self.notify(&msg);
        }
        log::line(&format!("start, {:?}", LANGUAGES[self.language].1));
        self.dictation += 1;
        let langs = LANGUAGES[self.language].1.to_vec();
        if self.engine.send(Command::Start { dictation: self.dictation, langs }).is_err() {
            return self.notify("Распознаватель остановился. Перезапустите tinydictate.");
        }
        let _ = self.saver.send(Save::Start(self.dictation));
        let t = log::local_time();
        self.started = format!("{:02}.{:02} {:02}:{:02}", t.day, t.month, t.hour, t.minute);
        self.text.clear();
        self.unsaved = None;
        match self.open_mic() {
            Ok(mic) => self.state = State::Listening { _mic: mic },
            Err(e) => {
                log::line(&format!("microphone: {e}"));
                let _ = self.engine.send(Command::Cancel);
                let _ = self.saver.send(Save::Finish);
                return self.notify(&format!("Микрофон: {e}"));
            }
        }
        if let Err(e) = self.hotkeys.register(self.cancel_key) {
            log::line(&format!("Esc hotkey: {e}"));
        }
        self.overlay.show("Говорите…");
        let _ = self.tray.set_icon(Some(icon(true)));
        self.toggle_item.set_text("Остановить диктовку");
    }

    /// Opens the microphone, feeding both the recordings (first, so the disk keeps pace) and the recognizer.
    fn open_mic(&mut self) -> Result<cpal::Stream, String> {
        self.mic_number += 1;
        let number = self.mic_number;
        let engine = self.engine.clone();
        let saver = self.saver.clone();
        let proxy = self.proxy.clone();
        audio::capture(
            move |pcm| {
                let _ = saver.send(Save::Audio(pcm.clone()));
                let _ = engine.send(Command::Audio(pcm));
            },
            move || {
                let _ = proxy.send_event(UserEvent::MicDead(number));
            },
        )
    }

    fn stop(&mut self) {
        log::line("stop");
        // Dropping the stream stops the microphone.
        self.state = State::Finishing;
        let _ = self.engine.send(Command::Stop);
    }

    /// Drops the running dictation; what was said so far stays saved, and in the menu.
    fn cancel(&mut self) {
        if matches!(self.state, State::Idle) {
            return;
        }
        log::line("cancel");
        let _ = self.engine.send(Command::Cancel);
        self.end_dictation();
    }

    /// Whether a report about the dictation of this number is about the running one.
    fn is_running(&self, dictation: u64) -> bool {
        dictation == self.dictation && !matches!(self.state, State::Idle)
    }

    /// Before quitting: drops a running dictation, gives the clipboard back and lets the recordings reach the disk.
    fn quit(&mut self) {
        self.cancel();
        if let Some(before) = self.clipboard.take() {
            paste::restore(before);
        }
        let _ = self.saver.send(Save::Exit);
        if let Some(thread) = self.saver_thread.take() {
            let _ = thread.join();
        }
    }

    /// Closes the running dictation: its recording is finished, its text goes to the menu, the app goes idle.
    fn end_dictation(&mut self) {
        let _ = self.saver.send(Save::Finish);
        if !self.text.trim().is_empty() {
            self.recent.insert(0, Saved { when: self.started.clone(), text: std::mem::take(&mut self.text) });
            self.recent.truncate(RECENT);
            self.show_recent();
        }
        self.state = State::Idle;
        let _ = self.hotkeys.unregister(self.cancel_key);
        self.overlay.hide();
        let _ = self.tray.set_icon_templated(Some(icon(false)));
        self.toggle_item.set_text("Начать диктовку");
    }

    /// Pastes the text into the focused app, or, without Accessibility access, leaves it on the clipboard.
    fn paste(&mut self, text: &str) {
        if !paste::allowed(false) {
            paste::copy(text);
            return self.notify("Нет доступа Accessibility: текст в буфере обмена, вставьте ⌘V.");
        }
        self.clipboard = Some(paste::paste(text));
        self.after(RESTORE_AFTER, UserEvent::RestoreClipboard);
    }

    /// Shows the running dictation's text, under a warning if it isn't being saved.
    fn show_text(&self) {
        match &self.unsaved {
            Some(e) => self.overlay.show(&format!("⚠️ Не сохраняется на диск: {e}\n\n{}", self.text)),
            None => self.overlay.show(&self.text),
        }
    }

    /// Shows a message for a few seconds.
    fn notify(&mut self, msg: &str) {
        self.overlay.show(msg);
        self.notice_number += 1;
        self.after(NOTICE_FOR, UserEvent::HideNotice(self.notice_number));
    }

    /// Sends the event to the app after a while.
    fn after(&self, delay: Duration, event: UserEvent) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            let _ = proxy.send_event(event);
        });
    }

    /// Fills the "Последние диктовки" menu: each item copies its dictation's text.
    fn show_recent(&mut self) {
        while self.recent_menu.remove_at(0).is_some() {}
        self.recent_ids.clear();
        if self.recent.is_empty() {
            let _ = self.recent_menu.append(&MenuItem::new("Пока пусто", false, None));
        }
        for saved in &self.recent {
            let item = MenuItem::new(format!("{} · {}", saved.when, preview(&saved.text)), true, None);
            self.recent_ids.push(item.id().clone());
            let _ = self.recent_menu.append(&item);
        }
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

/// The menu bar icon: five bars of a sound wave; black for the menu bar to tint when idle, red while recording.
fn icon(recording: bool) -> Icon {
    const SIZE: usize = 36;
    const BARS: [f32; 5] = [0.35, 0.7, 1.0, 0.7, 0.35];
    let color = if recording { [230, 50, 50, 255] } else { [0, 0, 0, 255] };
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
        assert_eq!(preview("Привет,\n  мир"), "Привет, мир");
        let long = "слово ".repeat(20);
        let p = preview(&long);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
    }
}
