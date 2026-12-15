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
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{files, log};

/// The running version, `v1.2.3` or `v1.2.3-rc.N`: set by the release build; none in a development build.
pub const CURRENT: Option<&str> = option_env!("TINYDICTATE_RELEASE");
const RELEASES: &str = "https://api.github.com/repos/askolesov/tinydictate/releases?per_page=50";
const DOWNLOADS: &str = "https://github.com/askolesov/tinydictate/releases/download";
const ASSET: &str = "tinydictate-mac.zip";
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

/// Lists the releases on GitHub.
pub fn fetch() -> Result<Vec<Release>, String> {
    let out = Command::new("/usr/bin/curl")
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
    let Ok(entries) = fs::read_dir(versions()) else { return Vec::new() };
    let mut out: Vec<(Version, String)> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|tag| Some(tag.as_str()) != CURRENT && kept_app(tag).is_dir())
        .filter_map(|tag| Some((Version::parse(&tag)?, tag)))
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.into_iter().map(|(_, tag)| tag).collect()
}

/// Installs `tag` in place of the running app, from the versions kept here or else downloaded, telling `step` how it
/// goes; returns the app to start. The running version is kept first, and only the most recent `KEEP` stay.
pub fn install(tag: &str, step: &impl Fn(String)) -> Result<PathBuf, String> {
    let current = CURRENT.ok_or("this is a development build, which doesn't update")?;
    let bundle = running_bundle()?;
    step(format!("Keeping {current}…"));
    if let Err(e) = keep(current, &bundle) {
        // Not a reason to stay: going back just won't offer it.
        log::line(&format!("keeping {current}: {e}"));
    }
    let staging = files::root().join("update");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let app = if kept_app(tag).is_dir() {
        kept_app(tag)
    } else {
        step(format!("Downloading {tag}…"));
        download(tag, &staging)?
    };
    step(format!("Installing {tag}…"));
    let replaced = replace(&app, &bundle);
    let _ = fs::remove_dir_all(&staging);
    replaced?;
    prune(tag);
    log::line(&format!("installed {tag} in place of {current}"));
    Ok(bundle)
}

/// Starts `bundle` once this process has exited.
pub fn relaunch(bundle: &Path) {
    let script = format!("while kill -0 {} 2>/dev/null; do sleep 0.2; done; open \"$0\"", std::process::id());
    if let Err(e) = Command::new("/bin/sh").args(["-c", &script]).arg(bundle).spawn() {
        log::line(&format!("relaunch: {e}"));
    }
}

/// Downloads `tag`'s app into `dir`, checked against the release's checksums, and unpacks it; returns the app.
fn download(tag: &str, dir: &Path) -> Result<PathBuf, String> {
    let zip = dir.join(ASSET);
    let sums = dir.join("checksums.txt");
    for (name, to) in [(ASSET, &zip), ("checksums.txt", &sums)] {
        let out = Command::new("/usr/bin/curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--retry", "3", "--output"])
            .arg(to)
            .arg(format!("{DOWNLOADS}/{tag}/{name}"))
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !out.status.success() {
            return Err(format!("downloading {name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    let sums = fs::read_to_string(&sums).map_err(|e| e.to_string())?;
    let expected = checksum_of(&sums, ASSET).ok_or("the release lists no checksum for the app")?;
    if sha256(&zip)? != expected {
        return Err("the download isn't the released file".to_owned());
    }
    ditto(&["-x", "-k"], &zip, dir)?;
    Ok(dir.join("tinydictate.app"))
}

/// The SHA-256 that `sums` (as `sha256sum` writes them) gives for `name`.
fn checksum_of(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.split_once(char::is_whitespace)?;
        (file.trim().trim_start_matches('*') == name).then(|| hash.to_lowercase())
    })
}

fn sha256(path: &Path) -> Result<String, String> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    Ok(Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect())
}

/// Copies the running app to the kept versions.
fn keep(tag: &str, bundle: &Path) -> Result<(), String> {
    let dir = versions().join(tag);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    ditto(&[], bundle, &dir.join("tinydictate.app"))
}

/// Removes the kept versions beyond the most recent `KEEP`, and the one now installed.
fn prune(installed: &str) {
    let _ = fs::remove_dir_all(versions().join(installed));
    let Ok(entries) = fs::read_dir(versions()) else { return };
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

/// Swaps the app `bundle` for `app`; the running app goes on from the old one, gone once it exits.
fn replace(app: &Path, bundle: &Path) -> Result<(), String> {
    let staged = bundle.with_extension("app.new");
    let old = bundle.with_extension("app.old");
    let _ = fs::remove_dir_all(&staged);
    let _ = fs::remove_dir_all(&old);
    ditto(&[], app, &staged).map_err(|e| writable(bundle, &e))?;
    if let Err(e) = fs::rename(bundle, &old) {
        let _ = fs::remove_dir_all(&staged);
        return Err(writable(bundle, &e.to_string()));
    }
    if let Err(e) = fs::rename(&staged, bundle) {
        let _ = fs::rename(&old, bundle);
        return Err(writable(bundle, &e.to_string()));
    }
    let _ = fs::remove_dir_all(old);
    Ok(())
}

fn writable(bundle: &Path, e: &str) -> String {
    format!("can't replace {} ({e}): put tinydictate where you can write, or update it by hand", bundle.display())
}

fn ditto(flags: &[&str], from: &Path, to: &Path) -> Result<(), String> {
    let out = Command::new("/usr/bin/ditto").args(flags).arg(from).arg(to).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
}

/// The app the running program is in.
fn running_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| e.to_string())?;
    let path = exe.to_string_lossy();
    if path.contains("/AppTranslocation/") {
        return Err("tinydictate runs from the read-only copy macOS makes of a downloaded app: move it to \
                    Applications, open it from there and try again"
            .to_owned());
    }
    let end = path.find(".app/Contents/MacOS/").ok_or("tinydictate isn't running from an app")?;
    Ok(PathBuf::from(&path[..end + ".app".len()]))
}

fn versions() -> PathBuf {
    files::root().join("versions")
}

fn kept_app(tag: &str) -> PathBuf {
    versions().join(tag).join("tinydictate.app")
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
            release("v0.3.0", false),
            release("v0.4.0-rc.1", true),
            release("v0.3.1", false),
            release("junk", false),
            Release { tag: "v0.5.0".into(), prerelease: false, draft: true },
        ];
        assert_eq!(listed(&all, Channel::Stable), ["v0.3.1", "v0.3.0"]);
        assert_eq!(listed(&all, Channel::ReleaseCandidate), ["v0.4.0-rc.1", "v0.3.1", "v0.3.0"]);
    }

    #[test]
    fn checksums_are_read_as_sha256sum_writes_them() {
        let sums = "abc123  tinydictate-mac.zip\ndef456 *other.zip\n";
        assert_eq!(checksum_of(sums, ASSET).as_deref(), Some("abc123"));
        assert_eq!(checksum_of(sums, "other.zip").as_deref(), Some("def456"));
        assert_eq!(checksum_of(sums, "missing"), None);
    }
}
