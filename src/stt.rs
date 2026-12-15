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
o autocarro chegou cedo e a equipa ficou contente com o registo.";
const EN_PROMPT: &str = "Hello, how are you? This is a dictated note, with punctuation.";

pub struct Engine {
    /// Kept alive for as long as the state that was made from it.
    _ctx: WhisperContext,
    /// Kept between dictations: building a fresh one each time costs GPU setup.
    state: RefCell<WhisperState>,
    pub backend: Backend,
    pub gpu_name: Option<String>,
    pub load_time: Duration,
}

pub struct Transcript {
    pub text: String,
    pub language: &'static str,
    pub elapsed: Duration,
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8)
}

/// Names of the Vulkan GPUs whisper.cpp can use (empty when none or built without Vulkan).
pub fn gpu_names() -> Vec<String> {
    #[cfg(feature = "vulkan")]
    {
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
        Ok(Engine { _ctx: ctx, state: RefCell::new(state), backend, gpu_name, load_time: t0.elapsed() })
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

    fn pick_language(&self, pcm: &[f32], lang: Language) -> Result<&'static str, String> {
        match lang {
            Language::English => Ok("en"),
            Language::Portuguese => Ok("pt"),
            Language::Auto => {
                // Reuses the engine's state, so no fresh GPU setup for this check.
                let mut st = self.state.borrow_mut();
                st.pcm_to_mel(pcm, threads()).map_err(|e| format!("{e:?}"))?;
                let (_, probs) = st.lang_detect(0, threads()).map_err(|e| format!("{e:?}"))?;
                let en = whisper_rs::get_lang_id("en").unwrap_or(0) as usize;
                let pt = whisper_rs::get_lang_id("pt").unwrap_or(8) as usize;
                let pe = probs.get(en).copied().unwrap_or(0.0);
                let pp = probs.get(pt).copied().unwrap_or(0.0);
                Ok(if pp > pe { "pt" } else { "en" })
            }
        }
    }

    pub fn transcribe(&self, pcm_16k: &[f32], lang: Language) -> Result<Transcript, String> {
        self.transcribe_with(pcm_16k, lang, "")
    }

    /// `terms`: your dictionary words, so Whisper knows how they're spelled.
    pub fn transcribe_with(&self, pcm_16k: &[f32], lang: Language, terms: &str) -> Result<Transcript, String> {
        let t0 = Instant::now();
        // A short silence tail helps the last word come out whole.
        let mut pcm = pcm_16k.to_vec();
        pcm.extend(std::iter::repeat_n(0.0, 16_000 * 3 / 10));
        // whisper.cpp needs at least ~1 s of audio.
        if pcm.len() < 16_000 + 1_600 {
            pcm.resize(16_000 + 1_600, 0.0);
        }
        let language = self.pick_language(&pcm, lang)?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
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
        let prompt = if terms.is_empty() { base.to_string() } else { format!("{base} {terms}.") };
        params.set_initial_prompt(&prompt);
        params.set_audio_ctx(audio_ctx_for(pcm.len()));

        let mut st = self.state.borrow_mut();
        st.full(params, &pcm).map_err(|e| format!("transcription failed: {e:?}"))?;
        let mut raw = String::new();
        for seg in st.as_iter() {
            if seg.no_speech_probability() > 0.75 {
                continue;
            }
            if let Ok(s) = seg.to_str_lossy() {
                raw.push_str(&s);
                raw.push(' ');
            }
        }
        let mut out = text::tidy(&raw);
        if language == "pt" {
            out = text::to_pt_pt(&out);
        }
        if text::is_hallucination(&out) {
            out.clear();
        }
        Ok(Transcript { text: out, language, elapsed: t0.elapsed() })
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

/// Loudness check so silence never reaches the model (which would invent words).
pub fn has_speech(pcm_16k: &[f32]) -> bool {
    if pcm_16k.len() < 16_000 / 4 {
        return false;
    }
    // Loudest 30 ms window must clear roughly -45 dBFS.
    pcm_16k
        .chunks(480)
        .map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
        .fold(0.0f32, f32::max)
        > 0.0056
}
