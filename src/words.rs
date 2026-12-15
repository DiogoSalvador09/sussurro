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

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config::data_dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = config::words_path().with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, config::words_path());
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn apply_words() {
        let w = Words {
            words: vec![
                Word { phrase: "Sussurro".into(), replacement: String::new() },
                Word { phrase: "kubernetes".into(), replacement: "Kubernetes".into() },
            ],
            snippets: vec![Snippet { trigger: "o meu email".into(), text: "eu@exemplo.pt".into() }],
        };
        assert_eq!(w.apply("Abre o sussurro agora."), "Abre o Sussurro agora.");
        assert_eq!(w.apply("o kubernetes caiu, kubernetess não"), "o Kubernetes caiu, kubernetess não");
        assert_eq!(w.apply("O meu email."), "eu@exemplo.pt");
        assert_eq!(w.apply("manda para o meu email por favor"), "manda para eu@exemplo.pt por favor");
    }
}
