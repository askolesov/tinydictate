//! The panel at the bottom of the screen with the live text and the app's messages: what it shows, and how big. The
//! window itself is the platform's, one that never takes focus from the app being typed into.

use crate::platform::Panel;

/// The panel's distance from the bottom of the screen's usable area, in points.
pub const BOTTOM: f64 = 90.0;

/// The panel's size and its text's: the full panel, or the compact one, which only shows that the text comes. In
/// points: the platform scales them to the screen.
pub struct Look {
    pub width: f64,
    pub padding: f64,
    pub max_height: f64,
    pub font_size: f64,
    pub corner_radius: f64,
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
    panel: Panel,
    look: &'static Look,
}

impl Overlay {
    pub fn new(compact: bool) -> Self {
        Overlay { panel: Panel::new(), look: if compact { &COMPACT } else { &FULL } }
    }

    /// Makes the panel compact, or full; the next `show` or `message` uses it.
    pub fn set_compact(&mut self, compact: bool) {
        self.look = if compact { &COMPACT } else { &FULL };
    }

    /// Shows the live text (its end, if it is long), sized to it, at the bottom of the screen. In the compact panel the
    /// text is put on one line, and its start is cut to fit.
    pub fn show(&self, text: &str) {
        self.panel.show(&shown(text, self.look), self.look, self.look.one_line, self.look.max_height);
    }

    /// Shows a message, wrapped and whole, also in the compact panel: its start says what happened.
    pub fn message(&self, text: &str) {
        self.panel.show(text, self.look, false, FULL.max_height);
    }

    pub fn hide(&self) {
        self.panel.hide();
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
