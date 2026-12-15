//! Updates, as claude-mux does them: the releases on GitHub, on two channels, and installing one of them, newer or
//! older, in place of the running app.
//!
//! - A release is tagged `v1.2.3`; a release candidate `v1.2.3-rc.N`, published as a GitHub pre-release. The Stable
//!   channel lists stable releases; Release candidate lists every release, newest first.
//! - Installing keeps the running version in `~/.tinydictate/versions/<version>/` (the two most recent stay), so
//!   going back to one of them needs no download.
//! - A build from the repo (`make install`) is a development build: it knows no version and doesn't update.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::platform::{self, app};
use crate::{files, log};

/// The running version, `v1.2.3` or `v1.2.3-rc.N`: set by the release build; none in a development build.
pub const CURRENT: Option<&str> = option_env!("TINYDICTATE_RELEASE");
const RELEASES: &str = "https://api.github.com/repos/askolesov/tinydictate/releases?per_page=50";
const DOWNLOADS: &str = "https://github.com/askolesov/tinydictate/releases/download";
/// How many earlier versions are kept to go back to.
const KEEP: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Channel {
    #[serde(rename = "stable")]
    Stable,
    #[serde(rename = "rc")]
    ReleaseCandidate,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Stable, Channel::ReleaseCandidate];

    pub fn title(self) -> &'static str {
        match self {
            Channel::Stable => "Stable",
            Channel::ReleaseCandidate => "Release candidate",
        }
    }
}

/// What the check reads of a GitHub release.
#[derive(Clone, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub tag: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
}

/// A version: `v1.2.3`, or `v1.2.3-rc.N`, a release candidate of `v1.2.3`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Version {
    n: [u32; 3],
    /// 0 for a stable release.
    rc: u32,
}

impl Version {
    fn parse(tag: &str) -> Option<Version> {
        let s = tag.strip_prefix('v')?;
        let (base, rc) = match s.split_once("-rc.") {
            Some((base, rc)) => (base, rc.parse().ok().filter(|&n| n > 0)?),
            None => (s, 0),
        };
        let parts: Vec<u32> = base.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
        let n: [u32; 3] = parts.try_into().ok()?;
        Some(Version { n, rc })
    }
}

impl Ord for Version {
    /// By number, and a stable release after its own release candidates.
    fn cmp(&self, other: &Self) -> Ordering {
        self.n.cmp(&other.n).then(match (self.rc, other.rc) {
            (a, b) if a == b => Ordering::Equal,
            (0, _) => Ordering::Greater,
            (_, 0) => Ordering::Less,
            (a, b) => a.cmp(&b),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether release `a` is newer than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((Version::parse(a), Version::parse(b)), (Some(x), Some(y)) if x > y)
}

/// The oldest version an update can go to: it waits for the version it replaces to quit (`--after`). An older one
/// would start beside it, find the hotkeys taken, and redo the same meetings' final pass.
const OLDEST: &str = "v0.5.1";

fn can_restart_into(v: Version) -> bool {
    Version::parse(OLDEST).is_some_and(|oldest| v >= oldest)
}

/// Lists the releases on GitHub.
pub fn fetch() -> Result<Vec<Release>, String> {
    let out = platform::curl()
        .args(["--fail", "--silent", "--show-error", "--location", "--max-time", "30"])
        .args(["--header", "Accept: application/vnd.github+json", RELEASES])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("GitHub's answer: {e}"))
}

/// The channel's versions, newest first: the releases it takes, and the running one.
pub fn listed(all: &[Release], channel: Channel) -> Vec<String> {
    let mut tags: Vec<(Version, String)> = all
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| Some((Version::parse(&r.tag)?, r)))
        .filter(|(v, _)| can_restart_into(*v))
        .filter(|(v, r)| channel == Channel::ReleaseCandidate || (v.rc == 0 && !r.prerelease))
        .map(|(v, r)| (v, r.tag.clone()))
        .collect();
    if let Some(current) = CURRENT.and_then(|c| Some((Version::parse(c)?, c.to_owned()))) {
        tags.push(current);
    }
    tags.sort_by_key(|a| std::cmp::Reverse(a.0));
    tags.dedup_by(|a, b| a.0 == b.0);
    tags.into_iter().map(|(_, tag)| tag).collect()
}

/// The earlier versions kept here to go back to, newest first; the running one isn't among them.
pub fn kept() -> Vec<String> {
    let Ok(entries) = fs::read_dir(files::versions()) else { return Vec::new() };
    let mut out: Vec<(Version, String)> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|tag| Some(tag.as_str()) != CURRENT && kept_app(tag).exists())
        .filter_map(|tag| Some((Version::parse(&tag)?, tag)))
        .filter(|(v, _)| can_restart_into(*v))
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.into_iter().map(|(_, tag)| tag).collect()
}

/// Installs `tag` in place of the running app, from the versions kept here or else downloaded, telling `step` how it
/// goes; returns the app to start. The running version is kept first, and only the most recent `KEEP` stay.
pub fn install(tag: &str, step: &impl Fn(String)) -> Result<PathBuf, String> {
    let current = CURRENT.ok_or("this is a development build, which doesn't update")?;
    let running = app::running()?;
    step(format!("Keeping {current}…"));
    if let Err(e) = keep(current, &running) {
        // Not a reason to stay: going back just won't offer it.
        log::line(&format!("keeping {current}: {e}"));
    }
    let staging = files::update_staging();
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let new = if kept_app(tag).exists() {
        kept_app(tag)
    } else {
        step(format!("Downloading {tag}…"));
        download(tag, &staging)?
    };
    step(format!("Installing {tag}…"));
    let replaced = app::replace(&new, &running).map_err(|e| writable(&running, &e));
    let _ = fs::remove_dir_all(&staging);
    replaced?;
    prune(tag);
    log::line(&format!("installed {tag} in place of {current}"));
    Ok(running)
}

/// Downloads `tag`'s app into `dir`, checked against the release's checksums, and unpacks it; returns the app.
fn download(tag: &str, dir: &Path) -> Result<PathBuf, String> {
    let asset = dir.join(app::ASSET);
    let sums = dir.join("checksums.txt");
    for (name, to) in [(app::ASSET, &asset), ("checksums.txt", &sums)] {
        let out =
            files::download(&format!("{DOWNLOADS}/{tag}/{name}"), to).output().map_err(|e| format!("curl: {e}"))?;
        if !out.status.success() {
            return Err(format!("downloading {name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    let sums = fs::read_to_string(&sums).map_err(|e| e.to_string())?;
    let expected = checksum_of(&sums, app::ASSET).ok_or("the release lists no checksum for the app")?;
    if files::sha256(&asset).map_err(|e| e.to_string())? != expected {
        return Err("the download isn't the released file".to_owned());
    }
    app::unpack(&asset, dir)
}

/// The SHA-256 that `sums` (as `sha256sum` writes them) gives for `name`.
fn checksum_of(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then(|| hash.to_lowercase())
    })
}

/// Copies the running app to the kept versions.
fn keep(tag: &str, running: &Path) -> Result<(), String> {
    let dir = files::versions().join(tag);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // A copy that failed half-way would be offered to go back to and install a broken app: none is kept then.
    app::copy(running, &dir.join(app::NAME)).inspect_err(|_| drop(fs::remove_dir_all(&dir)))
}

/// Removes the kept versions beyond the most recent `KEEP`, and the one now installed.
fn prune(installed: &str) {
    let _ = fs::remove_dir_all(files::versions().join(installed));
    let Ok(entries) = fs::read_dir(files::versions()) else { return };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            Some((e.metadata().ok()?.modified().ok()?, e.path()))
        })
        .collect();
    dirs.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, dir) in dirs.into_iter().skip(KEEP) {
        let _ = fs::remove_dir_all(dir);
    }
}

fn writable(app: &Path, e: &str) -> String {
    format!("can't replace {} ({e}): put tinydictate where you can write, or update it by hand", app.display())
}

fn kept_app(tag: &str) -> PathBuf {
    files::versions().join(tag).join(app::NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Release {
        Release { tag: tag.to_owned(), prerelease, draft: false }
    }

    #[test]
    fn versions_order_a_stable_release_after_its_candidates() {
        assert!(newer("v1.2.3", "v1.2.3-rc.2"));
        assert!(newer("v1.2.3-rc.2", "v1.2.3-rc.1"));
        assert!(newer("v1.10.0", "v1.9.9"));
        assert!(newer("v1.2.4-rc.1", "v1.2.3"));
        assert!(!newer("v1.2.3", "v1.2.3"));
        assert!(!newer("dev", "v1.0.0"));
        assert_eq!(Version::parse("v1.2"), None);
        assert_eq!(Version::parse("v1.2.3-rc.0"), None);
    }

    #[test]
    fn channels_list_their_releases_newest_first() {
        let all = [
            release("v0.6.0", false),
            release("v0.7.0-rc.1", true),
            release("v0.6.1", false),
            release("junk", false),
            Release { tag: "v0.8.0".into(), prerelease: false, draft: true },
        ];
        assert_eq!(listed(&all, Channel::Stable), ["v0.6.1", "v0.6.0"]);
        assert_eq!(listed(&all, Channel::ReleaseCandidate), ["v0.7.0-rc.1", "v0.6.1", "v0.6.0"]);
    }

    /// Versions before 0.5.1 don't wait for the one they replace to quit: they aren't offered.
    #[test]
    fn versions_that_cant_restart_cleanly_are_left_out() {
        let all = [release("v0.5.1", false), release("v0.5.0", false), release("v0.4.0", false)];
        assert_eq!(listed(&all, Channel::Stable), ["v0.5.1"]);
    }

    #[test]
    fn checksums_are_read_as_sha256sum_writes_them() {
        let sums = "abc123  tinydictate-mac.zip\ndef456 *other.zip\n";
        assert_eq!(checksum_of(sums, "tinydictate-mac.zip").as_deref(), Some("abc123"));
        assert_eq!(checksum_of(sums, "other.zip").as_deref(), Some("def456"));
        assert_eq!(checksum_of(sums, "missing"), None);
    }
}
