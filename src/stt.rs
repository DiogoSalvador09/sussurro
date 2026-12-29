//! Speech to text with TinyASR (tiny.rs), on the processor.

use crate::config::Language;
use crate::text;
use crate::tiny::Tiny;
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
        // A short silence tail helps the last word come out whole.
        let mut pcm = pcm_16k.to_vec();
        pcm.extend(std::iter::repeat_n(0.0, 16_000 * 3 / 10));
        let (raw, language, pt_share) = self.model.write(&pcm, lang, hint)?;
        let mut out = text::tidy(&raw);
        if language == "pt" {
            out = text::to_pt_pt(&out);
        }
        let (peak, voiced_secs) = speech_stats(pcm_16k);
        if text::drop_as_hallucination(&out, &text::Evidence { peak, voiced_secs }) {
            out.clear();
        }
        Ok(Transcript { text: out, language, elapsed: t0.elapsed(), pt_share })
    }
}

/// A 30 ms window louder than this (roughly -45 dBFS) may hold speech.
const SPEECH_RMS: f32 = 0.0056;

/// Loudness of each 30 ms window.
fn window_rms(pcm_16k: &[f32]) -> impl Iterator<Item = f32> + '_ {
    pcm_16k.chunks(480).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
}

/// Loudness check so silence never reaches the model (which would invent words).
pub fn has_speech(pcm_16k: &[f32]) -> bool {
    if pcm_16k.len() < 16_000 / 4 {
        return false;
    }
    // Loudest 30 ms window must clear the speech level.
    window_rms(pcm_16k).fold(0.0f32, f32::max) > SPEECH_RMS
}

/// For a whole dictation: something must stand out from the room (a voice,
/// not a fan, hiss or a key click) for a moment, or the model only invents words.
pub fn has_voice(pcm_16k: &[f32]) -> bool {
    if !has_speech(pcm_16k) {
        return false;
    }
    let (peak, voiced) = speech_stats(pcm_16k);
    peak > 0.0 && voiced >= 0.12
}

/// (loudest 30 ms window, seconds of windows that stand out as a voice).
/// "Stand out" is measured against the room: a window counts only if it is
/// over the speech level AND about 4x (12 dB) louder than the quiet floor of
/// this recording, so a fan, hiss or a loud mic gain doesn't count as talking.
pub fn speech_stats(pcm_16k: &[f32]) -> (f32, f32) {
    let rms: Vec<f32> = window_rms(pcm_16k).collect();
    if rms.is_empty() {
        return (0.0, 0.0);
    }
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    // The quietest bit of the recording (the room before/after you talk).
    let floor = sorted[sorted.len() / 20];
    let gate = SPEECH_RMS.max(floor * 3.0);
    let peak = *sorted.last().unwrap();
    let voiced = rms.iter().filter(|&&r| r > gate).count();
    // Relative to the room too: a peak barely over the floor isn't a voice.
    let peak = if peak > floor * 4.0 { peak } else { 0.0 };
    (peak, voiced as f32 * 0.03)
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
