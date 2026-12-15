//! Everything you've dictated, one JSON object per line in history.jsonl.
//! The engine appends; the window reads, deletes and clears.

use crate::config;
use serde::{Deserialize, Serialize};
use std::io::Write;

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
    if let Ok(line) = serde_json::to_string(e) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(config::history_path()) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Oldest first. Lines that don't parse are skipped.
pub fn load() -> Vec<Entry> {
    std::fs::read_to_string(config::history_path())
        .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

fn write_all(entries: &[Entry]) {
    let mut out = String::new();
    for e in entries {
        if let Ok(l) = serde_json::to_string(e) {
            out.push_str(&l);
            out.push('\n');
        }
    }
    let tmp = config::history_path().with_extension("jsonl.tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::rename(&tmp, config::history_path());
    }
}

pub fn delete(t: i64) {
    let mut all = load();
    all.retain(|e| e.t != t);
    write_all(&all);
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

/// `day_start_ms` is local midnight today; the week is the last 7 days including today.
pub fn stats(entries: &[Entry], day_start_ms: i64) -> Stats {
    let week_start = day_start_ms - 6 * 86_400_000;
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
        let e = |t, text: &str, ms| Entry { t, text: text.into(), lang: "en".into(), app: "x".into(), audio_ms: ms };
        let all = vec![e(day - 10 * 86_400_000, "one two", 1000), e(day + 5, "three four five six", 2000)];
        let s = stats(&all, day);
        assert_eq!(s.total, 6);
        assert_eq!(s.today, 4);
        assert_eq!(s.week, 4);
        assert!((s.wpm - 120.0).abs() < 0.01);
    }
}
