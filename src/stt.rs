//! Speech to text with TinyASR (tiny.rs), on the processor.

use crate::audio::Feed;
use crate::config::Language;
use crate::text;
use crate::tiny::{Tiny, Written};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How much higher the voice ends than it was just before: 1.0 is level, a
/// question asked by tone goes well above, a statement falls. 16 kHz audio.
/// 0.0 when there's no clear voice to go by.
fn rise(pcm: &[f32]) -> f32 {
    const FRAME: usize = 640;
    const HOP: usize = 160;
    // Voices, 70 to 400 Hz.
    const LAGS: std::ops::RangeInclusive<usize> = 40..=228;
    // The end of the clip is all it needs.
    let pcm = &pcm[pcm.len().saturating_sub(3 * 16_000)..];
    if pcm.len() < FRAME + LAGS.end() {
        return 0.0;
    }
    let energy = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>();
    let frames: Vec<usize> = (0..=pcm.len() - FRAME - LAGS.end()).step_by(HOP).collect();
    let loudest = frames.iter().map(|&i| energy(&pcm[i..i + FRAME])).fold(0.0, f32::max);
    let pitch = |i: usize| -> Option<f32> {
        let a = &pcm[i..i + FRAME];
        let ea = energy(a);
        if ea < loudest * 0.01 || ea <= 0.0 {
            return None;
        }
        let c: Vec<f32> = LAGS
            .map(|k| {
                let d = &pcm[i + k..i + k + FRAME];
                a.iter().zip(d).map(|(x, y)| x * y).sum::<f32>() / (ea * energy(d)).sqrt().max(1e-9)
            })
            .collect();
        let best = c.iter().copied().fold(0.0, f32::max);
        if best < 0.75 {
            return None;
        }
        // The first peak nearly as good as the best: a later one is an octave down.
        let at = (1..c.len() - 1).find(|&j| c[j] > best * 0.92 && c[j] >= c[j - 1] && c[j] >= c[j + 1])?;
        Some(16_000.0 / (LAGS.start() + at) as f32)
    };
    // The last voiced stretches, from the end back, about 0.6 s of voice.
    let mut voice: Vec<f32> = Vec::new();
    for &i in frames.iter().rev() {
        if let Some(f) = pitch(i) {
            voice.push(f);
            if voice.len() == 60 {
                break;
            }
        }
    }
    if voice.len() < 20 {
        return 0.0;
    }
    let median = |v: &[f32]| {
        let mut v = v.to_vec();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    median(&voice[..8]) / median(&voice[12..])
}

/// The voice goes up at the end, the way a question asked only by tone does.
/// Statements measure under 1.1, asked ones 1.2 to 1.7.
pub fn sounds_asked(pcm_16k: &[f32]) -> bool {
    rise(pcm_16k) >= 1.18
}

pub struct Engine {
    model: Tiny,
    pub load_time: Duration,
}

pub struct Transcript {
    pub text: String,
    pub language: &'static str,
    pub elapsed: Duration,
    /// On Auto: how sure the pick was that it's Portuguese (0..1, after the
    /// conversation hint). None when the language was set by hand.
    pub pt_share: Option<f32>,
}

/// Moves a Portuguese share toward the language you were just using in the same
/// app ("pt" or "en"): a strong hint for close calls, barely felt on clear ones.
pub fn apply_hint(share: f32, hint: Option<&str>) -> f32 {
    let w: f32 = match hint {
        Some("pt") => 3.0,
        Some("en") => 1.0 / 3.0,
        _ => return share,
    };
    let s = share.clamp(1e-4, 1.0 - 1e-4);
    s * w / (s * w + (1.0 - s))
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8)
}

impl Engine {
    pub fn load() -> Result<Engine, String> {
        let t0 = Instant::now();
        Ok(Engine { model: Tiny::load()?, load_time: t0.elapsed() })
    }

    /// `hint` is the language you last used in the same app a few minutes ago
    /// ("pt" / "en"), which settles close calls on Auto.
    pub fn transcribe(&self, pcm_16k: &[f32], lang: Language, hint: Option<&str>) -> Result<Transcript, String> {
        let t0 = Instant::now();
        // The audio goes in exactly as recorded: added silence only made it worse.
        Ok(transcript(self.model.write(pcm_16k, lang, hint)?, t0))
    }

    /// Like `transcribe`, for a recording still going on: most of it is written
    /// by the time it ends. `elapsed` counts from there. None when the recording
    /// was thrown away.
    pub fn listen(&self, feed: &Receiver<Feed>, lang: Language, hint: Option<&str>) -> Option<Result<Transcript, String>> {
        Some(self.model.listen(feed, lang, hint)?.map(|(w, ended)| transcript(w, ended)))
    }
}

fn transcript((raw, language, pt_share): Written, since: Instant) -> Transcript {
    let out = text::tidy(&raw);
    let out = if language == "pt" { text::to_pt_pt(&out) } else { out };
    Transcript { text: out, language, elapsed: since.elapsed(), pt_share }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// Every clip in SUSSURRO_CLIPS written while it "plays" (SUSSURRO_SPEED times
    /// as fast, default 8) must come out the same as written whole. Prints how long
    /// each takes after the end. Needs the model.
    #[test]
    #[ignore]
    fn live_text_is_the_same() {
        let Ok(dir) = std::env::var("SUSSURRO_CLIPS") else { return };
        let speed: f64 = std::env::var("SUSSURRO_SPEED").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
        let e = Engine::load().unwrap();
        let mut clips: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|f| f.ok()).map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        clips.sort();
        let mut wrong = 0;
        for p in &clips {
            let (pcm, secs) = crate::audio::read_wav_16k(p).unwrap();
            let whole = e.transcribe(&pcm, Language::Auto, None).unwrap();
            let (tx, rx) = channel();
            let x = pcm.clone();
            let play = std::thread::spawn(move || {
                for c in x.chunks(1_600) {
                    std::thread::sleep(Duration::from_secs_f64(0.1 / speed));
                    let _ = tx.send(Feed::More(c.to_vec()));
                }
                let _ = tx.send(Feed::End);
            });
            let live = e.listen(&rx, Language::Auto, None).unwrap().unwrap();
            play.join().unwrap();
            let same = live.text == whole.text && live.language == whole.language && live.pt_share == whole.pt_share;
            println!("{} {:>6.1} s  whole {:>5} ms  live {:>4} ms  {}", if same { "same" } else { "DIFF" }, secs, whole.elapsed.as_millis(), live.elapsed.as_millis(), p.file_name().unwrap().to_string_lossy());
            if !same {
                wrong += 1;
                println!("  whole {} {:?} {}\n  live  {} {:?} {}", whole.language, whole.pt_share, whole.text, live.language, live.pt_share, live.text);
            }
        }
        assert_eq!(wrong, 0, "of {}", clips.len());
        // Thrown away: no answer.
        let (tx, rx) = channel();
        tx.send(Feed::More(vec![0.1; 16_000])).unwrap();
        drop(tx);
        assert!(e.listen(&rx, Language::Auto, None).is_none());
    }
}

#[cfg(test)]
mod lang_tests {
    use super::*;

    #[test]
    fn hint_moves_close_calls_only() {
        assert!(apply_hint(0.4, Some("pt")) > 0.6);
        assert!(apply_hint(0.6, Some("en")) < 0.4);
        assert!(apply_hint(0.02, Some("pt")) < 0.1);
        assert_eq!(apply_hint(0.4, None), 0.4);
    }
}

#[cfg(test)]
mod question_tests {
    use super::*;

    /// Writes every clip in SUSSURRO_CLIPS as the app would, before and after
    /// the question marks, with how much the voice rises.
    #[test]
    #[ignore]
    fn question_marks() {
        let Ok(dir) = std::env::var("SUSSURRO_CLIPS") else { return };
        let e = Engine::load().unwrap();
        let mut clips: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|f| f.ok()).map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        clips.sort();
        for p in &clips {
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            let lang = if name.contains("pt") { Language::Portuguese } else { Language::English };
            let (pcm, _) = crate::audio::read_wav_16k(p).unwrap();
            let raw = e.transcribe(&pcm, lang, None).unwrap();
            let t = Instant::now();
            let asked = sounds_asked(&pcm);
            let us = t.elapsed().as_micros();
            println!("OUT\t{name}\t{:.2}\t{us}\t{}\t{}", rise(&pcm), raw.text, text::mark_questions(&raw.text, raw.language, asked));
        }
    }

    /// A buzz at a pitch that goes from `from` to `to` Hz over the last 0.3 s.
    fn hum(from: f32, to: f32) -> Vec<f32> {
        let (n, bend) = (16_000, 4_800);
        let mut phase = 0.0f32;
        let mut v: Vec<f32> = (0..n)
            .map(|i| {
                let t = (i as f32 - (n - bend) as f32).max(0.0) / bend as f32;
                phase += (from + (to - from) * t) / 16_000.0;
                (1..5).map(|h| (phase * h as f32 * std::f32::consts::TAU).sin() / h as f32).sum::<f32>() * 0.1
            })
            .collect();
        v.extend(vec![0.0; 6_000]);
        v
    }

    #[test]
    fn hears_a_rising_end() {
        for f in [90.0, 120.0, 200.0] {
            assert!(sounds_asked(&hum(f, f * 1.6)), "{f} up: {}", rise(&hum(f, f * 1.6)));
            assert!(!sounds_asked(&hum(f, f)), "{f} level: {}", rise(&hum(f, f)));
            assert!(!sounds_asked(&hum(f, f * 0.7)), "{f} down: {}", rise(&hum(f, f * 0.7)));
        }
        assert!(!sounds_asked(&[]));
        assert!(!sounds_asked(&vec![0.0; 32_000]));
    }
}
