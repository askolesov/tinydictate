//! What differs between the systems, one file each, giving the same calls: the panel window and the yes/no dialog;
//! the paste (clipboard, keystroke, permission); the shortcuts to choose from; the idle icon; curl; where the home
//! folder and the log are; local time; the cores to recognize on; opening a file, folder or web address; open at
//! login; one copy running; what the panel says when a device is silent; and replacing the running app with another
//! version.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
