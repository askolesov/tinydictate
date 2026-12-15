//! tinydictate: dictation and meeting recording in the menu bar (macOS) or the tray (Windows), recognized on the
//! computer itself.
//!
//! - A dictation (its shortcut, ⌘⇧D or Ctrl+Alt+D unless Settings → Shortcuts says otherwise; Esc drops it, Return
//!   also sends) records the microphone; its text is pasted where the cursor is.
//! - A meeting (⌘⇧M or Ctrl+Alt+M likewise) records the microphone ("Me") and what the computer plays ("Them") as
//!   two tracks; at the end both are recognized again with full context and merged into one transcript in
//!   `~/.tinydictate/meetings/<date time>/`.

// A tray app on Windows: no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod files;
mod log;
mod meeting;
mod menu;
mod model;
mod overlay;
mod platform;
mod recognizer;
mod settings;
mod shortcuts;
mod transcript;
mod update;
mod wav;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::MenuEvent;

use audio::{Source, Timeline};
use files::Saved;
use meeting::{Header, LIVE, REDOING, SPEAKERS};
use menu::{Action, Tray, UpdatesView};
use model::Model;
use overlay::Overlay;
use platform::paste;
use recognizer::{Command, LANGUAGES, Update};
use settings::{Panel, Settings};
use shortcuts::Shortcut;
use transcript::Transcript;
use update::Release;
use wav::Wav;

/// How long after the paste Return is pressed, when a dictation is ended with Return.
const SUBMIT_AFTER: Duration = Duration::from_millis(100);
/// How long the pasted text stays on the clipboard before the old content comes back.
const RESTORE_AFTER: Duration = Duration::from_millis(500);
/// How long a message stays on screen.
const NOTICE_FOR: Duration = Duration::from_secs(5);
/// How often the menu's status line and Accessibility item are brought up to date (a recording's clock ticks in it).
const TICK_EVERY: Duration = Duration::from_secs(1);
/// Every how many ticks the microphones are listed again (one may have been plugged in).
const MICROPHONES_EVERY: u64 = 5;
/// How many past meetings the menu lists.
const RECENT_MEETINGS: usize = 5;
/// How long a version an update started waits for the one it replaced to quit.
const UPDATE_WAIT: Duration = Duration::from_secs(30);
/// How often the releases are looked at, when the settings say so.
const UPDATE_CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// A microphone that has given no sound this long after the start is probably not allowed: the panel says so.
const MIC_SILENT_FOR: Duration = Duration::from_secs(5);
/// A meeting in which I have spoken but nothing was heard from the computer for this long probably can't record it.
const THEM_SILENT_FOR: Duration = Duration::from_secs(2 * 60);
/// How many past dictations the menu offers to copy.
const RECENT: usize = 10;
/// A session shorter than this with no words is a mis-pressed key: not kept.
const TOO_SHORT: Duration = Duration::from_secs(1);
/// A meeting with no word recognized on any track for this long has probably ended: the app asks whether to stop.
const QUIET_FOR: Duration = Duration::from_secs(5 * 60);
/// After "keep recording", the app doesn't ask again for this long.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
/// How often a meeting is checked for quiet.
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// How long to wait before trying again to open a meeting track's device, and how many times to try.
const REOPEN_AFTER: Duration = Duration::from_secs(2);
const REOPEN_TRIES: u32 = 5;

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
    /// A track's device delivers audio.
    AudioStarted {
        session: u64,
        track: usize,
    },
    /// Time to bring the menu up to date: the status line's clock, Accessibility, the microphones.
    Tick,
    /// The model's next step: downloaded, loaded, or failed.
    Model(Model),
    /// The releases on GitHub, or why they couldn't be listed.
    UpdatesChecked(Result<Vec<Release>, String>),
    /// How an install goes.
    UpdateStep(String),
    /// An install ended: the app to restart into, or why not.
    Installed {
        tag: String,
        result: Result<PathBuf, String>,
    },
    /// Time for the daily look at the releases.
    UpdateTick,
    /// Time to see whether the microphone of the session of this number has given sound.
    MicCheck(u64),
    /// Press Return after a paste: the dictation was ended with Return.
    Submit,
    /// The device opened as the `opened`th on this track went dead.
    DeviceDead {
        session: u64,
        track: usize,
        opened: u64,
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
pub(crate) enum Kind {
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
    text: Transcript,
    /// The recognizer has ended: given its last words, or broken down.
    done: bool,
    /// Its device has delivered audio.
    hearing: bool,
}

/// A running dictation or meeting.
struct Session {
    number: u64,
    kind: Kind,
    /// `2026-12-14 18-05-49`: its files' name.
    name: String,
    started: Instant,
    langs: &'static [&'static str],
    /// A dictation's text file, or a meeting's transcript.
    text_path: PathBuf,
    /// A meeting's files.
    meeting: Option<files::Meeting>,
    tracks: Vec<Track>,
    /// Stopped by the person; waiting for the recognizers' last words.
    stopping: bool,
    /// A dictation ended with Return: its text is pasted, then Return pressed.
    submit: bool,
    /// Why the audio isn't being saved, if it isn't: the panel says so.
    unsaved: Option<String>,
    last_speech: Instant,
    /// Not to ask "has the meeting ended?" before this.
    ask_after: Instant,
    /// The panel has said that nothing is heard from what the computer plays.
    warned_them_silent: bool,
}

impl Session {
    fn header(&self) -> Header {
        Header { name: self.name.clone(), duration: self.started.elapsed(), langs: self.langs }
    }

    /// The speakers' transcripts, with their guesses at the words not final yet or without.
    fn merged(&self, guesses: bool) -> String {
        let tracks: Vec<(&str, &Transcript)> = self.tracks.iter().map(|t| (t.speaker, &t.text)).collect();
        transcript::merge_transcripts(&tracks, guesses)
    }

    fn heard_nothing(&self) -> bool {
        self.tracks.iter().all(|t| t.text.so_far().trim().is_empty())
    }
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    /// The recognition models: until they are ready, nothing can be recorded.
    model: Model,
    hotkeys: GlobalHotKeyManager,
    cancel_key: HotKey,
    submit_key: HotKey,
    session: Option<Session>,
    sessions: u64,
    /// The settings; the menu shows them.
    settings: Settings,
    /// The releases the last check found.
    releases: Vec<Release>,
    /// How the last check or the install going on went, for the Updates menu.
    update_status: String,
    /// A check or an install runs.
    update_busy: bool,
    /// An install runs: the app restarts when it is done, so no recording may start meanwhile.
    installing: bool,
    /// The newest release the panel has announced, not to announce it again.
    announced: Option<String>,
    /// How many meetings are being transcribed again, and how far the latest has got.
    transcribing: u32,
    transcribed_percent: u32,
    /// Whether the app may paste (macOS asks for Accessibility).
    paste_allowed: bool,
    /// The microphones last listed, and the system's default one: the menu is redone when they change.
    microphones: (Vec<String>, Option<String>),
    ticks: u64,
    /// The status line last shown, not to set the same text every tick.
    status: String,
    /// Counts the messages shown, so that an old one's timer doesn't hide a newer one.
    notice_number: u64,
    /// A message is on the panel: the live text waits until its time is up.
    notice_showing: bool,
    /// What the clipboard held before the last paste, until it is put back.
    clipboard: Option<paste::Before>,
    recent: Vec<Saved>,
    overlay: Overlay,
    tray: Tray,
}

fn main() {
    std::panic::set_hook(Box::new(|info| log::line(&format!("panic: {info}"))));
    // Started by an update (`--after <pid>`): the version it replaced quits first, and gives up the hotkeys.
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(pid) = (arg == "--after").then(|| args.next()?.parse().ok()).flatten() {
            platform::wait_for_exit(pid, UPDATE_WAIT);
        }
    }
    // A second copy would find the hotkeys taken and redo the same meetings' final pass alongside the first.
    if !platform::first_instance() {
        log::line("already running");
        return;
    }
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    platform::prepare(&mut event_loop);
    platform::app::clean_up();
    let proxy = event_loop.create_proxy();

    let p = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e| {
        let _ = p.send_event(UserEvent::HotKey(e));
    }));
    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = p.send_event(UserEvent::Menu(e));
    })));
    let mut app = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            // The menu bar item can only be made once the app is running.
            Event::NewEvents(StartCause::Init) => app = Some(App::new(proxy.clone())),
            Event::UserEvent(e) => {
                if let Some(app) = app.as_mut() {
                    app.handle(e, control_flow);
                    app.show_status();
                }
            }
            // Quit from the menu, the Dock, a logout: what runs is saved first.
            Event::LoopDestroyed => {
                if let Some(app) = app.as_mut() {
                    app.quit();
                }
            }
            _ => {}
        }
    });
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> App {
        let settings = Settings::load();
        let cancel_key = HotKey::new(None, Code::Escape);
        let submit_key = HotKey::new(None, Code::Enter);
        let hotkeys = GlobalHotKeyManager::new().expect("global hotkeys");
        if !paste::allowed(true) {
            log::line("no Accessibility access yet: the text will be left on the clipboard");
        }
        let mut app = App {
            proxy,
            model: Model::Loading,
            hotkeys,
            cancel_key,
            submit_key,
            session: None,
            sessions: 0,
            releases: Vec::new(),
            update_status: String::new(),
            update_busy: false,
            installing: false,
            announced: None,
            transcribing: 0,
            transcribed_percent: 0,
            paste_allowed: true,
            microphones: audio::microphones(),
            ticks: 0,
            status: String::new(),
            notice_number: 0,
            notice_showing: false,
            clipboard: None,
            recent: files::recent_dictations(RECENT),
            overlay: Overlay::new(settings.panel == Panel::Compact),
            tray: Tray::new(&settings),
            settings,
        };
        app.tray.show_recent(&app.recent);
        app.tray.show_meetings(&files::recent_meetings(RECENT_MEETINGS));
        app.show_microphones();
        // Each kind's hotkey; one that can't be had is said once, and another can be chosen.
        for kind in [Kind::Dictation, Kind::Meeting] {
            let shortcut = app.shortcut(kind);
            if let Err(e) = app.hotkeys.register(shortcut.hotkey()) {
                log::line(&format!("hotkey {}: {e}", shortcut.title));
                app.notify(&format!("{} can't be used: {e}. Settings → Shortcuts has others.", shortcut.title));
            }
        }
        app.prepare_model();
        app.show_updates();
        if app.settings.check_updates {
            app.check_updates();
        }
        app.after(UPDATE_CHECK_EVERY, UserEvent::UpdateTick);
        // Access is given in System Settings and microphones plugged in outside the app, and a recording's clock runs:
        // the menu is brought up to date every second.
        let proxy = app.proxy.clone();
        std::thread::Builder::new()
            .name("tick".into())
            .spawn(move || {
                while proxy.send_event(UserEvent::Tick).is_ok() {
                    std::thread::sleep(TICK_EVERY);
                }
            })
            .expect("start the tick");
        app
    }

    /// Downloads the model if it isn't there yet, and loads it, in the background.
    fn prepare_model(&mut self) {
        self.set_model(Model::Loading);
        let proxy = self.proxy.clone();
        model::prepare(move |model| {
            let _ = proxy.send_event(UserEvent::Model(model));
        });
    }

    fn set_model(&mut self, model: Model) {
        self.model = model;
        self.tray.set_model(&self.model);
        match &self.model {
            Model::Ready(_) => {
                self.recover_meetings();
                self.welcome();
            }
            Model::Failed(_) => self.notify(&format!("{}. Settings → Model tries again.", self.model.status())),
            Model::Downloading(_) | Model::Loading => {}
        }
    }

    /// Shows the updates as they stand in the menu.
    fn show_updates(&mut self) {
        let view = UpdatesView {
            channel: self.settings.update_channel,
            auto: self.settings.check_updates,
            status: self.update_status.clone(),
            busy: self.update_busy,
            listed: update::listed(&self.releases, self.settings.update_channel),
            kept: update::kept(),
        };
        self.tray.show_updates(&view);
    }

    /// Lists the releases, in the background.
    fn check_updates(&mut self) {
        if update::CURRENT.is_none() || self.update_busy {
            return;
        }
        self.update_busy = true;
        self.update_status = "Checking…".to_owned();
        self.show_updates();
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("update check".into()).spawn(move || {
            let _ = proxy.send_event(UserEvent::UpdatesChecked(update::fetch()));
        });
        if let Err(e) = spawned {
            self.updates_checked(Err(e.to_string()));
        }
    }

    fn updates_checked(&mut self, result: Result<Vec<Release>, String>) {
        self.update_busy = false;
        match result {
            Ok(releases) => {
                log::line(&format!("update check: {} releases", releases.len()));
                self.releases = releases;
                self.update_status = format!("Checked at {}", log::local_time().clock());
            }
            Err(e) => {
                log::line(&format!("update check: {e}"));
                self.update_status = format!("Check failed: {e}");
            }
        }
        self.show_updates();
        let newest = update::listed(&self.releases, self.settings.update_channel).into_iter().next();
        if let (Some(tag), Some(current)) = (newest, update::CURRENT)
            && update::newer(&tag, current)
            && self.announced.as_ref() != Some(&tag)
        {
            self.notify(&format!("tinydictate {tag} is out: Updates → {tag} installs it."));
            self.announced = Some(tag);
        }
    }

    /// Installs `tag`, newer or older, once confirmed, and restarts into it; not while recording.
    fn install(&mut self, tag: String) {
        if self.session.is_some() {
            return self.notify("Stop the recording first, then install.");
        }
        let back = update::CURRENT.is_some_and(|c| update::newer(c, &tag));
        let detail = if back {
            "tinydictate restarts in the earlier version. Automatic update checks are turned off, so it isn't \
             updated again unasked."
        } else {
            "tinydictate restarts in the new version."
        };
        let verb = if back { "Go back" } else { "Update" };
        if !platform::ask(&format!("{verb} to {tag}?"), detail, &format!("{verb} and restart"), "Cancel") {
            return;
        }
        self.update_busy = true;
        self.installing = true;
        self.show_updates();
        let proxy = self.proxy.clone();
        let spawned = std::thread::Builder::new().name("update".into()).spawn(move || {
            let p = proxy.clone();
            let result = update::install(&tag, &move |step| {
                let _ = p.send_event(UserEvent::UpdateStep(step));
            });
            let _ = proxy.send_event(UserEvent::Installed { tag, result });
        });
        if let Err(e) = spawned {
            self.update_busy = false;
            self.installing = false;
            self.notify(&format!("Can't install: {e}"));
        }
    }

    /// Runs the final pass of the meetings whose transcript is still live: the app quit or crashed while recording or
    /// before the pass ended.
    fn recover_meetings(&mut self) {
        let unfinished = [format!("- Transcript: {LIVE}"), format!("- Transcript: {REDOING}")];
        for m in files::meetings_marked(&unfinished) {
            if let Ok(text) = std::fs::read_to_string(&m.transcript) {
                log::line(&format!("{}: running its final pass again", m.dir.display()));
                let header = Header::read(&m, &text);
                self.final_pass(m, header, Vec::new());
            }
        }
    }

    fn handle(&mut self, event: UserEvent, control_flow: &mut ControlFlow) {
        match event {
            UserEvent::HotKey(e) if e.state == HotKeyState::Pressed => {
                if e.id == self.shortcut(Kind::Dictation).hotkey().id() {
                    self.toggle(Kind::Dictation);
                } else if e.id == self.shortcut(Kind::Meeting).hotkey().id() {
                    self.toggle(Kind::Meeting);
                } else if e.id == self.cancel_key.id() {
                    self.cancel();
                } else if e.id == self.submit_key.id()
                    && let Some(s) = self.session.as_mut().filter(|s| s.kind == Kind::Dictation && !s.stopping)
                {
                    s.submit = true;
                    self.stop();
                }
            }
            UserEvent::HotKey(_) => {}
            UserEvent::Menu(e) => match self.tray.action(&e.id) {
                Some(Action::Dictation) => self.toggle(Kind::Dictation),
                Some(Action::Meeting) => self.toggle(Kind::Meeting),
                Some(Action::Panel(panel)) => {
                    self.settings.panel = panel;
                    self.save_settings();
                    self.tray.set_panel(panel);
                    self.overlay.set_compact(panel == Panel::Compact);
                    if self.session.is_some() {
                        self.overlay.hide();
                        self.show_live();
                    }
                }
                Some(Action::AskToStop) => {
                    self.settings.ask_to_stop_when_quiet = !self.settings.ask_to_stop_when_quiet;
                    self.save_settings();
                    self.tray.set_ask_to_stop(self.settings.ask_to_stop_when_quiet);
                }
                Some(Action::OpenAtLogin) => {
                    if let Err(e) = platform::set_open_at_login(!platform::opens_at_login()) {
                        log::line(&format!("open at login: {e}"));
                        self.notify(&format!("Can't change Open at login: {e}"));
                    }
                    self.tray.set_open_at_login(platform::opens_at_login());
                }
                Some(Action::Shortcut(kind, i)) => self.set_shortcut(kind, shortcuts::options(kind)[i]),
                Some(Action::Microphone(name)) => {
                    self.settings.microphone = name;
                    self.save_settings();
                    self.show_microphones();
                    if self.session.is_some() {
                        self.notify("The new microphone is used from the next recording.");
                    }
                }
                Some(Action::RequestAccess) => paste::ask_again(),
                Some(Action::CheckUpdates) => self.check_updates(),
                Some(Action::AutoUpdates) => {
                    self.settings.check_updates = !self.settings.check_updates;
                    self.save_settings();
                    self.show_updates();
                }
                Some(Action::Channel(channel)) => {
                    self.settings.update_channel = channel;
                    self.save_settings();
                    self.show_updates();
                }
                Some(Action::Install(tag)) => self.install(tag),
                Some(Action::RetryModel) => {
                    if matches!(self.model, Model::Failed(_)) {
                        self.prepare_model();
                    }
                }
                Some(Action::Language(i)) => {
                    self.settings.language = settings::codes(i);
                    self.save_settings();
                    self.tray.set_language(i);
                }
                Some(Action::Recent(i)) => paste::copy(&self.recent[i].text),
                Some(Action::RecentMeeting(path)) => platform::open(&path),
                Some(Action::ShowDictations) => show_folder(&files::dictations()),
                Some(Action::ShowMeetings) => show_folder(&files::meetings()),
                Some(Action::Help) => platform::open(help_url()),
                Some(Action::Quit) => *control_flow = ControlFlow::Exit,
                None => {}
            },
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
            UserEvent::DeviceDead { session, track, opened } => {
                let current = self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.number == session && !s.stopping && s.tracks[track].opened == opened);
                if current {
                    log::line(&format!("track {track}: input went dead, reopening"));
                    self.reopen(track, 1);
                }
            }
            UserEvent::AudioStarted { session, track } => {
                if let Some(s) = self.session.as_mut().filter(|s| s.number == session) {
                    s.tracks[track].hearing = true;
                    self.show_live();
                }
            }
            UserEvent::Submit => paste::press_return(),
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
            UserEvent::FinalProgress(percent) => self.transcribed_percent = percent,
            UserEvent::MeetingDone(result) => {
                self.transcribing -= 1;
                if self.transcribing == 0 {
                    self.tray.set_transcribing(false);
                }
                self.tray.show_meetings(&files::recent_meetings(RECENT_MEETINGS));
                match result {
                    Ok(dir) => {
                        log::line(&format!("meeting transcript ready: {}", dir.display()));
                        self.notify("Meeting transcript ready.");
                    }
                    Err(e) => self.notify(&format!("Meeting transcript: {e}. The live transcript is kept.")),
                }
            }
            UserEvent::RestoreClipboard => {
                if let Some(before) = self.clipboard.take() {
                    paste::restore(before);
                }
            }
            UserEvent::Tick => {
                self.paste_allowed = paste::allowed(false);
                self.tray.set_access(self.paste_allowed);
                self.ticks += 1;
                if self.ticks.is_multiple_of(MICROPHONES_EVERY) {
                    let found = audio::microphones();
                    if found != self.microphones {
                        self.microphones = found;
                        self.show_microphones();
                    }
                }
            }
            UserEvent::Model(model) => self.set_model(model),
            UserEvent::UpdatesChecked(result) => self.updates_checked(result),
            UserEvent::UpdateStep(step) => {
                self.update_status = step;
                self.show_updates();
            }
            UserEvent::Installed { tag, result } => match result {
                Ok(bundle) => {
                    // Going back turns automatic checks off, so the version left isn't offered again unasked.
                    if update::CURRENT.is_some_and(|c| update::newer(c, &tag)) {
                        self.settings.check_updates = false;
                        self.save_settings();
                    }
                    platform::app::relaunch(&bundle);
                    *control_flow = ControlFlow::Exit;
                }
                Err(e) => {
                    log::line(&format!("installing {tag}: {e}"));
                    self.update_busy = false;
                    self.installing = false;
                    self.update_status = format!("Installing {tag} failed: {e}");
                    self.show_updates();
                    self.notify(&self.update_status.clone());
                }
            },
            UserEvent::UpdateTick => {
                if self.settings.check_updates {
                    self.check_updates();
                }
                self.after(UPDATE_CHECK_EVERY, UserEvent::UpdateTick);
            }
            UserEvent::MicCheck(number) => {
                if self.session.as_ref().is_some_and(|s| s.number == number && !s.stopping && !s.tracks[0].hearing) {
                    self.notify(&format!("No sound from the microphone. {}", platform::MIC_SILENT_HINT));
                }
            }
            // What the panel showed before the message comes back: the live text, the warning, or nothing.
            UserEvent::HideNotice(number) => {
                if number == self.notice_number {
                    self.notice_showing = false;
                    self.overlay.hide();
                    self.show_live();
                }
            }
        }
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
                self.notify(msg);
            }
            Some(_) => {} // already stopping
        }
    }

    fn start(&mut self, kind: Kind) {
        if self.installing {
            return self.notify("An update is being installed: tinydictate restarts in a moment.");
        }
        let models = match &self.model {
            Model::Ready(m) => m.clone(),
            Model::Downloading(_) | Model::Loading => {
                let msg = format!("{}: recording can start once it is ready.", self.model.status());
                return self.notify(&msg);
            }
            Model::Failed(_) => {
                let msg = format!("{}. Settings → Model tries again.", self.model.status());
                return self.notify(&msg);
            }
        };
        let name = log::local_time().file_name();
        let (text_path, meeting, tracks) = match kind {
            Kind::Dictation => match files::new_dictation(&name) {
                Ok(d) => (d.text, None, vec![(SPEAKERS[0], Source::Microphone, d.wav)]),
                Err(e) => return self.notify(&format!("Can't save the dictation: {e}")),
            },
            Kind::Meeting => match files::new_meeting(&name) {
                Ok(m) => {
                    let [me, them] = m.wavs.clone();
                    let tracks = vec![(SPEAKERS[0], Source::Microphone, me), (SPEAKERS[1], Source::System, them)];
                    (m.transcript.clone(), Some(m), tracks)
                }
                Err(e) => return self.notify(&format!("Can't save the meeting: {e}")),
            },
        };
        self.sessions += 1;
        let number = self.sessions;
        let langs = LANGUAGES[self.settings.language_index()].1;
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
                let (wav, wav_thread) = wav::spawn(wav_path, move |error| {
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
                    text: Transcript::default(),
                    done: false,
                    hearing: false,
                }
            })
            .collect::<Vec<_>>();
        let count = tracks.len();
        self.session = Some(Session {
            number,
            kind,
            name,
            started,
            langs,
            text_path,
            meeting,
            tracks,
            stopping: false,
            submit: false,
            unsaved: None,
            last_speech: started,
            ask_after: started,
            warned_them_silent: false,
        });
        // A meeting's transcript is there from the start: if the app dies before a word is final, the next start still
        // finds the meeting and transcribes its audio.
        if let Some(s) = self.session.as_ref().filter(|s| s.kind == Kind::Meeting)
            && let Err(e) = files::write_text(&s.text_path, &s.header().markdown(LIVE, ""))
        {
            log::line(&format!("saving the transcript: {e}"));
        }
        // What the computer plays opens first: opening the microphone of a Bluetooth headset switches it to its call
        // mode, and while its output settles into it, the output can't be tapped.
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
                for key in [self.cancel_key, self.submit_key] {
                    if let Err(e) = self.hotkeys.register(key) {
                        log::line(&format!("Esc/Return hotkey: {e}"));
                    }
                }
            }
            Kind::Meeting => self.after(CHECK_EVERY, UserEvent::QuietCheck(number)),
        }
        self.after(MIC_SILENT_FOR, UserEvent::MicCheck(number));
        self.show_live();
        self.tray.set_running(Some(kind));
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
            self.settings.microphone.as_deref(),
            opened > 1,
            track.timeline.clone(),
            move |pcm| {
                let _ = wav.send(Wav::Audio(pcm.clone()));
                let _ = recognizer.send(Command::Audio(pcm));
            },
            {
                let proxy = proxy.clone();
                move || {
                    let _ = proxy.send_event(UserEvent::AudioStarted { session: number, track: i });
                }
            },
            move || {
                let _ = proxy.send_event(UserEvent::DeviceDead { session: number, track: i, opened });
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
                self.notify(&format!("Lost the \"{speaker}\" track: {e}. Recording goes on with the other."))
            }
        }
    }

    fn recognized(&mut self, i: usize, update: Update) {
        let Some(session) = self.session.as_mut() else { return };
        match update {
            Update::Events(events) => {
                let applied = session.tracks[i].text.apply(events);
                if applied.speech {
                    session.last_speech = Instant::now();
                }
                // The text is saved as words become final (each save is flushed to disk, too slow for every guess).
                let saved = match session.kind {
                    _ if !applied.final_changed => Ok(()),
                    Kind::Dictation => files::write_text(&session.text_path, &session.tracks[0].text.text()),
                    Kind::Meeting => {
                        files::write_text(&session.text_path, &session.header().markdown(LIVE, &session.merged(false)))
                    }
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
                log::line(&format!("track {i}: recognition failed"));
                match session.kind {
                    // A dictation without recognition has nothing to paste: it stops.
                    Kind::Dictation if !session.stopping => {
                        self.stop();
                        self.notify("Recognition broke down. The audio and the text so far are saved.");
                    }
                    // A meeting's audio is what matters, and its text is redone at the end: it goes on recording.
                    Kind::Meeting if !session.stopping => {
                        self.notify("Live recognition broke down; the recording goes on.")
                    }
                    _ => {}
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

    /// Drops the running session: no paste; what was said so far stays saved (and a dictation's, in the menu). How
    /// Esc drops a dictation, how a session that can't start is undone, and how quitting ends one.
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

    /// Ends a session: completes its files, or removes them if it was a mis-pressed key. A finished dictation's text
    /// is pasted; a meeting's transcript is redone with full context (a dropped one's at the next start).
    fn close(&mut self, mut session: Session, finished: bool) {
        for track in &mut session.tracks {
            track.stream = None;
        }
        let _ = self.hotkeys.unregister_all(&[self.cancel_key, self.submit_key]);
        self.overlay.hide();
        self.tray.set_running(None);
        if session.heard_nothing() && session.started.elapsed() < TOO_SHORT {
            for track in &session.tracks {
                let _ = track.wav.send(Wav::Discard);
            }
            let _ = std::fs::remove_file(&session.text_path);
            if let Some(m) = &session.meeting {
                let writers: Vec<_> = session.tracks.iter_mut().filter_map(|t| t.wav_thread.take()).collect();
                let dir = m.dir.clone();
                let removal = std::thread::Builder::new().name("meeting removal".into()).spawn(move || {
                    for w in writers {
                        let _ = w.join();
                    }
                    let _ = std::fs::remove_dir_all(dir);
                });
                if let Err(e) = removal {
                    log::line(&format!("removing {}: {e}", m.dir.display()));
                }
            }
            return;
        }
        for track in &session.tracks {
            let _ = track.wav.send(Wav::Finish);
        }
        match session.kind {
            Kind::Dictation => {
                let track = &session.tracks[0];
                let text = if finished { track.text.text() } else { track.text.so_far().trim().to_owned() };
                if let Err(e) = files::write_text(&session.text_path, &text) {
                    log::line(&format!("saving the text: {e}"));
                }
                log::line(&format!("dictation: {} chars", text.chars().count()));
                if !text.is_empty() {
                    let when = files::when(&session.name).unwrap_or_default();
                    self.recent.insert(0, Saved { when, text: text.clone() });
                    self.recent.truncate(RECENT);
                    self.tray.show_recent(&self.recent);
                    if finished && self.paste(&text) && session.submit {
                        self.after(SUBMIT_AFTER, UserEvent::Submit);
                    }
                }
            }
            Kind::Meeting => {
                let header = session.header();
                if let Err(e) = files::write_text(&session.text_path, &header.markdown(REDOING, &session.merged(false)))
                {
                    log::line(&format!("saving the transcript: {e}"));
                }
                log::line(&format!("meeting saved: {}", session.name));
                if let (true, Some(m)) = (finished, session.meeting.take()) {
                    self.notify("Meeting saved. Transcribing it again with full context…");
                    let writers = session.tracks.iter_mut().filter_map(|t| t.wav_thread.take()).collect();
                    self.final_pass(m, header, writers);
                }
            }
        }
    }

    /// Recognizes a meeting's tracks again, whole, in the background, once `writers` have completed them.
    fn final_pass(&mut self, files: files::Meeting, header: Header, writers: Vec<JoinHandle<()>>) {
        let Model::Ready(models) = &self.model else { return };
        let models = models.clone();
        self.transcribing += 1;
        self.transcribed_percent = 0;
        self.tray.set_transcribing(true);
        let p = self.proxy.clone();
        let progress = move |percent| {
            let _ = p.send_event(UserEvent::FinalProgress(percent));
        };
        let p = self.proxy.clone();
        let done = move |result| {
            let _ = p.send_event(UserEvent::MeetingDone(result));
        };
        meeting::final_pass(files, header, models, writers, progress, done);
    }

    /// While a meeting is recorded: if nobody has said a word for a while, asks whether it has ended.
    fn quiet_check(&mut self, number: u64) {
        let running = |s: &Session| s.number == number && !s.stopping;
        let Some(session) = self.session.as_ref().filter(|s| running(s)) else { return };
        let quiet = session.last_speech.elapsed();
        // A tap that isn't allowed gives silence, not an error: if I have spoken and the computer has played nothing,
        // the panel says so.
        let them_silent = session.kind == Kind::Meeting
            && !session.warned_them_silent
            && session.started.elapsed() >= THEM_SILENT_FOR
            && !session.tracks[0].text.text().is_empty()
            && !session.tracks[1].hearing;
        if them_silent {
            self.notify(&format!("Nothing heard from what the computer plays. {}", platform::SYSTEM_SILENT_HINT));
            if let Some(s) = self.session.as_mut() {
                s.warned_them_silent = true;
            }
        }
        let Some(session) = self.session.as_ref().filter(|s| running(s)) else { return };
        if self.settings.ask_to_stop_when_quiet && quiet >= QUIET_FOR && Instant::now() >= session.ask_after {
            // A modal dialog: the app's events wait until it is answered; recording and saving go on meanwhile.
            let stop = platform::ask(
                "Has the meeting ended?",
                &format!(
                    "Nobody has said anything for {} minutes, and the meeting is still being recorded.",
                    quiet.as_secs() / 60
                ),
                "Stop recording",
                "Keep recording",
            );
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

    /// Before quitting: ends a running session (a meeting's final pass runs at the next start), gives the clipboard
    /// back and lets the audio reach the disk.
    fn quit(&mut self) {
        let writers: Vec<JoinHandle<()>> = self
            .session
            .as_mut()
            .map(|s| s.tracks.iter_mut().filter_map(|t| t.wav_thread.take()).collect())
            .unwrap_or_default();
        self.cancel();
        if let Some(before) = self.clipboard.take() {
            paste::restore(before);
        }
        for w in writers {
            let _ = w.join();
        }
    }

    /// Pastes the text into the focused app, or, without Accessibility access, leaves it on the clipboard; returns
    /// whether it was pasted.
    fn paste(&mut self, text: &str) -> bool {
        if !paste::allowed(false) {
            paste::copy(text);
            self.notify(
                "No Accessibility access: the text is on the clipboard, paste it with ⌘V. \
                 To allow pasting: Settings → Accessibility → Request…",
            );
            return false;
        }
        let Some(before) = paste::paste(text) else {
            self.notify("Couldn't paste: another app held the clipboard. The text is in Recent dictations.");
            return false;
        };
        self.clipboard = Some(before);
        self.after(RESTORE_AFTER, UserEvent::RestoreClipboard);
        true
    }

    /// Shows the running session's text in the panel if the settings say so; or, if its audio isn't being saved, that
    /// warning, whatever they say. A message on the panel stays until its time is up.
    fn show_live(&self) {
        let Some(session) = self.session.as_ref().filter(|_| !self.notice_showing) else { return };
        if let Some(e) = &session.unsaved {
            return self.overlay.message(&format!("⚠️ Not saved to disk: {e}"));
        }
        if self.settings.panel == Panel::Off {
            return;
        }
        let text = match session.kind {
            Kind::Dictation => session.tracks[0].text.so_far(),
            Kind::Meeting => session.merged(true),
        };
        // Until words come: whether the microphone is up yet.
        let text = match text.trim() {
            "" if session.tracks[0].hearing => "Listening…".to_owned(),
            "" => "Opening the microphone…".to_owned(),
            _ => text,
        };
        self.overlay.show(&text);
    }

    /// Shows a message for a few seconds, also when the live text is off; then what was there before comes back.
    fn notify(&mut self, msg: &str) {
        self.overlay.message(msg);
        self.notice_showing = true;
        self.notice_number += 1;
        self.after(NOTICE_FOR, UserEvent::HideNotice(self.notice_number));
    }

    /// The hotkey of a kind of recording, as the settings say.
    fn shortcut(&self, kind: Kind) -> Shortcut {
        match kind {
            Kind::Dictation => shortcuts::find(kind, &self.settings.dictation_shortcut),
            Kind::Meeting => shortcuts::find(kind, &self.settings.meeting_shortcut),
        }
    }

    /// Makes `shortcut` start and stop the recordings of `kind`; if it can't be had, the one in use stays.
    fn set_shortcut(&mut self, kind: Kind, shortcut: Shortcut) {
        let old = self.shortcut(kind);
        if shortcut != old {
            let _ = self.hotkeys.unregister(old.hotkey());
            match self.hotkeys.register(shortcut.hotkey()) {
                Ok(()) => {
                    let id = shortcut.id.to_owned();
                    match kind {
                        Kind::Dictation => self.settings.dictation_shortcut = id,
                        Kind::Meeting => self.settings.meeting_shortcut = id,
                    }
                    self.save_settings();
                }
                Err(e) => {
                    log::line(&format!("hotkey {}: {e}", shortcut.title));
                    let _ = self.hotkeys.register(old.hotkey());
                    self.notify(&format!("{} can't be used: {e}", shortcut.title));
                }
            }
        }
        self.tray.set_shortcut(kind, self.shortcut(kind));
    }

    /// At the first start, once the model is ready: the shortcuts, and where the guide is. Shown once.
    fn welcome(&mut self) {
        if self.settings.welcomed {
            return;
        }
        let msg = format!(
            "Ready. {} starts and stops a dictation, {} a meeting. How to use… is in the menu.",
            self.shortcut(Kind::Dictation).title,
            self.shortcut(Kind::Meeting).title
        );
        self.notify(&msg);
        self.settings.welcomed = true;
        self.save_settings();
    }

    /// Lists the microphones last found in the menu, the chosen one checked.
    fn show_microphones(&mut self) {
        let (names, default) = &self.microphones;
        self.tray.show_microphones(names, default.as_deref(), self.settings.microphone.as_deref());
    }

    /// The menu's first line: what the app is doing.
    fn show_status(&mut self) {
        let status = if let Some(s) = &self.session {
            let what = if s.kind == Kind::Dictation { "dictation" } else { "meeting" };
            format!("Recording {what} · {}", transcript::clock(s.started.elapsed().as_secs()))
        } else if self.transcribing > 0 {
            format!("Transcribing the meeting · {}%", self.transcribed_percent)
        } else {
            match &self.model {
                Model::Downloading(_) | Model::Loading => self.model.status(),
                Model::Failed(_) => "The model failed — Settings → Model".to_owned(),
                Model::Ready(_) if platform::PASTE_PERMISSION && !self.paste_allowed => {
                    "Paste not allowed — Settings → Accessibility".to_owned()
                }
                Model::Ready(_) => "Ready".to_owned(),
            }
        };
        if status != self.status {
            self.tray.set_status(&status);
            self.status = status;
        }
    }

    fn save_settings(&self) {
        if let Err(e) = self.settings.save() {
            log::line(&format!("settings: {e}"));
        }
    }

    /// Sends the event to the app after a while.
    fn after(&self, delay: Duration, event: UserEvent) {
        let proxy = self.proxy.clone();
        let timer = std::thread::Builder::new().name("timer".into()).spawn(move || {
            std::thread::sleep(delay);
            let _ = proxy.send_event(event);
        });
        if let Err(e) = timer {
            log::line(&format!("timer: {e}"));
        }
    }
}

/// The guide: the README's How to use, as of the version running (a development build: the latest).
fn help_url() -> String {
    format!("https://github.com/askolesov/tinydictate/blob/{}/README.md#how-to-use", update::CURRENT.unwrap_or("main"))
}

/// Opens one of the app's folders, made first if nothing was saved there yet.
fn show_folder(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    platform::open(dir);
}
