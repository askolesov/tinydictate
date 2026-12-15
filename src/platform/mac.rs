//! macOS: AppKit's panel and alert, the pasteboard and Quartz key events, Accessibility, and the app bundle.

use std::path::PathBuf;
use std::process::Command;

use global_hotkey::hotkey::{Code, Modifiers};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSColor, NSFont, NSLineBreakMode, NSPanel, NSScreen, NSTextField,
    NSTitlePosition, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use tao::event_loop::EventLoop;
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};

use crate::log::LocalTime;
use crate::overlay::{BOTTOM, Look};
use crate::shortcuts::Shortcut;

/// The hotkeys a dictation and a meeting can have, the defaults first (see `shortcuts`). Left out: ⌘⇧S and ⌘⇧R, which
/// would take Save As and Reload from other apps.
pub const DICTATION_SHORTCUTS: [Shortcut; 5] = [
    shortcut("cmd+shift+d", Modifiers::META.union(Modifiers::SHIFT), Code::KeyD, "⌘⇧D"),
    shortcut("ctrl+alt+d", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyD, "⌃⌥D"),
    shortcut("alt+space", Modifiers::ALT, Code::Space, "⌥Space"),
    shortcut("ctrl+alt+space", Modifiers::CONTROL.union(Modifiers::ALT), Code::Space, "⌃⌥Space"),
    shortcut("ctrl+alt+e", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyE, "⌃⌥E"),
];
pub const MEETING_SHORTCUTS: [Shortcut; 5] = [
    shortcut("cmd+shift+m", Modifiers::META.union(Modifiers::SHIFT), Code::KeyM, "⌘⇧M"),
    shortcut("ctrl+alt+m", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyM, "⌃⌥M"),
    shortcut("ctrl+alt+r", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyR, "⌃⌥R"),
    shortcut("ctrl+alt+cmd+m", Modifiers::CONTROL.union(Modifiers::ALT).union(Modifiers::META), Code::KeyM, "⌃⌥⌘M"),
    shortcut("ctrl+alt+x", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyX, "⌃⌥X"),
];

const fn shortcut(id: &'static str, modifiers: Modifiers, code: Code, title: &'static str) -> Shortcut {
    Shortcut { id, modifiers, code, title }
}
/// Pasting needs a permission the person gives (Accessibility), which the menu shows.
pub const PASTE_PERMISSION: bool = true;
/// The idle menu bar icon's color: black, for the menu bar to tint (a template image).
pub const IDLE_ICON: [u8; 4] = [0, 0, 0, 255];
/// What the panel says when the microphone gives no sound, or what the Mac plays gives none in a meeting: in both,
/// the likely cause is a permission not given.
pub const MIC_SILENT_HINT: &str = "If tinydictate may not use it: System Settings → Privacy & Security → Microphone.";
pub const SYSTEM_SILENT_HINT: &str = "If the others are speaking, allow tinydictate in System Settings → Privacy & \
                                      Security → Screen & System Audio Recording.";
/// curl, which comes with the system and uses its certificates and proxy settings.
pub fn curl() -> Command {
    Command::new("/usr/bin/curl")
}

pub fn set_idle_icon(tray: &tray_icon::TrayIcon, icon: tray_icon::Icon) {
    let _ = tray.set_icon_templated(Some(icon));
}

/// Waits until process `pid` has exited, for at most `limit`.
pub fn wait_for_exit(pid: u32, limit: std::time::Duration) {
    let until = std::time::Instant::now() + limit;
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(pid as libc::pid_t, 0) } == 0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Whether no other copy of the app runs: taken as yes, as LaunchServices opens an app once; the copy an update
/// starts (`open -n`) waits for the old one to quit first, and `cargo run` beside an installed copy is a developer's
/// own doing.
pub fn first_instance() -> bool {
    true
}

/// A menu bar app: no Dock icon, no menu bar of its own.
pub fn prepare<T>(event_loop: &mut EventLoop<T>) {
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
}

/// The person's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).expect("HOME is set")
}

pub fn log_path() -> PathBuf {
    home().join("Library/Logs/tinydictate.log")
}

pub fn local_time() -> LocalTime {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    // SAFETY: localtime_r only reads `secs` and writes the struct we pass.
    let t = unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut t);
        t
    };
    LocalTime {
        year: t.tm_year + 1900,
        month: t.tm_mon as u32 + 1,
        day: t.tm_mday as u32,
        hour: t.tm_hour as u32,
        minute: t.tm_min as u32,
        second: t.tm_sec as u32,
        ms: now.subsec_millis(),
    }
}

/// The number of performance cores (tinyasr runs best on the fastest cluster alone).
pub fn performance_cores() -> usize {
    let out = Command::new("sysctl").args(["-n", "hw.perflevel0.physicalcpu"]).output();
    out.ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.trim().parse().ok()).unwrap_or(4)
}

/// Opens a file in its app, a folder in Finder, or a web address in the browser.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    // `open` returns at once; waiting for it leaves no zombie process behind.
    let _ = Command::new("open").arg(target).status();
}

/// The launch agent that opens the app at login: its being there is the setting.
fn login_agent() -> PathBuf {
    home().join("Library/LaunchAgents/com.askolesov.tinydictate.plist")
}

pub fn opens_at_login() -> bool {
    login_agent().is_file()
}

/// Makes the app open at login, or not, through a launch agent that opens the app where it is now.
pub fn set_open_at_login(on: bool) -> Result<(), String> {
    if !on {
        return std::fs::remove_file(login_agent()).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e.to_string()),
        });
    }
    let app = app::running()?;
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>com.askolesov.tinydictate</string>\n\
         <key>ProgramArguments</key><array><string>/usr/bin/open</string><string>{}</string></array>\n\
         <key>RunAtLoad</key><true/>\n\
         </dict></plist>\n",
        app.display().to_string().replace('&', "&amp;").replace('<', "&lt;")
    );
    if let Some(dir) = login_agent().parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::files::write_text(&login_agent(), &plist).map_err(|e| e.to_string())
}

/// The panel: a borderless, non-activating `NSPanel` above other windows, on every Space, that mouse clicks go
/// through.
pub struct Panel {
    panel: Retained<NSPanel>,
    background: Retained<NSBox>,
    label: Retained<NSTextField>,
    mtm: MainThreadMarker,
}

impl Panel {
    pub fn new() -> Panel {
        let mtm = MainThreadMarker::new().expect("on the main thread");
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(640.0, 60.0));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: the panel is kept by `Panel` for as long as it is used, so AppKit must not release it on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setLevel(25); // NSStatusWindowLevel: above ordinary windows
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setIgnoresMouseEvents(true);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary,
        );

        let background = NSBox::initWithFrame(mtm.alloc(), frame);
        background.setBoxType(NSBoxType::Custom);
        background.setTitlePosition(NSTitlePosition::NoTitle);
        background.setBorderWidth(0.0);
        background.setFillColor(&NSColor::colorWithWhite_alpha(0.08, 0.88));
        background.setContentViewMargins(NSSize::new(0.0, 0.0));

        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        label.setTextColor(Some(&NSColor::whiteColor()));

        background.addSubview(&label);
        panel.setContentView(Some(&background));
        Panel { panel, background, label, mtm }
    }

    /// Shows `text` in `look` at the bottom of the screen, sized to it: wrapped, or on one line whose start is cut; at
    /// most `max_height` high, keeping the last lines.
    pub fn show(&self, text: &str, look: &Look, one_line: bool, max_height: f64) {
        self.background.setCornerRadius(look.corner_radius);
        self.label.setFont(Some(&NSFont::systemFontOfSize(look.font_size)));
        self.label.setPreferredMaxLayoutWidth(look.width - 2.0 * look.padding);
        if one_line {
            self.label.setMaximumNumberOfLines(1);
            self.label.setLineBreakMode(NSLineBreakMode::ByTruncatingHead);
        } else {
            self.label.setMaximumNumberOfLines(0);
            self.label.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        }
        self.label.setStringValue(&NSString::from_str(text));
        let fit = self.label.fittingSize();
        let inner = fit.height.min(max_height - 2.0 * look.padding);
        let size = NSSize::new(look.width, inner + 2.0 * look.padding);
        // Pinned to the bottom (the y axis goes up): when the text is taller than the panel, its first lines are the
        // ones cut, and the latest stay in view.
        self.label.setFrame(NSRect::new(
            NSPoint::new(look.padding, look.padding),
            NSSize::new(look.width - 2.0 * look.padding, fit.height),
        ));
        let screen = NSScreen::mainScreen(self.mtm).map(|s| s.visibleFrame());
        let origin = match screen {
            Some(s) => NSPoint::new(s.origin.x + (s.size.width - look.width) / 2.0, s.origin.y + BOTTOM),
            None => NSPoint::new(0.0, BOTTOM),
        };
        self.panel.setFrame_display(NSRect::new(origin, size), true);
        self.panel.orderFrontRegardless();
    }

    pub fn hide(&self) {
        self.panel.orderOut(None);
    }
}

/// Asks a yes/no question in a dialog, brought to the front; returns whether the first button (`yes`) was chosen.
pub fn ask(question: &str, detail: &str, yes: &str, no: &str) -> bool {
    let mtm = MainThreadMarker::new().expect("on the main thread");
    let alert = objc2_app_kit::NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(question));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.addButtonWithTitle(&NSString::from_str(yes));
    alert.addButtonWithTitle(&NSString::from_str(no));
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn
}

/// Typing the text into the focused app: through the clipboard and a ⌘V, then the clipboard is given back as it was.
pub mod paste {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{
        NSPasteboard, NSPasteboardItem, NSPasteboardType, NSPasteboardTypeString, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSBundle, NSData, NSString};

    use crate::log;

    /// The key codes of V and Return: key positions, as on a US layout (on Dvorak, the key at V's place types K).
    const KEY_V: u16 = 9;
    const KEY_RETURN: u16 = 36;
    /// Marks the pasted text as passing through, so clipboard managers don't keep it (nspasteboard.org).
    const TRANSIENT_TYPE: &str = "org.nspasteboard.TransientType";

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        /// Returns a C `Boolean`: 0 or 1.
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
    }

    /// Whether the app may press keys in other apps (Accessibility); with `ask`, macOS asks the person to allow it if
    /// not.
    pub fn allowed(ask: bool) -> bool {
        // SAFETY: a constant CFString exported by ApplicationServices, valid for the life of the process.
        let key = unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt) };
        let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::from(ask))]);
        // SAFETY: a valid CFDictionary, alive for the call.
        unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) != 0 }
    }

    /// Asks for Accessibility access again from scratch: the app's entry in System Settings is removed first. An entry
    /// left by an earlier build looks allowed but is not this build's (each build is signed anew), and switching it off
    /// and on doesn't help; only removing it does.
    pub fn ask_again() {
        // Run from the repo, the app has no bundle identifier and no entry of its own.
        if let Some(id) = NSBundle::mainBundle().bundleIdentifier() {
            match std::process::Command::new("tccutil").args(["reset", "Accessibility", &id.to_string()]).output() {
                Ok(out) if out.status.success() => {}
                Ok(out) => log::line(&format!("tccutil: {}", String::from_utf8_lossy(&out.stderr).trim())),
                Err(e) => log::line(&format!("tccutil: {e}")),
            }
        }
        allowed(true);
    }

    /// What the clipboard held before a paste, every item in every type, and the clipboard's count of changes once the
    /// pasted text was on it: a different count later means someone copied since, and their copy wins.
    pub struct Before {
        items: Vec<Vec<(Retained<NSPasteboardType>, Retained<NSData>)>>,
        change: isize,
    }

    /// Puts `text` on the clipboard, to stay.
    pub fn copy(text: &str) {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        // SAFETY: a constant NSString exported by AppKit.
        board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    }

    /// Pastes `text` into the focused app; returns what the clipboard held, to be put back once the paste is done
    /// (always: the pasteboard is never held by another app).
    pub fn paste(text: &str) -> Option<Before> {
        let board = NSPasteboard::generalPasteboard();
        let items = board
            .pasteboardItems()
            .map(|items| {
                items
                    .iter()
                    .map(|item| item.types().iter().filter_map(|t| Some((t.clone(), item.dataForType(&t)?))).collect())
                    .collect()
            })
            .unwrap_or_default();
        copy(text);
        board.setData_forType(Some(&NSData::new()), &NSString::from_str(TRANSIENT_TYPE));
        let change = board.changeCount();
        press_command_v();
        Some(Before { items, change })
    }

    /// Puts back what the clipboard held before a paste, unless someone copied something since.
    pub fn restore(before: Before) {
        let board = NSPasteboard::generalPasteboard();
        if board.changeCount() != before.change {
            return;
        }
        board.clearContents();
        let items: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = before
            .items
            .into_iter()
            .map(|types| {
                let item = NSPasteboardItem::new();
                for (kind, data) in types {
                    item.setData_forType(&data, &kind);
                }
                ProtocolObject::from_retained(item)
            })
            .collect();
        if !items.is_empty() {
            board.writeObjects(&NSArray::from_retained_slice(&items));
        }
    }

    /// Presses Return in the focused app: sends what was pasted.
    pub fn press_return() {
        press(KEY_RETURN, CGEventFlags::CGEventFlagNull);
    }

    fn press_command_v() {
        press(KEY_V, CGEventFlags::CGEventFlagCommand);
    }

    fn press(key: u16, flags: CGEventFlags) {
        let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else { return };
        for down in [true, false] {
            if let Ok(event) = CGEvent::new_keyboard_event(source.clone(), key, down) {
                event.set_flags(flags);
                event.post(CGEventTapLocation::HID);
            }
        }
    }
}

/// The app as updates see it: the zipped `.app` a release carries, and the bundle the running program is in.
pub mod app {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use crate::log;

    /// The release file with this system's app.
    pub const ASSET: &str = "tinydictate-mac.zip";
    /// The app's name in a folder of kept versions.
    pub const NAME: &str = "tinydictate.app";

    /// The app the running program is in.
    pub fn running() -> Result<PathBuf, String> {
        let exe = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| e.to_string())?;
        let path = exe.to_string_lossy();
        if path.contains("/AppTranslocation/") {
            return Err("tinydictate runs from the read-only copy macOS makes of a downloaded app: move it to \
                        Applications, open it from there and try again"
                .to_owned());
        }
        let end = path.find(".app/Contents/MacOS/").ok_or("tinydictate isn't running from an app")?;
        Ok(PathBuf::from(&path[..end + ".app".len()]))
    }

    /// What a release must be: tinydictate, signed by its own certificate (this is its SHA-1). The checksum only
    /// says a download is the file the release lists; this says who made it, so whoever could publish a release
    /// (a stolen GitHub account) still couldn't make the app install theirs without the signing key.
    const SIGNED_BY: &str = "=identifier \"com.askolesov.tinydictate\" and certificate leaf = H\"5b6939fb2312e0e5b3ccbc3706f693523de9a786\"";

    /// The app in the downloaded `asset`, unpacked into `dir`, if it is signed by tinydictate's certificate.
    pub fn unpack(asset: &Path, dir: &Path) -> Result<PathBuf, String> {
        ditto(&["-x", "-k"], asset, dir)?;
        let app = dir.join(NAME);
        let checked = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep", "-R", SIGNED_BY])
            .arg(&app)
            .output()
            .map_err(|e| format!("codesign: {e}"))?;
        if !checked.status.success() {
            log::line(&format!("update signature: {}", String::from_utf8_lossy(&checked.stderr).trim()));
            return Err("this version isn't signed by tinydictate's certificate (versions before 0.5.3 aren't), so \
                        it isn't installed"
                .to_owned());
        }
        Ok(app)
    }

    pub fn copy(from: &Path, to: &Path) -> Result<(), String> {
        ditto(&[], from, to)
    }

    /// Swaps the app `running` for `app`; the running program goes on from the old one, gone once it exits.
    pub fn replace(app: &Path, running: &Path) -> Result<(), String> {
        let staged = running.with_extension("app.new");
        let old = running.with_extension("app.old");
        let _ = fs::remove_dir_all(&staged);
        let _ = fs::remove_dir_all(&old);
        ditto(&[], app, &staged)?;
        if let Err(e) = fs::rename(running, &old) {
            let _ = fs::remove_dir_all(&staged);
            return Err(e.to_string());
        }
        if let Err(e) = fs::rename(&staged, running) {
            let _ = fs::rename(&old, running);
            return Err(e.to_string());
        }
        let _ = fs::remove_dir_all(old);
        Ok(())
    }

    /// Starts `app`, which waits for this process to exit (`--after`). Through `open`: macOS removes every process an
    /// app started when it quits, so a helper of this one couldn't outlive it; an app `open` starts is its own.
    pub fn relaunch(app: &Path) {
        let pid = std::process::id().to_string();
        let opened = Command::new("/usr/bin/open").arg("-n").arg(app).args(["--args", "--after", &pid]).status();
        match opened {
            Ok(s) if s.success() => {}
            Ok(s) => log::line(&format!("relaunch: open: {s}")),
            Err(e) => log::line(&format!("relaunch: {e}")),
        }
    }

    /// What an earlier update left behind: nothing on macOS, where the old app goes as it is replaced.
    pub fn clean_up() {}

    fn ditto(flags: &[&str], from: &Path, to: &Path) -> Result<(), String> {
        let out = Command::new("/usr/bin/ditto").args(flags).arg(from).arg(to).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
    }
}
