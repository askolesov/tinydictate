//! The recognition models: downloaded at the first start into `~/.tinydictate/models/<engine commit>/` (versions of
//! the app built on different commits each have their own), then loaded, on a thread of their own. They come from
//! tinyasr's repository at the commit the engine is built from, each file checked against its SHA-256 before it is
//! unpacked; a file is under its own name only once it is whole and checked.

use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tinyasr::Models;

use crate::{files, log, recognizer};

/// The tinyasr commit the engine is built from (`scripts/fetch-engine.sh`): the models must be the ones it comes with.
const REV: &str = "25cfa0b2a486b4f72b5fd59fdd8c86367a8870b6";
/// How often the download's progress is looked at.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A model file: its name, and its gzipped download's size and SHA-256.
struct File {
    name: &'static str,
    gz_size: u64,
    gz_sha256: &'static str,
}

const FILES: [File; 3] = [
    File {
        name: "en-ru-uk.tzf",
        gz_size: 33_400_935,
        gz_sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
    },
    File {
        name: "silero_vad.onnx",
        gz_size: 1_936_861,
        gz_sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    },
    File {
        name: "tinypar.tpar",
        gz_size: 714_848,
        gz_sha256: "e8b35212b43fd673de7fd86ced813fe44a2b126132a52b1c394d227e04917f4c",
    },
];

/// Where the models stand.
#[derive(Clone)]
pub enum Model {
    /// Being downloaded: how far, in percent.
    Downloading(u32),
    Loading,
    Ready(Arc<Models>),
    /// Didn't download or load: why.
    Failed(String),
}

impl Model {
    /// What the menu and the panel say about it.
    pub fn status(&self) -> String {
        match self {
            Model::Downloading(p) => format!("downloading… {p}%"),
            Model::Loading => "loading…".to_owned(),
            Model::Ready(_) => "ready".to_owned(),
            Model::Failed(e) => format!("failed: {e}"),
        }
    }
}

/// Downloads the models that aren't there yet and loads them, on a thread of its own; `report` is told each step.
pub fn prepare(report: impl Fn(Model) + Send + 'static) {
    let spawned = thread::Builder::new().name("model".into()).spawn(move || {
        let dir = files::models().join(REV);
        let model = match download(&dir, &report) {
            Ok(()) => {
                report(Model::Loading);
                recognizer::load(&dir).map_or_else(Model::Failed, Model::Ready)
            }
            Err(e) => Model::Failed(e),
        };
        if let Model::Failed(e) = &model {
            log::line(&format!("models: {e}"));
        }
        report(model);
    });
    if let Err(e) = spawned {
        log::line(&format!("models: {e}"));
    }
}

/// Downloads into `dir` the files that aren't there.
fn download(dir: &Path, report: &impl Fn(Model)) -> Result<(), String> {
    let missing: Vec<&File> = FILES.iter().filter(|f| !dir.join(f.name).is_file()).collect();
    if missing.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let total: u64 = missing.iter().map(|f| f.gz_size).sum();
    let mut done = 0;
    let mut shown = None;
    for file in missing {
        log::line(&format!("downloading {}", file.name));
        let gz = dir.join(format!("{}.gz.part", file.name));
        let url = format!("https://raw.githubusercontent.com/dkaraush/tinyasr/{REV}/models/{}.gz", file.name);
        // curl comes with macOS and uses its certificates and proxy settings.
        let mut curl = Command::new("/usr/bin/curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--retry", "3", "--output"])
            .arg(&gz)
            .arg(&url)
            .spawn()
            .map_err(|e| format!("curl: {e}"))?;
        let status = loop {
            if let Some(status) = curl.try_wait().map_err(|e| format!("curl: {e}"))? {
                break status;
            }
            let got = fs::metadata(&gz).map_or(0, |m| m.len()).min(file.gz_size);
            let percent = ((done + got) * 100 / total) as u32;
            if shown != Some(percent) {
                shown = Some(percent);
                report(Model::Downloading(percent));
            }
            thread::sleep(PROGRESS_EVERY);
        };
        let result = if status.success() { unpack(&gz, &dir.join(file.name), file) } else { Err(format!("{status}")) };
        let _ = fs::remove_file(&gz);
        result.map_err(|e| format!("downloading {}: {e}", file.name))?;
        done += file.gz_size;
    }
    Ok(())
}

/// Checks the downloaded `gz` against `file`'s SHA-256 and unpacks it to `to`.
fn unpack(gz: &Path, to: &Path, file: &File) -> Result<(), String> {
    if sha256(gz).map_err(|e| e.to_string())? != file.gz_sha256 {
        return Err("the download isn't the expected file".to_owned());
    }
    let tmp = to.with_extension("tmp");
    let unpacked = (|| {
        let mut out = fs::File::create(&tmp)?;
        io::copy(&mut GzDecoder::new(fs::File::open(gz)?), &mut out)?;
        out.sync_all()?;
        fs::rename(&tmp, to)
    })();
    if unpacked.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    unpacked.map_err(|e| format!("unpacking: {e}"))
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0; 1 << 16];
    loop {
        match io::Read::read(&mut file, &mut buf)? {
            0 => break,
            n => hasher.update(&buf[..n]),
        }
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pinned commit, sizes and hashes are those of the engine `scripts/fetch-engine.sh` fetched: a new commit
    /// fails here until they are updated.
    #[test]
    fn pinned_files_match_the_engines_commit() {
        let head = Command::new("git").args(["-C", "vendor/tinyasr", "rev-parse", "HEAD"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), REV);
        for file in &FILES {
            let gz = Path::new("vendor/tinyasr/models").join(format!("{}.gz", file.name));
            assert_eq!(fs::metadata(&gz).unwrap().len(), file.gz_size, "{}", file.name);
            assert_eq!(sha256(&gz).unwrap(), file.gz_sha256, "{}", file.name);
        }
    }

    #[test]
    fn a_wrong_download_is_refused() {
        let dir = std::env::temp_dir().join(format!("tinydictate-model-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let gz = dir.join("x.gz.part");
        fs::write(&gz, b"not the model").unwrap();
        let to = dir.join("x");
        assert!(unpack(&gz, &to, &FILES[2]).is_err());
        assert!(!to.exists());
        let _ = fs::remove_dir_all(dir);
    }
}
