//! What differs between the systems, one file each, giving the same calls: the panel window and the yes/no dialog;
//! the paste (clipboard, keystroke, permission); the hotkeys' modifiers; where things are; local time; the cores to
//! recognize on; opening a folder; and replacing the running app with another version.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
