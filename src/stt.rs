//! Speech to text with whisper.cpp (via whisper-rs). Vulkan GPU first, CPU fallback.

use crate::config::Language;
use crate::text;
use std::path::Path;
use std::time::{Duration, Instant};
use std::cell::RefCell;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backend {
    Gpu,
    Cpu,
}

impl Backend {
    pub fn label(self) -> &'static str {
        match self {
            Backend::Gpu => "GPU (Vulkan)",
            Backend::Cpu => "CPU",
        }
    }
}

/// European Portuguese context: nudges the decoder to pt-PT spelling and
/// "estar a + infinitive" instead of Brazilian forms.
const PT_PT_PROMPT: &str = "Olá, está tudo bem? Estou a escrever no telemóvel. De facto, \
o autocarro chegou cedo e a equipa ficou contente com o registo, e quando paro, continuo a frase.";
const EN_PROMPT: &str = "Hello, how are you? This is a dictated note, with punctuation, and when I pause, I just carry on.";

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

struct Whisper {
    ctx: WhisperContext,
    /// Kept between dictations: building a fresh one each time costs GPU setup.
    state: RefCell<WhisperState>,
}

enum Model {
    Whisper(Whisper),
    Tiny(crate::tiny::Tiny),
}

pub struct Engine {
    model: Model,
    pub backend: Backend,
    pub gpu_name: Option<String>,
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

/// On Auto, a pick this close (Portuguese share between these) is checked by
/// writing the clip in both languages and keeping the one Whisper is surer of.
const UNSURE: (f32, f32) = (0.25, 0.75);

/// Your speech without the quiet start and end (keeps 0.2 s around it), so the
/// language check hears the voice, not room noise.
fn voiced_part(pcm: &[f32]) -> &[f32] {
    let rms: Vec<f32> = window_rms(pcm).collect();
    let peak = rms.iter().copied().fold(0.0f32, f32::max);
    let gate = (peak * 0.1).max(SPEECH_RMS);
    let (Some(first), Some(last)) = (rms.iter().position(|&r| r > gate), rms.iter().rposition(|&r| r > gate)) else {
        return pcm;
    };
    let a = (first * 480).saturating_sub(3_200);
    let b = ((last + 1) * 480 + 3_200).min(pcm.len());
    &pcm[a..b]
}

/// Close call settled: the language guess (as log-odds) plus how much surer
/// Whisper was writing it in Portuguese than in English (mean token probability).
pub fn prefer_pt(share: f32, p_pt: f32, p_en: f32) -> bool {
    let s = share.clamp(1e-4, 1.0 - 1e-4);
    let guess = (s / (1.0 - s)).ln();
    let check = 4.0 * (p_pt.max(1e-3) / p_en.max(1e-3)).ln();
    guess + check > 0.0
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

/// Names of the Vulkan GPUs whisper.cpp can use (empty when none, when the PC
/// has no vulkan-1.dll, or when built without Vulkan).
pub fn gpu_names() -> Vec<String> {
    #[cfg(feature = "vulkan")]
    {
        if !crate::vulkan::available() {
            return Vec::new();
        }
        whisper_rs::vulkan::list_devices().into_iter().map(|d| d.name).collect()
    }
    #[cfg(not(feature = "vulkan"))]
    {
        Vec::new()
    }
}

impl Engine {
    pub fn load(model: &Path, backend: Backend) -> Result<Engine, String> {
        let t0 = Instant::now();
        let gpu_name = if backend == Backend::Gpu {
            let names = gpu_names();
            if names.is_empty() {
                return Err("no Vulkan GPU available".into());
            }
            Some(names[0].clone())
        } else {
            None
        };
        let mut p = WhisperContextParameters::default();
        p.use_gpu(backend == Backend::Gpu);
        // Flash attention is faster on both the graphics card and the processor.
        p.flash_attn(true);
        let ctx = WhisperContext::new_with_params(model, p)
            .map_err(|e| format!("model load failed on {}: {e:?}", backend.label()))?;
        let state = ctx.create_state().map_err(|e| format!("{e:?}"))?;
        Ok(Engine { model: Model::Whisper(Whisper { ctx, state: RefCell::new(state) }), backend, gpu_name, load_time: t0.elapsed() })
    }

    /// TinyASR, always on the processor.
    pub fn load_tiny() -> Result<Engine, String> {
        let t0 = Instant::now();
        let model = Model::Tiny(crate::tiny::Tiny::load()?);
        Ok(Engine { model, backend: Backend::Cpu, gpu_name: None, load_time: t0.elapsed() })
    }

    pub fn is_tiny(&self) -> bool {
        matches!(self.model, Model::Tiny(_))
    }

    /// Runs one throwaway pass so the GPU builds its pipelines now, not on the
    /// first real dictation.
    pub fn warm_up(&self) {
        let pcm: Vec<f32> = (0..16_000).map(|i| ((i as f32) * 0.37).sin() * 0.01).collect();
        let _ = self.transcribe(&pcm, Language::English);
    }

    /// GPU if it works, otherwise CPU.
    pub fn load_best(model: &Path) -> Result<Engine, String> {
        match Engine::load(model, Backend::Gpu) {
            Ok(e) => Ok(e),
            Err(_) => Engine::load(model, Backend::Cpu),
        }
    }

    /// Portuguese share of Whisper's English-or-Portuguese guess for this audio (0..1).
    fn pt_share(&self, w: &Whisper, pcm: &[f32]) -> Result<f32, String> {
        let mut voice = voiced_part(pcm).to_vec();
        if voice.len() < 16_000 + 1_600 {
            voice.resize(16_000 + 1_600, 0.0);
        }
        // Reuses the engine's state, so no fresh GPU setup for this check.
        let mut st = w.state.borrow_mut();
        st.pcm_to_mel(&voice, threads()).map_err(|e| format!("{e:?}"))?;
        let (_, probs) = st.lang_detect(0, threads()).map_err(|e| format!("{e:?}"))?;
        let en = whisper_rs::get_lang_id("en").unwrap_or(0) as usize;
        let pt = whisper_rs::get_lang_id("pt").unwrap_or(8) as usize;
        let pe = probs.get(en).copied().unwrap_or(0.0);
        let pp = probs.get(pt).copied().unwrap_or(0.0);
        Ok(if pe + pp > 0.0 { pp / (pe + pp) } else { 0.5 })
    }

    pub fn transcribe(&self, pcm_16k: &[f32], lang: Language) -> Result<Transcript, String> {
        self.transcribe_with(pcm_16k, lang, "")
    }

    /// `terms`: your dictionary words, so Whisper knows how they're spelled.
    pub fn transcribe_with(&self, pcm_16k: &[f32], lang: Language, terms: &str) -> Result<Transcript, String> {
        self.transcribe_hinted(pcm_16k, lang, terms, None)
    }

    /// Like `transcribe_with`; `hint` is the language you last used in the same
    /// app a few minutes ago ("pt" / "en"), which settles close calls on Auto.
    pub fn transcribe_hinted(&self, pcm_16k: &[f32], lang: Language, terms: &str, hint: Option<&str>) -> Result<Transcript, String> {
        self.transcribe_after(pcm_16k, lang, terms, hint, "")
    }

    /// Like `transcribe_hinted`; `before` is the text said just before this
    /// audio (one piece of a long dictation), so Whisper carries on from it.
    pub fn transcribe_after(&self, pcm_16k: &[f32], lang: Language, terms: &str, hint: Option<&str>, before: &str) -> Result<Transcript, String> {
        let t0 = Instant::now();
        // A short silence tail helps the last word come out whole.
        let mut pcm = pcm_16k.to_vec();
        pcm.extend(std::iter::repeat_n(0.0, 16_000 * 3 / 10));
        // whisper.cpp needs at least ~1 s of audio.
        if pcm.len() < 16_000 + 1_600 {
            pcm.resize(16_000 + 1_600, 0.0);
        }
        let w = match &self.model {
            Model::Whisper(w) => w,
            Model::Tiny(t) => {
                let (raw, language, pt_share) = t.write(&pcm, lang, hint)?;
                let mut out = text::tidy(&raw);
                if language == "pt" {
                    out = text::to_pt_pt(&out);
                }
                return Ok(Transcript { text: out, language, elapsed: t0.elapsed(), pt_share });
            }
        };
        let (language, pt_share, both) = match lang {
            Language::English => ("en", None, false),
            Language::Portuguese => ("pt", None, false),
            Language::Auto => {
                let share = apply_hint(self.pt_share(w, &pcm)?, hint);
                let force = std::env::var_os("SUSSURRO_LANG_BOTH").is_some();
                let unsure = force || (share > UNSURE.0 && share < UNSURE.1);
                (if share > 0.5 { "pt" } else { "en" }, Some(share), unsure)
            }
        };
        let (language, (raw, _, no_speech)) = if both {
            // Close call: write it both ways and keep the one Whisper is surer of.
            // Whisper sounds sure of a wrong-language version too, so the
            // check only adds to the guess: a clear guess can't be overruled.
            let a = self.decode(w, &pcm, "pt", terms, before)?;
            let b = self.decode(w, &pcm, "en", terms, before)?;
            if prefer_pt(pt_share.unwrap_or(0.5), a.1, b.1) { ("pt", a) } else { ("en", b) }
        } else {
            (language, self.decode(w, &pcm, language, terms, before)?)
        };
        let mut out = text::tidy(&raw);
        if language == "pt" {
            out = text::to_pt_pt(&out);
        }
        let (peak, voiced_secs) = speech_stats(pcm_16k);
        if std::env::var_os("SUSSURRO_DEBUG_EVIDENCE").is_some() {
            eprintln!("evidence gate={} raw={out:?} peak={peak:.4} voiced={voiced_secs:.2}", has_voice(pcm_16k));
        }
        if text::drop_as_hallucination(&out, &text::Evidence { peak, voiced_secs, no_speech })
            || text::echoes_prompt(&out, &[EN_PROMPT, PT_PT_PROMPT], voiced_secs)
        {
            out.clear();
        }
        Ok(Transcript { text: out, language, elapsed: t0.elapsed(), pt_share })
    }

    /// One pass of Whisper in `language`: (raw text, mean token probability, no-speech).
    /// `before`: the text just before this audio, or "" for a whole dictation.
    fn decode(&self, w: &Whisper, pcm: &[f32], language: &'static str, terms: &str, before: &str) -> Result<(String, f32, f32), String> {
        // Beam search: weighs five candidate sentences and keeps the best.
        let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
        params.set_n_threads(threads() as i32);
        params.set_language(Some(language));
        params.set_translate(false);
        params.set_no_context(true);
        params.set_no_timestamps(true);
        params.set_single_segment(false);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_temperature(0.0);
        let base = if language == "pt" { PT_PT_PROMPT } else { EN_PROMPT };
        let mut prompt = if terms.is_empty() { base.to_string() } else { format!("{base} {terms}.") };
        // Last, so it's what Whisper reads right before the audio (and what it
        // keeps if the prompt is too long).
        if !before.is_empty() {
            prompt.push(' ');
            prompt.push_str(before);
        }
        params.set_initial_prompt(&prompt);
        params.set_audio_ctx(audio_ctx_for(pcm.len()));

        let mut st = w.state.borrow_mut();
        st.full(params, pcm).map_err(|e| format!("transcription failed: {e:?}"))?;
        let mut raw = String::new();
        let mut no_speech = 0.0f32;
        let (mut psum, mut pn) = (0.0f32, 0u32);
        for seg in st.as_iter() {
            let p = seg.no_speech_probability();
            if p > 0.75 {
                continue;
            }
            no_speech = no_speech.max(p);
            for i in 0..seg.n_tokens() {
                if let Some(tok) = seg.get_token(i) {
                    // Text tokens only: special ones (timestamps, [_BEG_]) come after end-of-text.
                    if tok.token_data().id < w.ctx.token_eot() {
                        psum += tok.token_probability();
                        pn += 1;
                    }
                }
            }
            if let Ok(s) = seg.to_str_lossy() {
                raw.push_str(&s);
                raw.push(' ');
            }
        }
        let mean = if pn > 0 { psum / pn as f32 } else { 0.0 };
        Ok((raw, mean, no_speech))
    }
}

/// Whisper encodes a 30 s window (1,500 frames of 20 ms) however short the clip.
/// A smaller window is 2-3x faster, but measured on real clips it wrecked short
/// Portuguese dictations ("We're" for a 4 s sentence), so it stays off.
/// SUSSURRO_MINCTX=<frames> turns it on for experiments only.
pub fn audio_ctx_for(n_samples: usize) -> i32 {
    let Some(floor) = std::env::var("SUSSURRO_MINCTX").ok().and_then(|v| v.parse::<i32>().ok()) else {
        return 0;
    };
    let secs = n_samples as f32 / 16_000.0;
    if secs >= 28.0 {
        return 0;
    }
    let need = (secs * 50.0).ceil() as i32 + 32;
    ((need + 63) / 64 * 64).clamp(floor, 1500)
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
/// not a fan, hiss or a key click) for a moment, or Whisper only invents words
/// ("Thank you."). Pieces of a long dictation use `has_speech`, since they
/// can be all talking with no quiet bit to compare against.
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

    #[test]
    fn clear_guess_beats_the_check() {
        // Sure it's Portuguese, but the English version reads more fluently.
        assert!(prefer_pt(0.999, 0.6, 0.9));
        assert!(!prefer_pt(0.001, 0.9, 0.6));
        // A real coin flip goes to the surer version.
        assert!(prefer_pt(0.5, 0.8, 0.7));
        assert!(!prefer_pt(0.5, 0.7, 0.8));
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
        let e = Engine::load(&crate::config::model_path(), Backend::Gpu).unwrap();
        let mut clips: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|f| f.ok()).map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        clips.sort();
        for p in &clips {
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            let lang = if name.contains("pt") { Language::Portuguese } else { Language::English };
            let (pcm, _) = crate::audio::read_wav_16k(p).unwrap();
            let raw = e.transcribe(&pcm, lang).unwrap();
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
