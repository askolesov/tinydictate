# tinydictate

Dictation and meeting recording for macOS, recognized on the Mac itself: a menu bar app around
[tinyasr](https://github.com/dkaraush/tinyasr), the on-device speech recognizer Telegram uses for
dictation and voice-message transcription.

**Dictation**
- **⌘⇧S** starts dictating; **⌘⇧S** again stops, and the text is pasted where the cursor is.
- **Esc** while dictating drops it (what was said stays saved); **Return** stops it, pastes and presses Return (sends a message in one go).
- The panel says "Opening the microphone…" until the microphone delivers sound, then "Listening — speak".
- The text appears in a panel at the bottom of the screen as you speak.
- **Recent dictations** in the menu: the last 10, a click copies one to the clipboard.

**Meetings**
- **⌘⇧M** starts and stops recording a meeting: two tracks, the microphone ("Me") and what the Mac
  plays ("Them", through a Core Audio process tap; macOS 14.2+, asks for system audio access).
- Each track is recognized live; when the meeting ends both are recognized again, whole, with full
  context, and merged by time into `transcript.md`: `[00:12:31] Me: …` / `[00:12:40] Them: …`.
  If the app quits (or crashes) before that pass ends, it runs again at the next start.
- While a meeting is transcribed again the menu bar icon turns amber and the menu shows how far it got.
- **Settings → Show live text in meetings** turns the panel on or off, also mid-meeting.
- If no word is recognized on either track for 5 minutes, the app asks whether the meeting has
  ended; "Keep recording" silences the question for 10 minutes. **Settings → Ask to stop when a meeting goes
  quiet** turns the question off, also mid-meeting.

Language: Russian, English, or both (menu). Model: `en-ru-uk` (63M parameters, ~40 MB).

## Where things are kept

`~/.tinydictate/` (the menu opens it):

| Path | Holds |
|---|---|
| `dictations/<date time>.wav`, `.txt` | each dictation's audio (16 kHz mono) and text; the last 500 are kept |
| `meetings/<date time>/` | `me.wav`, `them.wav` and `transcript.md`; never removed |

Audio and text are written while they are spoken: a crash loses at most the last second. A dictation
under a second with no text is not kept.

The log is `~/Library/Logs/tinydictate.log`. If the microphone's input turns to pure zeros mid-way
(AirPods drop their voice link this way when they get into a bad state; putting them back in the
case fixes it), the app reopens it; audio lost meanwhile becomes silence, so the tracks stay in time.

## Build

Needs Rust and the Xcode command line tools.

```sh
make install   # fetches the engine and models, builds dist/tinydictate.app, copies it to /Applications and starts it
make run       # runs it from the repo
cargo test
```

`scripts/fetch-engine.sh` fetches tinyasr at a pinned commit into `vendor/` (without its other
models) and unpacks the models into `models/`.

## Permissions

- **Microphone**: asked on the first dictation or meeting.
- **System audio recording**: asked on the first meeting.
- **Accessibility** (System Settings → Privacy & Security → Accessibility): needed to paste the
  text (the app presses ⌘V); without it the text is left on the clipboard. The build is signed ad
  hoc, so after every rebuild macOS sees a new app: `tccutil reset Accessibility
  com.askolesov.tinydictate` (and `Microphone`), then allow it again.

## How it works

| Piece | Does |
|---|---|
| `src/main.rs` | the hotkeys, sessions (a dictation or a meeting) and their tracks |
| `src/menu.rs` | the menu bar icon and menu |
| `src/meeting.rs` | a meeting's transcript file and its full-context pass |
| `src/audio.rs` | the microphone or what the Mac plays (cpal), down to 16 kHz mono, kept in time |
| `src/recognizer.rs` | the models and languages; a live tinyasr session per track; the pass over a file |
| `src/wav.rs` | a thread per track that writes its WAV as audio comes |
| `src/transcript.rs` | a track's words; two tracks merged into a meeting transcript |
| `src/files.rs` | where dictations and meetings are kept |
| `src/overlay.rs` | the panel with the text (an `NSPanel` that never takes focus), the yes/no dialog |
| `src/paste.rs` | the paste: clipboard, ⌘V, then the old clipboard back unless something was copied since |
| `src/log.rs` | the log file and local time |

## License

GPL-3.0-or-later, as tinyasr and its models are.
