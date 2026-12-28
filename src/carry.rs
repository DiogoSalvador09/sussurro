//! Carrying the sentence on: when you stop talking mid-sentence and dictate
//! again a moment later in the same place, the new piece joins the old one:
//! a space in front, a lowercase start (names and your words keep their
//! capitals) and the full stop the last piece ended on taken back.
//!
//! Works without reading the screen, so terminals get it too. It only
//! happens when nothing was typed and no other window was used in between.

use std::time::{Duration, Instant};

/// How long after a dictation the next one still carries it on.
pub const WINDOW: Duration = Duration::from_secs(20);

/// What Sussurro last typed.
#[derive(Clone, Debug)]
pub struct Last {
    pub window: isize,
    pub at: Instant,
    /// `hotkey::typed_count()` right after it went in.
    pub typed: u32,
    /// The sentence was left open (it trailed off, or had no closing mark).
    pub open: bool,
    /// It ends on a "." that stood in for a trailing "...": take it back.
    pub dot: bool,
    /// The writing style left out its closing full stop (`full_stop_first`).
    pub cut: bool,
    /// How it ended, to see that the cursor is still there (`still_there`).
    pub tail: String,
}

/// The last letters and digits of `text`: spaces and marks may change on the way in.
pub fn tail(text: &str) -> String {
    let t: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    t[t.len().saturating_sub(12)..].iter().collect()
}

/// Is the cursor still right after the last dictation? A click elsewhere types
/// nothing, so `carries` can't see it. `before` is the text before the cursor;
/// when nothing could be read there, it is taken to be.
pub fn still_there(last: &Last, before: &str) -> bool {
    let b = tail(before);
    b.is_empty() || last.tail.is_empty() || b.ends_with(&last.tail) || last.tail.ends_with(&b)
}

/// Turns a trailing "..." into "." and says whether the sentence was left open.
/// Returns (text, open, dot).
pub fn finish(text: &str) -> (String, bool, bool) {
    let t = text.trim_end();
    if let Some(body) = t.strip_suffix("...") {
        let body = body.trim_end_matches('.').trim_end();
        if body.is_empty() {
            return (String::new(), false, false);
        }
        return (format!("{body}."), true, true);
    }
    let closed = t.ends_with(['.', '!', '?', '…', '"', '”', ')']);
    (t.to_string(), !closed && !t.is_empty(), false)
}

/// Does a dictation now, into `window`, carry on `last`?
pub fn carries(last: Option<&Last>, window: isize, now: Instant, typed: u32) -> bool {
    match last {
        Some(l) => l.open && l.window == window && l.typed == typed && now.duration_since(l.at) <= WINDOW,
        None => false,
    }
}

/// Does the full stop the style left out go in now, before another sentence in
/// the same message? `before`: the text before the cursor, None when it can't
/// be read (or is a terminal's, which wraps and has prompts).
pub fn full_stop_first(last: Option<&Last>, before: Option<&str>, window: isize, now: Instant, typed: u32) -> bool {
    let Some(l) = last.filter(|l| l.cut && l.window == window) else { return false };
    match before {
        // Right after the last dictation, however long ago that was.
        Some(b) => b.ends_with(char::is_alphanumeric) && !l.tail.is_empty() && tail(b).ends_with(&l.tail),
        None => l.typed == typed && now.duration_since(l.at) <= WINDOW,
    }
}

/// The new piece, joined to the open sentence before it.
pub fn continue_text(text: &str, keep: &[&str]) -> String {
    let body = text.trim_start();
    if body.is_empty() {
        return String::new();
    }
    let body = if crate::context::keeps_capital(body, keep) { body.to_string() } else { crate::context::lowercase_first(body) };
    if body.starts_with([',', '.', ';', ':', '!', '?']) { body } else { format!(" {body}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(open: bool, ago: u64, typed: u32) -> Last {
        Last { window: 7, at: Instant::now() - Duration::from_secs(ago), typed, open, dot: open, cut: !open, tail: tail("what are you") }
    }

    #[test]
    fn trailing_pause_is_left_open() {
        assert_eq!(finish("so I was thinking..."), ("so I was thinking.".into(), true, true));
        assert_eq!(finish("Done."), ("Done.".into(), false, false));
        assert_eq!(finish("Really?"), ("Really?".into(), false, false));
        assert_eq!(finish("and then we went"), ("and then we went".into(), true, false));
        assert_eq!(finish("wait …"), ("wait …".into(), false, false));
    }

    #[test]
    fn carries_only_when_nothing_happened_in_between() {
        let now = Instant::now();
        assert!(carries(Some(&last(true, 3, 5)), 7, now, 5));
        assert!(!carries(Some(&last(false, 3, 5)), 7, now, 5), "closed sentence");
        assert!(!carries(Some(&last(true, 3, 5)), 8, now, 5), "other window");
        assert!(!carries(Some(&last(true, 3, 5)), 7, now, 6), "a key was typed (Enter too)");
        assert!(!carries(Some(&last(true, 25, 5)), 7, now, 5), "too long ago");
        assert!(!carries(None, 7, now, 5));
    }

    #[test]
    fn the_full_stop_goes_back_between_two_sentences() {
        let now = Instant::now();
        let l = last(false, 3, 5);
        let old = last(false, 300, 5);
        assert!(full_stop_first(Some(&l), Some("so what are you"), 7, now, 5));
        assert!(full_stop_first(Some(&old), Some("so what are you"), 7, now, 9), "still right there");
        assert!(!full_stop_first(Some(&l), Some(""), 7, now, 5), "sent: the box is empty");
        assert!(!full_stop_first(Some(&l), Some("so what are you."), 7, now, 6), "you typed it");
        assert!(!full_stop_first(Some(&l), Some("so what are you\n"), 7, now, 5), "a new line");
        assert!(!full_stop_first(Some(&l), Some("so what"), 7, now, 5), "clicked elsewhere");
        assert!(full_stop_first(Some(&l), None, 7, now, 5));
        assert!(!full_stop_first(Some(&l), None, 7, now, 6), "Enter was pressed");
        assert!(!full_stop_first(Some(&old), None, 7, now, 5), "too long ago");
        assert!(!full_stop_first(Some(&l), None, 8, now, 5), "other window");
        assert!(!full_stop_first(Some(&last(true, 3, 5)), None, 7, now, 5), "nothing was left out");
        assert!(!full_stop_first(None, None, 7, now, 5));
    }

    #[test]
    fn a_click_elsewhere_ends_the_carry() {
        let l = last(true, 3, 5);
        assert!(still_there(&l, "I don't understand what are you"));
        assert!(still_there(&l, "I don't understand what are you. "));
        assert!(still_there(&l, ""), "nothing readable: as before");
        assert!(!still_there(&l, "I don't underst"), "clicked inside a word");
        assert!(!still_there(&l, "I don't understand what are"));
    }

    #[test]
    fn joins_lowercase_but_keeps_names() {
        assert_eq!(continue_text("And then we left.", &[]), " and then we left.");
        assert_eq!(continue_text("I think so.", &[]), " I think so.");
        assert_eq!(continue_text("Lisboa is far.", &["Lisboa"]), " Lisboa is far.");
        assert_eq!(continue_text("NASA called.", &[]), " NASA called.");
        assert_eq!(continue_text(", right?", &[]), ", right?");
    }
}
