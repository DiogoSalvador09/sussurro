//! Everything you've dictated, one JSON object per line in history.jsonl.
//! The engine appends; the window reads, deletes and clears.

use crate::config;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    /// Unix time in milliseconds; also the entry's id.
    pub t: i64,
    pub text: String,
    /// "en" or "pt".
    pub lang: String,
    /// The app the text went into, e.g. "Discord".
    pub app: String,
    /// How long you spoke, in milliseconds.
    pub audio_ms: u64,
    /// On Auto: how sure it was that you spoke Portuguese (0..1), to tune the pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang_p: Option<f32>,
    /// Words the dictionary or snippets fixed in this dictation.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fixes: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The language of your last dictation into `app` if it was in the last
/// `within_ms`, read from the end of the history (cheap at any size).
pub fn recent_lang(app: &str, within_ms: i64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    if app.is_empty() {
        return None;
    }
    let mut f = std::fs::File::open(config::history_path()).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(32 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let cutoff = now_ms() - within_ms;
    parse(&buf).into_iter().rev().take_while(|e| e.t >= cutoff).find(|e| e.app == app && !e.lang.is_empty()).map(|e| e.lang)
}

impl Entry {
    pub fn words(&self) -> usize {
        self.text.split_whitespace().count()
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn append(e: &Entry) {
    let _ = std::fs::create_dir_all(config::data_dir());
    append_to(&config::history_path(), e);
}

fn append_to(path: &Path, e: &Entry) {
    if let Ok(line) = serde_json::to_string(e) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Oldest first. Lines that don't parse are skipped.
fn parse(bytes: &[u8]) -> Vec<Entry> {
    String::from_utf8_lossy(bytes).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Reads the history from byte `from` on, up to the last complete line.
/// Returns the new entries and where the next read should start, or None when
/// the file can't be continued from there (it shrank, or was rewritten), in
/// which case the caller reads it all again with `read_from(0)`.
pub fn read_from(from: u64) -> Option<(Vec<Entry>, u64)> {
    read_from_path(&config::history_path(), from)
}

fn read_from_path(path: &Path, from: u64) -> Option<(Vec<Entry>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len < from {
        return None;
    }
    // What we read last time ended with a newline; if that byte isn't one any
    // more, the file was rewritten under us.
    let start = from.saturating_sub(1);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    if from > 0 && buf.first() != Some(&b'\n') {
        return None;
    }
    let body = if from > 0 { &buf[1..] } else { &buf[..] };
    let complete = body.iter().rposition(|&b| b == b'\n').map(|i| i + 1).unwrap_or(0);
    Some((parse(&body[..complete]), from + complete as u64))
}

fn write_all(path: &Path, entries: &[Entry]) -> bool {
    let mut out = String::new();
    for e in entries {
        if let Ok(l) = serde_json::to_string(e) {
            out.push_str(&l);
            out.push('\n');
        }
    }
    let tmp = path.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, out).is_err() {
        return false;
    }
    // The engine opens the file only for a moment to append, so retry briefly.
    for _ in 0..10 {
        if std::fs::rename(&tmp, path).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Removes the entry with this time and text. Re-reads the file and only
/// swaps in the rewritten copy if nothing was appended meanwhile (else tries
/// again), so a dictation that lands during the delete is never lost.
pub fn delete(t: i64, text: &str) {
    delete_in(&config::history_path(), t, text);
}

fn delete_in(path: &Path, t: i64, text: &str) {
    for _ in 0..5 {
        let Ok(bytes) = std::fs::read(path) else { return };
        let mut all = parse(&bytes);
        let before = all.len();
        all.retain(|e| !(e.t == t && e.text == text));
        if all.len() == before {
            return;
        }
        let now = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if now != bytes.len() as u64 {
            continue;
        }
        if write_all(path, &all) {
            return;
        }
    }
}

/// Changes the text of entries in place: each `(t, old, new)` turns the entry
/// with time `t` and text `old` into `new`. Same safe rewrite as `delete` (a
/// dictation that lands meanwhile is kept). Returns how many entries changed.
pub fn replace_texts(changes: &[(i64, String, String)]) -> usize {
    replace_in(&config::history_path(), changes)
}

fn replace_in(path: &Path, changes: &[(i64, String, String)]) -> usize {
    for _ in 0..5 {
        let Ok(bytes) = std::fs::read(path) else { return 0 };
        let mut all = parse(&bytes);
        let mut n = 0;
        for e in &mut all {
            if let Some((_, _, new)) = changes.iter().find(|(t, old, _)| e.t == *t && e.text == *old) {
                e.text = new.clone();
                n += 1;
            }
        }
        if n == 0 {
            return 0;
        }
        let now = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if now != bytes.len() as u64 {
            continue;
        }
        if write_all(path, &all) {
            return n;
        }
    }
    0
}

pub fn clear() {
    let _ = std::fs::remove_file(config::history_path());
}

/// When the file last changed, so the window only re-reads it when needed.
pub fn modified() -> Option<std::time::SystemTime> {
    std::fs::metadata(config::history_path()).and_then(|m| m.modified()).ok()
}

/// Typing speed used for "time saved": an average person types ~40 words a minute.
pub const TYPING_WPM: f64 = 40.0;

#[derive(Default, Debug, Clone, Copy)]
pub struct Stats {
    pub today: usize,
    pub week: usize,
    pub total: usize,
    pub dictations: usize,
    /// Your speaking speed across everything, in words per minute.
    pub wpm: f64,
    /// Minutes saved compared with typing at TYPING_WPM.
    pub minutes_saved: f64,
}

/// `day_start_ms` is local midnight today, `week_start_ms` local midnight six days
/// earlier (the week is the last 7 days including today).
pub fn stats(entries: &[Entry], day_start_ms: i64, week_start_ms: i64) -> Stats {
    let week_start = week_start_ms;
    let mut s = Stats::default();
    let mut audio_ms = 0u64;
    for e in entries {
        let n = e.words();
        s.total += n;
        s.dictations += 1;
        audio_ms += e.audio_ms;
        if e.t >= day_start_ms {
            s.today += n;
        }
        if e.t >= week_start {
            s.week += n;
        }
    }
    let speak_min = audio_ms as f64 / 60_000.0;
    if speak_min > 0.0 {
        s.wpm = s.total as f64 / speak_min;
    }
    s.minutes_saved = (s.total as f64 / TYPING_WPM - speak_min).max(0.0);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stats_count() {
        let day = 1_000_000_000_000;
        let e = |t, text: &str, ms| Entry { t, text: text.into(), lang: "en".into(), app: "x".into(), audio_ms: ms, lang_p: None, fixes: 0 };
        let all = vec![e(day - 10 * 86_400_000, "one two", 1000), e(day + 5, "three four five six", 2000)];
        let s = stats(&all, day, day - 6 * 86_400_000);
        assert_eq!(s.total, 6);
        assert_eq!(s.today, 4);
        assert_eq!(s.week, 4);
        assert!((s.wpm - 120.0).abs() < 0.01);
    }

    #[test]
    fn appended_reads() {
        let dir = std::env::temp_dir().join(format!("sussurro-hist-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("history.jsonl");
        let _ = std::fs::remove_file(&path);
        let e = |t, text: &str| Entry { t, text: text.into(), lang: "en".into(), app: String::new(), audio_ms: 1, lang_p: None, fixes: 0 };
        append_to(&path, &e(1, "a"));
        let (first, at) = read_from_path(&path, 0).unwrap();
        assert_eq!(first.len(), 1);
        append_to(&path, &e(2, "b"));
        let (more, at2) = read_from_path(&path, at).unwrap();
        assert_eq!(more, vec![e(2, "b")]);
        append_to(&path, &e(2, "c"));
        delete_in(&path, 2, "b");
        let left = parse(&std::fs::read(&path).unwrap());
        assert_eq!(left.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), vec!["a", "c"]);
        assert!(read_from_path(&path, at2 + 10).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replaces_text_in_place() {
        let dir = std::env::temp_dir().join(format!("sussurro-hist-fix-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("history.jsonl");
        let _ = std::fs::remove_file(&path);
        let e = |t, text: &str| Entry { t, text: text.into(), lang: "en".into(), app: "Code".into(), audio_ms: 9, lang_p: Some(0.2), fixes: 1 };
        append_to(&path, &e(1, "ask Higsfield"));
        append_to(&path, &e(2, "Higsfield, again"));
        append_to(&path, &e(3, "untouched"));
        let n = replace_in(&path, &[(1, "ask Higsfield".into(), "ask Higgsfield".into()), (2, "Higsfield, again".into(), "Higgsfield, again".into())]);
        assert_eq!(n, 2);
        let all = parse(&std::fs::read(&path).unwrap());
        assert_eq!(all, vec![e(1, "ask Higgsfield"), e(2, "Higgsfield, again"), e(3, "untouched")]);
        // The old text no longer matches: nothing changes (an undo after another edit).
        assert_eq!(replace_in(&path, &[(1, "ask Higsfield".into(), "x".into())]), 0);
        // And back (Undo).
        assert_eq!(replace_in(&path, &[(1, "ask Higgsfield".into(), "ask Higsfield".into())]), 1);
        assert_eq!(parse(&std::fs::read(&path).unwrap())[0].text, "ask Higsfield");
        assert!(!path.with_extension("jsonl.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
