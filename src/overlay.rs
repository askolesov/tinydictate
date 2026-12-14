//! The panel at the bottom of the screen with the live text and the app's messages (it never takes focus from the app
//! being typed into), and the yes/no dialog.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBackingStoreType, NSBox, NSBoxType, NSColor, NSFont, NSPanel, NSScreen, NSTextField, NSTitlePosition,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

const WIDTH: f64 = 640.0;
const PADDING: f64 = 16.0;
const MAX_HEIGHT: f64 = 240.0;
const BOTTOM: f64 = 90.0;
/// How much of a long text is shown: its end.
const SHOWN_CHARS: usize = 600;

pub struct Overlay {
    panel: Retained<NSPanel>,
    label: Retained<NSTextField>,
    mtm: MainThreadMarker,
}

impl Overlay {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, 60.0));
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
        background.setCornerRadius(14.0);
        background.setFillColor(&NSColor::colorWithWhite_alpha(0.08, 0.88));
        background.setContentViewMargins(NSSize::new(0.0, 0.0));

        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        label.setTextColor(Some(&NSColor::whiteColor()));
        label.setFont(Some(&NSFont::systemFontOfSize(17.0)));
        label.setPreferredMaxLayoutWidth(WIDTH - 2.0 * PADDING);

        background.addSubview(&label);
        panel.setContentView(Some(&background));
        Overlay { panel, label, mtm }
    }

    /// Shows the panel with this text (its end, if it is long), sized to it, at the bottom of the screen.
    pub fn show(&self, text: &str) {
        let count = text.chars().count();
        let text = if count > SHOWN_CHARS {
            format!("…{}", text.chars().skip(count - SHOWN_CHARS).collect::<String>())
        } else {
            text.to_owned()
        };
        self.label.setStringValue(&NSString::from_str(&text));
        let fit = self.label.fittingSize();
        let inner = fit.height.min(MAX_HEIGHT - 2.0 * PADDING);
        let size = NSSize::new(WIDTH, inner + 2.0 * PADDING);
        // Pinned to the bottom (the y axis goes up): when the text is taller than the panel, its first lines are the
        // ones cut, and the latest stay in view.
        self.label
            .setFrame(NSRect::new(NSPoint::new(PADDING, PADDING), NSSize::new(WIDTH - 2.0 * PADDING, fit.height)));
        let screen = NSScreen::mainScreen(self.mtm).map(|s| s.visibleFrame());
        let origin = match screen {
            Some(s) => NSPoint::new(s.origin.x + (s.size.width - WIDTH) / 2.0, s.origin.y + BOTTOM),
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
pub fn ask(mtm: MainThreadMarker, question: &str, detail: &str, yes: &str, no: &str) -> bool {
    let alert = objc2_app_kit::NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(question));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.addButtonWithTitle(&NSString::from_str(yes));
    alert.addButtonWithTitle(&NSString::from_str(no));
    objc2_app_kit::NSApplication::sharedApplication(mtm).activate();
    alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn
}
