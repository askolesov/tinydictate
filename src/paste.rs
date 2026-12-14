//! Typing the text into the focused app: through the clipboard and a ⌘V, then the clipboard is given back.

use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

/// The key code of V (the same key on every layout).
const KEY_V: u16 = 9;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
    static kAXTrustedCheckOptionPrompt: CFStringRef;
}

/// Whether the app may press keys in other apps (Accessibility); if not, macOS asks the person to allow it.
pub fn ensure_allowed() -> bool {
    let key = unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt) };
    let options = CFDictionary::from_CFType_pairs(&[(key, CFBoolean::true_value())]);
    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) }
}

/// Pastes `text` into the focused app. Returns what the clipboard held before, to be put back once the paste is done.
pub fn paste(text: &str) -> Option<String> {
    let board = NSPasteboard::generalPasteboard();
    let kind = unsafe { NSPasteboardTypeString };
    let before = board.stringForType(kind).map(|s| s.to_string());
    board.clearContents();
    board.setString_forType(&NSString::from_str(text), kind);
    press_command_v();
    before
}

/// Puts back what the clipboard held before a paste.
pub fn restore(before: Option<String>) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    if let Some(text) = before {
        board.setString_forType(&NSString::from_str(&text), unsafe { NSPasteboardTypeString });
    }
}

fn press_command_v() {
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else { return };
    for down in [true, false] {
        if let Ok(event) = CGEvent::new_keyboard_event(source.clone(), KEY_V, down) {
            event.set_flags(CGEventFlags::CGEventFlagCommand);
            event.post(CGEventTapLocation::HID);
        }
    }
}
