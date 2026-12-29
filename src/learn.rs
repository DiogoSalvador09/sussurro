//! Learn from your corrections: after a dictation, the text box it went into is
//! read back a few times (see uia.rs). When you fix a word Sussurro got wrong,
//! the fix is added to your dictionary.
//!
//! This file is the pure part: given the text we wrote, the box right after the
//! paste (the snapshot) and the box later, which words did you correct?
//!
//! Rules, all conservative (a wrong word in the dictionary is worse than a
//! missed one):
//! - Only changes to words Sussurro wrote count. Text you typed before, after or
//!   inside it is ignored, and so is anything elsewhere in the box.
//! - A correction is one word replaced by one word (several separate ones are
//!   fine), two words joined into one ("git hub" -> "GitHub") or one word split
//!   in two ("wisprflow" -> "Wispr Flow").
//! - The new word must look like the old one: edit distance at most half the
//!   longer word, or the same letters in a different case.
//! - Ignored: punctuation-only changes, a capital added or removed at the start
//!   of a sentence, lower-casing, words you deleted, and any dictation you mostly
//!   rewrote.
//! - Never learned: very common English/Portuguese words. So "voce" -> "você"
//!   is seen as a fix but not learned: it is an ordinary accent fix, the model
//!   normally writes "você" itself, and a dictionary full of everyday words
//!   would crowd out the names it is for. Accent fixes on rarer words
//!   ("Conceicao" -> "Conceição") are learned.
//! - A misheard -> right replacement is stored only when the misheard form is a
//!   single word, not a common word, and appears nowhere in the box any more
//!   (if you left it somewhere, it may be a real word you use).
//! - At most 3 words per dictation.

/// One word to add to the dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Learned {
    /// The right spelling, as you typed it.
    pub word: String,
    /// What Sussurro wrote instead, when it is safe to replace it every time.
    pub misheard: Option<String>,
}

pub const MAX_PER_DICTATION: usize = 3;
/// Edit-distance budget for the diff between two reads; more means you rewrote a lot.
const MAX_EDITS: usize = 400;

/// Very common words that are never learned and never replaced.
const COMMON: &[&str] = &[
    // English
    "a", "about", "after", "again", "all", "also", "am", "an", "and", "any", "anyone", "anything", "anyway", "are", "as", "at",
    "back", "be", "because", "been", "before", "being", "best", "better", "both", "but", "by", "can", "cannot", "come", "could",
    "day", "did", "do", "does", "done", "dont", "down", "each", "even", "every", "everyone", "everything", "everytime", "few",
    "find", "first", "for", "from", "get", "give", "go", "going", "good", "got", "great", "had", "has", "have", "he", "her",
    "here", "him", "his", "how", "i", "if", "in", "into", "is", "it", "its", "just", "know", "last", "let", "like", "little",
    "long", "look", "make", "man", "many", "may", "maybe", "me", "more", "most", "much", "must", "my", "need", "never", "new",
    "no", "not", "now", "of", "off", "ok", "okay", "on", "once", "one", "online", "only", "or", "other", "our", "out", "over",
    "people", "please", "put", "really", "right", "said", "same", "say", "see", "she", "should", "so", "some", "someone",
    "something", "sometimes", "still", "such", "take", "than", "thank", "thanks", "that", "the", "their", "them", "then",
    "there", "these", "they", "thing", "think", "this", "those", "through", "time", "to", "today", "tomorrow", "too", "two",
    "up", "us", "use", "very", "want", "was", "way", "we", "well", "went", "were", "what", "when", "where", "which", "while",
    "who", "why", "will", "with", "without", "work", "would", "yeah", "yes", "yet", "you", "your", "youre", "it's", "don't",
    "i'm", "can't", "won't", "didn't", "doesn't", "isn't", "that's", "there's", "you're", "we're", "they're", "let's",
    // Portuguese
    "à", "às", "agora", "ainda", "alguém", "algum", "alguma", "algo", "além", "ao", "aos", "apenas", "aqui", "assim", "até",
    "bem", "boa", "bom", "cá", "cada", "coisa", "coisas", "com", "como", "da", "das", "de", "dela", "dele", "depois", "desde",
    "deve", "dia", "disse", "do", "dos", "e", "é", "ela", "elas", "ele", "eles", "em", "entre", "então", "era", "és", "essa",
    "esse", "esta", "está", "estão", "estar", "estás", "este", "estou", "eu", "faz", "fazer", "foi", "há", "hoje", "isso",
    "isto", "já", "lá", "lhe", "mais", "mas", "me", "mesmo", "meu", "minha", "muito", "muita", "na", "nada", "não", "nas",
    "nem", "no", "nos", "nós", "num", "numa", "o", "obrigado", "obrigada", "onde", "os", "ou", "para", "pela", "pelo", "pode",
    "porque", "porquê", "pois", "por", "pouco", "quando", "que", "quê", "quem", "se", "sei", "sem", "ser", "será", "seu",
    "sim", "só", "sobre", "sua", "também", "tão", "te", "tem", "têm", "tenho", "ter", "teu", "tua", "tu", "tudo", "um", "uma",
    "vai", "vamos", "vez", "você", "vocês", "vou",
];

pub fn is_common(word: &str) -> bool {
    let w = word.to_lowercase().replace('’', "'");
    COMMON.contains(&w.as_str())
}

/// The word inside a token, without surrounding punctuation or quotes.
fn core(tok: &str) -> &str {
    tok.trim_matches(|c: char| !c.is_alphanumeric())
}

/// 2-40 characters, at least one letter, only letters/digits plus a hyphen,
/// apostrophe or dot inside the word ("Node.js", "O'Neil").
pub(crate) fn valid_word(w: &str) -> bool {
    let n = w.chars().count();
    (2..=40).contains(&n)
        && w.chars().any(|c| c.is_alphabetic())
        && w.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '\'' | '’' | '.'))
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Edit distance over the longer length, case ignored (0 = same, 1 = nothing alike).
pub fn distance(a: &str, b: &str) -> f32 {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let n = a.len().max(b.len());
    if n == 0 { 0.0 } else { levenshtein(&a, &b) as f32 / n as f32 }
}

const SIMILAR: f32 = 0.5;

fn ends_sentence(tok: &str) -> bool {
    tok.trim_end_matches(['"', '\'', ')', '”', '’']).ends_with(['.', '!', '?', ':'])
}

// ------------------------------------------------------------------ diff ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Eq,
    Del,
    Ins,
}

/// Token diff (Myers), or None when it needs more than `max_d` edits.
fn diff(a: &[&str], b: &[&str], max_d: usize) -> Option<Vec<Op>> {
    let mut p = 0;
    while p < a.len() && p < b.len() && a[p] == b[p] {
        p += 1;
    }
    let mut s = 0;
    while s < a.len() - p && s < b.len() - p && a[a.len() - 1 - s] == b[b.len() - 1 - s] {
        s += 1;
    }
    let mid = myers(&a[p..a.len() - s], &b[p..b.len() - s], max_d)?;
    let mut out = vec![Op::Eq; p];
    out.extend(mid);
    out.extend(std::iter::repeat_n(Op::Eq, s));
    Some(out)
}

fn myers(a: &[&str], b: &[&str], max_d: usize) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let limit = (a.len() + b.len()).min(max_d);
    let off = limit as isize + 1;
    let mut v = vec![0isize; 2 * limit + 3];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=limit as isize {
        trace.push(v.clone());
        let mut k = -d;
        while k <= d {
            let i = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= n && y >= m {
                return Some(backtrack(&trace, n, m, off, d));
            }
            k += 2;
        }
    }
    None
}

fn backtrack(trace: &[Vec<isize>], n: isize, m: isize, off: isize, last: isize) -> Vec<Op> {
    let (mut x, mut y) = (n, m);
    let mut ops = Vec::new();
    for d in (0..=last).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let pk = if k == -d || (k != d && v[(k - 1 + off) as usize] < v[(k + 1 + off) as usize]) { k + 1 } else { k - 1 };
        let px = v[(pk + off) as usize];
        let py = px - pk;
        while x > px && y > py {
            ops.push(Op::Eq);
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == px {
                ops.push(Op::Ins);
                y -= 1;
            } else {
                ops.push(Op::Del);
                x -= 1;
            }
        }
    }
    ops.reverse();
    ops
}

/// A run of changes: snapshot tokens `a` became later tokens `b`.
struct Hunk {
    a: std::ops::Range<usize>,
    b: std::ops::Range<usize>,
}

fn hunks(ops: &[Op]) -> Vec<Hunk> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    let mut k = 0;
    while k < ops.len() {
        if ops[k] == Op::Eq {
            i += 1;
            j += 1;
            k += 1;
            continue;
        }
        let (i0, j0) = (i, j);
        while k < ops.len() && ops[k] != Op::Eq {
            if ops[k] == Op::Del { i += 1 } else { j += 1 }
            k += 1;
        }
        out.push(Hunk { a: i0..i, b: j0..j });
    }
    out
}

// ------------------------------------------------------------ candidates ----

/// Where the dictation sits in the snapshot: its token range, when it appears exactly once.
pub fn locate(snapshot: &str, dictated: &str) -> Option<(usize, usize)> {
    let s: Vec<&str> = snapshot.split_whitespace().collect();
    let d: Vec<&str> = dictated.split_whitespace().collect();
    if d.is_empty() || d.len() > s.len() {
        return None;
    }
    let mut found = None;
    for start in 0..=s.len() - d.len() {
        if s[start..start + d.len()] == d[..] {
            if found.is_some() {
                return None; // twice: can't tell which one is ours
            }
            found = Some((start, start + d.len()));
        }
    }
    found
}

/// One old word -> one new word.
fn one_to_one(old: &str, new: &str, sentence_start: bool) -> Option<(Learned, f32)> {
    let (oc, nc) = (core(old), core(new));
    if oc == nc || !valid_word(nc) || oc.is_empty() {
        return None;
    }
    if oc.to_lowercase() == nc.to_lowercase() {
        // Only the case changed.
        if !nc.chars().any(char::is_uppercase) {
            return None; // lower-casing: nothing to learn
        }
        let (mut a, mut b) = (oc.chars(), nc.chars());
        let first_only = a.next().map(|c| c.to_lowercase().to_string()) == b.next().map(|c| c.to_lowercase().to_string())
            && a.as_str() == b.as_str();
        if first_only && sentence_start {
            return None; // a capital at the start of a sentence
        }
        if is_common(nc) {
            return None;
        }
        return Some((Learned { word: nc.to_string(), misheard: None }, 0.0));
    }
    let d = distance(oc, nc);
    if d > SIMILAR || is_common(nc) {
        return None;
    }
    Some((Learned { word: nc.to_string(), misheard: Some(oc.to_string()) }, d))
}

/// Two old words -> one new word ("git hub" -> "GitHub").
fn joined(o1: &str, o2: &str, new: &str) -> Option<(Learned, f32)> {
    let nc = core(new);
    // "word, other" is two words on purpose.
    if core(o1) != o1.trim_start_matches(|c: char| !c.is_alphanumeric()) || !valid_word(nc) || is_common(nc) {
        return None;
    }
    let old = format!("{}{}", core(o1), core(o2));
    let d = distance(&old, nc);
    (d <= SIMILAR && old != nc).then(|| (Learned { word: nc.to_string(), misheard: None }, d))
}

/// One old word -> two new words ("wisprflow" -> "Wispr Flow").
fn split(old: &str, n1: &str, n2: &str) -> Option<(Learned, f32)> {
    let (oc, c1, c2) = (core(old), core(n1), core(n2));
    if core(n1) != n1.trim_start_matches(|c: char| !c.is_alphanumeric()) || !valid_word(c1) || !valid_word(c2) {
        return None;
    }
    if is_common(c1) && is_common(c2) {
        return None; // "everytime" -> "every time" is grammar
    }
    let d = distance(oc, &format!("{c1}{c2}"));
    (d <= SIMILAR).then(|| (Learned { word: format!("{c1} {c2}"), misheard: Some(oc.to_string()) }, d))
}

/// The best reading of one change, or None when it is not a correction.
fn judge(a: &[&str], b: &[&str], sentence_start: bool) -> Vec<Learned> {
    let best = |c: Vec<Option<(Learned, f32)>>| -> Option<Learned> {
        c.into_iter().flatten().min_by(|x, y| x.1.total_cmp(&y.1)).map(|x| x.0)
    };
    match (a.len(), b.len()) {
        (n, m) if n == m && n <= 3 => a.iter().zip(b).enumerate().filter_map(|(i, (o, w))| one_to_one(o, w, sentence_start && i == 0).map(|x| x.0)).collect(),
        (2, 1) => joined(a[0], a[1], b[0]).map(|x| x.0).into_iter().collect(),
        // One word fixed and more typed right before or after it: the piece at
        // either end that looks like the old word is the correction.
        (1, m) if m <= 8 => best(vec![
            one_to_one(a[0], b[0], sentence_start),
            one_to_one(a[0], b[m - 1], false),
            split(a[0], b[0], b[1]),
            split(a[0], b[m - 2], b[m - 1]),
        ])
        .into_iter()
        .collect(),
        (2, m) if m <= 8 => best(vec![joined(a[0], a[1], b[0]), joined(a[0], a[1], b[m - 1])]).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The corrections in `later` to the dictation at `region` of `snapshot`, or
/// None when the dictation is gone from the box or mostly rewritten (or the
/// box changed too much to tell).
#[cfg(test)]
pub fn corrections(snapshot: &str, region: (usize, usize), later: &str) -> Option<Vec<Learned>> {
    let s: Vec<&str> = snapshot.split_whitespace().collect();
    let l: Vec<&str> = later.split_whitespace().collect();
    corrections_in(&s, region, &l)
}

/// Words of context kept on each side of the dictation.
const CONTEXT: usize = 4;
/// Extra words taken on each side when finding the dictation again.
const SLACK: usize = 10;

/// Where the dictation's neighbourhood `w` most likely sits in `l` now: each
/// word of `w` votes for the shift that lines it up with every equal word in
/// `l`, and the shift with most votes wins (the rest of the box can scroll,
/// grow or change around it). None when nothing lines up.
fn realign(w: &[&str], l: &[&str]) -> Option<isize> {
    let mut votes: std::collections::HashMap<isize, usize> = std::collections::HashMap::new();
    for (i, a) in w.iter().enumerate() {
        for (j, b) in l.iter().enumerate() {
            if a == b {
                *votes.entry(j as isize - i as isize).or_default() += 1;
            }
        }
    }
    // Ties: the latest position (the box being typed in is usually last on screen).
    let best = votes.into_iter().max_by(|x, y| x.1.cmp(&y.1).then(x.0.cmp(&y.0)))?;
    // Half the words must still line up, or it isn't our text any more.
    (best.1 * 2 >= w.len()).then_some(best.0)
}

fn corrections_in(s: &[&str], region: (usize, usize), l: &[&str]) -> Option<Vec<Learned>> {
    let (ra, rb) = region;
    if ra >= rb || rb > s.len() {
        return None;
    }
    let ops = diff(s, l, MAX_EDITS)?;
    let mut found: Vec<Learned> = Vec::new();
    let mut damaged = 0usize; // our words deleted or rewritten
    let mut changed = 0usize; // our words changed in any way
    for h in hunks(&ops) {
        if h.a.is_empty() {
            continue; // pure typing: never learned from
        }
        let lo = h.a.start.max(ra);
        let hi = h.a.end.min(rb);
        if lo >= hi {
            continue; // not our words
        }
        changed += hi - lo;
        // Only changes entirely inside our text can be corrections.
        let inside = h.a.start >= ra && h.a.end <= rb;
        let start = h.a.start == 0 || ends_sentence(s[h.a.start - 1]);
        let got = if inside { judge(&s[h.a.clone()], &l[h.b.clone()], start) } else { Vec::new() };
        if got.is_empty() {
            damaged += hi - lo;
        }
        found.extend(got);
    }
    let len = rb - ra;
    if damaged * 2 > len || (len >= 4 && changed * 2 > len) {
        return None; // deleted or rewritten
    }
    // A misheard form you kept somewhere in the box may be a real word: no replacement.
    let left: std::collections::HashSet<String> = l.iter().map(|t| core(t).to_lowercase()).collect();
    let mut out: Vec<Learned> = Vec::new();
    for mut f in found {
        if let Some(m) = &f.misheard {
            let lm = m.to_lowercase();
            if lm == f.word.to_lowercase() || m.chars().count() < 3 || is_common(m) || !valid_word(m) || left.contains(&lm) {
                f.misheard = None;
            }
        }
        if !out.iter().any(|o| o.word.to_lowercase() == f.word.to_lowercase()) {
            out.push(f);
        }
    }
    out.truncate(MAX_PER_DICTATION);
    Some(out)
}

/// The whole check in one call: `dictated` in `snapshot`, corrected in `later`.
#[cfg(test)]
pub fn find_corrections(dictated: &str, snapshot: &str, later: &str) -> Vec<Learned> {
    locate(snapshot, dictated).and_then(|r| corrections(snapshot, r, later)).unwrap_or_default()
}

// --------------------------------------------------------------- tracker ----

/// Follows one dictation through several reads of its box.
pub struct Tracker {
    /// The dictation plus a few words either side, as first seen.
    window: Vec<String>,
    region: (usize, usize),
    last: Option<Vec<Learned>>,
    prev: Option<Vec<Learned>>,
    present: bool,
}

impl Tracker {
    /// Starts when the dictation is found in the box; None until it is.
    pub fn start(snapshot: &str, dictated: &str) -> Option<Tracker> {
        let (ra, rb) = locate(snapshot, dictated)?;
        let s: Vec<&str> = snapshot.split_whitespace().collect();
        let (wa, wb) = (ra.saturating_sub(CONTEXT), (rb + CONTEXT).min(s.len()));
        let window = s[wa..wb].iter().map(|t| t.to_string()).collect();
        Some(Tracker { window, region: (ra - wa, rb - wa), last: None, prev: None, present: true })
    }

    /// Compares only the dictation's neighbourhood, found again in `later`, so
    /// a box whose other text keeps changing (a terminal, a busy chat) still works.
    pub fn read(&mut self, later: &str) {
        let w: Vec<&str> = self.window.iter().map(String::as_str).collect();
        let l: Vec<&str> = later.split_whitespace().collect();
        let got = realign(&w, &l).and_then(|shift| {
            let from = (shift - SLACK as isize).max(0) as usize;
            let to = ((shift + w.len() as isize + SLACK as isize).max(0) as usize).min(l.len());
            (from < to).then(|| corrections_in(&w, self.region, &l[from..to])).flatten()
        });
        match got {
            Some(v) => {
                self.prev = self.last.replace(v);
                self.present = true;
            }
            None => self.present = false,
        }
    }

    /// What to learn. When the dictation was still in the box at the last read,
    /// what that read shows. When it then vanished (a chat message sent, the box
    /// cleared), only fixes seen in the last two reads, so a word caught half
    /// typed is never learned.
    pub fn result(&self) -> Vec<Learned> {
        match (&self.last, &self.prev) {
            (Some(last), _) if self.present => last.clone(),
            (Some(last), Some(prev)) => last.iter().filter(|x| prev.contains(x)).cloned().collect(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_in_a_busy_terminal() {
        let mut noise_a = String::new();
        let mut noise_b = String::new();
        for i in 0..900 {
            noise_a.push_str(&format!("line{i} spinner {} ", i % 7));
            noise_b.push_str(&format!("other{i} output {} ", i % 5));
        }
        let dictated = "I generated the video with Higsfield yesterday.";
        let snap = format!("{noise_a} > {dictated} ? for shortcuts");
        let mut t = Tracker::start(&snap, dictated).unwrap();
        // The screen scrolled, the spinner moved and the status line changed.
        let later = format!("{noise_b} more text > I generated the video with Higgsfield yesterday. ? for shortcuts 13m 41s");
        t.read(&later);
        assert_eq!(words(&t.result()), vec![("Higgsfield", Some("Higsfield"))]);
    }

    #[test]
    fn gone_from_a_busy_box_learns_nothing_new() {
        let dictated = "Send the build notes to Joao tomorrow morning please.";
        let mut t = Tracker::start(&format!("a b c > {dictated} x"), dictated).unwrap();
        t.read("totally different screen now with nothing of ours left in it at all");
        assert!(t.result().is_empty());
    }

    fn words(v: &[Learned]) -> Vec<(&str, Option<&str>)> {
        v.iter().map(|l| (l.word.as_str(), l.misheard.as_deref())).collect()
    }

    const D: &str = "I generated the video with Higsfield yesterday.";

    #[test]
    fn single_word_fix() {
        let later = "I generated the video with Higgsfield yesterday.";
        assert_eq!(words(&find_corrections(D, D, later)), [("Higgsfield", Some("Higsfield"))]);
        // With punctuation stuck to it.
        let d = "Try Higsfield, it works.";
        assert_eq!(words(&find_corrections(d, d, "Try Higgsfield, it works.")), [("Higgsfield", Some("Higsfield"))]);
    }

    #[test]
    fn case_fix() {
        let d = "the code is on github now";
        assert_eq!(words(&find_corrections(d, d, "the code is on GitHub now")), [("GitHub", None)]);
        // Capital at the start of a sentence: not learned.
        let d = "done. then we left";
        assert!(find_corrections(d, d, "done. Then we left").is_empty());
        // A proper noun mid-sentence is.
        let d = "we met at kaffeehaus today";
        assert_eq!(words(&find_corrections(d, d, "we met at Kaffeehaus today")), [("Kaffeehaus", None)]);
        // Lower-casing is not.
        let d = "send it to Bob";
        assert!(find_corrections(d, d, "send it to bob").is_empty());
    }

    #[test]
    fn join_and_split() {
        let d = "push it to git hub please";
        assert_eq!(words(&find_corrections(d, d, "push it to GitHub please")), [("GitHub", None)]);
        let d = "I use wisprflow daily";
        assert_eq!(words(&find_corrections(d, d, "I use Wispr Flow daily")), [("Wispr Flow", Some("wisprflow"))]);
        // Grammar splits of common words are not learned.
        let d = "I call everytime";
        assert!(find_corrections(d, d, "I call every time").is_empty());
    }

    #[test]
    fn appended_text_is_not_learned() {
        let later = format!("{D} Then I posted it on Instagram and TikTok.");
        assert!(find_corrections(D, D, &later).is_empty());
        // Typing right after our last word.
        let d = "Ask Higsfield";
        assert!(find_corrections(d, d, "Ask Higsfield Pro about it").is_empty());
        // Typing inside it.
        assert!(find_corrections(D, D, &D.replace("the video", "the new video")).is_empty());
    }

    #[test]
    fn fix_then_keep_typing() {
        let d = "Ask Higsfield";
        assert_eq!(words(&find_corrections(d, d, "Ask Higgsfield about the price")), [("Higgsfield", Some("Higsfield"))]);
    }

    #[test]
    fn deleted_sentence_is_not_learned() {
        let d = "First sentence here. Second one about Higsfield.";
        assert!(find_corrections(d, d, "First sentence here.").is_empty());
        assert!(find_corrections(d, d, "").is_empty());
    }

    #[test]
    fn rewritten_text_is_not_learned() {
        let later = "Honestly the clip came from some other tool, never mind.";
        assert!(find_corrections(D, D, later).is_empty());
        // Every word swapped for a look-alike is a rewrite too.
        let d = "cat sat mat hat";
        assert!(find_corrections(d, d, "cot sit met hit").is_empty());
    }

    #[test]
    fn portuguese_accents() {
        // A fix, but "você" is a common word: not learned.
        let d = "e voce vem amanha";
        assert!(find_corrections(d, d, "e você vem amanha").is_empty());
        // A rarer word with accents is.
        let d = "moro na Conceicao agora";
        assert_eq!(words(&find_corrections(d, d, "moro na Conceição agora")), [("Conceição", Some("Conceicao"))]);
    }

    #[test]
    fn at_most_three() {
        let d = "Alise and Jhon met Marrk, Sofie and Petr at the Kafe on Tuesday evening after work with everyone";
        let later = "Alice and John met Mark, Sophie and Peter at the Cafe on Tuesday evening after work with everyone";
        let got = find_corrections(d, d, later);
        assert_eq!(got.len(), MAX_PER_DICTATION);
        assert_eq!(got[0].word, "Alice");
    }

    #[test]
    fn text_typed_before_moves_it() {
        let snap = format!("Hi team, {D} Bye");
        let later = format!("Hi team, quick update first. {} Bye", D.replace("Higsfield", "Higgsfield"));
        assert_eq!(words(&find_corrections(D, &snap, &later)), [("Higgsfield", Some("Higsfield"))]);
    }

    #[test]
    fn other_text_in_the_box_is_never_learned() {
        let snap = format!("Notes from Teusday. {D}");
        let later = format!("Notes from Tuesday. {D}");
        assert!(find_corrections(D, &snap, &later).is_empty());
    }

    #[test]
    fn unrelated_retype_is_not_learned() {
        assert!(find_corrections(D, D, &D.replace("Higsfield", "Photoshop")).is_empty());
    }

    #[test]
    fn misheard_common_or_kept_word_gets_no_replacement() {
        // "were" is a real word: learn the spelling but never replace "were".
        let d = "we use were daily";
        assert_eq!(words(&find_corrections(d, d, "we use Werra daily")), [("Werra", None)]);
        // The misheard form is still elsewhere in the box: maybe a real word you use.
        let snap = format!("Higsfield is the old name. {D}");
        let later = format!("Higsfield is the old name. {}", D.replace("Higsfield", "Higgsfield"));
        assert_eq!(words(&find_corrections(D, &snap, &later)), [("Higgsfield", None)]);
    }

    #[test]
    fn punctuation_only_is_ignored() {
        assert!(find_corrections(D, D, &D.replace("yesterday.", "yesterday!")).is_empty());
    }

    #[test]
    fn duplicate_dictation_is_not_located() {
        let snap = format!("{D} {D}");
        assert!(locate(&snap, D).is_none());
    }

    #[test]
    fn tracker_keeps_stable_fixes_when_the_box_clears() {
        let fixed = D.replace("Higsfield", "Higgsfield");
        // Fixed, seen twice, then the message was sent (box empty): learned.
        let mut t = Tracker::start(D, D).unwrap();
        t.read(&fixed);
        t.read(&fixed);
        t.read("");
        assert_eq!(words(&t.result()), [("Higgsfield", Some("Higsfield"))]);
        // Caught half typed, then the box cleared: not learned.
        let mut t = Tracker::start(D, D).unwrap();
        t.read(D);
        t.read(&D.replace("Higsfield", "Higgsfie"));
        t.read("");
        assert!(t.result().is_empty());
        // Still in the box at the end: the last read wins.
        let mut t = Tracker::start(D, D).unwrap();
        t.read(&D.replace("Higsfield", "Higgsfie"));
        t.read(&fixed);
        assert_eq!(t.result()[0].word, "Higgsfield");
    }

    #[test]
    fn diff_is_minimal() {
        let a = ["a", "b", "c", "d"];
        let b = ["a", "x", "c", "d", "e"];
        let ops = diff(&a, &b, 10).unwrap();
        assert_eq!(ops.iter().filter(|o| **o != Op::Eq).count(), 3);
        assert!(diff(&a, &["q", "r", "s", "t"], 2).is_none());
    }
}
