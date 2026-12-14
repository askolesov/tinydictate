//! The recognizer: one thread that owns the loaded models and turns audio into text.

use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use tinyasr::{Event, Files, Models, Options, Session, Word};

use crate::log;

/// What the app asks of the recognizer.
pub enum Command {
    /// Start a dictation in these languages (codes of the model's).
    Start(Vec<&'static str>),
    /// 16 kHz mono audio of the running dictation.
    Audio(Vec<f32>),
    /// End the dictation and give its final text.
    Stop,
    /// End the dictation and drop its text.
    Cancel,
}

/// What the recognizer reports.
pub enum Update {
    /// The text so far, final and not yet final words together.
    Text(String),
    /// The dictation's final text.
    Final(String),
    /// The models didn't load: no dictation can run.
    Unavailable(String),
    /// Recognition broke down in the running dictation; the next one starts afresh.
    Failed,
}

/// Starts the recognizer thread: it loads the models from `dir`, then serves commands.
pub fn spawn(dir: &Path, report: impl Fn(Update) + Send + 'static) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    let dir = dir.to_owned();
    thread::Builder::new()
        .name("recognizer".into())
        .spawn(move || {
            let models = match load(&dir) {
                Ok(m) => {
                    log::line(&format!("models loaded: {:?}", m.langs()));
                    m
                }
                Err(e) => return report(Update::Unavailable(e)),
            };
            while let Ok(cmd) = rx.recv() {
                let Command::Start(langs) = cmd else { continue };
                // A panic in the engine ends the dictation, not the thread: the next one gets a fresh session.
                if panic::catch_unwind(AssertUnwindSafe(|| dictate(&models, &langs, &rx, &report))).is_err() {
                    report(Update::Failed);
                }
            }
        })
        .expect("start the recognizer thread");
    tx
}

/// Runs one dictation, until it is stopped or dropped.
fn dictate(models: &Models, langs: &[&str], rx: &Receiver<Command>, report: &impl Fn(Update)) {
    let start = Instant::now();
    let opt = Options { clock: Some(Box::new(move || start.elapsed().as_secs_f64())), ..Default::default() };
    let mut session = Session::new(models, langs, opt);
    let mut text = Transcript::default();
    let mut shown = String::new();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Audio(pcm) => {
                let t = Instant::now();
                text.apply(session.push(&pcm));
                if t.elapsed().as_millis() > 200 {
                    log::line(&format!("slow push: {} ms", t.elapsed().as_millis()));
                }
                let now = text.so_far();
                if now != shown {
                    report(Update::Text(now.clone()));
                    shown = now;
                }
            }
            Command::Stop => {
                text.apply(session.finish());
                report(Update::Final(text.last()));
                return;
            }
            Command::Cancel => return,
            Command::Start(_) => {}
        }
    }
}

fn load(dir: &Path) -> Result<Models, String> {
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));
    let asr = read("en-ru-uk.tzf")?;
    let vad = read("silero_vad.onnx")?;
    let para = read("tinypar.tpar")?;
    let mut models = Models::load(Files { asr: &asr, vad: &vad }).map_err(|e| format!("en-ru-uk.tzf: {e}"))?;
    models.set_para(Some(&para)).map_err(|e| format!("tinypar.tpar: {e}"))?;
    models.set_threads(performance_cores());
    Ok(models)
}

/// The number of performance cores (tinyasr runs best on the fastest cluster alone).
fn performance_cores() -> usize {
    let out = std::process::Command::new("sysctl").args(["-n", "hw.perflevel0.physicalcpu"]).output();
    out.ok().and_then(|o| String::from_utf8(o.stdout).ok()).and_then(|s| s.trim().parse().ok()).unwrap_or(4)
}

/// The words of a dictation: final ones and the guess at the rest.
#[derive(Default)]
struct Transcript {
    committed: Vec<Word>,
    partial: Vec<Word>,
}

impl Transcript {
    fn apply(&mut self, events: Vec<Event>) {
        for e in events {
            match e {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.partial.clear();
                }
                Event::Replace(words) => self.committed = words,
                Event::Partial { open, tail } => self.partial = open.into_iter().chain(tail).collect(),
                Event::Language(_) | Event::Eou { .. } => {}
            }
        }
    }

    fn so_far(&self) -> String {
        join(self.committed.iter().chain(&self.partial))
    }

    fn last(&self) -> String {
        join(&self.committed).trim().to_owned()
    }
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
