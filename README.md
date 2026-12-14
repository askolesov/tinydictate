# tinydictate

Dictation for macOS that runs on the Mac itself: a menu bar app around
[tinyasr](https://github.com/dkaraush/tinyasr), the on-device speech recognizer Telegram uses for
dictation and voice-message transcription.

- **⌘⇧S** starts dictating; **⌘⇧S** again stops, and the text is pasted where the cursor is.
- **Esc** while dictating drops it.
- The text appears in a panel at the bottom of the screen as you speak.
- Language: Russian, English, or both (menu bar menu). Model: `en-ru-uk` (63M parameters, ~40 MB).

## Build

Needs Rust and the Xcode command line tools.

```sh
make install   # fetches the engine and models, builds dist/tinydictate.app, copies it to /Applications and starts it
make run       # runs it from the repo
```

`scripts/fetch-engine.sh` fetches tinyasr at a pinned commit into `vendor/` (without its other
models) and unpacks the models into `models/`.

## Permissions

- **Microphone**: asked on the first dictation.
- **Accessibility** (System Settings → Privacy & Security → Accessibility): needed to paste the
  text (the app presses ⌘V). The build is signed ad hoc, so after every rebuild macOS sees a new
  app: remove tinydictate from the list and add it again.

## How it works

| Piece | Does |
|---|---|
| `src/main.rs` | the menu bar item, the hotkeys, start / stop / cancel |
| `src/audio.rs` | the microphone (cpal), down to 16 kHz mono |
| `src/engine.rs` | a thread that owns the models and runs a tinyasr live session |
| `src/overlay.rs` | the panel with the text (an `NSPanel` that never takes focus) |
| `src/paste.rs` | the paste: clipboard, ⌘V, then the old clipboard text back |

## License

GPL-3.0-or-later, as tinyasr and its models are.
