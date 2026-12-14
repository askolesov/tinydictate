//! Recognition: the models, loaded once and shared; a live session per track on a thread of its own; and the
//! full-context pass over a recorded track.

use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use tinyasr::{Event, Files, Models, Options, Session, Transcription, Word};

use crate::log;

/// The languages one can speak in: their menu title and the model's codes.
pub const LANGUAGES: [(&str, &[&str]); 3] =
    [("Russian", &["ru"]), ("English", &["en"]), ("Russian + English", &["ru", "en"])];

/// What a live session is told.
pub enum Command {
    /// 16 kHz mono audio.
    Audio(Vec<f32>),
    /// End the session and report its last words.
    Stop,
}

/// What a live session reports.
pub enum Update {
    /// What recognition made of the latest audio.
    Events(Vec<Event>),
    /// The session's last words, at its end.
    Finished(Vec<Event>),
    /// Recognition broke down; the session is over.
    Failed,
}

pub fn load(dir: &Path) -> Result<Arc<Models>, String> {
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));
    let asr = read("en-ru-uk.tzf")?;
    let vad = read("silero_vad.onnx")?;
    let para = read("tinypar.tpar")?;
    let mut models = Models::load(Files { asr: &asr, vad: &vad }).map_err(|e| format!("en-ru-uk.tzf: {e}"))?;
    models.set_para(Some(&para)).map_err(|e| format!("tinypar.tpar: {e}"))?;
    models.set_threads(performance_cores());
    log::line(&format!("models loaded: {:?}", models.langs()));
    Ok(Arc::new(models))
}

/// Starts a live session in `langs` on a thread of its own; it ends at `Stop`, or when the sender is dropped. With
/// `low_cpu`, it spends less on the live text (for long recordings whose text is redone at the end).
pub fn live(
    models: Arc<Models>,
    langs: &'static [&'static str],
    low_cpu: bool,
    report: impl Fn(Update) + Send + 'static,
) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("recognizer".into())
        .spawn(move || {
            // A panic in the engine ends this session, not the app.
            let run = panic::catch_unwind(AssertUnwindSafe(|| {
                let start = Instant::now();
                let clock = Box::new(move || start.elapsed().as_secs_f64());
                let mut session =
                    Session::new(&models, langs, Options { clock: Some(clock), low_cpu, ..Default::default() });
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        Command::Audio(pcm) => {
                            let t = Instant::now();
                            let events = session.push(&pcm);
                            if t.elapsed().as_millis() > 200 {
                                log::line(&format!("slow push: {} ms", t.elapsed().as_millis()));
                            }
                            if !events.is_empty() {
                                report(Update::Events(events));
                            }
                        }
                        Command::Stop => return report(Update::Finished(session.finish())),
                    }
                }
            }));
            if run.is_err() {
                report(Update::Failed);
            }
        })
        .expect("start a recognizer thread");
    tx
}

/// The words of a whole recording, by the full-context pass (it sees whole sentences: better than the live text);
/// `progress` is told how far it has got, in seconds of the recording.
pub fn transcribe(models: &Models, audio: &[f32], langs: &[&str], mut progress: impl FnMut(f32)) -> Vec<Word> {
    let mut pass = Transcription::new(models, audio, langs, tinyasr::DEFAULT_BEAM);
    let mut words = Vec::new();
    while let Some(piece) = pass.next() {
        words.extend(piece);
        progress(pass.position());
    }
    words
}

/// The number of performance cores (tinyasr runs best on the fastest cluster alone).
fn performance_cores() -> usize {
    let out = std::process::Command::new("sysctl").args(["-n", "hw.perflevel0.physicalcpu"]).output();
    out.ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.trim().parse().ok()).unwrap_or(4)
}
