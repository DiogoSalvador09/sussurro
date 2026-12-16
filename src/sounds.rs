//! Start and stop sounds: soft, short ticks made in code (no sound files) and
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

const RATE: u32 = 44_100;
/// About -24 dBFS at the loudest point: quiet next to anything else on the PC.
const PEAK: f32 = 0.063;

/// (start Hz, end Hz, length in ms) of each sound.
fn shape(s: Sound) -> (f32, f32, f32) {
    match s {
        Sound::Start => (1320.0, 1320.0, 40.0),
        Sound::Stop => (880.0, 880.0, 45.0),
        Sound::Cancel => (620.0, 470.0, 70.0),
    }
}

/// The sound as samples (-1..1) at `rate`: a sine with a little second
/// harmonic, a 3 ms rise and an exponential fall to silence.
pub fn samples(s: Sound, rate: u32) -> Vec<f32> {
    let (f0, f1, ms) = shape(s);
    let n = (rate as f32 * ms / 1000.0) as usize;
    let attack = rate as f32 * 0.003;
    // Falls about 40 dB over the sound's length.
    let tau = n as f32 / 4.6;
    let mut phase = 0.0f32;
    let raw: Vec<f32> = (0..n)
        .map(|i| {
            let x = i as f32 / n as f32;
            let f = f0 + (f1 - f0) * x;
            phase += std::f32::consts::TAU * f / rate as f32;
            let rise = (i as f32 / attack).min(1.0);
            // The last 2 ms go smoothly to zero so it ends without a click.
            let tail = ((n - i) as f32 / (rate as f32 * 0.002)).min(1.0);
            let env = rise * (-(i as f32) / tau).exp() * tail;
            env * (0.85 * phase.sin() + 0.15 * (2.0 * phase).sin())
        })
        .collect();
    let top = raw.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    raw.into_iter().map(|v| v * PEAK / top).collect()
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
    for v in pcm {
        b.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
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
            assert!((35.0..=80.0).contains(&ms), "{s:?} lasts {ms} ms");
            // Quiet: about -24 dBFS at the loudest.
            let db = 20.0 * peak(&v).log10();
            assert!((-26.0..=-23.0).contains(&db), "{s:?} peaks at {db} dBFS");
            // Starts and ends at (near) zero: no click.
            assert!(v[0].abs() < 0.005 && v[v.len() - 1].abs() < 0.002, "{s:?} clicks");
        }
        // Start is higher than stop.
        assert!(shape(Sound::Start).0 > shape(Sound::Stop).0);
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
