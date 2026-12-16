//! Write while I talk: a long dictation is cut at pauses while you are still
//! talking, and each piece is written in the background. When you let go only
//! the last few seconds are left to write.
//!
//! The pure parts live here so they can be tested without a microphone or a
//! model: where to cut ([`pick_cut`], [`Chunker`]), how the pieces are written
//! with one language for the whole dictation ([`Streams`]), and how their texts
//! are joined back together ([`join_pieces`]).

use crate::config::Language;
use crate::stt::Transcript;
use std::sync::Mutex;

/// Nothing is cut before the recording is this long, so short dictations take
/// exactly the path they always did.
pub const FIRST_AFTER_SECS: f32 = 12.0;
/// A piece is never shorter than this (Whisper needs context to do well).
pub const MIN_PIECE_SECS: f32 = 6.0;
/// Start looking for a pause once this much audio is waiting.
pub const LOOK_AT_SECS: f32 = 10.0;
/// No pause by now: cut at the quietest moment anyway (well under Whisper's 30 s window).
pub const MAX_PIECE_SECS: f32 = 20.0;
/// The pause a cut sits in the middle of.
const QUIET_SECS: f32 = 0.3;
/// Never cut in the last bit of audio: the word there may not be finished.
const KEEP_END_SECS: f32 = 0.3;
/// The loudness windows, as in stt.rs (30 ms).
const WIN_SECS: f32 = 0.03;
/// Quiet enough to count as a pause: under -45 dBFS...
const SPEECH_RMS: f32 = 0.0056;
/// ...or well under the voice's own level (noisy rooms).
const QUIET_SHARE: f32 = 0.15;

/// Loudness of each 30 ms window.
fn window_rms(pcm: &[f32], win: usize) -> Vec<f32> {
    pcm.chunks(win.max(1)).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect()
}

/// The quietest run of `run` windows starting in `lo..=hi - run`: (first window, mean loudness).
pub fn quietest(rms: &[f32], lo: usize, hi: usize, run: usize) -> Option<(usize, f32)> {
    let hi = hi.min(rms.len());
    if run == 0 || hi < lo + run {
        return None;
    }
    let mut sum: f32 = rms[lo..lo + run].iter().sum();
    let mut best = (lo, sum);
    for s in lo + 1..=hi - run {
        sum += rms[s + run - 1] - rms[s - 1];
        // Ties go to the later spot: longer pieces, fewer seams.
        if sum <= best.1 {
            best = (s, sum);
        }
    }
    Some((best.0, best.1 / run as f32))
}

/// Where to cut `pcm` (samples at `rate`): the middle of the quietest 300 ms
/// between [`MIN_PIECE_SECS`] and the last [`KEEP_END_SECS`]. None when that
/// spot isn't a real pause, unless `force`.
pub fn pick_cut(pcm: &[f32], rate: u32, force: bool) -> Option<usize> {
    let win = ((rate as f32 * WIN_SECS) as usize).max(1);
    let rms = window_rms(pcm, win);
    let run = ((QUIET_SECS / WIN_SECS).round() as usize).max(1);
    let lo = (MIN_PIECE_SECS / WIN_SECS) as usize;
    let hi = rms.len().saturating_sub((KEEP_END_SECS / WIN_SECS).ceil() as usize);
    let (start, mean) = quietest(&rms, lo, hi, run)?;
    // The voice's level: the loud end of the windows (90th percentile).
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let loud = sorted[(sorted.len() * 9 / 10).min(sorted.len() - 1)];
    let gate = SPEECH_RMS.max(loud * QUIET_SHARE);
    (force || mean <= gate).then_some(((start + run / 2) * win).min(pcm.len()))
}

/// Takes the recording as it arrives and hands back pieces cut at pauses.
pub struct Chunker {
    rate: u32,
    /// Audio not yet handed out.
    buf: Vec<f32>,
    /// Samples seen in all.
    seen: usize,
    /// Where each piece ended, in samples from the start of the recording.
    cuts: Vec<usize>,
}

impl Chunker {
    pub fn new(rate: u32) -> Chunker {
        Chunker { rate: rate.max(1), buf: Vec::new(), seen: 0, cuts: Vec::new() }
    }

    fn secs(&self, n: usize) -> f32 {
        n as f32 / self.rate as f32
    }

    /// Adds newly recorded samples. Returns a finished piece when one is ready.
    pub fn feed(&mut self, new: &[f32]) -> Option<Vec<f32>> {
        self.buf.extend_from_slice(new);
        self.seen += new.len();
        if self.cuts.is_empty() && self.secs(self.seen) < FIRST_AFTER_SECS {
            return None;
        }
        let waiting = self.secs(self.buf.len());
        if waiting < LOOK_AT_SECS {
            return None;
        }
        let cut = pick_cut(&self.buf, self.rate, waiting >= MAX_PIECE_SECS)?;
        if cut == 0 {
            return None;
        }
        let piece: Vec<f32> = self.buf.drain(..cut).collect();
        let at = self.cuts.last().copied().unwrap_or(0) + cut;
        self.cuts.push(at);
        Some(piece)
    }

    /// The cuts made so far, as positions in the same recording at 16 kHz.
    pub fn cuts_16k(&self) -> Vec<usize> {
        self.cuts.iter().map(|&c| (c as u64 * 16_000 / self.rate as u64) as usize).collect()
    }
}

// ------------------------------------------------------------- cancelling ----

/// Recordings thrown away (Esc, a tap): their queued pieces are skipped, so a
/// new dictation never waits behind them.
static CANCELLED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

pub fn cancel(take: u64) {
    if let Ok(mut c) = CANCELLED.lock() {
        c.push(take);
        let n = c.len();
        if n > 32 {
            c.drain(..n - 32);
        }
    }
}

pub fn is_cancelled(take: u64) -> bool {
    CANCELLED.lock().map(|c| c.contains(&take)).unwrap_or(false)
}

// ---------------------------------------------------------------- writing ----

/// One piece written: (pcm, language to write it in, the app's recent language, the text before it).
pub type Write<'a> = dyn FnMut(&[f32], Language, Option<&str>, &str) -> Result<Transcript, String> + 'a;

/// The words of the last piece, handed to Whisper as the text that came before.
const CONTEXT_WORDS: usize = 40;

struct Stream {
    take: u64,
    /// Decided once, from the first piece with words: (language, Portuguese share).
    lock: Option<(&'static str, Option<f32>)>,
    /// Each piece's text, in order (None = failed, written again at the end).
    texts: Vec<Option<String>>,
}

/// The whole dictation, once written.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub text: String,
    /// "en" / "pt", or "" when nothing was heard.
    pub language: &'static str,
    pub pt_share: Option<f32>,
}

/// The pieces of the recordings being written, by take.
#[derive(Default)]
pub struct Streams {
    list: Vec<Stream>,
}

impl Streams {
    fn get(&mut self, take: u64) -> &mut Stream {
        if let Some(i) = self.list.iter().position(|s| s.take == take) {
            return &mut self.list[i];
        }
        // Only the last few matter (one recording, maybe one still being written).
        if self.list.len() >= 4 {
            self.list.remove(0);
        }
        self.list.push(Stream { take, lock: None, texts: Vec::new() });
        self.list.last_mut().unwrap()
    }

    pub fn forget(&mut self, take: u64) {
        self.list.retain(|s| s.take != take);
    }

    /// Writes piece `index` of recording `take` now. `hint` is only asked for
    /// when the language is still to be decided.
    pub fn piece(&mut self, take: u64, index: usize, pcm: &[f32], lang: Language, hint: impl FnOnce() -> Option<String>, write: &mut Write) {
        let s = self.get(take);
        // Out of order (one went missing): leave the rest to the end.
        if index != s.texts.len() {
            return;
        }
        let r = write_piece(s, pcm, lang, hint, write);
        s.texts.push(r.ok());
    }

    /// The recording ended: writes what's left (the tail, and any piece that
    /// failed or never came), then joins it all. `cuts` are where the pieces
    /// end in `full` (16 kHz).
    pub fn finish(&mut self, take: u64, full: &[f32], cuts: &[usize], lang: Language, hint: Option<&str>, write: &mut Write) -> Result<Done, String> {
        let mut bounds = vec![0usize];
        for &c in cuts {
            let c = c.min(full.len());
            if c > *bounds.last().unwrap() {
                bounds.push(c);
            }
        }
        bounds.push(full.len());
        let mut parts = Vec::new();
        {
            let s = self.get(take);
            for (i, w) in bounds.windows(2).enumerate() {
                let done = s.texts.get(i).cloned().flatten();
                let text = match done {
                    Some(t) => t,
                    None => {
                        let hint = hint.map(str::to_string);
                        let t = write_piece(s, &full[w[0]..w[1]], lang, || hint, write)?;
                        if i < s.texts.len() {
                            s.texts[i] = Some(t.clone());
                        } else {
                            s.texts.push(Some(t.clone()));
                        }
                        t
                    }
                };
                parts.push(text);
            }
        }
        let lock = self.get(take).lock;
        self.forget(take);
        let text = join_pieces(&parts);
        Ok(match lock {
            Some((language, pt_share)) if !text.is_empty() => Done { text, language, pt_share },
            _ => Done { text: String::new(), language: "", pt_share: None },
        })
    }
}

/// The text Whisper is given as what came just before this piece.
fn context(s: &Stream) -> String {
    let last = s.texts.iter().rev().flatten().find(|t| !t.is_empty());
    let Some(t) = last else { return String::new() };
    let words: Vec<&str> = t.split_whitespace().collect();
    words[words.len().saturating_sub(CONTEXT_WORDS)..].join(" ")
}

fn write_piece(s: &mut Stream, pcm: &[f32], lang: Language, hint: impl FnOnce() -> Option<String>, write: &mut Write) -> Result<String, String> {
    // Silence never reaches the model (it would invent words), as for a whole dictation.
    if !crate::stt::has_speech(pcm) {
        return Ok(String::new());
    }
    let (lang, hint) = match (lang, s.lock) {
        (Language::Auto, Some(("pt", _))) => (Language::Portuguese, None),
        (Language::Auto, Some(_)) => (Language::English, None),
        (Language::Auto, None) => (Language::Auto, hint()),
        (set, _) => (set, None),
    };
    let prev = context(s);
    let t = write(pcm, lang, hint.as_deref(), &prev)?;
    if s.lock.is_none() && !t.text.is_empty() {
        s.lock = Some((t.language, t.pt_share));
    }
    Ok(t.text)
}

// ---------------------------------------------------------------- joining ----

/// A word as compared at a seam: lower case, no punctuation around it.
fn bare(w: &str) -> String {
    w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// Words that start a piece with a capital only because Whisper thought a new
/// sentence began, and are safe to write in lower case mid-sentence.
const COMMON: &[&str] = &[
    "and", "but", "so", "or", "then", "because", "the", "a", "an", "to", "of", "in", "on", "at", "for", "with",
    "it", "it's", "is", "that", "this", "we", "you", "they", "he", "she", "which", "if", "when", "also",
    "e", "mas", "então", "ou", "porque", "que", "o", "os", "as", "de", "do", "da", "dos", "das", "em", "no",
    "na", "nos", "nas", "um", "uma", "para", "com", "se", "também", "já", "depois", "eu", "ele", "ela",
    "nós", "eles", "elas", "isto", "isso", "quando", "mais",
];

/// The first letter in upper (or lower) case.
fn with_first(w: &str, upper: bool) -> String {
    let mut cs = w.chars();
    match cs.next() {
        Some(f) if upper => f.to_uppercase().collect::<String>() + cs.as_str(),
        Some(f) => f.to_lowercase().collect::<String>() + cs.as_str(),
        None => String::new(),
    }
}

/// Words of `next` with an overlap Whisper repeated at the seam removed and the
/// first word's case fixed for what came before.
fn seam(prev: &str, next: &str, all: &str) -> String {
    let pw: Vec<&str> = prev.split_whitespace().collect();
    let mut nw: Vec<&str> = next.split_whitespace().collect();
    let ends_sentence = prev.trim_end().ends_with(['.', '!', '?', '…']);
    // The longest run (up to 5 words) that ends `prev` and starts `next`. One
    // word alone only counts when it's long and mid-sentence: "that that" and
    // "Hello. Hello." can be meant.
    for k in (1..=5.min(pw.len()).min(nw.len())).rev() {
        let same = (0..k).all(|i| {
            let a = bare(pw[pw.len() - k + i]);
            !a.is_empty() && a == bare(nw[i])
        });
        if same && (k > 1 || (!ends_sentence && bare(nw[0]).chars().count() >= 5)) {
            nw.drain(..k);
            break;
        }
    }
    let Some(first) = nw.first().copied() else { return String::new() };
    let starts_upper = first.chars().next().is_some_and(char::is_uppercase);
    let fixed = if ends_sentence && !starts_upper {
        with_first(first, true)
    } else if !ends_sentence && starts_upper {
        let low = bare(first);
        // Lower case only for everyday words, never for names ("João") or "I".
        let all_caps = first.chars().filter(|c| c.is_alphabetic()).count() > 1 && first.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase);
        let everyday = COMMON.contains(&low.as_str()) || all.split_whitespace().any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()) == low);
        if everyday && !all_caps && low != "i" && !low.starts_with("i'") { with_first(first, false) } else { first.to_string() }
    } else {
        first.to_string()
    };
    nw[0] = &fixed;
    nw.join(" ")
}

/// The pieces' texts as one: single spaces, no word repeated at a seam, and
/// capitals that follow the punctuation before them.
pub fn join_pieces(parts: &[String]) -> String {
    let all = parts.join(" ");
    let mut out = String::new();
    for p in parts {
        let p = p.split_whitespace().collect::<Vec<_>>().join(" ");
        if p.is_empty() {
            continue;
        }
        if out.is_empty() {
            out = p;
            continue;
        }
        let next = seam(&out, &p, &all);
        if !next.is_empty() {
            out.push(' ');
            out.push_str(&next);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const R: u32 = 16_000;

    /// `secs` of "speech" (a loud tone) with quiet gaps at the given times.
    fn speech_with_gaps(secs: f32, gaps: &[(f32, f32)]) -> Vec<f32> {
        let n = (secs * R as f32) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / R as f32;
                let quiet = gaps.iter().any(|&(a, b)| t >= a && t < b);
                if quiet { 0.0005 * (t * 900.0).sin() } else { 0.2 * (t * 1300.0).sin() }
            })
            .collect()
    }

    #[test]
    fn cut_lands_in_the_pause() {
        let pcm = speech_with_gaps(11.0, &[(8.2, 8.7)]);
        let c = pick_cut(&pcm, R, false).unwrap() as f32 / R as f32;
        assert!((8.2..8.7).contains(&c), "cut at {c}");
        // Before MIN_PIECE_SECS a pause is ignored.
        let pcm = speech_with_gaps(11.0, &[(3.0, 3.6)]);
        assert_eq!(pick_cut(&pcm, R, false), None);
        // No pause: no cut, unless forced, and never in the last 0.3 s.
        let pcm = speech_with_gaps(11.0, &[]);
        assert_eq!(pick_cut(&pcm, R, false), None);
        let c = pick_cut(&pcm, R, true).unwrap();
        assert!(c <= pcm.len() - (0.3 * R as f32) as usize + 480 * 5);
        // Any rate: same spot at 48 kHz.
        let up = crate::audio::resample(&speech_with_gaps(11.0, &[(7.0, 7.5)]), R, 48_000);
        let c = pick_cut(&up, 48_000, false).unwrap() as f32 / 48_000.0;
        assert!((7.0..7.5).contains(&c), "cut at {c}");
    }

    #[test]
    fn noisy_room_pause_still_found() {
        // Background hiss well above -45 dBFS, voice far above it.
        let mut pcm = speech_with_gaps(11.0, &[(9.0, 9.5)]);
        for (i, v) in pcm.iter_mut().enumerate() {
            *v += 0.012 * ((i as f32 * 12.9898).sin() * 43758.547).fract();
        }
        let c = pick_cut(&pcm, R, false).unwrap() as f32 / R as f32;
        assert!((9.0..9.5).contains(&c), "cut at {c}");
    }

    #[test]
    fn short_recordings_are_never_cut() {
        let pcm = speech_with_gaps(11.9, &[(7.0, 7.5), (10.0, 10.5)]);
        let mut ch = Chunker::new(R);
        for s in pcm.chunks(1600) {
            assert!(ch.feed(s).is_none());
        }
        assert!(ch.cuts_16k().is_empty());
    }

    #[test]
    fn long_recording_cut_into_pieces() {
        // 45 s with a pause every ~4 s, fed in 100 ms slices like the recorder.
        let gaps: Vec<(f32, f32)> = (1..12).map(|i| (i as f32 * 3.9, i as f32 * 3.9 + 0.4)).collect();
        let pcm = speech_with_gaps(45.0, &gaps);
        let mut ch = Chunker::new(R);
        let mut pieces = Vec::new();
        for s in pcm.chunks(1600) {
            if let Some(p) = ch.feed(s) {
                pieces.push(p);
            }
        }
        let cuts = ch.cuts_16k();
        assert_eq!(pieces.len(), cuts.len());
        assert!(pieces.len() >= 3, "{} pieces", pieces.len());
        // Every cut is inside a pause, every piece between the limits, and
        // the pieces are the recording in order.
        let mut at = 0;
        for (p, c) in pieces.iter().zip(&cuts) {
            let t = *c as f32 / R as f32;
            assert!(gaps.iter().any(|&(a, b)| t >= a && t < b), "cut at {t}");
            let len = p.len() as f32 / R as f32;
            assert!((MIN_PIECE_SECS..=MAX_PIECE_SECS).contains(&len), "piece of {len} s");
            assert_eq!(&pcm[at..*c], &p[..]);
            at = *c;
        }
    }

    #[test]
    fn no_pause_for_long_is_cut_anyway() {
        let pcm = speech_with_gaps(30.0, &[]);
        let mut ch = Chunker::new(R);
        let mut n = 0;
        for s in pcm.chunks(1600) {
            if let Some(p) = ch.feed(s) {
                // Cut at the quietest spot, wherever that is, within the limits.
                let len = p.len() as f32 / R as f32;
                assert!((MIN_PIECE_SECS..=MAX_PIECE_SECS + 0.2).contains(&len), "piece of {len} s");
                n += 1;
            }
        }
        assert!(n >= 1);
    }

    #[test]
    fn cuts_map_to_16k() {
        let mut ch = Chunker::new(48_000);
        ch.cuts = vec![480_000, 960_030];
        assert_eq!(ch.cuts_16k(), vec![160_000, 320_010]);
    }

    #[test]
    fn seams_dedupe_and_spacing() {
        let j = |v: &[&str]| join_pieces(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        // Repeated boundary words, up to five.
        assert_eq!(j(&["We should ship the update", "the update tonight."]), "We should ship the update tonight.");
        assert_eq!(j(&["I said we go now.", "We go now. Then we test."]), "I said we go now. Then we test.");
        // A short single word is left alone ("that that" can be meant)...
        assert_eq!(j(&["I know that", "that works."]), "I know that that works.");
        // ...a long one mid-sentence is a repeat.
        assert_eq!(j(&["Send it tomorrow", "tomorrow morning."]), "Send it tomorrow morning.");
        assert_eq!(j(&["Hello.", "Hello."]), "Hello. Hello.");
        // Spacing: no doubles, empty pieces skipped.
        assert_eq!(j(&["  Olá.  ", "", "   ", "Tudo bem?  "]), "Olá. Tudo bem?");
        assert_eq!(j(&[]), "");
        assert_eq!(j(&["", "Only this."]), "Only this.");
    }

    #[test]
    fn seams_fix_capitals() {
        let j = |v: &[&str]| join_pieces(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        // Whisper starts every piece with a capital; mid-sentence it goes.
        assert_eq!(j(&["I went to the shop,", "And then I came back."]), "I went to the shop, and then I came back.");
        assert_eq!(j(&["Fui à loja", "Mas estava fechada."]), "Fui à loja mas estava fechada.");
        // Names and "I" keep theirs.
        assert_eq!(j(&["Send the file to", "João in Lisboa."]), "Send the file to João in Lisboa.");
        assert_eq!(j(&["Yesterday,", "I tested it."]), "Yesterday, I tested it.");
        assert_eq!(j(&["Check the", "API first."]), "Check the API first.");
        // After a full stop the next sentence starts with a capital.
        assert_eq!(j(&["It works.", "then we ship."]), "It works. Then we ship.");
        // A word seen in lower case elsewhere is everyday too.
        assert_eq!(j(&["the deploy failed again,", "Deploy logs say why."]), "the deploy failed again, deploy logs say why.");
    }

    fn t(text: &str, language: &'static str, pt_share: Option<f32>) -> Transcript {
        Transcript { text: text.into(), language, elapsed: Duration::ZERO, pt_share }
    }

    #[test]
    fn language_decided_once() {
        let speech = speech_with_gaps(8.0, &[]);
        let silence = vec![0.0f32; 8 * R as usize];
        let mut calls: Vec<(Language, Option<String>, String)> = Vec::new();
        let mut hints = 0;
        // The fake engine answers in Portuguese on Auto, then in whatever it's told.
        let mut write = |_: &[f32], l: Language, h: Option<&str>, prev: &str| {
            calls.push((l, h.map(str::to_string), prev.to_string()));
            let n = calls.len();
            Ok(match l {
                Language::Auto => t("Olá, tudo bem.", "pt", Some(0.9)),
                Language::Portuguese => t(&format!("Parte {n}."), "pt", None),
                Language::English => t("Some text.", "en", None),
            })
        };
        let mut s = Streams::default();
        // A silent first piece decides nothing and never reaches the engine.
        s.piece(7, 0, &silence, Language::Auto, || { hints += 1; Some("en".into()) }, &mut write);
        s.piece(7, 1, &speech, Language::Auto, || { hints += 1; Some("pt".into()) }, &mut write);
        s.piece(7, 2, &speech, Language::Auto, || { hints += 1; Some("en".into()) }, &mut write);
        let full: Vec<f32> = [&silence[..], &speech, &speech, &speech].concat();
        let n = 8 * R as usize;
        let d = s.finish(7, &full, &[n, 2 * n, 3 * n], Language::Auto, Some("en"), &mut write).unwrap();
        drop(write);
        assert_eq!(hints, 1, "the hint is asked for only while deciding");
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0], (Language::Auto, Some("pt".into()), String::new()));
        // Later pieces are forced to the language decided, with the text before as context.
        assert_eq!(calls[1], (Language::Portuguese, None, "Olá, tudo bem.".into()));
        assert_eq!(calls[2], (Language::Portuguese, None, "Parte 2.".into()));
        assert_eq!(d, Done { text: "Olá, tudo bem. Parte 2. Parte 3.".into(), language: "pt", pt_share: Some(0.9) });
    }

    #[test]
    fn missing_or_failed_pieces_written_at_the_end() {
        let speech = speech_with_gaps(7.0, &[]);
        let n = speech.len();
        let full: Vec<f32> = [&speech[..], &speech, &speech].concat();
        let mut k = 0;
        let mut write = |_: &[f32], l: Language, _: Option<&str>, _: &str| {
            k += 1;
            if k == 1 {
                return Err("GPU hiccup".to_string());
            }
            Ok(t(&format!("Part {k}."), "en", if l == Language::Auto { Some(0.1) } else { None }))
        };
        let mut s = Streams::default();
        s.piece(1, 0, &speech, Language::Auto, || None, &mut write); // fails
        s.piece(1, 5, &speech, Language::Auto, || None, &mut write); // out of order: skipped
        let d = s.finish(1, &full, &[n, 2 * n], Language::Auto, None, &mut write).unwrap();
        assert_eq!(d.text, "Part 2. Part 3. Part 4.");
        assert_eq!(d.language, "en");
        assert_eq!(d.pt_share, Some(0.1));
        // Finished takes are forgotten.
        assert!(s.list.is_empty());
    }

    #[test]
    fn language_set_by_hand_is_kept() {
        let speech = speech_with_gaps(7.0, &[]);
        let mut seen = Vec::new();
        let mut write = |_: &[f32], l: Language, _: Option<&str>, _: &str| {
            seen.push(l);
            Ok(t("Hello.", "en", None))
        };
        let mut s = Streams::default();
        s.piece(2, 0, &speech, Language::English, || panic!("no hint needed"), &mut write);
        let d = s.finish(2, &[speech.clone(), speech.clone()].concat(), &[speech.len()], Language::English, None, &mut write).unwrap();
        assert_eq!(seen, vec![Language::English, Language::English]);
        // "Hello. Hello." was said twice on purpose: a full stop between them.
        assert_eq!(d.text, "Hello. Hello.");
    }

    #[test]
    fn nothing_heard_is_empty() {
        let silence = vec![0.0f32; 7 * R as usize];
        let mut write = |_: &[f32], _: Language, _: Option<&str>, _: &str| -> Result<Transcript, String> { panic!("silence never reaches the model") };
        let mut s = Streams::default();
        let d = s.finish(3, &[silence.clone(), silence.clone()].concat(), &[silence.len()], Language::Auto, None, &mut write).unwrap();
        assert_eq!(d, Done { text: String::new(), language: "", pt_share: None });
    }

    #[test]
    fn cancelled_takes_are_remembered() {
        cancel(9_001);
        assert!(is_cancelled(9_001));
        assert!(!is_cancelled(9_002));
    }
}
