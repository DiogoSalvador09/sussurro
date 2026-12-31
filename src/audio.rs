//! Microphone capture with cpal. The stream only exists while the keys are held,
//! so Windows only shows "microphone in use" while you are actually talking.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MODEL_RATE: u32 = 16_000;

/// Collects mono samples at the device rate and keeps a live loudness value for the pill.
#[derive(Clone)]
pub struct Sink {
    samples: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
}

impl Sink {
    pub fn new() -> Sink {
        Sink { samples: Arc::new(Mutex::new(Vec::new())), level: Arc::new(AtomicU32::new(0)) }
    }

    pub fn level_handle(&self) -> Arc<AtomicU32> {
        self.level.clone()
    }

    /// Accepts interleaved frames, mixes them down to mono.
    pub fn push_interleaved(&self, data: &[f32], channels: usize) {
        let ch = channels.max(1);
        let mut sum_sq = 0.0f32;
        let mut n = 0usize;
        if let Ok(mut buf) = self.samples.lock() {
            buf.reserve(data.len() / ch);
            for frame in data.chunks_exact(ch) {
                let m = frame.iter().sum::<f32>() / ch as f32;
                sum_sq += m * m;
                n += 1;
                buf.push(m);
            }
        }
        if n > 0 {
            let rms = (sum_sq / n as f32).sqrt();
            // Map roughly -55 dBFS..-12 dBFS onto 0..1 for the level bars.
            let db = 20.0 * rms.max(1e-6).log10();
            let lvl = ((db + 55.0) / 43.0).clamp(0.0, 1.0);
            self.level.store(lvl.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn take(&self) -> Vec<f32> {
        self.level.store(0f32.to_bits(), Ordering::Relaxed);
        self.samples.lock().map(|mut b| std::mem::take(&mut *b)).unwrap_or_default()
    }

    /// The samples so far, handed over while the recording goes on.
    fn drain(&self) -> Vec<f32> {
        self.samples.lock().map(|mut b| std::mem::take(&mut *b)).unwrap_or_default()
    }

    pub fn clear(&self) {
        let _ = self.take();
    }

    /// Drops buffered audio but keeps the current level (for the level meter).
    pub fn drop_samples(&self) {
        if let Ok(mut b) = self.samples.lock() {
            b.clear();
        }
    }
}

pub fn level_of(h: &AtomicU32) -> f32 {
    f32::from_bits(h.load(Ordering::Relaxed))
}

/// Band-limited (windowed-sinc) resampler, any ratio.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let mut r = Resampler::new(from, to);
    let mut out = r.push(input);
    out.extend(r.finish());
    out
}

/// [`resample`] for audio that is still arriving: the pieces it gives back,
/// put together, are exactly what the whole recording would have given.
pub struct Resampler {
    from: u32,
    to: u32,
    /// Input still needed, starting at sample `base` of the recording.
    buf: Vec<f32>,
    base: usize,
    /// Output samples given so far.
    done: usize,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler { from, to, buf: Vec::new(), base: 0, done: 0 }
    }

    /// Adds input; returns the output that no later input can change.
    pub fn push(&mut self, input: &[f32]) -> Vec<f32> {
        if self.from == self.to {
            return input.to_vec();
        }
        self.buf.extend_from_slice(input);
        self.run(false)
    }

    /// The recording ended: the last bit of output.
    pub fn finish(&mut self) -> Vec<f32> {
        if self.from == self.to { Vec::new() } else { self.run(true) }
    }

    fn run(&mut self, last: bool) -> Vec<f32> {
        let ratio = self.to as f64 / self.from as f64;
        let len = self.base + self.buf.len();
        let out_len = ((len as f64) * ratio).floor() as usize;
        let fc = ratio.min(1.0) * 0.95; // cutoff relative to the input Nyquist, small guard band
        let half = (12.0 / fc).ceil() as isize;
        let step = self.from as f64 / self.to as f64;
        let mut out = Vec::new();
        while self.done < out_len {
            let t = self.done as f64 * step;
            let centre = t.floor() as isize;
            if !last && centre + half >= len as isize {
                break;
            }
            let mut acc = 0.0f64;
            let mut wsum = 0.0f64;
            for k in (centre - half + 1)..=(centre + half) {
                if k < 0 || k as usize >= len {
                    continue;
                }
                let x = t - k as f64;
                let sinc = if x.abs() < 1e-9 {
                    1.0
                } else {
                    let a = std::f64::consts::PI * fc * x;
                    a.sin() / a
                };
                // Blackman window over [-half, half]
                let wpos = (x / half as f64 + 1.0) * 0.5;
                let w = if (0.0..=1.0).contains(&wpos) {
                    0.42 - 0.5 * (2.0 * std::f64::consts::PI * wpos).cos()
                        + 0.08 * (4.0 * std::f64::consts::PI * wpos).cos()
                } else {
                    0.0
                };
                let h = sinc * w;
                acc += self.buf[k as usize - self.base] as f64 * h;
                wsum += h;
            }
            out.push(if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 });
            self.done += 1;
        }
        // What the next output still reaches back to.
        let next = (self.done as f64 * step).floor() as isize - half + 1;
        let drop = (next.max(0) as usize).saturating_sub(self.base).min(self.buf.len());
        self.buf.drain(..drop);
        self.base += drop;
        out
    }
}

/// A recording on its way to the speech model while you talk. When the channel
/// closes without an `End`, the recording was thrown away.
pub enum Feed {
    /// The next bit of audio, 16 kHz mono.
    More(Vec<f32>),
    End,
}

/// The last buffer needs this long to arrive after you let go.
pub const LAST_BUFFER: Duration = Duration::from_millis(30);

/// You have said something and stopped: the last 0.12 s (longer than the gap
/// inside a word like "okay") is far below your voice. In a noisy room it may
/// never say so.
pub fn gone_quiet(pcm_16k: &[f32]) -> bool {
    let loud = |s: &[f32]| s.chunks(320).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).fold(0.0, f32::max);
    let Some(at) = pcm_16k.len().checked_sub(1_920) else { return false };
    let voice = loud(&pcm_16k[..at]);
    voice > 0.005 && loud(&pcm_16k[at..]) < voice * 0.1
}

/// How often the audio so far is converted and passed on while recording.
const FEED_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

pub enum Cmd {
    /// Start recording from this microphone (None = Windows default). Once it's
    /// open, the closure gets the audio as it comes in.
    Start(Option<String>, Box<dyn FnOnce(Receiver<Feed>) + Send>),
    /// Stop and hand over the recording as 16 kHz mono.
    /// It listens up to this much longer first: until you stop talking or
    /// another command comes.
    Stop(Duration, Box<dyn FnOnce(Recording) + Send>),
    /// Stop and throw the recording away.
    Cancel,
}

pub struct Recording {
    pub samples_16k: Vec<f32>,
    pub error: Option<String>,
}

pub struct Recorder {
    tx: Sender<Cmd>,
    pub level: Arc<AtomicU32>,
}

impl Recorder {
    pub fn spawn(on_error: impl Fn(String) + Send + 'static) -> Recorder {
        let (tx, rx) = channel::<Cmd>();
        let sink = Sink::new();
        let level = sink.level_handle();
        std::thread::Builder::new()
            .name("sussurro-audio".into())
            .spawn(move || audio_thread(rx, sink, on_error))
            .expect("audio thread");
        Recorder { tx, level }
    }

    /// Both closures run on the recorder's thread, so what they pass on stays in order.
    pub fn start(&self, mic: Option<String>, live: impl FnOnce(Receiver<Feed>) + Send + 'static) {
        let _ = self.tx.send(Cmd::Start(mic, Box::new(live)));
    }

    pub fn stop(&self, tail: Duration, done: impl FnOnce(Recording) + Send + 'static) {
        let _ = self.tx.send(Cmd::Stop(tail, Box::new(done)));
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(Cmd::Cancel);
    }
}

/// The recording running now. Converting it bit by bit leaves next to nothing
/// to do at the end, so the microphone is free for the next one straight away.
struct Take {
    _stream: cpal::Stream,
    resampler: Resampler,
    samples_16k: Vec<f32>,
    feed: Sender<Feed>,
}

impl Take {
    fn add(&mut self, new: Vec<f32>) {
        if !new.is_empty() {
            self.samples_16k.extend_from_slice(&new);
            let _ = self.feed.send(Feed::More(new));
        }
    }
}

fn audio_thread(rx: Receiver<Cmd>, sink: Sink, on_error: impl Fn(String)) {
    let mut take: Option<Take> = None;
    let mut last_error: Option<String> = None;
    // Came in while the end of a recording was still being heard.
    let mut waiting: Option<Cmd> = None;
    loop {
        let cmd = match &mut take {
            _ if waiting.is_some() => waiting.take().unwrap(),
            Some(t) => match rx.recv_timeout(FEED_EVERY) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => {
                    let new = t.resampler.push(&sink.drain());
                    t.add(new);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
        };
        match cmd {
            Cmd::Start(mic, live) => {
                take = None;
                sink.clear();
                last_error = None;
                match open_stream(&sink, mic.as_deref()) {
                    Ok((stream, rate)) => {
                        let (feed, audio) = channel();
                        live(audio);
                        take = Some(Take { _stream: stream, resampler: Resampler::new(rate, MODEL_RATE), samples_16k: Vec::new(), feed });
                    }
                    Err(e) => {
                        on_error(e.clone());
                        last_error = Some(e);
                    }
                }
            }
            Cmd::Stop(tail, done) => {
                let mut samples_16k = Vec::new();
                if let Some(mut t) = take.take() {
                    let let_go = Instant::now();
                    std::thread::sleep(LAST_BUFFER);
                    while waiting.is_none() && let_go.elapsed() < tail {
                        let new = t.resampler.push(&sink.drain());
                        t.add(new);
                        if gone_quiet(&t.samples_16k) {
                            break;
                        }
                        waiting = rx.recv_timeout(Duration::from_millis(10)).ok();
                    }
                    let mut new = t.resampler.push(&sink.take());
                    new.extend(t.resampler.finish());
                    t.add(new);
                    let _ = t.feed.send(Feed::End);
                    samples_16k = t.samples_16k;
                }
                done(Recording { samples_16k, error: last_error.take() });
            }
            Cmd::Cancel => {
                take = None;
                sink.clear();
            }
        }
    }
}

/// What the default microphone is, without opening it (used by the self-test).
pub fn default_input_summary() -> Option<String> {
    let host = cpal::default_host();
    let dev = host.default_input_device()?;
    let cfg = dev.default_input_config().ok()?;
    Some(format!("{} Hz, {} ch, {:?}", cfg.sample_rate(), cfg.channels(), cfg.sample_format()))
}

/// Names of the microphones Windows offers, for the settings page.
pub fn input_names() -> Vec<String> {
    let host = cpal::default_host();
    let mut out = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for d in devs {
            if let Ok(desc) = d.description() {
                let n = desc.name().to_string();
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out
}

fn find_input(name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = name {
        if let Ok(devs) = host.input_devices() {
            for d in devs {
                if d.description().map(|x| x.name() == name).unwrap_or(false) {
                    return Some(d);
                }
            }
        }
    }
    // The chosen mic is unplugged (or none chosen): use the Windows default.
    host.default_input_device()
}

/// A live input level for the settings page; recording stops when it's dropped.
pub struct Meter {
    _stream: cpal::Stream,
    sink: Sink,
    pub level: Arc<AtomicU32>,
}

impl Meter {
    pub fn open(mic: Option<&str>) -> Result<Meter, String> {
        let sink = Sink::new();
        let level = sink.level_handle();
        let (stream, _) = open_stream(&sink, mic)?;
        Ok(Meter { _stream: stream, sink, level })
    }

    /// Current level 0..1. Also drops the buffered audio so it never grows.
    pub fn level(&self) -> f32 {
        self.sink.drop_samples();
        level_of(&self.level)
    }
}

/// A [`Meter`] that opens, runs and closes on its own thread, so opening the
/// device never stalls the window. It also keeps the list of microphones fresh.
/// Dropping it stops the thread and frees the microphone.
pub struct BackgroundMeter {
    level: Arc<AtomicU32>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    shared: Arc<Mutex<MeterInfo>>,
}

#[derive(Default, Clone)]
pub struct MeterInfo {
    /// The device is open and the level is live.
    pub open: bool,
    pub error: Option<String>,
    /// Microphone names, refreshed every few seconds; None until the first look.
    pub names: Option<Vec<String>>,
}

impl BackgroundMeter {
    pub fn spawn(mic: Option<String>) -> BackgroundMeter {
        BackgroundMeter::start(mic, true)
    }

    /// Only the level, without listing the microphones first (opens sooner).
    pub fn spawn_level_only(mic: Option<String>) -> BackgroundMeter {
        BackgroundMeter::start(mic, false)
    }

    fn start(mic: Option<String>, list: bool) -> BackgroundMeter {
        use std::sync::atomic::AtomicBool;
        let level = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(MeterInfo::default()));
        let (l, st, sh) = (level.clone(), stop.clone(), shared.clone());
        let _ = std::thread::Builder::new().name("sussurro-meter".into()).spawn(move || {
            if list {
                let names = input_names();
                if let Ok(mut i) = sh.lock() {
                    i.names = Some(names);
                }
            }
            if st.load(Ordering::Relaxed) {
                return;
            }
            let meter = Meter::open(mic.as_deref());
            if let Ok(mut i) = sh.lock() {
                match &meter {
                    Ok(_) => i.open = true,
                    Err(e) => i.error = Some(e.clone()),
                }
            }
            let mut ticks = 0u32;
            while !st.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(30));
                if let Ok(m) = &meter {
                    l.store(m.level().to_bits(), Ordering::Relaxed);
                }
                ticks += 1;
                if list && ticks % 100 == 0 {
                    let names = input_names();
                    if let Ok(mut i) = sh.lock() {
                        i.names = Some(names);
                    }
                }
            }
        });
        BackgroundMeter { level, stop, shared }
    }

    pub fn level(&self) -> f32 {
        level_of(&self.level)
    }

    pub fn info(&self) -> MeterInfo {
        self.shared.lock().map(|i| i.clone()).unwrap_or_default()
    }
}

impl Drop for BackgroundMeter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open_stream(sink: &Sink, mic: Option<&str>) -> Result<(cpal::Stream, u32), String> {
    let dev = find_input(mic).ok_or("No microphone found")?;
    let supported = dev.default_input_config().map_err(|e| format!("Microphone unavailable: {e}"))?;
    let fmt = supported.sample_format();
    let config = supported.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;
    let err_fn = |_e: cpal::Error| {};
    let timeout = Some(std::time::Duration::from_secs(2));

    macro_rules! build {
        ($t:ty, $conv:expr) => {{
            let s = sink.clone();
            let mut scratch: Vec<f32> = Vec::new();
            dev.build_input_stream::<$t, _, _>(
                config.clone(),
                move |data: &[$t], _| {
                    scratch.clear();
                    scratch.extend(data.iter().map(|&v| $conv(v)));
                    s.push_interleaved(&scratch, channels);
                },
                err_fn,
                timeout,
            )
        }};
    }

    let stream = match fmt {
        cpal::SampleFormat::F32 => build!(f32, |v: f32| v),
        cpal::SampleFormat::I16 => build!(i16, |v: i16| v as f32 / 32768.0),
        cpal::SampleFormat::I32 => build!(i32, |v: i32| v as f32 / 2147483648.0),
        cpal::SampleFormat::U16 => build!(u16, |v: u16| (v as f32 - 32768.0) / 32768.0),
        cpal::SampleFormat::I8 => build!(i8, |v: i8| v as f32 / 128.0),
        cpal::SampleFormat::U8 => build!(u8, |v: u8| (v as f32 - 128.0) / 128.0),
        cpal::SampleFormat::F64 => build!(f64, |v: f64| v as f32),
        other => return Err(format!("Unsupported microphone format {other:?}")),
    }
    .map_err(|e| format!("Microphone unavailable: {e}"))?;
    stream.play().map_err(|e| format!("Microphone unavailable: {e}"))?;
    Ok((stream, rate))
}

/// Reads any PCM WAV file as 16 kHz mono.
pub fn read_wav_16k(path: &std::path::Path) -> Result<(Vec<f32>, f32), String> {
    let mut r = hound::WavReader::open(path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().filter_map(Result::ok).map(|v| v as f32 * scale).collect()
        }
    };
    let mono: Vec<f32> = interleaved
        .chunks_exact(ch.max(1))
        .map(|f| f.iter().sum::<f32>() / ch.max(1) as f32)
        .collect();
    let secs = mono.len() as f32 / spec.sample_rate as f32;
    Ok((resample(&mono, spec.sample_rate, MODEL_RATE), secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converting_bit_by_bit_changes_nothing() {
        let input: Vec<f32> = (0..30_000).map(|i| ((i * i % 9973) as f32 / 9973.0 - 0.5) * 0.4).collect();
        for from in [48_000, 44_100, 16_000, 8_000] {
            let whole = resample(&input, from, MODEL_RATE);
            assert_eq!(whole.len(), (input.len() as f64 * (MODEL_RATE as f64 / from as f64)).floor() as usize);
            for size in [1, 37, 480, 4_801] {
                let mut r = Resampler::new(from, MODEL_RATE);
                let mut out = Vec::new();
                for c in input.chunks(size) {
                    out.extend(r.push(c));
                }
                out.extend(r.finish());
                assert!(out == whole, "{from} Hz in pieces of {size}");
            }
        }
        assert!(resample(&[], 48_000, MODEL_RATE).is_empty());
    }

    #[test]
    fn quiet_only_after_talking() {
        let tone = |n: usize, a: f32| (0..n).map(|i| (i as f32 * 0.1).sin() * a).collect::<Vec<f32>>();
        assert!(!gone_quiet(&[]));
        assert!(!gone_quiet(&tone(8_000, 0.001)), "nothing said yet");
        assert!(!gone_quiet(&tone(8_000, 0.2)), "still talking");
        assert!(!gone_quiet(&[tone(8_000, 0.2), tone(1_280, 0.001)].concat()), "a gap inside a word");
        assert!(gone_quiet(&[tone(8_000, 0.2), tone(2_400, 0.001)].concat()), "done");
    }

    /// Uses the real microphone: pressing again right after letting go records
    /// from the start. SUSSURRO_TALK=<seconds> for the first recording.
    #[test]
    #[ignore]
    fn press_again_straight_away() {
        let secs = std::env::var("SUSSURRO_TALK").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
        let rec = Recorder::spawn(|e| panic!("{e}"));
        let (tx, rx) = channel();
        let (tx2, t0) = (tx.clone(), Instant::now());
        rec.start(None, |_| {});
        std::thread::sleep(Duration::from_secs(secs));
        let let_go = Instant::now();
        // A long tail, which the second press must cut short.
        rec.stop(Duration::from_millis(800), move |r| tx.send((r.samples_16k.len(), let_go.elapsed())).unwrap());
        rec.start(None, |_| {});
        std::thread::sleep(Duration::from_millis(1000));
        rec.stop(LAST_BUFFER, move |r| tx2.send((r.samples_16k.len(), t0.elapsed())).unwrap());
        let ((a, took), (b, _)) = (rx.recv().unwrap(), rx.recv().unwrap());
        println!("first: {} ms heard of {secs} s, handed over {took:?} after letting go; second: {} ms heard of 1000", a / 16, b / 16);
        assert!(b > 14_000, "the start of the second one was missed");
    }
}
