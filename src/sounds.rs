//! Start and stop sounds: short, soft taps built into the exe, and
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

/// The three sounds, built into the exe: Google's Material Design
/// "navigation forward / backward selection (minimal)" and "unavailable
/// selection" taps (CC-BY 4.0, see assets/sounds/NOTICE), as 48 kHz mono
/// 16-bit WAV, trimmed and set to about -30 dBFS (cancel -34).
static START: &[u8] = include_bytes!("../assets/sounds/start.wav");
static STOP: &[u8] = include_bytes!("../assets/sounds/stop.wav");
static CANCEL: &[u8] = include_bytes!("../assets/sounds/cancel.wav");

fn wav(s: Sound) -> &'static [u8] {
    match s {
        Sound::Start => START,
        Sound::Stop => STOP,
        Sound::Cancel => CANCEL,
    }
}

/// The sound as samples (-1..1) and its sample rate (the bench mixes the start
/// sound into test clips to check it never ends up in a dictation).
#[allow(dead_code)]
pub fn samples(s: Sound) -> (Vec<f32>, u32) {
    let b = wav(s);
    let rate = u32::from_le_bytes([b[24], b[25], b[26], b[27]]);
    let pcm = b[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    (pcm, rate)
}

/// Plays a WAV held in memory without waiting for it. False when Windows refused.
fn play_now(bytes: &'static [u8]) -> bool {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    unsafe { PlaySoundW(bytes.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) != 0 }
}

enum Req {
    One(Sound, Duration),
    Preview,
}

fn sender() -> Option<Sender<Req>> {
    static TX: OnceLock<Mutex<Sender<Req>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Req>();
        let _ = std::thread::Builder::new().name("sussurro-sound".into()).spawn(move || {
            while let Ok(r) = rx.recv() {
                match r {
                    Req::One(s, mic) => {
                        if s == Sound::Stop {
                            // The microphone takes a moment to close: wait so the
                            // tick can't end up at the end of the dictation.
                            std::thread::sleep(mic + Duration::from_millis(30));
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
        let _ = tx.send(Req::One(s, crate::audio::LAST_BUFFER));
    }
}

/// The stop tick, once the microphone has listened `mic` longer.
pub fn play_stop(mic: Duration) {
    if let Some(tx) = sender() {
        let _ = tx.send(Req::One(Sound::Stop, mic));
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

    #[test]
    fn short_quiet_and_well_formed() {
        for s in [Sound::Start, Sound::Stop, Sound::Cancel] {
            let b = wav(s);
            let r = hound::WavReader::new(std::io::Cursor::new(b)).unwrap();
            assert_eq!((r.spec().channels, r.spec().sample_rate, r.spec().bits_per_sample), (1, 48_000, 16), "{s:?}");
            let (v, rate) = samples(s);
            assert_eq!(rate, 48_000);
            assert_eq!(v.len(), r.len() as usize, "{s:?}: data starts at byte 44");
            let ms = v.len() as f32 * 1000.0 / rate as f32;
            assert!((150.0..=350.0).contains(&ms), "{s:?} lasts {ms} ms");
            let db = 20.0 * v.iter().fold(0.0f32, |m, x| m.max(x.abs())).log10();
            assert!((-35.0..=-29.0).contains(&db), "{s:?} peaks at {db} dBFS");
            assert!(v[0].abs() < 0.002 && v[v.len() - 1].abs() < 0.002, "{s:?} clicks");
        }
    }

    #[test]
    fn playsound_accepts_the_bytes() {
        // Same header and call as the real sounds, but all silence, so nothing is heard.
        static SILENT: OnceLock<Vec<u8>> = OnceLock::new();
        let b = SILENT.get_or_init(|| {
            let mut w = START[..44].to_vec();
            let n = 4800u32 * 2;
            w[4..8].copy_from_slice(&(36 + n).to_le_bytes());
            w[40..44].copy_from_slice(&n.to_le_bytes());
            w.extend(std::iter::repeat_n(0u8, n as usize));
            w
        });
        let ok = play_now(b);
        let devices = unsafe { windows_sys::Win32::Media::Audio::waveOutGetNumDevs() };
        assert!(ok || devices == 0);
    }
}
