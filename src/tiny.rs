//! TinyASR, the experimental speech model: small and quick on any processor,
//! but it gets more words wrong than Whisper. The library is in vendor/tinyasr.

use crate::config::{self, Language};
use std::path::PathBuf;

/// The three files it needs, each as (name, download size, SHA-256 of the
/// download, unpacked size). They come gzipped from the commit in [`URL`].
pub const FILES: [(&str, u64, &str, u64); 3] = [
    ("en-es-it-pt.tzf", 32_201_841, "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20", 36_923_569),
    ("silero_vad.onnx", 1_936_861, "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13", 2_204_103),
    ("tinylid.bin", 3_878_012, "3c5a84e8ef21c8245f07a9fe1f3ea2c0bf1366b2a2db7ecc26668d491ecf8e79", 4_443_098),
];
/// The same commit as the library in vendor/tinyasr, so the two always match.
pub const URL: &str = "https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models";

pub fn dir() -> PathBuf {
    config::models_dir().join("tinyasr")
}

pub fn ready() -> bool {
    FILES.iter().all(|(f, _, _, size)| std::fs::metadata(dir().join(f)).is_ok_and(|m| m.len() == *size))
}

pub struct Tiny {
    models: tinyasr::Models,
    /// Tells English from Portuguese.
    lid: tinyasr::lid::Model,
}

impl Tiny {
    pub fn load() -> Result<Tiny, String> {
        let fail = |e: &str| format!("TinyASR didn't load: {e}");
        let path = |i: usize| dir().join(FILES[i].0);
        // More than four threads measured no faster.
        let threads = crate::stt::threads().min(4);
        let mut models = tinyasr::Models::load_file(path(0), path(1)).map_err(fail)?;
        models.set_threads(threads);
        let mut lid = tinyasr::lid::Model::from_file(path(2)).map_err(fail)?;
        let vad = std::fs::read(path(1)).map_err(|e| fail(&e.to_string()))?;
        lid.set_vad(&vad).map_err(fail)?;
        lid.set_threads(threads);
        Ok(Tiny { models, lid })
    }

    /// (text, language, Portuguese share on Auto).
    pub fn write(&self, pcm: &[f32], lang: Language, hint: Option<&str>) -> Result<(String, &'static str, Option<f32>), String> {
        let (mut language, share) = match lang {
            Language::English => ("en", None),
            Language::Portuguese => ("pt", None),
            Language::Auto => {
                let share = crate::stt::apply_hint(self.pt_share(pcm), hint);
                (if share > 0.5 { "pt" } else { "en" }, Some(share))
            }
        };
        let mut out = self.pass(pcm, language)?;
        if out.is_empty() && share.is_some() {
            // Heard as the wrong language, it often writes nothing at all.
            let other = if language == "pt" { "en" } else { "pt" };
            out = self.pass(pcm, other)?;
            if !out.is_empty() {
                language = other;
            }
        }
        Ok((plain_end(&out), language, share))
    }

    /// How sure it is that this is Portuguese and not English (0..1).
    /// `detect` can't say: its answer is low when it isn't sure of either.
    fn pt_share(&self, pcm: &[f32]) -> f32 {
        let speech = self.lid.speech(pcm);
        let x = speech.as_deref().filter(|s| !s.is_empty()).unwrap_or(pcm);
        let probs = self.lid.predict_parallel(x, tinyasr::lid::Mode::Fast);
        let of = |code: &str| self.lid.languages().iter().position(|l| l == code).and_then(|i| probs.get(i)).copied().unwrap_or(0.0);
        // European Portuguese is often heard as Spanish or Galician.
        lean_pt(of("pt") + of("es") + of("gl"), of("en"))
    }

    fn pass(&self, pcm: &[f32], language: &str) -> Result<String, String> {
        let mut job = tinyasr::Transcription::new(&self.models, language, tinyasr::DEFAULT_BEAM)?;
        job.push(pcm);
        job.finish();
        let mut out = String::new();
        for w in job.flatten() {
            if !w.join && !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&w.text);
        }
        Ok(out)
    }
}

/// Portuguese share of the two, with 0.35 counting as even: on 166 test clips
/// English never measured above 0.15, but Portuguese often fell under 0.5.
fn lean_pt(pt: f32, en: f32) -> f32 {
    let pt = pt * (0.65 / 0.35);
    if pt + en > 0.0 { pt / (pt + en) } else { 0.5 }
}

/// It ends anything that sounds unfinished with "...", even "Sim, pode ser...".
fn plain_end(s: &str) -> String {
    let s = s.trim();
    match s.strip_suffix("...").or_else(|| s.strip_suffix('…')) {
        Some(rest) if !rest.is_empty() => format!("{}.", rest.trim_end_matches(['.', ',', ' '])),
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{lean_pt, plain_end};

    #[test]
    fn close_calls_lean_portuguese() {
        assert!(lean_pt(0.4, 0.6) > 0.5);
        assert!(lean_pt(0.15, 0.85) < 0.5);
        assert_eq!(lean_pt(0.0, 0.0), 0.5);
    }

    #[test]
    fn closing_dots_become_a_full_stop() {
        assert_eq!(plain_end("Sim, pode ser..."), "Sim, pode ser.");
        assert_eq!(plain_end("Okay, thanks…"), "Okay, thanks.");
        assert_eq!(plain_end("Wait... what?"), "Wait... what?");
        assert_eq!(plain_end("Done."), "Done.");
        assert_eq!(plain_end(""), "");
    }
}
