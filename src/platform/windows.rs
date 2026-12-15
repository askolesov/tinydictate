//! Windows: a layered Win32 window for the panel, a message box, the clipboard and SendInput, and the app as one
//! portable `.exe`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{null, null_mut};

use global_hotkey::hotkey::{Code, Modifiers};
use tao::event_loop::EventLoop;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DT_CALCRECT, DT_EDITCONTROL, DT_NOPREFIX,
    DT_SINGLELINE, DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC, GetTextExtentPoint32W, HDC, HFONT,
    InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
    UpdateWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CreateMutexW};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HTTRANSPARENT, HWND_TOPMOST, IDOK, LWA_ALPHA, MA_NOACTIVATE, MB_ICONQUESTION,
    MB_OKCANCEL, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW, RegisterClassW, SPI_GETWORKAREA, SW_HIDE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, SystemParametersInfoW, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::log::LocalTime;
use crate::overlay::{BOTTOM, Look};
use crate::shortcuts::Shortcut;

/// The hotkeys a dictation and a meeting can have, the defaults first (see `shortcuts`). Windows has no ⌘, and keeps
/// Win+H for its own voice typing; Ctrl+Shift+M is Teams' mute, offered but not the default.
pub const DICTATION_SHORTCUTS: [Shortcut; 5] = [
    shortcut("ctrl+alt+d", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyD, "Ctrl+Alt+D"),
    shortcut("ctrl+shift+d", Modifiers::CONTROL.union(Modifiers::SHIFT), Code::KeyD, "Ctrl+Shift+D"),
    shortcut("ctrl+alt+space", Modifiers::CONTROL.union(Modifiers::ALT), Code::Space, "Ctrl+Alt+Space"),
    shortcut("ctrl+shift+space", Modifiers::CONTROL.union(Modifiers::SHIFT), Code::Space, "Ctrl+Shift+Space"),
    shortcut("ctrl+alt+s", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyS, "Ctrl+Alt+S"),
];
pub const MEETING_SHORTCUTS: [Shortcut; 5] = [
    shortcut("ctrl+alt+m", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyM, "Ctrl+Alt+M"),
    shortcut("ctrl+alt+r", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyR, "Ctrl+Alt+R"),
    shortcut("ctrl+shift+m", Modifiers::CONTROL.union(Modifiers::SHIFT), Code::KeyM, "Ctrl+Shift+M"),
    shortcut(
        "ctrl+alt+shift+m",
        Modifiers::CONTROL.union(Modifiers::ALT).union(Modifiers::SHIFT),
        Code::KeyM,
        "Ctrl+Alt+Shift+M",
    ),
    shortcut("ctrl+alt+t", Modifiers::CONTROL.union(Modifiers::ALT), Code::KeyT, "Ctrl+Alt+T"),
];

const fn shortcut(id: &'static str, modifiers: Modifiers, code: Code, title: &'static str) -> Shortcut {
    Shortcut { id, modifiers, code, title }
}
/// Pasting needs no permission on Windows.
pub const PASTE_PERMISSION: bool = false;
/// The idle tray icon's color: grey, seen on a light taskbar and on a dark one.
pub const IDLE_ICON: [u8; 4] = [128, 128, 128, 255];
/// What the panel says when the microphone gives no sound, or what the computer plays gives none in a meeting
/// (Windows asks no permission for that: the meeting probably plays elsewhere).
pub const MIC_SILENT_HINT: &str = "If tinydictate may not use it: Windows Settings → Privacy & security → Microphone.";
pub const SYSTEM_SILENT_HINT: &str =
    "If the others are speaking, the meeting may be playing on another device than the default one.";
/// The Windows folder. The system's programs are started from it by their full path: by bare name, Windows would run
/// a program of that name next to the app first (one dropped into Downloads, say).
fn windows_dir() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
}

/// curl, which comes with Windows 10 and later: from System32 by its full path (not whatever curl.exe sits next to the
/// app), and without a console window flashing up.
pub fn curl() -> Command {
    use std::os::windows::process::CommandExt;
    let mut curl = Command::new(windows_dir().join(r"System32\curl.exe"));
    curl.creation_flags(CREATE_NO_WINDOW);
    curl
}

pub fn set_idle_icon(tray: &tray_icon::TrayIcon, icon: tray_icon::Icon) {
    let _ = tray.set_icon(Some(icon));
}

/// Waits until process `pid` has exited, for at most `limit`.
pub fn wait_for_exit(pid: u32, limit: std::time::Duration) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: the handle, if opened, is waited on and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, u32::try_from(limit.as_millis()).unwrap_or(u32::MAX));
            CloseHandle(process);
        }
    }
}

/// Whether no other copy of the app runs (started at login and again by hand, say): a named mutex the first copy
/// holds until it exits.
pub fn first_instance() -> bool {
    let name = wide("Local\\tinydictate");
    // SAFETY: the name outlives the call; the mutex is kept (never closed) for as long as the app runs.
    unsafe {
        CreateMutexW(null(), 0, name.as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Nothing to prepare: a tray app is what tao makes without a window.
pub fn prepare<T>(_event_loop: &mut EventLoop<T>) {}

/// The person's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).expect("USERPROFILE is set")
}

pub fn log_path() -> PathBuf {
    home().join(".tinydictate").join("tinydictate.log")
}

pub fn local_time() -> LocalTime {
    // SAFETY: GetLocalTime only fills in the struct it is given.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    LocalTime {
        year: i32::from(t.wYear),
        month: u32::from(t.wMonth),
        day: u32::from(t.wDay),
        hour: u32::from(t.wHour),
        minute: u32::from(t.wMinute),
        second: u32::from(t.wSecond),
        ms: u32::from(t.wMilliseconds),
    }
}

/// The cores to recognize on: the physical ones, about half the logical ones the system reports.
pub fn performance_cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8))
}

/// Opens a file in its app, a folder in Explorer, or a web address in the browser.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    let _ = Command::new(windows_dir().join("explorer.exe")).arg(target).status();
}

/// The Run entry that starts the app at login: its being there is the setting.
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    Command::new(windows_dir().join(r"System32\reg.exe")).args(args).creation_flags(CREATE_NO_WINDOW).output()
}

pub fn opens_at_login() -> bool {
    reg(&["query", RUN_KEY, "/v", "tinydictate"]).is_ok_and(|o| o.status.success())
}

/// Makes the app start at login, or not, through the current user's Run entry for the program where it is now.
pub fn set_open_at_login(on: bool) -> Result<(), String> {
    let out = if on {
        let exe = app::running()?;
        reg(&["add", RUN_KEY, "/v", "tinydictate", "/t", "REG_SZ", "/d", &format!("\"{}\"", exe.display()), "/f"])
    } else {
        reg(&["delete", RUN_KEY, "/v", "tinydictate", "/f"])
    };
    match out {
        Ok(o) if o.status.success() || !on => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
        Err(e) => Err(e.to_string()),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// What the panel paints, kept where its window procedure finds it.
struct Painted {
    text: Vec<u16>,
    font: HFONT,
    one_line: bool,
    /// The text's area, in pixels from the window's corner; the text is drawn pinned to its bottom.
    area: RECT,
    /// The text's full height when wrapped: taller than the area, its first lines are cut.
    text_height: i32,
}

thread_local! {
    static PAINTED: RefCell<Option<Painted>> = const { RefCell::new(None) };
}

/// The panel: a borderless, topmost, layered window that never takes focus, that clicks go through, and that isn't
/// on the taskbar.
pub struct Panel {
    hwnd: HWND,
}

impl Panel {
    pub fn new() -> Panel {
        let class = wide("tinydictate panel");
        // SAFETY: plain Win32 calls with valid arguments; the class name outlives the calls that read it.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(panel_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                640,
                60,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            SetLayeredWindowAttributes(hwnd, 0, 225, LWA_ALPHA);
            hwnd
        };
        Panel { hwnd }
    }

    /// Shows `text` in `look` at the bottom of the screen, sized to it: wrapped, or on one line whose start is cut; at
    /// most `max_height` high, keeping the last lines.
    pub fn show(&self, text: &str, look: &Look, one_line: bool, max_height: f64) {
        // SAFETY: GetDpiForSystem takes nothing.
        let scale = f64::from(unsafe { GetDpiForSystem() }) / 96.0;
        let px = |points: f64| (points * scale).round() as i32;
        let (width, padding) = (px(look.width), px(look.padding));
        let inner_width = width - 2 * padding;
        // SAFETY: the font and the device context are made, used and released here; the text buffers outlive the
        // calls that read them.
        unsafe {
            let font =
                CreateFontW(-px(look.font_size), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
            let dc = GetDC(self.hwnd);
            let previous = SelectObject(dc, font);
            let text: Vec<u16> = if one_line { fit_end(dc, text, inner_width) } else { wide(text) };
            let mut calc = RECT { left: 0, top: 0, right: inner_width, bottom: 0 };
            let flags = if one_line { DT_SINGLELINE } else { DT_WORDBREAK | DT_EDITCONTROL };
            DrawTextW(dc, text.as_ptr(), -1, &mut calc, flags | DT_NOPREFIX | DT_CALCRECT);
            SelectObject(dc, previous);
            ReleaseDC(self.hwnd, dc);
            let text_height = calc.bottom - calc.top;
            let inner_height = text_height.min(px(max_height) - 2 * padding);
            let height = inner_height + 2 * padding;
            let area = RECT { left: padding, top: padding, right: width - padding, bottom: padding + inner_height };
            PAINTED.with(|p| {
                if let Some(old) = p.borrow_mut().replace(Painted { text, font, one_line, area, text_height }) {
                    DeleteObject(old.font);
                }
            });

            let mut work = RECT { left: 0, top: 0, right: 1280, bottom: 800 };
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0);
            let x = work.left + (work.right - work.left - width) / 2;
            let y = work.bottom - px(BOTTOM) - height;
            let radius = 2 * px(look.corner_radius);
            SetWindowRgn(self.hwnd, CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius), 1);
            SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(self.hwnd, null(), 1);
            UpdateWindow(self.hwnd);
        }
    }

    pub fn hide(&self) {
        // SAFETY: the window is this panel's.
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
}

/// The end of `text` on one line that fits `width` pixels in `dc`'s font, its start cut to "…".
///
/// # Safety
/// `dc` must be a valid device context.
unsafe fn fit_end(dc: HDC, text: &str, width: i32) -> Vec<u16> {
    let fits = |s: &[u16]| {
        let mut size = SIZE { cx: 0, cy: 0 };
        // SAFETY: `s` is valid for its length, and `size` for the write.
        unsafe { GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut size) };
        size.cx <= width
    };
    let chars: Vec<char> = text.chars().collect();
    let line = |from: usize| -> Vec<u16> {
        let cut: String = chars[from..].iter().collect();
        if from == 0 { cut.encode_utf16().collect() } else { format!("…{cut}").encode_utf16().collect() }
    };
    // The fewest characters cut so that the rest fits.
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(&line(mid)) { hi = mid } else { lo = mid + 1 }
    }
    line(lo).into_iter().chain(Some(0)).collect()
}

extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_PAINT => {
            // SAFETY: painting the window this procedure is for, between BeginPaint and EndPaint.
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let brush = CreateSolidBrush(0x0014_1414);
                FillRect(dc, &ps.rcPaint, brush);
                DeleteObject(brush);
                PAINTED.with(|p| {
                    if let Some(p) = p.borrow().as_ref() {
                        let previous = SelectObject(dc, p.font);
                        SetTextColor(dc, 0x00FF_FFFF);
                        SetBkMode(dc, TRANSPARENT as i32);
                        // Pinned to the bottom: a text taller than its area loses its first lines.
                        let mut rect = p.area;
                        rect.top = p.area.bottom - p.text_height;
                        let flags = if p.one_line { DT_SINGLELINE } else { DT_WORDBREAK | DT_EDITCONTROL };
                        DrawTextW(dc, p.text.as_ptr(), -1, &mut rect, flags | DT_NOPREFIX);
                        SelectObject(dc, previous);
                    }
                });
                EndPaint(hwnd, &ps);
            }
            0
        }
        // SAFETY: the default handling of every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Asks a yes/no question in a message box, brought to the front; returns whether `yes` was chosen (its OK button).
pub fn ask(question: &str, detail: &str, yes: &str, no: &str) -> bool {
    let text = wide(&format!("{question}\n\n{detail}\n\nOK: {yes}. Cancel: {no}."));
    let caption = wide("tinydictate");
    // SAFETY: both strings are valid and outlive the call.
    let answer = unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OKCANCEL | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    answer == IDOK
}

/// Typing the text into the focused app: through the clipboard and a Ctrl+V, then the clipboard's text is given back.
pub mod paste {
    use std::ptr::null_mut;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW,
        SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
    };

    use super::wide;

    /// The virtual key of V: the key that types V in the current layout, as Ctrl+V means.
    const VK_V: VIRTUAL_KEY = 0x56;
    /// How many times, and how far apart, the clipboard is tried while another app holds it: half a second in all.
    const CLIPBOARD_TRIES: u32 = 25;
    const CLIPBOARD_WAIT: Duration = Duration::from_millis(20);
    /// A key no keyboard has: pressed before a held Alt or Win is let go, so that letting it go opens no menu.
    const VK_NONE: VIRTUAL_KEY = 0xE8;

    /// Pasting needs no permission on Windows.
    pub fn allowed(_ask: bool) -> bool {
        true
    }

    pub fn ask_again() {}

    /// The clipboard's text before a paste, and its count of changes once the pasted text was on it: a different count
    /// later means someone copied since, and their copy wins.
    pub struct Before {
        text: Option<String>,
        change: u32,
    }

    /// Puts `text` on the clipboard, to stay.
    pub fn copy(text: &str) {
        set_text(text, false);
    }

    /// Pastes `text` into the focused app; returns the clipboard's text before, to be put back once the paste is done.
    /// Only text comes back: an image or files on the clipboard are replaced by the pasted text. None if the text
    /// couldn't be put on the clipboard: then nothing is pressed, or Ctrl+V would paste what was there before.
    pub fn paste(text: &str) -> Option<Before> {
        let before = get_text();
        if !set_text(text, true) {
            return None;
        }
        // SAFETY: takes nothing.
        let change = unsafe { GetClipboardSequenceNumber() };
        release_modifiers();
        press(&[VK_CONTROL, VK_V]);
        Some(Before { text: before, change })
    }

    /// Puts back the clipboard's text from before a paste, unless someone copied something since.
    pub fn restore(before: Before) {
        // SAFETY: takes nothing.
        if unsafe { GetClipboardSequenceNumber() } != before.change {
            return;
        }
        if let Some(text) = before.text {
            set_text(&text, false);
        }
    }

    /// Presses Return in the focused app: sends what was pasted.
    pub fn press_return() {
        press(&[VK_RETURN]);
    }

    fn get_text() -> Option<String> {
        if !open_clipboard() {
            return None;
        }
        // SAFETY: the clipboard is open until CloseClipboard; the data is read while locked, within its block's size
        // (another app may have left out the terminating 0).
        unsafe {
            let data = GetClipboardData(u32::from(CF_UNICODETEXT));
            let text = if data.is_null() {
                None
            } else {
                let p = GlobalLock(data).cast::<u16>();
                let text = (!p.is_null()).then(|| {
                    let units = std::slice::from_raw_parts(p, GlobalSize(data) / 2);
                    let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
                    String::from_utf16_lossy(&units[..len])
                });
                GlobalUnlock(data);
                text
            };
            CloseClipboard();
            text
        }
    }

    /// Opens the clipboard, trying again for a moment while another app holds it (clipboard managers, Remote Desktop
    /// and Office do, briefly).
    fn open_clipboard() -> bool {
        for _ in 0..CLIPBOARD_TRIES {
            // SAFETY: takes no window; closed by the caller.
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return true;
            }
            std::thread::sleep(CLIPBOARD_WAIT);
        }
        false
    }

    /// Puts `text` on the clipboard; `passing`, it is marked to stay out of the clipboard history and other apps'
    /// records, as text that only passes through. Returns whether the text is there.
    fn set_text(text: &str, passing: bool) -> bool {
        if !open_clipboard() {
            return false;
        }
        // SAFETY: the clipboard is open until CloseClipboard; each block is filled while locked, then owned by the
        // clipboard, or freed here if the clipboard didn't take it.
        unsafe {
            EmptyClipboard();
            let placed =
                place(u32::from(CF_UNICODETEXT), &wide(text).iter().flat_map(|u| u.to_ne_bytes()).collect::<Vec<u8>>());
            if passing && placed {
                for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory"] {
                    let format = RegisterClipboardFormatW(wide(name).as_ptr());
                    if format != 0 {
                        place(format, &0u32.to_ne_bytes());
                    }
                }
            }
            CloseClipboard();
            placed
        }
    }

    /// Puts `bytes` on the open clipboard as `format`; returns whether the clipboard took them.
    ///
    /// # Safety
    /// The clipboard must be open, by this thread.
    unsafe fn place(format: u32, bytes: &[u8]) -> bool {
        // SAFETY: the block is ours until SetClipboardData takes it; written while locked, within its size.
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if block.is_null() {
                return false;
            }
            let p = GlobalLock(block).cast::<u8>();
            if p.is_null() {
                GlobalFree(block);
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(block);
            if SetClipboardData(format, block).is_null() {
                GlobalFree(block);
                return false;
            }
            true
        }
    }

    /// Lets go of Shift, Alt and Win if the person still holds them (the hotkey was just pressed), so that the paste
    /// isn't Ctrl+Alt+V.
    fn release_modifiers() {
        let held: Vec<VIRTUAL_KEY> = [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .into_iter()
            // SAFETY: takes a key code.
            .filter(|&k| unsafe { GetAsyncKeyState(i32::from(k)) } < 0)
            .collect();
        if held.is_empty() {
            return;
        }
        let mut inputs = vec![key(VK_NONE, false), key(VK_NONE, true)];
        inputs.extend(held.iter().map(|&k| key(k, true)));
        send(&inputs);
    }

    /// Presses `keys` down in order and lets them go in reverse.
    fn press(keys: &[VIRTUAL_KEY]) {
        let mut inputs: Vec<INPUT> = keys.iter().map(|&k| key(k, false)).collect();
        inputs.extend(keys.iter().rev().map(|&k| key(k, true)));
        send(&inputs);
    }

    /// A key press or release, with the key's scan code as well: apps built on Chromium or WebView2 (claude-mux among
    /// them) tell keys by the physical key, which a press without one doesn't have, so Ctrl+V wouldn't paste there.
    /// The key no keyboard has keeps none.
    fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        // SAFETY: takes a key code.
        let scan = if vk == VK_NONE { 0 } else { unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan as u16,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send(inputs: &[INPUT]) {
        // SAFETY: `inputs` is valid for its length.
        unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }
}

/// The app as updates see it: one portable `.exe`, which a release carries as it is.
pub mod app {
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use crate::log;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};

    /// The release file with this system's app.
    pub const ASSET: &str = "tinydictate-windows-x64.exe";
    /// The app's name in a folder of kept versions.
    pub const NAME: &str = "tinydictate.exe";

    /// The running program.
    pub fn running() -> Result<PathBuf, String> {
        std::env::current_exe().map_err(|e| e.to_string())
    }

    /// The app in the downloaded `asset`: the asset itself (unsigned on Windows: its checksum is the check).
    pub fn unpack(asset: &Path, _dir: &Path) -> Result<PathBuf, String> {
        Ok(asset.to_path_buf())
    }

    pub fn copy(from: &Path, to: &Path) -> Result<(), String> {
        fs::copy(from, to).map(drop).map_err(|e| e.to_string())
    }

    /// Puts `app` in place of the `running` program. Windows won't overwrite a running program but lets it be
    /// renamed: it moves aside to `.exe.old`, which the next start removes, and back if the copy fails.
    pub fn replace(app: &Path, running: &Path) -> Result<(), String> {
        let old = old(running);
        let _ = fs::remove_file(&old);
        fs::rename(running, &old).map_err(|e| e.to_string())?;
        if let Err(e) = fs::copy(app, running) {
            let _ = fs::rename(&old, running);
            return Err(e.to_string());
        }
        Ok(())
    }

    /// Starts `app`, which waits for this process to exit (`--after`), detached from it.
    pub fn relaunch(app: &Path) {
        let started = Command::new(app)
            .args(["--after", &std::process::id().to_string()])
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn();
        if let Err(e) = started {
            log::line(&format!("relaunch: {e}"));
        }
    }

    /// Removes the program an update moved aside.
    pub fn clean_up() {
        if let Ok(running) = running() {
            let _ = fs::remove_file(old(&running));
        }
    }

    fn old(running: &Path) -> PathBuf {
        running.with_extension("exe.old")
    }
}
