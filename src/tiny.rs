//! TinyASR, the speech model: small and quick on any processor. The library is
//! in vendor/tinyasr; the model files are downloaded once (model.rs).

use crate::audio::Feed;
use crate::config::{self, Language};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::Instant;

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

/// (text, language, Portuguese share on Auto).
pub type Written = (String, &'static str, Option<f32>);

/// The language is judged on the first 30 s of speech; a little over, to be past it for sure.
const LANG_SETTLED: usize = 31 * 16_000;
/// The language is first judged after this much audio, then each time it has doubled.
const LANG_FIRST: usize = 2 * 16_000;

/// One recording being written, sentence by sentence as each one ends.
struct Job<'m> {
    inner: tinyasr::Transcription<'m>,
    out: String,
}

impl<'m> Job<'m> {
    fn new(models: &'m tinyasr::Models, language: &str) -> Result<Job<'m>, String> {
        Ok(Job { inner: tinyasr::Transcription::new(models, language, tinyasr::DEFAULT_BEAM)?, out: String::new() })
    }

    /// Adds audio and writes every sentence that is over.
    fn push(&mut self, pcm: &[f32]) {
        self.inner.push(pcm);
        self.write();
    }

    fn finish(mut self) -> String {
        self.inner.finish();
        self.write();
        self.out
    }

    fn write(&mut self) {
        while let Some(words) = self.inner.next() {
            for w in words {
                if !w.join && !self.out.is_empty() {
                    self.out.push(' ');
                }
                self.out.push_str(&w.text);
            }
        }
    }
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

    /// Writes a recording while it is still being spoken, so only the last
    /// sentence is left when it ends. The text is the same as [`Tiny::write`] gives
    /// for the whole of it. Also returns when the recording ended; None when it was
    /// thrown away.
    pub fn listen(&self, feed: &Receiver<Feed>, lang: Language, hint: Option<&str>) -> Option<Result<(Written, Instant), String>> {
        let mut pcm: Vec<f32> = Vec::new();
        let mut job: Option<(&'static str, Job)> = None;
        let mut share = None;
        let (mut settled, mut check_at) = (lang != Language::Auto, LANG_FIRST);
        loop {
            let from = pcm.len();
            // Everything that has come in, at once: it may have piled up while the model loaded.
            let mut ended = false;
            let mut next = feed.recv().ok()?;
            loop {
                match next {
                    Feed::More(x) => pcm.extend_from_slice(&x),
                    Feed::End => {
                        ended = true;
                        break;
                    }
                }
                match feed.try_recv() {
                    Ok(f) => next = f,
                    Err(_) => break,
                }
            }
            let end = Instant::now();
            if !settled && (ended || pcm.len() >= check_at) {
                let (p, heard) = self.pt_share_of(&pcm);
                share = Some(crate::stt::apply_hint(p, hint));
                settled = heard >= LANG_SETTLED;
                check_at = pcm.len() * 2;
            }
            let language = match (lang, share) {
                (Language::English, _) => "en",
                (Language::Portuguese, _) => "pt",
                (Language::Auto, Some(s)) => pick(s),
                // Too early to tell.
                (Language::Auto, None) => continue,
            };
            // The first audio, or it turns out to be the other language: from the top.
            let new = match &mut job {
                Some((l, _)) if *l == language => &pcm[from..],
                _ => {
                    job = Some((language, match Job::new(&self.models, language) {
                        Ok(j) => j,
                        Err(e) => return Some(Err(e)),
                    }));
                    &pcm[..]
                }
            };
            if let Some((_, j)) = &mut job {
                j.push(new);
            }
            if ended {
                let out = job.map(|(_, j)| j.finish()).unwrap_or_default();
                // Nothing written: the other language and louder are tried on all of it.
                let written = if out.is_empty() { self.write(&pcm, lang, hint) } else { Ok((plain_end(&out), language, share)) };
                return Some(written.map(|w| (w, end)));
            }
        }
    }

    pub fn write(&self, pcm: &[f32], lang: Language, hint: Option<&str>) -> Result<Written, String> {
        let (mut language, share) = match lang {
            Language::English => ("en", None),
            Language::Portuguese => ("pt", None),
            Language::Auto => {
                let share = crate::stt::apply_hint(self.pt_share_of(pcm).0, hint);
                (pick(share), Some(share))
            }
        };
        // Nothing written: heard as the wrong language, or too quiet. Try the
        // other language, then both again with the sound turned up, then with
        // silence around it, which helps with one short word.
        let other = if language == "pt" { "en" } else { "pt" };
        let tries: &[&'static str] = if share.is_some() { &[language, other] } else { &[language] };
        let mut out = String::new();
        'done: for again in 0..4 {
            let changed = match again {
                0 => Vec::new(),
                1 => turned_up(pcm),
                2 => with_silence(pcm, 300, 0),
                _ => with_silence(&turned_up(pcm), 300, 500),
            };
            for &l in tries {
                out = self.pass(if again > 0 { &changed } else { pcm }, l)?;
                if !out.is_empty() {
                    language = l;
                    break 'done;
                }
            }
        }
        Ok((plain_end(&out), language, share))
    }

    /// How sure it is that this is Portuguese and not English (0..1), and how
    /// much speech there was to go by (in samples).
    /// `detect` can't say: its answer is low when it isn't sure of either.
    fn pt_share_of(&self, pcm: &[f32]) -> (f32, usize) {
        let speech = self.lid.speech(pcm);
        let x = speech.as_deref().filter(|s| !s.is_empty()).unwrap_or(pcm);
        let probs = self.lid.predict_parallel(x, tinyasr::lid::Mode::Fast);
        let of = |code: &str| self.lid.languages().iter().position(|l| l == code).and_then(|i| probs.get(i)).copied().unwrap_or(0.0);
        // European Portuguese is often heard as Spanish or Galician.
        (lean_pt(of("pt") + of("es") + of("gl"), of("en")), speech.as_ref().map_or(0, Vec::len))
    }

    fn pass(&self, pcm: &[f32], language: &str) -> Result<String, String> {
        let mut job = Job::new(&self.models, language)?;
        // All of it before the first word is asked for: nothing is waited on.
        job.inner.push(pcm);
        Ok(job.finish())
    }
}

/// The same audio with this much silence (ms) before and after.
fn with_silence(pcm: &[f32], before: usize, after: usize) -> Vec<f32> {
    let mut v = vec![0.0; before * 16];
    v.extend_from_slice(pcm);
    v.resize(v.len() + after * 16, 0.0);
    v
}

/// The language for a Portuguese share.
fn pick(share: f32) -> &'static str {
    if share > 0.5 { "pt" } else { "en" }
}

/// The same audio with its loudest moment at a normal speaking level.
fn turned_up(pcm: &[f32]) -> Vec<f32> {
    let loudest = pcm.chunks(480).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).fold(0.0, f32::max);
    let gain = (0.2 / loudest.max(1e-6)).clamp(1.0, 60.0);
    pcm.iter().map(|v| (v * gain).clamp(-1.0, 1.0)).collect()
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
mod brief_tests {
    use super::*;

    /// The first moments of every clip in SUSSURRO_CLIPS (names start with the
    /// language), as if the key came up that soon: how often nothing is written,
    /// with and without the microphone listening a little longer.
    #[test]
    #[ignore]
    fn brief_words_are_written() {
        let Ok(dir) = std::env::var("SUSSURRO_CLIPS") else { return };
        let t = Tiny::load().unwrap();
        let clips: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        // 0 = as the app does it: up to 250 ms, less when the voice has gone quiet.
        for tail in [30, 250, 0] {
            for ms in [300, 350, 500, 700, 900, 1_400, 1_900] {
                let mut waits = Vec::new();
                let (mut empty, mut other, mut slowest) = (0, 0, std::time::Duration::ZERO);
                for p in &clips {
                    let (pcm, _) = crate::audio::read_wav_16k(p).unwrap();
                    let on = t.lid.speech_ranges(&pcm).unwrap().first().map_or(0, |r| r.0 + 1_600);
                    let upto = |extra: usize| &pcm[on..(on + (ms + extra) * 16).min(pcm.len())];
                    let tail = if tail > 0 { tail } else { (30..250).step_by(10).find(|&e| crate::audio::gone_quiet(upto(e))).unwrap_or(250) };
                    waits.push(tail);
                    let x = upto(tail);
                    let t0 = Instant::now();
                    let (text, l, _) = t.write(x, Language::Auto, None).unwrap();
                    slowest = slowest.max(t0.elapsed());
                    empty += text.is_empty() as u32;
                    other += (!text.is_empty() && !p.file_name().unwrap().to_string_lossy().starts_with(l)) as u32;
                }
                let wait = waits.iter().sum::<usize>() / waits.len();
                println!("held {ms} ms, +{tail} ms (on average {wait}): {empty} of {} empty, {other} in the other language, slowest {slowest:?}", clips.len());
            }
        }
        for quiet in [vec![0.0; 9_600], (0..9_600).map(|i| ((i as f32 * 12.9898).sin() * 43758.547).fract() * 0.01).collect()] {
            assert_eq!(t.write(&quiet, Language::Auto, None).unwrap().0, "", "nothing is made up from silence");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lean_pt, plain_end, turned_up};

    #[test]
    fn quiet_audio_is_turned_up_loud_audio_is_not() {
        let peak = |v: Vec<f32>| v.into_iter().fold(0.0f32, |a, b| a.max(b.abs()));
        assert!((peak(turned_up(&[0.01; 960])) - 0.2).abs() < 1e-3);
        assert_eq!(peak(turned_up(&[0.5; 960])), 0.5);
        assert_eq!(peak(turned_up(&[0.0; 960])), 0.0);
        assert!(turned_up(&[]).is_empty());
    }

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
