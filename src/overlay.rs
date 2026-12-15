//! The panel at the bottom of the screen with the live text and the app's messages (it never takes focus from the app
//! being typed into), and the yes/no dialog.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSColor, NSFont, NSLineBreakMode, NSPanel, NSScreen, NSTextField,
    NSTitlePosition, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

const BOTTOM: f64 = 90.0;

/// The panel's size and its text's: the full panel, or the compact one, which only shows that the text comes.
struct Look {
    width: f64,
    padding: f64,
    max_height: f64,
    font_size: f64,
    corner_radius: f64,
    /// How much of a long text is shown: its end.
    shown_chars: usize,
    /// One line, whose start is cut, instead of the text wrapped.
    one_line: bool,
}

const FULL: Look = Look {
    width: 640.0,
    padding: 16.0,
    max_height: 240.0,
    font_size: 17.0,
    corner_radius: 14.0,
    shown_chars: 600,
    one_line: false,
};

const COMPACT: Look = Look {
    width: 260.0,
    padding: 8.0,
    max_height: 40.0,
    font_size: 13.0,
    corner_radius: 10.0,
    shown_chars: 120,
    one_line: true,
};

pub struct Overlay {
    panel: Retained<NSPanel>,
    background: Retained<NSBox>,
    label: Retained<NSTextField>,
    look: &'static Look,
    mtm: MainThreadMarker,
}

impl Overlay {
    pub fn new(mtm: MainThreadMarker, compact: bool) -> Self {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(FULL.width, 60.0));
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: the panel is kept by `Overlay` for as long as it is used, so AppKit must not release it on close.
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
        let mut overlay = Overlay { panel, background, label, look: &FULL, mtm };
        overlay.set_compact(compact);
        overlay
    }

    /// Makes the panel compact, or full; the next `show` or `message` uses it.
    pub fn set_compact(&mut self, compact: bool) {
        let look = if compact { &COMPACT } else { &FULL };
        self.look = look;
        self.background.setCornerRadius(look.corner_radius);
        self.label.setFont(Some(&NSFont::systemFontOfSize(look.font_size)));
        self.label.setPreferredMaxLayoutWidth(look.width - 2.0 * look.padding);
    }

    /// Shows the live text (its end, if it is long), sized to it, at the bottom of the screen. In the compact panel the
    /// text is put on one line, and its start is cut to fit.
    pub fn show(&self, text: &str) {
        self.present(&shown(text, self.look), self.look.one_line, self.look.max_height);
    }

    /// Shows a message, wrapped and whole, also in the compact panel: its start says what happened.
    pub fn message(&self, text: &str) {
        self.present(text, false, FULL.max_height);
    }

    fn present(&self, text: &str, one_line: bool, max_height: f64) {
        let look = self.look;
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

/// What of `text` the panel shows: its end, on one line if the look has one.
fn shown(text: &str, look: &Look) -> String {
    let text = if look.one_line { text.split_whitespace().collect::<Vec<_>>().join(" ") } else { text.to_owned() };
    let count = text.chars().count();
    if count > look.shown_chars {
        format!("…{}", text.chars().skip(count - look.shown_chars).collect::<String>())
    } else {
        text
    }
}

/// Asks a yes/no question in a dialog, brought to the front; returns whether the first button (`yes`) was chosen.
pub fn ask(mtm: MainThreadMarker, question: &str, detail: &str, yes: &str, no: &str) -> bool {
    let alert = objc2_app_kit::NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(question));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.addButtonWithTitle(&NSString::from_str(yes));
    alert.addButtonWithTitle(&NSString::from_str(no));
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_keeps_lines_and_shows_the_end() {
        assert_eq!(shown("Me: hi\nThem: hello", &FULL), "Me: hi\nThem: hello");
        let long = "a".repeat(FULL.shown_chars + 10);
        let s = shown(&long, &FULL);
        assert!(s.starts_with('…'));
        assert_eq!(s.chars().count(), FULL.shown_chars + 1);
    }

    #[test]
    fn compact_is_one_line() {
        assert_eq!(shown("Me: hi\n\nThem:  hello", &COMPACT), "Me: hi Them: hello");
        let long = "word ".repeat(100);
        assert_eq!(shown(&long, &COMPACT).chars().count(), COMPACT.shown_chars + 1);
    }
}
