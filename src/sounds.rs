//! Start and stop sounds: "the pill", a short soft sweep made in code (no sound files) and
//! played with Windows' PlaySound from a thread of their own, so the talk key
//! is never held up.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sound {
    /// Listening started: short and high.
    Start,
    /// You let go: same tick, lower.
    Stop,
    /// Thrown away (Esc): a soft falling note.
    Cancel,
}

const RATE: u32 = 48_000;
/// About -30 dBFS at the loudest point: half as loud as the first ticks, and
/// quiet next to anything else on the PC.
const PEAK: f32 = 0.0316;

/// (from Hz, to Hz, length in s) of each sound's sweep: "the pill" opening up
/// to start, closing down to stop, and a smaller, lower close to cancel.
fn shape(s: Sound) -> (f32, f32, f32) {
    match s {
        Sound::Start => (520.0, 1040.0, 0.16),
        Sound::Stop => (1040.0, 520.0, 0.16),
        Sound::Cancel => (600.0, 420.0, 0.12),
    }
}

/// Every sound is padded to this length (s), so its soft echoes can finish.
const LENGTH: f32 = 0.2;

/// The sound as samples (-1..1) at `rate`: a sine whose pitch glides from one
/// note to the other over the first 70%, under a smooth rise-and-fall, with a
/// few faint early echoes (a small room, no long tail), then a 15 ms fade out.
pub fn samples(s: Sound, rate: u32) -> Vec<f32> {
    let (f0, f1, dur) = shape(s);
    let r = rate as f32;
    let total = (r * LENGTH) as usize;
    let n = ((r * dur) as usize).min(total);
    let mut dry = vec![0.0f32; total];
    let mut phase = 0.0f64;
    for (i, v) in dry.iter_mut().take(n).enumerate() {
        let t = i as f32 / r;
        let f = f0 * (f1 / f0).powf((t / (dur * 0.7)).min(1.0));
        phase += std::f64::consts::TAU * f as f64 / r as f64;
        let env = (std::f32::consts::PI * (t / dur).min(1.0)).sin().max(0.0).powf(1.5);
        *v = env * phase.sin() as f32;
    }
    // Early echoes: (delay ms, gain).
    let mut out = dry.clone();
    for (ms, g) in [(11.0, 0.5), (17.0, 0.4), (23.0, 0.3), (31.0, 0.22), (43.0, 0.15), (59.0, 0.1)] {
        let k = (r * ms / 1000.0) as usize;
        for i in k..total {
            out[i] += 0.05 * g * 4.0 * dry[i - k];
        }
    }
    let top = out.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let fade = (r * 0.015) as usize;
    for (i, v) in out.iter_mut().enumerate() {
        *v *= PEAK / top;
        if i + fade >= total {
            *v *= (total - i) as f32 / fade as f32;
        }
    }
    out
}

/// A 16-bit mono WAV file in memory.
pub fn wav_bytes(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    // Triangular dither keeps the quiet fade smooth instead of grainy.
    let mut seed = 0x9E37_79B9u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    for v in pcm {
        let d = rnd() - rnd();
        b.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0 + d).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes());
    }
    b
}

/// The three sounds, made once. PlaySound reads them while they play, so they live for good.
fn bank() -> &'static [Vec<u8>; 3] {
    static BANK: OnceLock<[Vec<u8>; 3]> = OnceLock::new();
    BANK.get_or_init(|| [Sound::Start, Sound::Stop, Sound::Cancel].map(|s| wav_bytes(&samples(s, RATE), RATE)))
}

fn wav(s: Sound) -> &'static [u8] {
    &bank()[s as usize]
}

/// Plays a WAV held in memory without waiting for it. False when Windows refused.
fn play_now(bytes: &'static [u8]) -> bool {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    unsafe { PlaySoundW(bytes.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
}

enum Req {
    One(Sound),
    Preview,
}

fn sender() -> Option<Sender<Req>> {
    static TX: OnceLock<Mutex<Sender<Req>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Req>();
        let _ = std::thread::Builder::new().name("sussurro-sound".into()).spawn(move || {
            while let Ok(r) = rx.recv() {
                match r {
                    Req::One(s) => {
                        if s == Sound::Stop {
                            // The microphone takes a moment to close: wait so the
                            // tick can't end up at the end of the dictation.
                            std::thread::sleep(Duration::from_millis(60));
                        }
                        play_now(wav(s));
                    }
                    Req::Preview => {
                        play_now(wav(Sound::Start));
                        std::thread::sleep(Duration::from_millis(450));
                        play_now(wav(Sound::Stop));
                    }
                }
            }
        });
        Mutex::new(tx)
    });
    tx.lock().ok().map(|t| t.clone())
}

/// Plays a sound in the background; returns at once.
pub fn play(s: Sound) {
    if let Some(tx) = sender() {
        let _ = tx.send(Req::One(s));
    }
}

/// Settings' preview button: the start tick, then the stop tick.
pub fn preview() {
    if let Some(tx) = sender() {
        let _ = tx.send(Req::Preview);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(v: &[f32]) -> f32 {
        v.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    }

    #[test]
    fn soft_short_and_click_free() {
        for s in [Sound::Start, Sound::Stop, Sound::Cancel] {
            let v = samples(s, RATE);
            let ms = v.len() as f32 * 1000.0 / RATE as f32;
            assert!((150.0..=250.0).contains(&ms), "{s:?} lasts {ms} ms");
            // Quiet: about -30 dBFS at the loudest.
            let db = 20.0 * peak(&v).log10();
            assert!((-31.0..=-29.0).contains(&db), "{s:?} peaks at {db} dBFS");
            // Starts and ends at (near) zero: no click.
            assert!(v[0].abs() < 0.005 && v[v.len() - 1].abs() < 0.002, "{s:?} clicks");
        }
        // Start opens upward, stop closes downward.
        assert!(shape(Sound::Start).1 > shape(Sound::Start).0 && shape(Sound::Stop).1 < shape(Sound::Stop).0);
    }

    #[test]
    fn wav_is_well_formed() {
        let pcm = samples(Sound::Start, RATE);
        let b = wav_bytes(&pcm, RATE);
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(&b[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize, b.len() - 8);
        assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), RATE);
        assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize, pcm.len() * 2);
        // hound reads it back the same.
        let r = hound::WavReader::new(std::io::Cursor::new(b)).unwrap();
        assert_eq!(r.spec().channels, 1);
        assert_eq!(r.len() as usize, pcm.len());
    }

    #[test]
    fn playsound_accepts_the_bytes() {
        // Same header and call as the real sounds, but all silence, so nothing is heard.
        static SILENT: OnceLock<Vec<u8>> = OnceLock::new();
        let b = SILENT.get_or_init(|| wav_bytes(&vec![0.0; 1764], RATE));
        // No sound device (a CI box) is the one acceptable refusal.
        let ok = play_now(b);
        let devices = unsafe { windows_sys::Win32::Media::Audio::waveOutGetNumDevs() };
        assert!(ok || devices == 0);
    }
}
