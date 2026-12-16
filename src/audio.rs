//! Microphone capture with cpal. The stream only exists while the keys are held,
//! so Windows only shows "microphone in use" while you are actually talking.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub const WHISPER_RATE: u32 = 16_000;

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

    /// A copy of the samples from `from` on (while recording, for the chunker).
    pub fn copy_from(&self, from: usize) -> Vec<f32> {
        self.samples.lock().map(|b| b.get(from..).map(<[f32]>::to_vec).unwrap_or_default()).unwrap_or_default()
    }

    pub fn take(&self) -> Vec<f32> {
        self.level.store(0f32.to_bits(), Ordering::Relaxed);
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
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = to as f64 / from as f64;
    let out_len = ((input.len() as f64) * ratio).floor() as usize;
    let fc = ratio.min(1.0) * 0.95; // cutoff relative to the input Nyquist, small guard band
    let half = (12.0 / fc).ceil() as isize;
    let step = from as f64 / to as f64;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let t = i as f64 * step;
        let centre = t.floor() as isize;
        let mut acc = 0.0f64;
        let mut wsum = 0.0f64;
        for k in (centre - half + 1)..=(centre + half) {
            if k < 0 || k as usize >= input.len() {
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
            acc += input[k as usize] as f64 * h;
            wsum += h;
        }
        out.push(if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 });
    }
    out
}

/// Marks a recording that is written in pieces while you talk (stream.rs).
#[derive(Clone, Debug)]
pub struct ChunkTag {
    pub take: u64,
    pub lang: crate::config::Language,
    /// The app you were talking into (for the language hint).
    pub app: String,
}

/// One piece of a recording still going on, cut at a pause.
pub struct Chunk {
    pub tag: ChunkTag,
    /// 0, 1, 2... in order.
    pub index: usize,
    pub samples_16k: Vec<f32>,
}

/// How often a recording written in pieces is checked for a pause.
const CHUNK_POLL: std::time::Duration = std::time::Duration::from_millis(200);

pub enum Cmd {
    /// Start recording from this microphone (None = Windows default); with a
    /// tag, pieces are handed out while recording.
    Start(Option<String>, Option<ChunkTag>),
    /// Stop and hand back the recording as 16 kHz mono.
    Stop(Sender<Recording>),
    /// Stop and throw the recording away.
    Cancel,
}

pub struct Recording {
    pub samples_16k: Vec<f32>,
    pub error: Option<String>,
    /// The take it belongs to when it was written in pieces (0 otherwise).
    pub take: u64,
    /// Where the pieces already handed out end, at 16 kHz. Empty = one piece, as always.
    pub cuts: Vec<usize>,
}

pub struct Recorder {
    tx: Sender<Cmd>,
    pub level: Arc<AtomicU32>,
}

impl Recorder {
    pub fn spawn(on_error: impl Fn(String) + Send + 'static, on_chunk: impl Fn(Chunk) + Send + 'static) -> Recorder {
        let (tx, rx) = channel::<Cmd>();
        let sink = Sink::new();
        let level = sink.level_handle();
        std::thread::Builder::new()
            .name("sussurro-audio".into())
            .spawn(move || audio_thread(rx, sink, on_error, on_chunk))
            .expect("audio thread");
        Recorder { tx, level }
    }

    pub fn start(&self, mic: Option<String>, chunks: Option<ChunkTag>) {
        let _ = self.tx.send(Cmd::Start(mic, chunks));
    }

    pub fn stop(&self) -> Receiver<Recording> {
        let (tx, rx) = channel();
        let _ = self.tx.send(Cmd::Stop(tx));
        rx
    }

    pub fn cancel(&self) {
        let _ = self.tx.send(Cmd::Cancel);
    }
}

/// A recording being cut into pieces: the chunker, its tag, how much of the
/// sink it has read, and the next piece's number.
struct Pieces {
    chunker: crate::stream::Chunker,
    tag: ChunkTag,
    read: usize,
    next: usize,
}

fn audio_thread(rx: Receiver<Cmd>, sink: Sink, on_error: impl Fn(String), on_chunk: impl Fn(Chunk)) {
    use std::sync::mpsc::RecvTimeoutError;
    let mut stream: Option<cpal::Stream> = None;
    let mut rate = WHISPER_RATE;
    let mut last_error: Option<String> = None;
    let mut pieces: Option<Pieces> = None;
    loop {
        // While a recording is cut into pieces, wake up now and then to look for a pause.
        let cmd = if let (Some(p), true) = (pieces.as_mut(), stream.is_some()) {
            match rx.recv_timeout(CHUNK_POLL) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => {
                    let new = sink.copy_from(p.read);
                    p.read += new.len();
                    if let Some(raw) = p.chunker.feed(&new) {
                        let samples_16k = resample(&raw, rate, WHISPER_RATE);
                        on_chunk(Chunk { tag: p.tag.clone(), index: p.next, samples_16k });
                        p.next += 1;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            }
        };
        match cmd {
            Cmd::Start(mic, tag) => {
                stream = None;
                pieces = None;
                sink.clear();
                last_error = None;
                match open_stream(&sink, mic.as_deref()) {
                    Ok((s, r)) => {
                        rate = r;
                        stream = Some(s);
                        pieces = tag.map(|tag| Pieces { chunker: crate::stream::Chunker::new(r), tag, read: 0, next: 0 });
                    }
                    Err(e) => {
                        on_error(e.clone());
                        last_error = Some(e);
                    }
                }
            }
            Cmd::Stop(reply) => {
                // Let the last buffer arrive before closing the device.
                if stream.is_some() {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                stream = None;
                let raw = sink.take();
                let samples_16k = resample(&raw, rate, WHISPER_RATE);
                let (take, cuts) = match pieces.take() {
                    Some(p) => (p.tag.take, p.chunker.cuts_16k()),
                    None => (0, Vec::new()),
                };
                let _ = reply.send(Recording { samples_16k, error: last_error.take(), take, cuts });
            }
            Cmd::Cancel => {
                stream = None;
                pieces = None;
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
    Ok((resample(&mono, spec.sample_rate, WHISPER_RATE), secs))
}
