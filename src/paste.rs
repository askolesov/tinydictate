//! Typing the text into the focused app: through the clipboard and a ⌘V, then the clipboard is given back as it was.

use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardType, NSPasteboardTypeString, NSPasteboardWriting};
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

/// Whether the app may press keys in other apps (Accessibility); with `ask`, macOS asks the person to allow it if not.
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

/// Pastes `text` into the focused app; returns what the clipboard held, to be put back once the paste is done.
pub fn paste(text: &str) -> Before {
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
    Before { items, change }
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
