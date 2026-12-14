//! tinydictate: dictation and meeting recording in the menu bar, recognized on this Mac.
//!
//! - A dictation (⌘⇧S to start and stop, Esc to drop) records the microphone; its text is pasted where the cursor is.
//! - A meeting (⌘⇧M) records the microphone ("Me") and what the Mac plays ("Them") as two tracks; at the end both are
//!   recognized again with full context and merged into one transcript in `~/.tinydictate/meetings/<date time>/`.

mod audio;
mod files;
mod log;
mod overlay;
mod paste;
mod recognizer;
mod transcript;
mod wav;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use objc2::MainThreadMarker;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tinyasr::Models;
use tray_icon::menu::accelerator::Accelerator;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use audio::{Source, Timeline};
use files::Saved;
use overlay::Overlay;
use recognizer::{Command, Update};
use transcript::Transcript;
use wav::Wav;

const MODIFIERS: Modifiers = Modifiers::META.union(Modifiers::SHIFT);
/// ⌘⇧S starts and stops a dictation.
const DICTATION_KEY: Code = Code::KeyS;
/// ⌘⇧M starts and stops a meeting recording.
const MEETING_KEY: Code = Code::KeyM;
/// The languages one can dictate in: menu title and the model's codes.
const LANGUAGES: [(&str, &[&str]); 3] =
    [("Russian", &["ru"]), ("English", &["en"]), ("Russian + English", &["ru", "en"])];
/// How long the pasted text stays on the clipboard before the old content comes back.
const RESTORE_AFTER: Duration = Duration::from_millis(500);
/// How long a message stays on screen.
const NOTICE_FOR: Duration = Duration::from_secs(5);
/// How many past dictations the menu offers to copy.
const RECENT: usize = 10;
/// How much of a past dictation its menu item shows.
const PREVIEW_CHARS: usize = 50;
/// A dictation shorter than this with no text is a mis-pressed key: not kept.
const TOO_SHORT: Duration = Duration::from_secs(1);
/// A meeting with no word recognized on any track for this long has probably ended: the app asks whether to stop.
const QUIET_FOR: Duration = Duration::from_secs(5 * 60);
/// After "keep recording", the app doesn't ask again for this long.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
/// How long to wait before trying again to open a meeting track's device, and how many times to try.
const REOPEN_AFTER: Duration = Duration::from_secs(2);
const REOPEN_TRIES: u32 = 5;
/// How often a meeting is checked for quiet.
const CHECK_EVERY: Duration = Duration::from_secs(30);

enum UserEvent {
    HotKey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    /// A track's recognizer reports, about the session of this number.
    Recognized {
        session: u64,
        track: usize,
        update: Update,
    },
    /// A track's audio can't be saved.
    SaveFailed {
        session: u64,
        error: String,
    },
    /// The device opened as `number` on this track went dead.
    DeviceDead {
        session: u64,
        track: usize,
        number: u64,
    },
    /// Try again to open a meeting track's device that didn't open: the `attempt`th try.
    Reopen {
        session: u64,
        track: usize,
        attempt: u32,
    },
    /// Time to see whether the meeting has gone quiet.
    QuietCheck(u64),
    /// How far the full-context pass over a meeting has got, in percent.
    FinalProgress(u32),
    /// A meeting's transcript is final: its folder, or why not.
    MeetingDone(Result<PathBuf, String>),
    RestoreClipboard,
    /// The message shown as this number has had its time.
    HideNotice(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Dictation,
    Meeting,
}

/// One audio source of a session, recorded and recognized.
struct Track {
    speaker: &'static str,
    source: Source,
    timeline: Arc<Timeline>,
    /// The device runs while its stream is held; `None` once the session stops.
    stream: Option<cpal::Stream>,
    /// Counts the streams opened, so that a dead one's late report is told from the current one's.
    opened: u64,
    recognizer: Sender<Command>,
    wav: Sender<Wav>,
    wav_thread: Option<JoinHandle<()>>,
    wav_path: PathBuf,
    text: Transcript,
    /// The recognizer has reported its end.
    done: bool,
}

/// A running dictation or meeting.
struct Session {
    number: u64,
    kind: Kind,
    /// `2026-12-14 18-05-49`, its files' name.
    name: String,
    /// `14.12 18:05`, for the menu.
    when: String,
    started: Instant,
    /// A dictation's text file, or a meeting's transcript.
    text_path: PathBuf,
    tracks: Vec<Track>,
    /// Stopped by the person; waiting for the recognizers' last words.
    stopping: bool,
    /// Why the audio isn't being saved, if it isn't: the panel says so.
    unsaved: Option<String>,
    last_speech: Instant,
    /// Not to ask "has the meeting ended?" before this.
    ask_after: Instant,
}

struct App {
    mtm: MainThreadMarker,
    proxy: EventLoopProxy<UserEvent>,
    models: Result<Arc<Models>, String>,
    hotkeys: GlobalHotKeyManager,
    dictation_key: HotKey,
    meeting_key: HotKey,
    cancel_key: HotKey,
    session: Option<Session>,
    sessions: u64,
    language: usize,
    /// Counts the messages shown, so that an old one's timer doesn't hide a newer one.
    notice_number: u64,
    /// What the clipboard held before the last paste, until it is put back.
    clipboard: Option<paste::Before>,
    recent: Vec<Saved>,
    recent_ids: Vec<MenuId>,
    overlay: Overlay,
    tray: TrayIcon,
    menu: Menu,
    /// The menu's first line while a meeting is transcribed again: how far it has got.
    status_item: MenuItem,
    /// How many meetings are being transcribed again.
    transcribing: u32,
    dictation_item: MenuItem,
    meeting_item: MenuItem,
    live_item: CheckMenuItem,
    /// Whether to ask "has the meeting ended?"; read at each check, so it can be turned off mid-meeting.
    ask_item: CheckMenuItem,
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
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = p.send_event(UserEvent::Menu(e));
    })));
    let models = recognizer::load(&models_dir());
    if let Err(e) = &models {
        log::line(&format!("models: {e}"));
    }

    let mut models = Some(models);
    let mut app = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // The menu bar item can only be made once the app is running.
            Event::NewEvents(StartCause::Init) => {
                if let Some(models) = models.take() {
                    app = Some(App::new(proxy.clone(), models));
                }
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
    fn new(proxy: EventLoopProxy<UserEvent>, models: Result<Arc<Models>, String>) -> App {
        let mtm = MainThreadMarker::new().expect("on the main thread");
        let dictation_key = HotKey::new(Some(MODIFIERS), DICTATION_KEY);
        let meeting_key = HotKey::new(Some(MODIFIERS), MEETING_KEY);
        let cancel_key = HotKey::new(None, Code::Escape);
        let hotkeys = GlobalHotKeyManager::new().expect("global hotkeys");
        for key in [dictation_key, meeting_key] {
            if let Err(e) = hotkeys.register(key) {
                log::line(&format!("hotkey: {e}"));
            }
        }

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
        let folder_item = MenuItem::new("Open recordings folder", true, None);
        let quit_item = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append(&dictation_item).expect("menu");
        menu.append(&meeting_item).expect("menu");
        let settings = Submenu::new("Settings", true);
        settings.append(&live_item).expect("menu");
        settings.append(&ask_item).expect("menu");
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

        if !paste::allowed(true) {
            log::line("no Accessibility access yet: the text will be left on the clipboard");
        }
        let mut app = App {
            mtm,
            proxy,
            models,
            hotkeys,
            dictation_key,
            meeting_key,
            cancel_key,
            session: None,
            sessions: 0,
            language: 0,
            notice_number: 0,
            clipboard: None,
            recent: files::recent_dictations(RECENT),
            recent_ids: Vec::new(),
            overlay: Overlay::new(mtm),
            tray,
            menu,
            status_item: MenuItem::new("", false, None),
            transcribing: 0,
            dictation_item,
            meeting_item,
            live_item,
            ask_item,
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
                if e.id == self.dictation_key.id() {
                    self.toggle(Kind::Dictation);
                } else if e.id == self.meeting_key.id() {
                    self.toggle(Kind::Meeting);
                } else if e.id == self.cancel_key.id() {
                    self.cancel();
                }
            }
            UserEvent::HotKey(_) => {}
            UserEvent::Menu(e) => self.menu(e.id, control_flow),
            UserEvent::Recognized { session, track, update } => {
                if self.session.as_ref().is_some_and(|s| s.number == session) {
                    self.recognized(track, update);
                }
            }
            UserEvent::SaveFailed { session, error } => {
                if let Some(s) = self.session.as_mut().filter(|s| s.number == session) {
                    s.unsaved = Some(error);
                    self.show_live();
                } else {
                    self.notify(&format!("The last recording wasn't saved completely: {error}"));
                }
            }
            UserEvent::DeviceDead { session, track, number } => {
                let current = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.number == session && !s.stopping && s.tracks[track].opened == number);
                if current {
                    log::line(&format!("track {track}: input went dead, reopening"));
                    self.reopen(track, 1);
                }
            }
            UserEvent::Reopen { session, track, attempt } => {
                let closed = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.number == session && !s.stopping && s.tracks[track].stream.is_none());
                if closed {
                    self.reopen(track, attempt);
                }
            }
            UserEvent::QuietCheck(session) => self.quiet_check(session),
            UserEvent::RestoreClipboard => {
                if let Some(before) = self.clipboard.take() {
                    paste::restore(before);
                }
            }
            UserEvent::HideNotice(number) => {
                if number == self.notice_number && self.session.is_none() {
                    self.overlay.hide();
                }
            }
            UserEvent::FinalProgress(percent) => {
                self.status_item.set_text(format!("Transcribing the meeting… {percent}%"));
            }
            UserEvent::MeetingDone(result) => {
                self.transcribing -= 1;
                if self.transcribing == 0 {
                    let _ = self.menu.remove(&self.status_item);
                }
                self.show_state();
                self.meeting_done(result);
            }
        }
    }

    fn meeting_done(&mut self, result: Result<PathBuf, String>) {
        match result {
            Ok(dir) => {
                log::line(&format!("meeting transcript ready: {}", dir.display()));
                self.notify("Meeting transcript ready.");
            }
            Err(e) => self.notify(&format!("Meeting transcript: {e}. The live transcript is kept.")),
        }
    }

    fn menu(&mut self, id: MenuId, control_flow: &mut ControlFlow) {
        if id == *self.dictation_item.id() {
            self.toggle(Kind::Dictation);
        } else if id == *self.meeting_item.id() {
            self.toggle(Kind::Meeting);
        } else if id == *self.folder_item.id() {
            let dir = files::root();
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
        } else if id == *self.live_item.id() {
            // Takes effect at once, also mid-meeting.
            match self.session.as_ref() {
                Some(s) if s.kind == Kind::Meeting && !self.live_item.is_checked() => self.overlay.hide(),
                _ => self.show_live(),
            }
        }
        // `ask_item` checks itself; it is read at each quiet check.
    }

    /// A kind's hotkey: starts one when nothing runs, stops the running one if it is of that kind.
    fn toggle(&mut self, kind: Kind) {
        match &self.session {
            None => self.start(kind),
            Some(s) if s.kind == kind && !s.stopping => self.stop(),
            Some(s) if s.kind != kind => {
                let msg = match s.kind {
                    Kind::Dictation => "A dictation is running.",
                    Kind::Meeting => "A meeting is being recorded.",
                };
                self.overlay_message(msg);
            }
            Some(_) => {} // already stopping
        }
    }

    fn start(&mut self, kind: Kind) {
        let models = match &self.models {
            Ok(m) => m.clone(),
            Err(e) => return self.notify(&format!("The model didn't load: {e}")),
        };
        let t = log::local_time();
        let name = t.file_name();
        let (text_path, tracks) = match kind {
            Kind::Dictation => match files::new_dictation(&name) {
                Ok(base) => (base.with_extension("txt"), vec![("Me", Source::Microphone, base.with_extension("wav"))]),
                Err(e) => return self.notify(&format!("Can't save the dictation: {e}")),
            },
            Kind::Meeting => match files::new_meeting(&name) {
                Ok(dir) => (
                    dir.join("transcript.md"),
                    vec![
                        ("Me", Source::Microphone, dir.join("me.wav")),
                        ("Them", Source::System, dir.join("them.wav")),
                    ],
                ),
                Err(e) => return self.notify(&format!("Can't save the meeting: {e}")),
            },
        };
        self.sessions += 1;
        let number = self.sessions;
        let langs = LANGUAGES[self.language].1;
        log::line(&format!("start {}, {langs:?}", if kind == Kind::Meeting { "meeting" } else { "dictation" }));
        let started = Instant::now();
        let tracks = tracks
            .into_iter()
            .enumerate()
            .map(|(i, (speaker, source, wav_path))| {
                let p = self.proxy.clone();
                let recognizer = recognizer::live(models.clone(), langs, kind == Kind::Meeting, move |update| {
                    let _ = p.send_event(UserEvent::Recognized { session: number, track: i, update });
                });
                let p = self.proxy.clone();
                let (wav, wav_thread) = wav::spawn(wav_path.clone(), move |error| {
                    let _ = p.send_event(UserEvent::SaveFailed { session: number, error });
                });
                Track {
                    speaker,
                    source,
                    timeline: Timeline::new(started),
                    stream: None,
                    opened: 0,
                    recognizer,
                    wav,
                    wav_thread: Some(wav_thread),
                    wav_path,
                    text: Transcript::default(),
                    done: false,
                }
            })
            .collect::<Vec<_>>();
        let count = tracks.len();
        self.session = Some(Session {
            number,
            kind,
            name,
            when: format!("{:02}.{:02} {:02}:{:02}", t.day, t.month, t.hour, t.minute),
            started,
            text_path,
            tracks,
            stopping: false,
            unsaved: None,
            last_speech: started,
            ask_after: started,
        });
        // What the Mac plays opens first: opening the microphone of a Bluetooth headset switches it to its call mode,
        // and while its output settles into it, the output can't be tapped.
        for i in (0..count).rev() {
            if let Err(e) = self.open(i) {
                log::line(&format!("track {i}: {e}"));
                if i == 0 {
                    self.cancel();
                    return self.notify(&format!("Can't record: {e}"));
                }
                self.after(REOPEN_AFTER, UserEvent::Reopen { session: number, track: i, attempt: 1 });
            }
        }

        match kind {
            Kind::Dictation => {
                if let Err(e) = self.hotkeys.register(self.cancel_key) {
                    log::line(&format!("Esc hotkey: {e}"));
                }
                self.overlay.show("Listening…");
                self.dictation_item.set_text("Stop dictation");
                self.meeting_item.set_enabled(false);
            }
            Kind::Meeting => {
                self.after(CHECK_EVERY, UserEvent::QuietCheck(number));
                self.overlay_message("Recording the meeting…");
                self.meeting_item.set_text("Stop meeting recording");
                self.dictation_item.set_enabled(false);
            }
        }
        self.show_state();
    }

    /// Opens a track's device, feeding its recording (first, so the disk keeps pace) and its recognizer.
    fn open(&mut self, i: usize) -> Result<(), String> {
        let Some(session) = self.session.as_mut() else { return Ok(()) };
        let number = session.number;
        let track = &mut session.tracks[i];
        track.stream = None; // the old one goes first: a device takes a fresh start better than a second client
        track.opened += 1;
        let opened = track.opened;
        let wav = track.wav.clone();
        let recognizer = track.recognizer.clone();
        let proxy = self.proxy.clone();
        let stream = audio::capture(
            track.source,
            track.timeline.clone(),
            move |pcm| {
                let _ = wav.send(Wav::Audio(pcm.clone()));
                let _ = recognizer.send(Command::Audio(pcm));
            },
            move || {
                let _ = proxy.send_event(UserEvent::DeviceDead { session: number, track: i, number: opened });
            },
        )?;
        track.stream = Some(stream);
        Ok(())
    }

    /// Opens a track's device again (the `attempt`th try). If it won't open: a dictation stops, and what was said is
    /// pasted; a meeting tries again a little later (a headset switching modes takes a few seconds), then goes on
    /// without the track.
    fn reopen(&mut self, i: usize, attempt: u32) {
        let Err(e) = self.open(i) else { return };
        log::line(&format!("track {i}: {e} (try {attempt})"));
        let Some(session) = self.session.as_ref() else { return };
        let number = session.number;
        match session.kind {
            Kind::Dictation => self.stop(),
            Kind::Meeting if attempt < REOPEN_TRIES => {
                self.after(REOPEN_AFTER, UserEvent::Reopen { session: number, track: i, attempt: attempt + 1 })
            }
            Kind::Meeting => {
                let speaker = session.tracks[i].speaker;
                self.overlay_message(&format!("Lost the \"{speaker}\" track: {e}. Recording goes on with the other."))
            }
        }
    }

    fn recognized(&mut self, i: usize, update: Update) {
        let Some(session) = self.session.as_mut() else { return };
        match update {
            Update::Events(events) => {
                let track = &mut session.tracks[i];
                let committed = track.text.committed.len();
                if track.text.apply(events) {
                    session.last_speech = Instant::now();
                }
                let changed = session.tracks[i].text.committed.len() != committed;
                // A dictation's text is saved as it grows; a meeting's live transcript as words become final.
                let saved = match session.kind {
                    Kind::Dictation => files::write_text(&session.text_path, &session.tracks[0].text.so_far()),
                    Kind::Meeting if changed => {
                        files::write_text(&session.text_path, &meeting_markdown(session, &live_body(session)))
                    }
                    Kind::Meeting => Ok(()),
                };
                if let Err(e) = saved {
                    log::line(&format!("saving the text: {e}"));
                }
                self.show_live();
            }
            Update::Finished(events) => {
                session.tracks[i].text.apply(events);
                session.tracks[i].done = true;
                self.finish_if_done();
            }
            Update::Failed => {
                session.tracks[i].done = true;
                let stopping = session.stopping;
                log::line(&format!("track {i}: recognition failed"));
                if !stopping {
                    self.stop();
                    self.overlay_message("Recognition broke down. The audio and the text so far are saved.");
                }
                self.finish_if_done();
            }
        }
    }

    fn stop(&mut self) {
        let Some(session) = self.session.as_mut() else { return };
        log::line("stop");
        session.stopping = true;
        for track in &mut session.tracks {
            track.stream = None; // the devices stop
            if !track.done {
                let _ = track.recognizer.send(Command::Stop);
            }
        }
        self.finish_if_done();
    }

    /// Drops the running session: no paste, no final pass; what was said so far stays saved (and a dictation's, in
    /// the menu). How Esc drops a dictation, how a session that can't start is undone, and how quitting ends one.
    fn cancel(&mut self) {
        let Some(session) = self.session.take() else { return };
        log::line("cancel");
        // Dropping the session drops its streams and the recognizers' senders: they end without a report.
        self.close(session, false);
    }

    /// Once every recognizer of a stopping session has given its last words: closes it.
    fn finish_if_done(&mut self) {
        if self.session.as_ref().is_some_and(|s| s.stopping && s.tracks.iter().all(|t| t.done)) {
            let session = self.session.take().expect("checked");
            self.close(session, true);
        }
    }

    /// Ends a session: completes its files; a finished dictation's text is pasted, a finished meeting's transcript is
    /// redone with full context in the background.
    fn close(&mut self, mut session: Session, finished: bool) {
        for track in &mut session.tracks {
            track.stream = None;
        }
        let _ = self.hotkeys.unregister(self.cancel_key);
        self.overlay.hide();
        self.show_state();
        self.dictation_item.set_text("Start dictation");
        self.meeting_item.set_text("Start meeting recording");
        self.dictation_item.set_enabled(true);
        self.meeting_item.set_enabled(true);

        match session.kind {
            Kind::Dictation => {
                let track = &session.tracks[0];
                let text = if finished { track.text.text() } else { track.text.so_far().trim().to_owned() };
                if text.is_empty() && session.started.elapsed() < TOO_SHORT {
                    let _ = track.wav.send(Wav::Discard);
                    let _ = std::fs::remove_file(&session.text_path);
                    return;
                }
                let _ = track.wav.send(Wav::Finish);
                if let Err(e) = files::write_text(&session.text_path, &text) {
                    log::line(&format!("saving the text: {e}"));
                }
                log::line(&format!("dictation: {} chars", text.chars().count()));
                if !text.is_empty() {
                    self.recent.insert(0, Saved { when: session.when.clone(), text: text.clone() });
                    self.recent.truncate(RECENT);
                    self.show_recent();
                    if finished {
                        self.paste(&text);
                    }
                }
            }
            Kind::Meeting => {
                for track in &session.tracks {
                    let _ = track.wav.send(Wav::Finish);
                }
                let live = meeting_markdown(&session, &live_body(&session));
                if let Err(e) = files::write_text(&session.text_path, &live) {
                    log::line(&format!("saving the transcript: {e}"));
                }
                log::line(&format!("meeting saved: {}", session.name));
                if finished && let Ok(models) = self.models.clone() {
                    self.notify("Meeting saved. Transcribing it again with full context…");
                    self.final_pass(session, models);
                }
            }
        }
    }

    /// Recognizes a meeting's tracks again, whole, once their files are complete, and replaces the live transcript.
    fn final_pass(&mut self, mut session: Session, models: Arc<Models>) {
        self.transcribing += 1;
        if self.transcribing == 1 {
            self.status_item.set_text("Transcribing the meeting… 0%");
            let _ = self.menu.insert(&self.status_item, 0);
        }
        self.show_state();
        let langs = LANGUAGES[self.language].1;
        let proxy = self.proxy.clone();
        let threads: Vec<_> = session.tracks.iter_mut().filter_map(|t| t.wav_thread.take()).collect();
        let duration = session.started.elapsed();
        std::thread::spawn(move || {
            for t in threads {
                let _ = t.join();
            }
            let audio: Result<Vec<Vec<f32>>, _> = session.tracks.iter().map(|t| wav::read(&t.wav_path)).collect();
            let audio = match audio {
                Ok(audio) => audio,
                Err(e) => {
                    let _ = proxy.send_event(UserEvent::MeetingDone(Err(e.to_string())));
                    return;
                }
            };
            let total = audio.iter().map(Vec::len).sum::<usize>().max(1) as f32 / audio::SAMPLE_RATE as f32;
            let mut done = 0.0;
            let mut shown = 0;
            let mut words = Vec::new();
            for track in &audio {
                words.push(recognizer::transcribe(&models, track, langs, |at| {
                    let percent = ((done + at) / total * 100.0) as u32;
                    if percent != shown {
                        shown = percent;
                        let _ = proxy.send_event(UserEvent::FinalProgress(percent));
                    }
                }));
                done += track.len() as f32 / audio::SAMPLE_RATE as f32;
            }
            let tracks: Vec<(&str, &[tinyasr::Word])> =
                session.tracks.iter().zip(&words).map(|(t, w)| (t.speaker, w.as_slice())).collect();
            let text = markdown(&session.name, duration, &transcript::merge(&tracks), "final");
            let result = files::write_text(&session.text_path, &text)
                .map(|_| session.text_path.parent().map(PathBuf::from).unwrap_or_default())
                .map_err(|e| e.to_string());
            let _ = proxy.send_event(UserEvent::MeetingDone(result));
        });
    }

    /// While a meeting is recorded: if nobody has said a word for a while, asks whether it has ended.
    fn quiet_check(&mut self, number: u64) {
        let running = |s: &Session| s.number == number && !s.stopping;
        let Some(session) = self.session.as_ref().filter(|s| running(s)) else { return };
        let quiet = session.last_speech.elapsed();
        if self.ask_item.is_checked() && quiet >= QUIET_FOR && Instant::now() >= session.ask_after {
            let stop = overlay::ask(
                self.mtm,
                "Has the meeting ended?",
                &format!(
                    "Nobody has said anything for {} minutes, and the meeting is still being recorded.",
                    quiet.as_secs() / 60
                ),
                "Stop recording",
                "Keep recording",
            );
            // The question may have waited a while: the session may have ended meanwhile.
            match self.session.as_mut().filter(|s| running(s)) {
                Some(_) if stop => self.stop(),
                Some(s) => s.ask_after = Instant::now() + ASK_AGAIN_AFTER,
                None => {}
            }
        }
        if self.session.as_ref().is_some_and(running) {
            self.after(CHECK_EVERY, UserEvent::QuietCheck(number));
        }
    }

    /// Before quitting: ends a running session, gives the clipboard back and lets the audio reach the disk.
    fn quit(&mut self) {
        let threads: Vec<JoinHandle<()>> = self
            .session
            .as_mut()
            .map(|s| s.tracks.iter_mut().filter_map(|t| t.wav_thread.take()).collect())
            .unwrap_or_default();
        self.cancel();
        if let Some(before) = self.clipboard.take() {
            paste::restore(before);
        }
        for t in threads {
            let _ = t.join();
        }
    }

    /// Pastes the text into the focused app, or, without Accessibility access, leaves it on the clipboard.
    fn paste(&mut self, text: &str) {
        if !paste::allowed(false) {
            paste::copy(text);
            return self.notify("No Accessibility access: the text is on the clipboard, paste it with ⌘V.");
        }
        self.clipboard = Some(paste::paste(text));
        self.after(RESTORE_AFTER, UserEvent::RestoreClipboard);
    }

    /// Shows the running session's text in the panel, under a warning if its audio isn't being saved.
    fn show_live(&self) {
        let Some(session) = self.session.as_ref().filter(|s| self.shows_live(s)) else { return };
        let text = match session.kind {
            Kind::Dictation => session.tracks[0].text.so_far(),
            Kind::Meeting => {
                let tracks: Vec<(&str, &Transcript)> = session.tracks.iter().map(|t| (t.speaker, &t.text)).collect();
                transcript::merge_live(&tracks)
            }
        };
        match &session.unsaved {
            Some(e) => self.overlay.show(&format!("⚠️ Not saved to disk: {e}\n\n{text}")),
            None => self.overlay.show(&text),
        }
    }

    /// Shows in the menu bar what the app is doing: recording, transcribing a meeting again, or nothing.
    fn show_state(&self) {
        let _ = if self.session.is_some() {
            self.tray.set_icon(Some(icon(RECORDING)))
        } else if self.transcribing > 0 {
            self.tray.set_icon(Some(icon(TRANSCRIBING)))
        } else {
            self.tray.set_icon_templated(Some(icon(IDLE)))
        };
    }

    /// Whether the panel shows a session's live text: always a dictation's, a meeting's as the settings say.
    fn shows_live(&self, session: &Session) -> bool {
        session.kind == Kind::Dictation || self.live_item.is_checked()
    }

    /// A message in the panel while a session shows its text (the next text replaces it), or for a few seconds when
    /// none runs.
    fn overlay_message(&mut self, msg: &str) {
        match &self.session {
            Some(s) if self.shows_live(s) => self.overlay.show(msg),
            Some(_) => {}
            None => self.notify(msg),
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

    /// Fills the "Recent dictations" menu: each item copies its dictation's text.
    fn show_recent(&mut self) {
        while self.recent_menu.remove_at(0).is_some() {}
        self.recent_ids.clear();
        if self.recent.is_empty() {
            let _ = self.recent_menu.append(&MenuItem::new("Nothing yet", false, None));
        }
        for saved in &self.recent {
            let item = MenuItem::new(format!("{} · {}", saved.when, preview(&saved.text)), true, None);
            self.recent_ids.push(item.id().clone());
            let _ = self.recent_menu.append(&item);
        }
    }
}

/// A meeting's transcript so far: the final words of each track.
fn live_body(session: &Session) -> String {
    let tracks: Vec<(&str, &[tinyasr::Word])> =
        session.tracks.iter().map(|t| (t.speaker, t.text.committed.as_slice())).collect();
    transcript::merge(&tracks)
}

/// A meeting's live transcript file.
fn meeting_markdown(session: &Session, body: &str) -> String {
    let state = if session.stopping { "live (being redone with full context)" } else { "live" };
    markdown(&session.name, session.started.elapsed(), body, state)
}

/// A meeting's transcript file: what it is, then its lines.
fn markdown(name: &str, duration: Duration, body: &str, state: &str) -> String {
    let secs = duration.as_secs();
    format!(
        "# Meeting {name}\n\n- Duration: {:02}:{:02}:{:02}\n- Audio: me.wav (microphone), them.wav (what the Mac \
         played)\n- Transcript: {state}\n\n{body}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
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

/// The menu bar icon's colors: black for the menu bar to tint (a template), red while recording, amber while a meeting
/// is transcribed again.
const IDLE: [u8; 4] = [0, 0, 0, 255];
const RECORDING: [u8; 4] = [230, 50, 50, 255];
const TRANSCRIBING: [u8; 4] = [235, 160, 20, 255];

/// The menu bar icon: five bars of a sound wave.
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
        assert_eq!(preview("Привет,\n  мир"), "Привет, мир");
        let long = "слово ".repeat(20);
        let p = preview(&long);
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
    }
}
