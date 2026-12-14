//! tinydictate: dictation in the menu bar. ⌘⇧S starts and stops it, Esc drops it; the text is pasted where the cursor is.

mod audio;
mod engine;
mod history;
mod log;
mod overlay;
mod paste;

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
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use engine::{Command, Update};
use overlay::Overlay;

/// How long the pasted text stays on the clipboard before the old content comes back.
const RESTORE_AFTER: Duration = Duration::from_millis(500);

enum UserEvent {
    HotKey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    Engine(Update),
    RestoreClipboard(Option<String>),
    /// The microphone opened as this number went dead.
    MicDead(u64),
}

/// The languages one can dictate in: menu title and the model's codes.
const LANGUAGES: [(&str, &str); 3] = [("Русский", "ru"), ("English", "en"), ("Русский + English", "ru,en")];

enum State {
    Idle,
    /// The microphone runs while its stream is held.
    Recording { _mic: cpal::Stream },
    /// Stopped; waiting for the recognizer's final text.
    Finishing,
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    engine: Sender<Command>,
    hotkeys: GlobalHotKeyManager,
    toggle_key: HotKey,
    cancel_key: HotKey,
    state: State,
    /// Counts the microphones opened, so that a dead one's late report is told from the current one's.
    mic_number: u64,
    language: usize,
    error: Option<String>,
    overlay: Overlay,
    tray: TrayIcon,
    toggle_item: MenuItem,
    language_items: Vec<CheckMenuItem>,
    recordings_item: MenuItem,
    quit_item: MenuItem,
}

fn main() {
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

    let mut app = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // The menu bar item can only be made once the app is running.
            Event::NewEvents(StartCause::Init) => app = Some(App::new(proxy.clone(), engine.clone())),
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
    fn new(proxy: EventLoopProxy<UserEvent>, engine: Sender<Command>) -> App {
        let mtm = MainThreadMarker::new().expect("on the main thread");
        let toggle_key = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyS);
        let cancel_key = HotKey::new(None, Code::Escape);
        let hotkeys = GlobalHotKeyManager::new().expect("global hotkeys");
        if let Err(e) = hotkeys.register(toggle_key) {
            log::line(&format!("⌘⇧S: {e}"));
        }

        let toggle_item =
            MenuItem::new("Start dictation", true, Some(Accelerator::new(Modifiers::META | Modifiers::SHIFT, Code::KeyS)));
        let language_items: Vec<CheckMenuItem> =
            LANGUAGES.iter().enumerate().map(|(i, (title, _))| CheckMenuItem::new(*title, true, i == 0, None)).collect();
        let recordings_item = MenuItem::new("Open recordings folder", true, None);
        let quit_item = MenuItem::new("Quit tinydictate", true, None);
        let menu = Menu::new();
        menu.append(&toggle_item).unwrap();
        menu.append(&PredefinedMenuItem::separator()).unwrap();
        for item in &language_items {
            menu.append(item).unwrap();
        }
        menu.append(&PredefinedMenuItem::separator()).unwrap();
        menu.append(&recordings_item).unwrap();
        menu.append(&quit_item).unwrap();

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(icon(false))
            .with_tooltip("tinydictate — ⌘⇧S")
            .build()
            .expect("menu bar item");

        paste::ensure_allowed();
        App {
            proxy,
            engine,
            hotkeys,
            toggle_key,
            cancel_key,
            state: State::Idle,
            mic_number: 0,
            language: 0,
            error: None,
            overlay: Overlay::new(mtm),
            tray,
            toggle_item,
            language_items,
            recordings_item,
            quit_item,
        }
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
            UserEvent::Menu(e) => {
                if e.id == self.toggle_item.id() {
                    self.toggle();
                } else if e.id == self.recordings_item.id() {
                    let dir = history::dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("open").arg(dir).spawn();
                } else if e.id == self.quit_item.id() {
                    *control_flow = ControlFlow::Exit;
                } else if let Some(i) = self.language_items.iter().position(|item| item.id() == &e.id) {
                    self.language = i;
                    for (j, item) in self.language_items.iter().enumerate() {
                        item.set_checked(j == i);
                    }
                }
            }
            UserEvent::Engine(Update::Text(text)) => {
                if !matches!(self.state, State::Idle) {
                    self.overlay.show(&text);
                }
            }
            UserEvent::Engine(Update::Final(text)) => {
                log::line(&format!("final: {} chars", text.chars().count()));
                if matches!(self.state, State::Finishing) {
                    self.set_idle();
                    if !text.is_empty() {
                        let before = paste::paste(&text);
                        let p = self.proxy.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(RESTORE_AFTER);
                            let _ = p.send_event(UserEvent::RestoreClipboard(before));
                        });
                    }
                }
            }
            UserEvent::Engine(Update::Error(e)) => {
                log::line(&format!("recognizer: {e}"));
                self.error = Some(e);
            }
            UserEvent::RestoreClipboard(before) => paste::restore(before),
            UserEvent::MicDead(number) => {
                if number == self.mic_number && matches!(self.state, State::Recording { .. }) {
                    log::line("microphone: reopening");
                    // The old stream goes first: the device takes a fresh start better than a second client.
                    self.state = State::Finishing;
                    match self.open_mic() {
                        Ok(mic) => self.state = State::Recording { _mic: mic },
                        Err(e) => {
                            log::line(&format!("microphone: {e}"));
                            self.cancel();
                        }
                    }
                }
            }
        }
    }

    fn toggle(&mut self) {
        match self.state {
            State::Idle => self.start(),
            State::Recording { .. } => self.stop(),
            State::Finishing => {}
        }
    }

    fn start(&mut self) {
        if let Some(e) = &self.error {
            self.overlay.show(&format!("Не загрузилась модель: {e}"));
            return;
        }
        log::line(&format!("start, {}", LANGUAGES[self.language].1));
        let langs = LANGUAGES[self.language].1.split(',').map(str::to_owned).collect();
        let _ = self.engine.send(Command::Start(langs));
        match self.open_mic() {
            Ok(mic) => self.state = State::Recording { _mic: mic },
            Err(e) => {
                log::line(&format!("microphone: {e}"));
                let _ = self.engine.send(Command::Cancel);
                self.overlay.show(&format!("Микрофон: {e}"));
                return;
            }
        }
        let _ = self.hotkeys.register(self.cancel_key);
        self.overlay.show("Говорите…");
        let _ = self.tray.set_icon(Some(icon(true)));
        self.toggle_item.set_text("Stop dictation");
    }

    /// Opens the microphone, feeding the running dictation.
    fn open_mic(&mut self) -> Result<cpal::Stream, String> {
        self.mic_number += 1;
        let number = self.mic_number;
        let engine = self.engine.clone();
        let proxy = self.proxy.clone();
        audio::capture(
            move |pcm| {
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

    fn cancel(&mut self) {
        if matches!(self.state, State::Idle) {
            return;
        }
        log::line("cancel");
        let _ = self.engine.send(Command::Cancel);
        self.set_idle();
    }

    fn set_idle(&mut self) {
        self.state = State::Idle;
        let _ = self.hotkeys.unregister(self.cancel_key);
        self.overlay.hide();
        let _ = self.tray.set_icon_templated(Some(icon(false)));
        self.toggle_item.set_text("Start dictation");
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
