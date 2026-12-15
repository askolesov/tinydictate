# tinydictate

<img src="bundle/icon.png" width="96" alt="">

Dictation and meeting recording for macOS and Windows, recognized on the computer itself: a menu bar (tray) app
around [tinyasr](https://github.com/dkaraush/tinyasr), the on-device speech recognizer Telegram uses for dictation and
voice-message transcription.

## How to use

tinydictate turns speech into text on your computer: nothing goes to a server. It lives in the menu bar (macOS) or
the tray (Windows); its icon says what it is doing: plain when ready, **red** while recording, **amber** while a
meeting is transcribed again, **blue** while the model is downloaded or loaded (once, at the first start: 36 MB).

**Dictate** into any app: put the cursor where the text should go, press **⌘⇧D** (Windows: **Ctrl+Alt+D**) and speak.
A panel at the bottom of the screen shows the words as they are recognized. Then:
- **⌘⇧D** again stops, and the text is pasted where the cursor is;
- **Return** stops, pastes, and presses Return: a chat message sent in one go;
- **Esc** drops it: nothing is pasted (it is still saved).

**Record a meeting**: press **⌘⇧M** (Windows: **Ctrl+Alt+M**) when it starts and again when it ends. It records you
and what the computer plays (the others) as two tracks, and shows the live text. When it ends, the whole meeting is
transcribed again with full context, which is more accurate than the live text; the icon is amber meanwhile, and the
panel says when the transcript is ready.

**Find what was recorded**: the menu's **Recent dictations** (a click copies one) and **Recent meetings** (a click
opens its transcript); **Show all** opens the folder. Everything is in `~/.tinydictate/` (Windows:
`%USERPROFILE%\.tinydictate\`): each dictation's audio and text, and each meeting's folder with both tracks' audio
and `transcript.md`, `[00:12:31] Me: …` / `[00:12:40] Them: …`. Meetings are never deleted; the last 500
dictations are kept.

**Choose** in the menu the language (Russian, English, or either: auto), the microphone, and in Settings other
shortcuts, how the panel looks, and Open at login. On macOS, pasting needs Accessibility access: Settings →
Accessibility → Request… if the status line says Paste not allowed.

## The menu

Top to bottom: what the app is doing, the two recordings, what a recording uses, what was recorded, then the
settings.

```
Ready                                      what it is doing: Recording dictation · 0:42, Transcribing the meeting · 40%,
                                           Downloading the model · 37%, Paste not allowed — Settings → Accessibility
Start dictation                  ⌘⇧D
Start meeting recording          ⌘⇧M
Language: Russian or English ▸   Russian / English / Russian or English (auto)
Microphone: AirPods ▸            System default (…) / each one connected
Recent dictations ▸              the last 10, a click copies one; Show all
Recent meetings ▸                the last 5 with their first words, a click opens the transcript; Show all
Settings ▸                       Shortcuts ▸ Dictation / Meeting, Live text ▸ Full / Compact / Off,
                                 Ask to stop when a meeting goes quiet, Open at login, Accessibility (macOS), Model
Updates ▸                        see Install and update
How to use…                      this guide, as of the version running
Quit tinydictate
```

**Language.** One model knows Russian, English and Ukrainian. *Russian* or *English* makes it write only in that
language (an English phrase in Russian comes out in Cyrillic); *Russian or English (auto)*, the default, lets it decide
for each stretch of speech, not each word, at twice the work for the meeting's full-context pass.

**Shortcuts** (Settings → Shortcuts), five to choose from for each, the default first; the two lists share none:

| | macOS | Windows |
|---|---|---|
| Dictation | ⌘⇧D, ⌃⌥D, ⌥Space, ⌃⌥Space, ⌃⌥E | Ctrl+Alt+D, Ctrl+Shift+D, Ctrl+Alt+Space, Ctrl+Shift+Space, Ctrl+Alt+S |
| Meeting | ⌘⇧M, ⌃⌥M, ⌃⌥R, ⌃⌥⌘M, ⌃⌥X | Ctrl+Alt+M, Ctrl+Alt+R, Ctrl+Shift+M (Teams' mute), Ctrl+Alt+Shift+M, Ctrl+Alt+T |

Left out on macOS: ⌘⇧S and ⌘⇧R, which would take Save As and Reload from other apps. Below, ⌘⇧D and ⌘⇧M stand for
whichever is chosen, and ⌘V is Ctrl+V on Windows.

**Microphone.** The system's default one, or one by name; a chosen one that isn't connected is listed as such, and the
default is used meanwhile. A change applies from the next recording.

**Open at login** starts the app when you log in (a launch agent on macOS, the Run entry on Windows).

**Dictation**
- **⌘⇧D** starts dictating; **⌘⇧D** again stops, and the text is pasted where the cursor is.
- **Esc** while dictating drops it (what was said stays saved); **Return** stops it, pastes and presses Return
  (sends a message in one go).

**Meetings**
- **⌘⇧M** starts and stops recording a meeting: two tracks, the microphone ("Me") and what the computer plays
  ("Them"; on macOS through a Core Audio process tap, 14.2+, which asks for system audio access).
- Each track is recognized live; when the meeting ends both are recognized again, whole, with full
  context, and merged by time into `transcript.md`: `[00:12:31] Me: …` / `[00:12:40] Them: …`.
  If the app quits (or crashes) while recording or before that pass ends, it runs at the next start. If the pass
  fails, the live transcript stays (its header says so) and the pass isn't tried again; if one track can't be read,
  the final transcript leaves it out and the live one is kept as `transcript-live.md`.
- While a meeting is transcribed again the menu bar icon turns amber and the status line shows how far it got.
- If you have spoken for 2 minutes and nothing was heard from what the computer plays, the panel says so.
- If no word is recognized on either track for 5 minutes, the app asks whether the meeting has
  ended; "Keep recording" silences the question for 10 minutes. **Settings → Ask to stop when a meeting goes
  quiet** turns the question off, also mid-meeting.

**The panel** at the bottom of the screen shows the text as it is recognized, for dictations and meetings: "Opening
the microphone…" until the microphone delivers sound, then "Listening…", then the words. If the microphone gives no
sound for 5 seconds, it says to check the Microphone permission. **Settings → Live text**, also mid-way:
- **Full**: the panel as described.
- **Compact**: about 2.5 times narrower and one line high, the end of what is being said, enough to see that
  recognition runs; messages still show whole.
- **Off**: no live text; the red menu bar icon and the status line show that recording runs. Warnings ("Not saved to
  disk", a lost track) are shown either way.

Model: `en-ru-uk` (63M parameters; a 36 MB download, 41 MB on disk).

**The model** isn't in the app: the first start downloads it (36 MB) into `~/.tinydictate/models/`, from tinyasr's
repository at the commit the engine is built from, each file checked against its SHA-256. While it downloads and
loads, the menu bar icon is blue, recording can't start (the shortcuts say how far it got) and **Settings → Model**
shows the percentage; if it fails, that item tries again. Later starts only load it (about 2 seconds).

## Install and update

From the [latest release](https://github.com/askolesov/tinydictate/releases/latest):
- **macOS** (Apple Silicon): `tinydictate-mac.zip`; unzip it, move `tinydictate.app` to Applications and open it. The
  first time macOS refuses it (it is signed by its own certificate, not by a developer Apple knows): then System
  Settings → Privacy & Security → **Open Anyway** (on macOS 14 and earlier, right-click → Open does it).
- **Windows** (x64): `tinydictate-windows-x64.exe`, the whole app; put it where it can stay (it replaces itself on
  updates, so somewhere you can write, like `%LOCALAPPDATA%\Programs`) and run it. It is unsigned: SmartScreen asks
  once, More info → Run anyway. It sits in the tray; to start it with Windows, Settings → Open at login.

It updates itself, as claude-mux does. **Updates** in the menu:
- the version running, and **Check for updates now**; **Check automatically every day** (on by default) looks at
  each start and once a day, and the panel says when a newer release is out.
- **Channel**: Stable (stable releases) or Release candidate (every release, `v1.2.3-rc.N` too), newest first.
- the channel's versions: a newer one is **update and restart**, an older one **go back**; the two versions last
  replaced are kept in `~/.tinydictate/versions/`, so going back to them needs no download. Going back turns the
  automatic checks off, so the version left isn't offered again unasked.

Each install is checked against the release's `checksums.txt`, and on macOS against tinydictate's certificate too:
a download not signed by it isn't installed, so even someone who could publish a release couldn't make the app take
theirs. The app restarts into it (not while recording).
From 0.5.3 every version is signed by the same certificate, so macOS keeps the permissions it gave across updates;
updating into 0.5.3 from an older version asks for them once more (Settings → Accessibility → Request…). Going back
is offered to versions from 0.5.1 on: older ones don't wait for the version they replace to quit.

## Where things are kept

`~/.tinydictate/` (the menu opens it):

| Path | Holds |
|---|---|
| `dictations/<date time>.wav`, `.txt` | each dictation's audio (16 kHz mono) and text; the last 500 are kept |
| `meetings/<date time>/` | `me.wav`, `them.wav` and `transcript.md`; never removed |
| `models/<commit>/` | the recognition model of the engine's commit, downloaded at the first start |
| `settings.json` | the settings chosen in the menu, and the language |
| `versions/<version>/` | the two versions last replaced by an update, to go back to |

Audio is written while it is spoken (a crash loses at most the last second), text as its words become final. A
dictation or meeting under a second with no words is not kept.

The log is `~/Library/Logs/tinydictate.log` on macOS, `%USERPROFILE%\.tinydictate\tinydictate.log` on Windows
(`~` is `%USERPROFILE%` there). If the microphone's input turns to pure zeros mid-way
(AirPods drop their voice link this way when they get into a bad state; putting them back in the
case fixes it), the app reopens it; audio lost meanwhile becomes silence, so the tracks stay in time.

## Build

Needs Rust; on macOS the Xcode command line tools, on Windows the MSVC build tools (and Git Bash for the scripts).

```sh
make install   # fetches the engine, builds dist/tinydictate.app, copies it to /Applications and starts it
make zip RELEASE=v1.2.3   # a release build zipped, with its checksums, in out/
python3 scripts/icons.py  # draws the icons into bundle/ (needs Pillow)
make run       # runs it from the repo
cargo test
```

On Windows: `scripts/fetch-engine.sh`, then `cargo build --release` gives `target/release/tinydictate.exe`. From a
Mac, `cargo clippy --target x86_64-pc-windows-msvc` checks the Windows code (with `rustup target add
x86_64-pc-windows-msvc`).

`scripts/fetch-engine.sh` fetches tinyasr at a pinned commit into `vendor/`, with only this app's models, gzipped; the
app downloads its own copy at its first start (`src/model.rs`, whose pinned commit and checksums a test compares with
these).

A build from the repo is a development build: it doesn't update itself. A release is made by pushing a tag `v1.2.3`
(its version must be Cargo.toml's) or `v1.2.3-rc.N` for a release candidate: CI tests and builds both systems' apps on
their own runners and publishes them (`.github/workflows/release.yml`).

## Permissions

On Windows none: the microphone is under Windows Settings → Privacy & security → Microphone (on by default for desktop apps),
what the computer plays is recorded from the default output device without asking, and pasting needs nothing.

On macOS:

Releases, and builds on a Mac that has the signing key, are signed by tinydictate's own certificate (a self-signed
one; the key is in the repo's Actions secrets): macOS ties the permissions to it, so they outlive updates and rebuilds.
A build without the key is signed ad hoc, and macOS sees each such build as a new app: an entry left by an earlier one
in System Settings looks allowed but isn't, and switching it off and on doesn't help; only removing it does.

- **Microphone**: asked on the first dictation or meeting. After an ad hoc build: `tccutil reset Microphone
  com.askolesov.tinydictate`, then allow it at the next dictation.
- **System audio recording**: asked on the first meeting.
- **Accessibility** (pasting; the app presses ⌘V): asked at the first start; without it the text is left on the
  clipboard. **Settings → Accessibility** shows whether it is allowed; if not, **Request…** removes the old entry and
  asks again.

## How it works

| Piece | Does |
|---|---|
| `src/main.rs` | the hotkeys, sessions (a dictation or a meeting) and their tracks |
| `src/menu.rs` | the menu bar icon and menu |
| `src/settings.rs` | the settings chosen in the menu, kept in `settings.json` |
| `src/meeting.rs` | a meeting's transcript file and its full-context pass |
| `src/audio.rs` | the microphone or what the computer plays (cpal), down to 16 kHz mono, kept in time; the microphones to choose from |
| `src/shortcuts.rs` | the hotkeys to choose from (the platforms' lists), kept in the settings by id |
| `src/model.rs` | the model's download at the first start, and its load |
| `src/update.rs` | updates: the releases on GitHub, channels, installing a newer or an older version |
| `src/recognizer.rs` | the models and languages; a live tinyasr session per track; the pass over a file |
| `src/wav.rs` | a thread per track that writes its WAV as audio comes |
| `src/transcript.rs` | a track's words; two tracks merged into a meeting transcript |
| `src/files.rs` | where dictations, meetings and the settings are kept |
| `src/overlay.rs` | the panel with the text: what it shows, and its full and compact looks |
| `src/platform/mac.rs`, `windows.rs` | what differs between the systems, the same calls in each (listed in `src/platform/mod.rs`): the panel window and the yes/no dialog; the paste (clipboard, ⌘V or Ctrl+V, the old clipboard back unless something was copied since; Accessibility on macOS); the shortcuts; open at login; replacing the running app on an update |
| `src/log.rs` | the log file and local time |

## License

GPL-3.0-or-later, as tinyasr and its models are.
