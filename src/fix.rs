//! Fix a word right in History: the pure part. Splits a dictation into the words
//! you can click (punctuation left out), puts your spelling in their place
//! (punctuation kept), decides what goes into the dictionary, and finds the
//! same mistake in other dictations.
//!
//! The dictionary rules are the ones learning from corrections uses (learn.rs):
//! common words are never added or replaced, and a misheard -> right
//! replacement is stored only for a single, uncommon word of 3+ letters.

use crate::learn::{is_common, valid_word};
use crate::words::{Word, Words, replace_phrase};
use std::ops::Range;

/// One clickable word: where its letters are, in bytes (for editing) and in
/// chars (for finding it on screen). Punctuation around it is not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub bytes: Range<usize>,
    pub chars: Range<usize>,
}

/// The words of `text`, in order. A word is a run of non-space characters
/// without the punctuation at either end ("(Higsfield)," -> "Higsfield");
/// punctuation inside stays ("Node.js", "O'Neil"). Pieces with no letter or
/// digit at all ("-", "...") are not words.
pub fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().enumerate().peekable();
    while let Some((ci, (bi, c))) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        // One whitespace-separated token: remember where its letters start and end.
        let mut first: Option<(usize, usize)> = None;
        let mut last: Option<(usize, usize)> = None;
        let mut take = |ci: usize, bi: usize, c: char| {
            if c.is_alphanumeric() {
                if first.is_none() {
                    first = Some((ci, bi));
                }
                last = Some((ci + 1, bi + c.len_utf8()));
            }
        };
        take(ci, bi, c);
        while let Some(&(ci, (bi, c))) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            take(ci, bi, c);
            chars.next();
        }
        if let (Some((c0, b0)), Some((c1, b1))) = (first, last) {
            out.push(Span { bytes: b0..b1, chars: c0..c1 });
        }
    }
    out
}

/// The text from the start of word `a` to the end of word `b` (inclusive):
/// what gets replaced when you fix those words.
pub fn selection(words: &[Span], a: usize, b: usize) -> Option<Range<usize>> {
    let (a, b) = (a.min(b), a.max(b));
    Some(words.get(a)?.bytes.start..words.get(b)?.bytes.end)
}

/// `text` with `range` replaced by `correct`; the punctuation around it stays.
pub fn apply(text: &str, range: Range<usize>, correct: &str) -> String {
    let mut out = String::with_capacity(text.len() + correct.len());
    out.push_str(&text[..range.start]);
    out.push_str(correct);
    out.push_str(&text[range.end..]);
    out
}

/// What you typed, made safe to store: trimmed, one line, spaces collapsed.
pub fn clean(correct: &str) -> String {
    correct.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `misheard` -> `correct` may be replaced everywhere: the same rule
/// learning uses (one word, 3+ letters, not a common word) and the fix is
/// more than a change of case.
pub fn safe_replacement(misheard: &str, correct: &str) -> bool {
    !misheard.contains(char::is_whitespace)
        && misheard.chars().count() >= 3
        && valid_word(misheard)
        && !is_common(misheard)
        && misheard.to_lowercase() != correct.to_lowercase()
        && !correct_is_common(correct)
}

/// A common word ("you", "não") never goes into the dictionary. For several
/// words, only when every one of them is common ("every time").
fn correct_is_common(correct: &str) -> bool {
    let mut ws = correct.split_whitespace().peekable();
    ws.peek().is_none() || ws.all(is_common)
}

/// Whether the fix only lowered letters ("Apple" -> "apple"): nothing to learn.
fn only_lowered(misheard: &str, correct: &str) -> bool {
    misheard.to_lowercase() == correct.to_lowercase() && !correct.chars().any(char::is_uppercase)
}

/// The one entry your fix adds to the dictionary, or None when it adds nothing.
/// - Safe replacement: `misheard` -> `correct` (also teaches the spelling), even
///   when `correct` is already there; skipped if `misheard` already has an entry.
/// - Otherwise the right spelling on its own, unless it's common, a plain
///   lower-casing, or already in the dictionary.
///
/// Added by you, so not marked `learned`.
pub fn dictionary_entry(misheard: &str, correct: &str, words: &Words) -> Option<Word> {
    let correct = clean(correct);
    if correct.is_empty() || correct.chars().count() > 60 || correct == misheard {
        return None;
    }
    let has_phrase = |t: &str| words.words.iter().any(|w| w.phrase.eq_ignore_ascii_case(t));
    let known = |t: &str| words.words.iter().any(|w| w.phrase.eq_ignore_ascii_case(t) || w.replacement.eq_ignore_ascii_case(t));
    if safe_replacement(misheard, &correct) && !has_phrase(misheard) {
        return Some(Word { phrase: misheard.to_string(), replacement: correct, learned: false, added: 0 });
    }
    if correct_is_common(&correct) || only_lowered(misheard, &correct) || known(&correct) {
        return None;
    }
    Some(Word { phrase: correct, ..Default::default() })
}

/// Whether "Fix all" may change other dictations: the misheard word is safe to
/// replace everywhere, or the fix gives an uncommon single word its capitals
/// ("github" -> "GitHub").
pub fn fix_all_allowed(misheard: &str, correct: &str) -> bool {
    let correct = clean(correct);
    if safe_replacement(misheard, &correct) {
        return true;
    }
    !misheard.contains(char::is_whitespace)
        && misheard.chars().count() >= 3
        && valid_word(misheard)
        && !is_common(misheard)
        && misheard.to_lowercase() == correct.to_lowercase()
        && misheard != correct
        && correct.chars().any(char::is_uppercase)
}

/// `text` with every whole-word `misheard` (any case) spelled `correct`, or None
/// when that changes nothing (not there, or already spelled right).
pub fn fix_in(text: &str, misheard: &str, correct: &str) -> Option<String> {
    let out = replace_phrase(text, misheard, &clean(correct));
    (out != text).then_some(out)
}

/// Other dictations with the same mistake, for "Fix all": (time, text, fixed text).
pub fn others<'a>(entries: impl IntoIterator<Item = (i64, &'a str)>, skip_t: i64, misheard: &str, correct: &str) -> Vec<(i64, String, String)> {
    if !fix_all_allowed(misheard, correct) {
        return Vec::new();
    }
    entries
        .into_iter()
        .filter(|(t, _)| *t != skip_t)
        .filter_map(|(t, text)| fix_in(text, misheard, correct).map(|new| (t, text.to_string(), new)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words_of(text: &str) -> Vec<&str> {
        spans(text).iter().map(|s| &text[s.bytes.clone()]).collect()
    }

    #[test]
    fn splits_words_without_punctuation() {
        assert_eq!(words_of("Try Higsfield, it works."), ["Try", "Higsfield", "it", "works"]);
        assert_eq!(words_of("  (Node.js)  -  O'Neil's \"quote\"..."), ["Node.js", "O'Neil's", "quote"]);
        assert_eq!(words_of("Já viste? Não!"), ["Já", "viste", "Não"]);
        assert!(words_of("... - !").is_empty());
        // Char ranges line up with the bytes, past accented letters too.
        let t = "Já viste a Conceição, hoje?";
        for s in spans(t) {
            let by_chars: String = t.chars().skip(s.chars.start).take(s.chars.len()).collect();
            assert_eq!(by_chars, &t[s.bytes.clone()]);
        }
        // Line breaks (from snippets) split words too.
        assert_eq!(words_of("Cheers,\nD."), ["Cheers", "D"]);
    }

    #[test]
    fn fix_keeps_punctuation() {
        let t = "Try Higsfield, it works.";
        let w = spans(t);
        let r = selection(&w, 1, 1).unwrap();
        assert_eq!(apply(t, r, "Higgsfield"), "Try Higgsfield, it works.");
        let t = "(higsfield)";
        let w = spans(t);
        assert_eq!(apply(t, selection(&w, 0, 0).unwrap(), "Higgsfield"), "(Higgsfield)");
        // Two words into one: the space between them goes, the comma after stays.
        let t = "push it to git hub, please";
        let w = spans(t);
        let r = selection(&w, 4, 3).unwrap();
        assert_eq!(&t[r.clone()], "git hub");
        assert_eq!(apply(t, r, "GitHub"), "push it to GitHub, please");
        assert!(selection(&w, 3, 9).is_none());
    }

    #[test]
    fn what_goes_into_the_dictionary() {
        let empty = Words::default();
        // Misheard word: stored as a replacement, which also teaches the spelling.
        assert_eq!(
            dictionary_entry("Higsfield", "Higgsfield", &empty),
            Some(Word { phrase: "Higsfield".into(), replacement: "Higgsfield".into(), learned: false, added: 0 })
        );
        // The right word is already there: still add the replacement.
        let has = Words { words: vec![Word { phrase: "Higgsfield".into(), ..Default::default() }], snippets: vec![] };
        assert_eq!(dictionary_entry("Higsfield", "Higgsfield", &has).unwrap().replacement, "Higgsfield");
        // ...unless the misheard word already has an entry; then nothing new.
        let both = Words { words: vec![Word { phrase: "higsfield".into(), replacement: "Higgsfield".into(), ..Default::default() }], snippets: vec![] };
        assert_eq!(dictionary_entry("Higsfield", "Higgsfield", &both), None);
        // A common misheard word is never replaced: only the spelling is added.
        assert_eq!(dictionary_entry("were", "Werra", &empty), Some(Word { phrase: "Werra".into(), ..Default::default() }));
        // Short misheard word: no replacement either.
        assert_eq!(dictionary_entry("Kae", "Kai", &empty).unwrap().replacement, "Kai");
        assert_eq!(dictionary_entry("Ky", "Kai", &empty), Some(Word { phrase: "Kai".into(), ..Default::default() }));
        // Several words fixed into one: the word only.
        assert_eq!(dictionary_entry("git hub", "GitHub", &empty), Some(Word { phrase: "GitHub".into(), ..Default::default() }));
        // Only the case: the spelling, no replacement.
        assert_eq!(dictionary_entry("github", "GitHub", &empty), Some(Word { phrase: "GitHub".into(), ..Default::default() }));
        // Already known (any case), common, lower-cased, unchanged or empty: nothing.
        assert_eq!(dictionary_entry("Higgs field", "higgsfield", &has), None);
        assert_eq!(dictionary_entry("Higgsfeld", "higgsfield", &has).map(|w| w.phrase), Some("Higgsfeld".into()));
        assert_eq!(dictionary_entry("teh", "the", &empty), None);
        assert_eq!(dictionary_entry("voce", "você", &empty), None);
        assert_eq!(dictionary_entry("Apple", "apple", &empty), None);
        assert_eq!(dictionary_entry("Sussurro", "Sussurro", &empty), None);
        assert_eq!(dictionary_entry("Sussurro", "   ", &empty), None);
        // What you typed is tidied: one line, single spaces.
        assert_eq!(dictionary_entry("wisprflow", "  Wispr \n Flow ", &empty).unwrap().replacement, "Wispr Flow");
    }

    #[test]
    fn fix_all_finds_whole_words_any_case() {
        let entries = [
            (1, "Ask higsfield about it."),
            (2, "HIGSFIELD again"),
            (3, "Higsfieldx is another word"),
            (4, "Higgsfield is already right"),
            (5, "Try Higsfield, it works."),
        ];
        let got = others(entries.iter().map(|(t, s)| (*t, *s)), 5, "Higsfield", "Higgsfield");
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(got[0].2, "Ask Higgsfield about it.");
        assert_eq!(got[1].2, "Higgsfield again");
        // Case fixes: entries already spelled right don't count.
        let entries = [(1, "on github"), (2, "on GitHub"), (3, "the Github page")];
        let got = others(entries.iter().map(|(t, s)| (*t, *s)), 0, "github", "GitHub");
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [1, 3]);
        // Never for common words or several words.
        assert!(others([(1, "we were there")], 0, "were", "Werra").is_empty());
        assert!(others([(1, "git hub")], 0, "git hub", "GitHub").is_empty());
        assert!(!fix_all_allowed("Apple", "apple"));
    }
}
