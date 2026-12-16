//! Update check and self-update from GitHub Releases.
//!
//! The engine calls [`check_if_due`] in the background (at most every 5 minutes); it
//! asks GitHub for the latest release and remembers the answer in
//! `%LOCALAPPDATA%\sussurro\update.json`. The window reads that file through
//! [`available`] and, when you say yes, calls [`apply`], which downloads the new
//! exe, checks its SHA-256, swaps it in place and restarts Sussurro.
//!
//! Release contract (do not rename): tags like `v1.0.1`, with two assets,
//! `sussurro-windows-x64.exe` and `sussurro-windows-x64.exe.sha256` (the
//! lowercase hex SHA-256 of the exe, optionally followed by a file name).

use crate::config;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const REPO: &str = "DiogoSalvador09/sussurro";

/// The exe asset on each release.
pub const EXE_ASSET: &str = "sussurro-windows-x64.exe";
/// The checksum asset on each release.
pub const SHA_ASSET: &str = "sussurro-windows-x64.exe.sha256";

/// What the running exe is renamed to while the new one takes its place.
/// Deleted on the next start by [`cleanup_old`].
pub const OLD_EXE: &str = "sussurro.old.exe";
/// Download in progress, next to the installed exe.
const PART_EXE: &str = "sussurro.new.exe.part";

/// Automatic checks happen at most this often. Each one sends the ETag of the
/// last answer, so "nothing new" comes back as 304, which GitHub doesn't count
/// against its 60-an-hour limit for unauthenticated requests.
const CHECK_EVERY_SECS: u64 = 5 * 60;
const USER_AGENT: &str = "sussurro-updater";

/// "Later" hides the banner for this long.
const REMIND_AFTER_SECS: u64 = 24 * 60 * 60;

/// A newer release that you have not skipped or put off.
#[derive(Clone, Debug, PartialEq)]
pub struct Available {
    /// "1.0.1" (no leading v).
    pub version: String,
    /// The release notes (GitHub markdown).
    pub notes: String,
    /// The release page on GitHub.
    pub page_url: String,
}

/// The version of this exe, from Cargo.toml.
pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// ------------------------------------------------------------ update.json --

/// Everything remembered between checks. Every field has a default so an old
/// or hand-edited file never breaks the app.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
struct State {
    /// Unix seconds of the last check attempt, successful or not.
    checked_at: u64,
    /// Latest release seen, without the leading 'v'. Empty = none known.
    version: String,
    notes: String,
    page_url: String,
    exe_url: String,
    sha_url: String,
    /// Version you chose to skip: not offered again (a newer one still is).
    skipped: String,
    /// Version you said "Later" to, hidden until `later_until` (Unix seconds).
    later: String,
    later_until: u64,
    /// Version the engine already showed a balloon for.
    notified: String,
    /// Short reason the last check failed (offline, rate limit, ...). Empty on success.
    last_error: String,
    /// GitHub's ETag for the last full answer: sent back so an unchanged release costs nothing.
    etag: String,
}

fn state_path() -> PathBuf {
    config::data_dir().join("update.json")
}

fn load() -> State {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Written to a temp file and renamed, so the engine and the window never read half a file.
fn save(s: &State) {
    let _ = std::fs::create_dir_all(config::data_dir());
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = write_atomic(&state_path(), text.as_bytes());
    }
}

/// Writes `path` through a temp file next to it and a rename, so a reader sees
/// the old contents or the new, never half. The temp name has this process's
/// id, so the engine and the window never write the same temp file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ------------------------------------------------------------- versions --

/// "v1.2.3" / "1.2" / "1.2.3-beta.1" -> ([1, 2, 3], is_prerelease).
/// Returns None for anything that isn't a version.
fn parse_version(v: &str) -> Option<([u64; 3], bool)> {
    let v = v.trim();
    let v = v.strip_prefix('v').or_else(|| v.strip_prefix('V')).unwrap_or(v);
    // Build metadata ("+abc") never matters for ordering.
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, _)) => (c, true),
        None => (v, false),
    };
    let mut out = [0u64; 3];
    let mut n = 0;
    for part in core.split('.') {
        if n == 3 {
            return None;
        }
        out[n] = part.parse().ok()?;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    Some((out, pre))
}

/// True when `candidate` is a newer version than `base`.
/// A pre-release counts as older than the same version without a tag
/// (1.0.1-beta < 1.0.1), and a pre-release is never offered as an update.
pub(crate) fn is_newer(candidate: &str, base: &str) -> bool {
    let (Some((c, c_pre)), Some((b, b_pre))) = (parse_version(candidate), parse_version(base)) else {
        return false;
    };
    if c_pre {
        return false;
    }
    c > b || (c == b && b_pre)
}

/// Same version, ignoring a leading 'v'.
fn same_version(a: &str, b: &str) -> bool {
    match (parse_version(a), parse_version(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

fn strip_v(tag: &str) -> String {
    let t = tag.trim();
    t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t).to_string()
}

fn available_from(s: &State, current: &str, now: u64) -> Option<Available> {
    if s.version.is_empty() || !is_newer(&s.version, current) {
        return None;
    }
    if !s.skipped.is_empty() && same_version(&s.version, &s.skipped) {
        return None;
    }
    // "Later" lasts a day; a clock set backwards doesn't make it last longer.
    if !s.later.is_empty()
        && same_version(&s.version, &s.later)
        && now < s.later_until
        && s.later_until - now <= REMIND_AFTER_SECS
    {
        return None;
    }
    Some(Available { version: s.version.clone(), notes: s.notes.clone(), page_url: s.page_url.clone() })
}

/// Forgets "Skip" and "Later": you asked for a check yourself, so show what it finds.
fn clear_choices(s: &mut State) {
    s.skipped.clear();
    s.later.clear();
    s.later_until = 0;
}

// ---------------------------------------------------------------- public --

/// A newer release from the last check, unless you skipped that version or
/// said "Later" to it in the last 24 hours.
/// Reads update.json only; never touches the network.
pub fn available() -> Option<Available> {
    available_from(&load(), current(), now_secs())
}

/// "Skip this version": don't offer it again (a newer one will still be offered,
/// and checking by hand shows it again).
pub fn skip(version: &str) {
    let mut s = load();
    s.skipped = strip_v(version);
    save(&s);
}

/// "Later": hide this version for 24 hours, then offer it again.
pub fn remind_later(version: &str) {
    let mut s = load();
    s.later = strip_v(version);
    s.later_until = now_secs() + REMIND_AFTER_SECS;
    save(&s);
}

/// Blocking. Asks GitHub at most once every 5 minutes; every failure is silent.
pub fn check_if_due() {
    // A little early, so a loop that wakes every CHECK_EVERY_SECS never skips a turn.
    check_if_older_than(CHECK_EVERY_SECS - 30);
}

/// Blocking. Asks GitHub unless the last check is younger than `secs`
/// (the window uses a short limit, so opening it finds a new release at once).
pub fn check_if_older_than(secs: u64) {
    let s = load();
    let now = now_secs();
    // A clock moved backwards also counts as due.
    if s.checked_at != 0 && now >= s.checked_at && now - s.checked_at < secs {
        return;
    }
    let _ = check(false);
}

/// Blocking. Asks GitHub right now, ignoring the time limit. You asked for it,
/// so a version you skipped or put off is shown again.
/// Ok(None) = up to date (or no release published yet).
pub fn check_now() -> Result<Option<Available>, String> {
    check(true).0
}

/// [`check_now`] plus a one-line human description of what GitHub said, for the CLI.
pub fn check_detailed() -> (Result<Option<Available>, String>, String) {
    check(true)
}

/// Asks GitHub and records the answer. `by_hand` clears "Skip" and "Later".
fn check(by_hand: bool) -> (Result<Option<Available>, String>, String) {
    // A check by hand always gets the full answer; automatic ones may get "not modified".
    let etag = if by_hand { String::new() } else { load().etag };
    let fetched = fetch_latest(&etag);
    // Read the file again after the network call: the window may have saved a
    // "Later" or "Skip" while GitHub was answering, and that must not be lost.
    let mut s = load();
    s.checked_at = now_secs();
    if by_hand {
        clear_choices(&mut s);
    }
    match fetched {
        Ok(Fetched::NotModified) if !s.version.is_empty() => {
            s.last_error.clear();
            save(&s);
            let detail = format!("latest release on GitHub: {} (unchanged; this is {})", s.version, current());
            (Ok(available_from(&s, current(), now_secs())), detail)
        }
        Ok(Fetched::NotModified) => {
            // Nothing stored to fall back on: forget the tag so the next check gets the full answer.
            s.etag.clear();
            save(&s);
            (Ok(None), "GitHub said unchanged, nothing stored yet".into())
        }
        Ok(Fetched::Release(r, etag)) => {
            s.etag = etag;
            s.version = strip_v(&r.tag);
            s.notes = r.notes;
            s.page_url = r.page_url;
            s.exe_url = r.exe_url.unwrap_or_default();
            s.sha_url = r.sha_url.unwrap_or_default();
            s.last_error.clear();
            save(&s);
            let detail = format!("latest release on GitHub: {} (this is {})", s.version, current());
            (Ok(available_from(&s, current(), now_secs())), detail)
        }
        Ok(Fetched::NoRelease) => {
            // 404: the repository has no published release yet.
            s.etag.clear();
            s.version.clear();
            s.notes.clear();
            s.page_url.clear();
            s.exe_url.clear();
            s.sha_url.clear();
            s.last_error.clear();
            save(&s);
            (Ok(None), "no release published yet (GitHub answered 404)".into())
        }
        Err(e) => {
            s.last_error = e.clone();
            save(&s);
            (Err(e.clone()), e)
        }
    }
}

// ---------------------------------------------------------------- GitHub --

#[derive(Debug, PartialEq)]
struct Release {
    tag: String,
    notes: String,
    page_url: String,
    exe_url: Option<String>,
    sha_url: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Parses the JSON of GET /repos/{owner}/{repo}/releases/latest.
fn parse_release(json: &str) -> Result<Release, String> {
    let r: GhRelease = serde_json::from_str(json).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    if r.draft || r.prerelease {
        return Err("latest release is a draft or pre-release".into());
    }
    let url_of = |name: &str| r.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone());
    Ok(Release {
        exe_url: url_of(EXE_ASSET),
        sha_url: url_of(SHA_ASSET),
        tag: r.tag_name,
        notes: r.body.unwrap_or_default(),
        page_url: r.html_url,
    })
}

fn agent(global_timeout: Option<Duration>) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent(USER_AGENT)
        .timeout_global(global_timeout)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .build()
        .into()
}

enum Fetched {
    /// The latest release, and the ETag GitHub sent with it.
    Release(Release, String),
    /// 304: same as the answer with the ETag we sent.
    NotModified,
    /// 404: the repo has no release.
    NoRelease,
}

/// `etag`: from the last full answer, or "" to always get the full answer.
fn fetch_latest(etag: &str) -> Result<Fetched, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut req = agent(Some(Duration::from_secs(10)))
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if !etag.is_empty() {
        req = req.header("If-None-Match", etag);
    }
    match req.call() {
        Ok(r) if r.status().as_u16() == 304 => Ok(Fetched::NotModified),
        Ok(mut r) => {
            let tag = r.headers().get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
            let body = r.body_mut().read_to_string().map_err(|e| format!("couldn't read GitHub's answer: {e}"))?;
            parse_release(&body).map(|rel| Fetched::Release(rel, tag))
        }
        Err(ureq::Error::StatusCode(304)) => Ok(Fetched::NotModified),
        Err(ureq::Error::StatusCode(404)) => Ok(Fetched::NoRelease),
        Err(ureq::Error::StatusCode(403)) | Err(ureq::Error::StatusCode(429)) => {
            Err("GitHub rate limit reached, try again later".into())
        }
        Err(ureq::Error::StatusCode(c)) => Err(format!("GitHub answered HTTP {c}")),
        Err(e) => Err(format!("couldn't reach GitHub ({e})")),
    }
}

// ----------------------------------------------------------------- apply --

/// Lowercase hex of a SHA-256 digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The hash in a .sha256 file: the first word that is exactly 64 hex characters.
/// Accepts the bare hash (our release format), `sha256sum` output ("<hash>  <file>")
/// and PowerShell `Get-FileHash` text.
fn parse_sha_file(text: &str) -> Result<String, String> {
    text.split(|c: char| c.is_whitespace() || c == ':' || c == '*' || c == '\u{feff}')
        .find(|w| w.len() == 64 && w.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|w| w.to_ascii_lowercase())
        .ok_or_else(|| "the checksum file on GitHub is not a SHA-256".into())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).map_err(|e| format!("can't read the download: {e}"))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("can't read the download: {e}"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// Downloads `url` into `dest`, reporting 0..1.
fn download_to(url: &str, dest: &Path, progress: &impl Fn(f32)) -> Result<(), String> {
    // No overall time limit: the exe can take a while on a slow line.
    let resp = agent(None).get(url).call().map_err(|e| format!("download failed: {e}"))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let mut reader = resp.into_body().into_reader();
    let mut file = std::io::BufWriter::new(std::fs::File::create(dest).map_err(|e| format!("can't write the download: {e}"))?);
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("disk write failed: {e}"))?;
        done += n as u64;
        if let Some(t) = total.filter(|t| *t > 0) {
            progress((done as f32 / t as f32).min(1.0) * 0.98);
        }
    }
    file.flush().map_err(|e| format!("disk write failed: {e}"))?;
    if let Some(t) = total {
        if done != t {
            return Err(format!("download incomplete ({done} of {t} bytes)"));
        }
    }
    Ok(())
}

fn fetch_text(url: &str) -> Result<String, String> {
    let mut r = agent(Some(Duration::from_secs(20))).get(url).call().map_err(|e| format!("download failed: {e}"))?;
    r.body_mut().read_to_string().map_err(|e| format!("download failed: {e}"))
}

/// Downloads the latest release, checks its SHA-256, swaps it in for the
/// running exe, stops the engine and starts the new version. The caller (the
/// window) should exit right after this returns Ok.
///
/// `progress` gets 0.0..=1.0 while downloading.
pub fn apply(progress: impl Fn(f32)) -> Result<(), String> {
    // One update at a time: a second click (or a second caller) would fight
    // over the same download and exe.
    static RUNNING: AtomicBool = AtomicBool::new(false);
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("an update is already in progress".into());
    }
    let _running = Running;

    let exe = std::env::current_exe().map_err(|e| format!("can't find Sussurro's own file: {e}"))?;
    if crate::install::is_dev_build(&exe) {
        return Err("this is a development build; updates only apply to the installed app".into());
    }
    let dir = exe.parent().ok_or("can't find Sussurro's folder")?.to_path_buf();

    // Use what the last check found; ask again if it is missing the download links.
    let mut s = load();
    if s.exe_url.is_empty() || s.sha_url.is_empty() || !is_newer(&s.version, current()) {
        check(false).0?;
        s = load();
    }
    if !is_newer(&s.version, current()) {
        return Err("already up to date".into());
    }
    if s.exe_url.is_empty() || s.sha_url.is_empty() {
        return Err(format!("release {} has no Windows download", s.version));
    }

    progress(0.0);
    let part = dir.join(PART_EXE);
    let _ = std::fs::remove_file(&part);
    let result = (|| {
        let want = parse_sha_file(&fetch_text(&s.sha_url)?)?;
        download_to(&s.exe_url, &part, &progress)?;
        let got = sha256_file(&part)?;
        if got != want {
            return Err("the download is damaged (checksum mismatch); nothing was changed".to_string());
        }
        // Cheap sanity check that it is a Windows program at all.
        let mut head = [0u8; 2];
        std::fs::File::open(&part).and_then(|mut f| f.read_exact(&mut head)).map_err(|e| e.to_string())?;
        if &head != b"MZ" {
            return Err("the download is not a Windows program; nothing was changed".to_string());
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    progress(1.0);

    // Swap: Windows lets a running exe be renamed, just not overwritten.
    let old = dir.join(OLD_EXE);
    let _ = std::fs::remove_file(&old);
    let old = if old.exists() { dir.join(format!("sussurro.old.{}.exe", now_secs())) } else { old };
    std::fs::rename(&exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("can't move the current version aside: {e}")
    })?;
    if let Err(e) = std::fs::rename(&part, &exe) {
        // Put the current version back so Sussurro still starts.
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&part);
        return Err(format!("can't put the new version in place: {e}"));
    }
    // Same path, new icon: make Explorer drop the one it cached.
    crate::install::refresh_shell_icons(&exe);

    // Stop the engine (still the old version) and wait until it is gone, so
    // the new one doesn't find it running.
    crate::install::stop_engine(Duration::from_secs(10));

    // Start the new version with no arguments: it starts the engine and opens
    // the window. It first waits for this process (the old window) to exit,
    // because only one window may be open at a time.
    std::process::Command::new(&exe)
        .current_dir(&dir)
        .env(WAIT_PID_ENV, std::process::id().to_string())
        .spawn()
        .map_err(|e| format!("updated, but couldn't start the new version: {e}"))?;
    Ok(())
}

/// Set by [`apply`] on the new process: the old window's process id to wait for.
pub const WAIT_PID_ENV: &str = "SUSSURRO_WAIT_PID";

/// Called first thing in main: after an update, wait (up to 10 s) for the old
/// window to close so the new one can open.
pub fn wait_for_previous() {
    let Some(pid) = std::env::var(WAIT_PID_ENV).ok().and_then(|v| v.parse::<u32>().ok()) else { return };
    // Don't pass it on to the processes this one starts.
    // SAFETY: called at the top of main before any other thread exists.
    unsafe { std::env::remove_var(WAIT_PID_ENV) };
    crate::install::wait_for_pid(pid, Duration::from_secs(10));
}

/// Deletes what an update left behind next to the exe (the previous version
/// and any half-finished download). The previous version may still be running
/// for a moment, so this retries in the background for a few seconds.
pub fn cleanup_old() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent().map(Path::to_path_buf) else { return };
    let leftovers = move || -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
        rd.filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                (name.starts_with("sussurro.old") && name.ends_with(".exe")) || name == PART_EXE
            })
            .collect()
    };
    let mut left = leftovers();
    left.retain(|p| std::fs::remove_file(p).is_err());
    if left.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(500));
            left.retain(|p| p.exists() && std::fs::remove_file(p).is_err());
            if left.is_empty() {
                break;
            }
        }
    });
}

// --------------------------------------------------- engine notification --

/// For the engine: Some(version) when a newer, not-skipped release exists that
/// it hasn't shown a balloon for yet. Marks it as shown.
pub fn take_new_notification() -> Option<String> {
    let mut s = load();
    let a = available_from(&s, current(), now_secs())?;
    if same_version(&s.notified, &a.version) {
        return None;
    }
    s.notified = a.version.clone();
    save(&s);
    Some(a.version)
}

// ----------------------------------------------------------------- tests --

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing() {
        assert_eq!(parse_version("v1.2.3"), Some(([1, 2, 3], false)));
        assert_eq!(parse_version("1.2"), Some(([1, 2, 0], false)));
        assert_eq!(parse_version("V2"), Some(([2, 0, 0], false)));
        assert_eq!(parse_version("1.0.1-beta.2"), Some(([1, 0, 1], true)));
        assert_eq!(parse_version("1.0.1+build5"), Some(([1, 0, 1], false)));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
    }

    #[test]
    fn version_ordering() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("1.1.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.99.99"));
        assert!(is_newer("1.0.10", "1.0.9")); // numeric, not text
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
        // Pre-releases are older than the release and never offered.
        assert!(!is_newer("1.0.1-beta", "1.0.0"));
        assert!(is_newer("1.0.1", "1.0.1-rc.1"));
        assert!(!is_newer("garbage", "1.0.0"));
    }

    fn state(version: &str) -> State {
        State { version: version.into(), notes: "n".into(), page_url: "p".into(), ..Default::default() }
    }

    #[test]
    fn available_respects_skip() {
        let now = 1_000_000;
        assert_eq!(available_from(&state(""), "1.0.0", now), None);
        assert_eq!(available_from(&state("1.0.0"), "1.0.0", now), None);
        let a = available_from(&state("1.0.1"), "1.0.0", now).unwrap();
        assert_eq!(a.version, "1.0.1");
        let mut s = state("1.0.1");
        s.skipped = "1.0.1".into();
        assert_eq!(available_from(&s, "1.0.0", now), None);
        // Skipping 1.0.1 doesn't hide 1.0.2.
        let mut s = state("1.0.2");
        s.skipped = "1.0.1".into();
        assert!(available_from(&s, "1.0.0", now).is_some());
        // A check by hand shows a skipped version again.
        let mut s = state("1.0.1");
        s.skipped = "v1.0.1".into();
        clear_choices(&mut s);
        assert!(available_from(&s, "1.0.0", now).is_some());
    }

    #[test]
    fn later_lasts_a_day() {
        let now = 1_000_000;
        let mut s = state("1.0.1");
        s.later = "1.0.1".into();
        s.later_until = now + REMIND_AFTER_SECS;
        assert_eq!(available_from(&s, "1.0.0", now), None);
        assert_eq!(available_from(&s, "1.0.0", now + REMIND_AFTER_SECS - 1), None);
        assert!(available_from(&s, "1.0.0", now + REMIND_AFTER_SECS).is_some());
        // Only for that version.
        let mut t = s.clone();
        t.version = "1.0.2".into();
        assert!(available_from(&t, "1.0.0", now).is_some());
        // A clock moved far back doesn't stretch it past a day.
        assert!(available_from(&s, "1.0.0", now - REMIND_AFTER_SECS).is_some());
        clear_choices(&mut s);
        assert!(available_from(&s, "1.0.0", now).is_some());
    }

    #[test]
    fn atomic_write_replaces() {
        let dir = std::env::temp_dir().join(format!("sussurro-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("status.txt");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "v1.2.3" must name the version in Cargo.toml (the release workflow checks this too).
    fn tag_matches_version(tag: &str, version: &str) -> bool {
        tag.starts_with('v') && parse_version(tag).is_some() && strip_v(tag) == version
    }

    #[test]
    fn release_tag_check() {
        assert!(tag_matches_version("v1.0.2", "1.0.2"));
        assert!(!tag_matches_version("v1.0.1", "1.0.2"));
        assert!(!tag_matches_version("1.0.2", "1.0.2"));
        assert!(!tag_matches_version("v1.0", "1.0.0"));
        assert!(!tag_matches_version("vnext", "1.0.2"));
        // CI sets SUSSURRO_RELEASE_TAG to the tag being released (empty on main builds).
        if let Ok(tag) = std::env::var("SUSSURRO_RELEASE_TAG").map(|t| t.trim().to_string()).and_then(|t| if t.is_empty() { Err(std::env::VarError::NotPresent) } else { Ok(t) }) {
            assert!(tag_matches_version(&tag, current()), "tag {tag} but Cargo.toml says {}", current());
        }
    }

    #[test]
    fn parses_github_release() {
        // Trimmed sample of GitHub's /releases/latest answer.
        let json = r#"{
          "url": "https://api.github.com/repos/DiogoSalvador09/sussurro/releases/1",
          "html_url": "https://github.com/DiogoSalvador09/sussurro/releases/tag/v1.0.1",
          "id": 1,
          "tag_name": "v1.0.1",
          "name": "Sussurro 1.0.1",
          "draft": false,
          "prerelease": false,
          "body": "- Faster start\r\n- Fixes",
          "assets": [
            {"name": "sussurro-windows-x64.exe.sha256", "size": 64,
             "browser_download_url": "https://github.com/DiogoSalvador09/sussurro/releases/download/v1.0.1/sussurro-windows-x64.exe.sha256"},
            {"name": "sussurro-windows-x64.exe", "size": 12345678,
             "browser_download_url": "https://github.com/DiogoSalvador09/sussurro/releases/download/v1.0.1/sussurro-windows-x64.exe"}
          ]
        }"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.tag, "v1.0.1");
        assert_eq!(strip_v(&r.tag), "1.0.1");
        assert_eq!(r.notes, "- Faster start\r\n- Fixes");
        assert_eq!(r.page_url, "https://github.com/DiogoSalvador09/sussurro/releases/tag/v1.0.1");
        assert!(r.exe_url.unwrap().ends_with("/v1.0.1/sussurro-windows-x64.exe"));
        assert!(r.sha_url.unwrap().ends_with("/v1.0.1/sussurro-windows-x64.exe.sha256"));

        // No body, no assets: still parses, links just missing.
        let r = parse_release(r#"{"tag_name":"v2.0.0","html_url":"h","body":null,"assets":[]}"#).unwrap();
        assert_eq!(r.notes, "");
        assert_eq!(r.exe_url, None);

        assert!(parse_release(r#"{"tag_name":"v2.0.0","prerelease":true}"#).is_err());
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
    }

    /// Network: the same parse + download + SHA-256 path as `apply`, against a
    /// public repo that publishes `.sha256` assets (Sussurro has no release yet).
    /// Run with `cargo test --release -- --ignored`.
    #[test]
    #[ignore]
    fn live_download_and_verify() {
        let mut r = agent(Some(Duration::from_secs(10)))
            .get("https://api.github.com/repos/BurntSushi/ripgrep/releases/latest")
            .header("Accept", "application/vnd.github+json")
            .call()
            .unwrap();
        let json = r.body_mut().read_to_string().unwrap();
        let rel: GhRelease = serde_json::from_str(&json).unwrap();
        let zip = rel.assets.iter().find(|a| a.name.ends_with("x86_64-pc-windows-msvc.zip")).unwrap();
        let sha = rel.assets.iter().find(|a| a.name == format!("{}.sha256", zip.name)).unwrap();
        let want = parse_sha_file(&fetch_text(&sha.browser_download_url).unwrap()).unwrap();
        let dest = std::env::temp_dir().join(format!("sussurro-live-{}.part", std::process::id()));
        let last = std::cell::Cell::new(0.0f32);
        download_to(&zip.browser_download_url, &dest, &|p| last.set(p)).unwrap();
        assert!(last.get() > 0.9);
        assert_eq!(sha256_file(&dest).unwrap(), want);
        let _ = std::fs::remove_file(&dest);
    }

    #[test]
    fn sha_file_and_hex() {
        let h = "a".repeat(64);
        assert_eq!(parse_sha_file(&format!("{h}\n")).unwrap(), h);
        assert_eq!(parse_sha_file(&format!("{}  sussurro-windows-x64.exe\r\n", h.to_uppercase())).unwrap(), h);
        assert_eq!(parse_sha_file(&format!("\u{feff}{h}")).unwrap(), h);
        assert_eq!(parse_sha_file(&format!("SHA256 hash of x.zip:\r\n{h}\r\n")).unwrap(), h);
        assert!(parse_sha_file(&"a".repeat(65)).is_err());
        assert!(parse_sha_file("abc").is_err());
        assert!(parse_sha_file("").is_err());

        use sha2::{Digest, Sha256};
        assert_eq!(
            hex(&Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
