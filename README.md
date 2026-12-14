# tinydictate

Dictation for macOS that runs on the Mac itself: a menu bar app around
[tinyasr](https://github.com/dkaraush/tinyasr), the on-device speech recognizer Telegram uses for
dictation and voice-message transcription.

- **⌘⇧S** starts dictating; **⌘⇧S** again stops, and the text is pasted where the cursor is.
- **Esc** while dictating drops it.
- The text appears in a panel at the bottom of the screen as you speak.
- Language: Russian, English, or both (menu bar menu). Model: `en-ru-uk` (63M parameters, ~40 MB).
- **Последние диктовки** in the menu: the last 10, a click copies one to the clipboard.

## Recordings and log

Every dictation is saved while it is spoken, in `~/Library/Application Support/tinydictate/recordings`:
`<date time>.wav` (16 kHz mono) and `<date time>.txt`, its text. The last 20 are kept; a dictation under a
second with no text is not. A crash loses at most the last second, and a dropped one (Esc) keeps what was said.
The menu opens the folder.

The log is `~/Library/Logs/tinydictate.log`.

If the microphone's input turns to pure zeros mid-dictation (AirPods drop their voice link this way when they get
into a bad state; putting them back in the case fixes it), the app reopens the microphone.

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

- **Microphone**: asked on the first dictation.
- **Accessibility** (System Settings → Privacy & Security → Accessibility): needed to paste the
  text (the app presses ⌘V); without it the text is left on the clipboard. The build is signed ad
  hoc, so after every rebuild macOS sees a new app: `tccutil reset Accessibility
  com.askolesov.tinydictate` (and `Microphone`), then allow it again.

## How it works

| Piece | Does |
|---|---|
| `src/main.rs` | the menu bar item, the hotkeys, start / stop / cancel, the recent dictations |
| `src/audio.rs` | the microphone (cpal), down to 16 kHz mono; notices a dead input |
| `src/engine.rs` | a thread that owns the models and runs a tinyasr live session |
| `src/recordings.rs` | a thread that saves each dictation's audio and text as it comes |
| `src/overlay.rs` | the panel with the text (an `NSPanel` that never takes focus) |
| `src/paste.rs` | the paste: clipboard, ⌘V, then the old clipboard back unless something was copied since |
| `src/log.rs` | the log file and local time |

## License

GPL-3.0-or-later, as tinyasr and its models are.
