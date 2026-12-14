//! Text from recognition: a track's words as they come, and a meeting's two tracks merged into one transcript.

use tinyasr::{Event, Word};

/// A silence longer than this between two words starts a new line of a meeting's transcript.
const PAUSE: f32 = 1.5;

/// What recognition's events brought.
#[derive(Default)]
pub struct Applied {
    /// Words came: someone spoke.
    pub speech: bool,
    /// The final words changed.
    pub final_changed: bool,
}

/// A track's words: final ones and the guess at the rest.
#[derive(Default)]
pub struct Transcript {
    pub committed: Vec<Word>,
    partial: Vec<Word>,
}

impl Transcript {
    /// Applies recognition's events.
    pub fn apply(&mut self, events: Vec<Event>) -> Applied {
        let mut applied = Applied::default();
        for e in events {
            match e {
                Event::Commit(new) => {
                    applied.speech |= !new.is_empty();
                    applied.final_changed |= !new.is_empty();
                    self.committed.extend(new);
                    self.partial.clear();
                }
                Event::Replace(all) => {
                    applied.final_changed = true;
                    self.committed = all;
                }
                Event::Partial { open, tail } => {
                    applied.speech |= !open.is_empty() || !tail.is_empty();
                    self.partial = open.into_iter().chain(tail).collect();
                }
                Event::Language(_) | Event::Eou { .. } => {}
            }
        }
        applied
    }

    /// Every word so far, the guesses included.
    pub fn so_far(&self) -> String {
        join(self.committed.iter().chain(&self.partial))
    }

    /// The final words.
    pub fn text(&self) -> String {
        join(&self.committed).trim().to_owned()
    }
}

/// A meeting's speakers' words merged into lines in time order: `[00:12:31] Me: …`.
pub fn merge(tracks: &[(&str, &[Word])]) -> String {
    let mut lines: Vec<(f32, &str, String)> = Vec::new();
    for (speaker, words) in tracks {
        for (start, text) in utterances(words) {
            lines.push((start, speaker, text));
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines.into_iter().map(|(start, speaker, text)| format!("[{}] {speaker}: {text}\n", clock(start as u64))).collect()
}

/// The speakers' transcripts merged: their final words, and with `guesses`, the words not final yet too (for the live
/// panel).
pub fn merge_transcripts(tracks: &[(&str, &Transcript)], guesses: bool) -> String {
    let words: Vec<Vec<Word>> = tracks
        .iter()
        .map(
            |(_, t)| {
                if guesses { t.committed.iter().chain(&t.partial).cloned().collect() } else { t.committed.clone() }
            },
        )
        .collect();
    let tracks: Vec<(&str, &[Word])> = tracks.iter().zip(&words).map(|((s, _), w)| (*s, w.as_slice())).collect();
    merge(&tracks)
}

/// Seconds as `00:12:31`.
pub fn clock(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// A track's words in stretches of speech: each one's start and text. A stretch ends at a pause or a paragraph break.
fn utterances(words: &[Word]) -> Vec<(f32, String)> {
    let mut out: Vec<(f32, Vec<&Word>)> = Vec::new();
    let mut last_end = f32::NEG_INFINITY;
    for w in words {
        if w.text.trim().is_empty() {
            last_end = f32::NEG_INFINITY; // a line or paragraph break from tinypar
            continue;
        }
        match out.last_mut() {
            Some((_, stretch)) if w.start - last_end < PAUSE => stretch.push(w),
            _ => out.push((w.start, vec![w])),
        }
        last_end = w.end;
    }
    out.into_iter().map(|(start, stretch)| (start, join(stretch).trim().to_owned())).collect()
}

fn join<'a>(words: impl IntoIterator<Item = &'a Word>) -> String {
    let mut out = String::new();
    for w in words {
        if !w.join && !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32) -> Word {
        Word { text: text.into(), start, end: start + 0.3, join: false }
    }

    #[test]
    fn tracks_merge_in_time_order_split_at_pauses() {
        let me = [word("Hello", 0.0), word("there.", 0.4), word("Bye.", 10.0)];
        let them = [word("Hi!", 2.0)];
        assert_eq!(
            merge(&[("Me", &me), ("Them", &them)]),
            "[00:00:00] Me: Hello there.\n[00:00:02] Them: Hi!\n[00:00:10] Me: Bye.\n"
        );
    }
}
