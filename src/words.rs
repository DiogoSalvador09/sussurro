//! Your dictionary (words Whisper should know and spell your way) and snippets
//! (say a short trigger, get a longer text). Stored in words.json.

use crate::config;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Word {
    /// What you say, spelled the way it should appear.
    pub phrase: String,
    /// Optional: write this instead of the phrase.
    #[serde(default)]
    pub replacement: String,
    /// Added by Sussurro from a correction you made (not typed in here).
    #[serde(default, skip_serializing_if = "is_false")]
    pub learned: bool,
    /// When it was learned (Unix ms); 0 for words you added yourself.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub added: i64,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Snippet {
    pub trigger: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Words {
    #[serde(default)]
    pub words: Vec<Word>,
    #[serde(default)]
    pub snippets: Vec<Snippet>,
}

impl Words {
    /// Reads words.json; a new user starts with an empty list.
    pub fn load() -> Words {
        std::fs::read_to_string(config::words_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// When words.json last changed (the engine adds learned words to it).
    pub fn modified() -> Option<std::time::SystemTime> {
        std::fs::metadata(config::words_path()).and_then(|m| m.modified()).ok()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config::data_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = config::words_path().with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, config::words_path());
            }
        }
    }

    /// Adds words learned from your corrections, newest first. A word already in
    /// the dictionary (as a word or a replacement) is left alone. Returns the
    /// words added, for the "Learned" notice.
    pub fn learn(&mut self, found: &[crate::learn::Learned], now_ms: i64) -> Vec<String> {
        let mut added = Vec::new();
        for f in found {
            let known = |t: &str| self.words.iter().any(|w| w.phrase.eq_ignore_ascii_case(t) || w.replacement.eq_ignore_ascii_case(t));
            if known(&f.word) || f.misheard.as_deref().is_some_and(known) {
                continue;
            }
            let w = match &f.misheard {
                Some(m) => Word { phrase: m.clone(), replacement: f.word.clone(), learned: true, added: now_ms },
                None => Word { phrase: f.word.clone(), replacement: String::new(), learned: true, added: now_ms },
            };
            self.words.insert(0, w);
            added.push(f.word.clone());
        }
        added
    }

    /// Extra context for Whisper so it knows how your words are spelled.
    pub fn prompt_terms(&self) -> String {
        let mut out = String::new();
        for w in &self.words {
            let t = if w.replacement.is_empty() { &w.phrase } else { &w.replacement };
            if out.len() + t.len() > 220 {
                break;
            }
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(t);
        }
        out
    }

    /// Applies spellings, replacements and snippets to a finished transcript.
    pub fn apply(&self, text: &str) -> String {
        // A whole dictation that is just a trigger becomes the snippet exactly.
        let bare = text.trim().trim_end_matches(['.', '!', '?', ',']).trim();
        for s in &self.snippets {
            if !s.trigger.trim().is_empty() && bare.to_lowercase() == s.trigger.trim().to_lowercase() {
                return s.text.clone();
            }
        }
        let mut out = text.to_string();
        for w in &self.words {
            let target = if w.replacement.is_empty() { &w.phrase } else { &w.replacement };
            out = replace_phrase(&out, &w.phrase, target);
        }
        for s in &self.snippets {
            out = replace_phrase(&out, &s.trigger, &s.text);
        }
        out
    }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// Case-insensitive, whole-word replacement of `pat` by `with`.
pub fn replace_phrase(text: &str, pat: &str, with: &str) -> String {
    let pat: Vec<char> = pat.trim().chars().map(lower).collect();
    if pat.is_empty() {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let low: Vec<char> = chars.iter().map(|&c| lower(c)).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let fits = i + pat.len() <= chars.len() && low[i..i + pat.len()] == pat[..];
        let bounded = fits && {
            let left_ok = i == 0 || !is_word(chars[i - 1]) || !is_word(pat[0]);
            let right_ok = i + pat.len() == chars.len() || !is_word(chars[i + pat.len()]) || !is_word(pat[pat.len() - 1]);
            left_ok && right_ok
        };
        if bounded {
            out.push_str(with);
            i += pat.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// How many words differ between Whisper's text and the text after the dictionary
/// and snippets ran (for the Insights "fixes" count).
pub fn changed_words(before: &str, after: &str) -> u32 {
    if before == after {
        return 0;
    }
    let mut pool: std::collections::HashMap<&str, i32> = std::collections::HashMap::new();
    for w in before.split_whitespace() {
        *pool.entry(w).or_default() += 1;
    }
    let mut n = 0;
    for w in after.split_whitespace() {
        match pool.get_mut(w) {
            Some(c) if *c > 0 => *c -= 1,
            _ => n += 1,
        }
    }
    n
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_changed_words() {
        assert_eq!(super::changed_words("ask higsfield now", "ask Higgsfield now"), 1);
        assert_eq!(super::changed_words("same text", "same text"), 0);
        assert_eq!(super::changed_words("my email", "my me@example.com"), 1);
    }

    use super::*;
    #[test]
    fn apply_words() {
        let w = Words {
            words: vec![
                Word { phrase: "Sussurro".into(), ..Default::default() },
                Word { phrase: "kubernetes".into(), replacement: "Kubernetes".into(), ..Default::default() },
            ],
            snippets: vec![Snippet { trigger: "o meu email".into(), text: "eu@exemplo.pt".into() }],
        };
        assert_eq!(w.apply("Abre o sussurro agora."), "Abre o Sussurro agora.");
        assert_eq!(w.apply("o kubernetes caiu, kubernetess não"), "o Kubernetes caiu, kubernetess não");
        assert_eq!(w.apply("O meu email."), "eu@exemplo.pt");
        assert_eq!(w.apply("manda para o meu email por favor"), "manda para eu@exemplo.pt por favor");
    }

    #[test]
    fn learned_words() {
        use crate::learn::Learned;
        let mut w = Words { words: vec![Word { phrase: "GitHub".into(), ..Default::default() }], snippets: vec![] };
        let found = [
            Learned { word: "Higgsfield".into(), misheard: Some("Higsfield".into()) },
            Learned { word: "github".into(), misheard: None }, // already there
            Learned { word: "Kaffeehaus".into(), misheard: None },
        ];
        assert_eq!(w.learn(&found, 5), ["Higgsfield", "Kaffeehaus"]);
        assert_eq!(w.words[1], Word { phrase: "Higsfield".into(), replacement: "Higgsfield".into(), learned: true, added: 5 });
        assert_eq!(w.apply("ask higsfield"), "ask Higgsfield");
        assert!(w.prompt_terms().contains("Higgsfield"));
        // Learned again: nothing new.
        assert!(w.learn(&found, 6).is_empty());
        // Old files load, and words you typed in stay without the new fields.
        let old: Words = serde_json::from_str(r#"{"words":[{"phrase":"Sussurro"}]}"#).unwrap();
        assert!(!old.words[0].learned);
        assert!(!serde_json::to_string(&old).unwrap().contains("learned"));
    }
}
