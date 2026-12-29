//! The tray app: keyboard hook, pill window, tray menu, and the
//! record -> transcribe -> paste loop.

use crate::audio::{self, Recorder, Recording};
use crate::config::{self, EngineChoice, EnginePref, InsertMode, Language, Settings, SpeechModel};
use crate::history;
use crate::words::Words;
use crate::hotkey::{self, Action, Mode};
use crate::paste;
use crate::render::{self, BARS, PillFrame, PillState};
use crate::stt::{self, Backend, Engine};
use crate::traymenu;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_HOTKEY_ACTION: u32 = WM_APP + 2;
const WM_WORKER: u32 = WM_APP + 3;

/// The always-on logo follows the window you're using to its screen at once:
/// Windows tells us when another window comes to the front or finishes moving,
/// instead of us checking once a second.
mod follow_focus {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};

    pub const MOVED: u32 = WM_APP + 42;
    const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
    const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
    const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
    static TARGET: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, _: HWND, id_object: i32, _: i32, _: u32, _: u32) {
        // Only whole windows (OBJID_WINDOW = 0), not their parts.
        if id_object == 0 {
            let t = TARGET.load(Ordering::Acquire);
            if t != 0 {
                unsafe { PostMessageW(t as HWND, MOVED, 0, 0) };
            }
        }
    }

    /// Starts watching (once); later calls only update which window is told.
    pub fn watch(pill: HWND) {
        if TARGET.swap(pill as usize, Ordering::AcqRel) != 0 {
            return;
        }
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        unsafe {
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(on_event), 0, 0, flags);
            SetWinEventHook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, std::ptr::null_mut(), Some(on_event), 0, 0, flags);
            SetWinEventHook(EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND, std::ptr::null_mut(), Some(on_event), 0, 0, flags);
        }
    }
}

/// Pill animation paced by the screen: one frame per refresh (60, 144, 240 Hz...),
/// and only while something moves. A thread waits for each composition
/// (DwmFlush) and asks the pill window for a frame; it never queues more than one.
mod vsync {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex, OnceLock};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

    pub const FRAME_MSG: u32 = WM_APP + 41;
    static ON: AtomicBool = AtomicBool::new(false);
    static PENDING: AtomicBool = AtomicBool::new(false);
    static TARGET: AtomicUsize = AtomicUsize::new(0);
    static WAKE: OnceLock<(Mutex<()>, Condvar)> = OnceLock::new();

    fn wake() -> &'static (Mutex<()>, Condvar) {
        WAKE.get_or_init(|| {
            std::thread::spawn(|| loop {
                let (m, cv) = wake();
                {
                    let mut g = m.lock().unwrap();
                    while !ON.load(Ordering::Acquire) {
                        g = cv.wait(g).unwrap();
                    }
                }
                // Blocks until the next screen refresh is composed.
                let ok = unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } >= 0;
                if !ok {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
                if ON.load(Ordering::Acquire) && !PENDING.swap(true, Ordering::AcqRel) {
                    unsafe { PostMessageW(TARGET.load(Ordering::Acquire) as HWND, FRAME_MSG, 0, 0) };
                }
            });
            (Mutex::new(()), Condvar::new())
        })
    }

    pub fn start(hwnd: HWND) {
        TARGET.store(hwnd as usize, Ordering::Release);
        if !ON.swap(true, Ordering::AcqRel) {
            let (m, cv) = wake();
            let _g = m.lock().unwrap();
            cv.notify_all();
        }
    }

    pub fn stop() {
        ON.store(false, Ordering::Release);
    }

    pub fn frame_taken() {
        PENDING.store(false, Ordering::Release);
    }
}
const TIMER_PASTE: usize = 2;
const TIMER_RESTORE: usize = 3;
const TIMER_NOTICE: usize = 4;
const TIMER_MAX_RECORD: usize = 5;
const TIMER_START_SOUND: usize = 6;

/// The start tick waits this long, so a Windows shortcut that begins like the
/// talk key (Ctrl+Win+Right) is cancelled before it ever ticks.
const START_SOUND_DELAY_MS: u32 = 120;

/// Holds shorter than this are treated as an accidental tap.
pub const MIN_HOLD_MS: u64 = 300;
/// A recording cut short after this long is kept in history (shorter ones are stray taps).
pub const SAVE_ON_CANCEL_MS: u64 = 1000;
/// The clipboard is put back no sooner than this after Ctrl+V...
pub const RESTORE_MIN_MS: u64 = 600;
/// ...and once the target app has answered twice in a row (it is pumping
/// messages, so it has handled the paste), or at the latest after this.
pub const RESTORE_MAX_MS: u64 = 2000;
const RESTORE_POLL_MS: u32 = 100;
/// Safety cap: a recording stops on its own after 5 minutes.
pub const MAX_RECORD_MS: u32 = 5 * 60 * 1000;
/// Longer cap while hands-free, for long dictations.
pub const MAX_LOCKED_MS: u32 = 10 * 60 * 1000;
/// Longest wait for Ctrl/Win to be physically released before pasting anyway.
pub const KEY_RELEASE_WAIT_MS: u64 = 1500;
pub const NOTICE_MS: u32 = 1600;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let w: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

// ---------------------------------------------------------------- worker ----

pub enum WorkerMsg {
    Audio { rec: Recording, lang: Language, hint: Option<String> },
    /// A piece of a long recording still going on (Write while I talk).
    Chunk(audio::Chunk),
    /// Settings changed which processor runs the model: load it again.
    SetEngine(EngineChoice),
    /// Try the model download (or load) again now (tray menu).
    Retry,
    /// The talk key went down: have the model in memory by the time you stop.
    Wake,
    /// The window closed: leave memory now instead of after `FREE_AFTER`.
    Free,
}

pub enum Event {
    Downloading(f32),
    Loading,
    Ready { backend: Backend, gpu: Option<String> },
    ModelError(String),
    /// The answer to one recording: its text (empty = nothing heard).
    Text { text: String, lang: String, pt_share: Option<f32>, fixes: u32 },
    /// The answer to one recording: it failed.
    Failed(String),
    /// The microphone couldn't be opened (from the recorder, not an answer).
    MicError(String),
    /// The update check found a newer release (version) not yet announced.
    UpdateAvailable(String),
    /// Words learned from corrections you made after a dictation.
    Learned(Vec<String>),
}

fn spawn_worker(main: HWND, events: Sender<Event>, pref: EngineChoice) -> Sender<WorkerMsg> {
    let (tx, rx) = channel::<WorkerMsg>();
    let main = main as usize;
    std::thread::Builder::new()
        .name("sussurro-engine".into())
        .spawn(move || worker(rx, events, main, pref, || Settings::load().free_idle.then_some(FREE_AFTER)))
        .expect("worker thread");
    tx
}

fn post(main: usize, events: &Sender<Event>, e: Event) {
    let _ = events.send(e);
    unsafe { PostMessageW(main as HWND, WM_WORKER, 0, 0) };
}

/// How often the engine looks for an update (update::check_if_due asks GitHub
/// at most every 5 minutes, and an unchanged answer costs nothing).
const UPDATE_LOOP: Duration = Duration::from_secs(5 * 60);

/// Starts the background update checker once per engine, after the model is ready.
fn spawn_update_checker(main: usize, events: Sender<Event>) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("sussurro-update".into()).spawn(move || {
        loop {
            crate::update::check_if_due();
            if let Some(version) = crate::update::take_new_notification() {
                post(main, &events, Event::UpdateAvailable(version));
            }
            std::thread::sleep(UPDATE_LOOP);
        }
    });
}

fn load_engine(pref: EngineChoice) -> Result<Engine, String> {
    if pref.model == SpeechModel::Tiny {
        return Engine::load_tiny();
    }
    match pref.pref {
        EnginePref::Auto => Engine::load_best(&config::model_path()),
        EnginePref::CpuOnly => Engine::load(&config::model_path(), Backend::Cpu),
    }
}

/// After a failed download the engine tries again on its own after these waits
/// (the last one repeats). "Retry download" in the tray menu skips the wait.
const DOWNLOAD_RETRY: [Duration; 4] =
    [Duration::from_secs(60), Duration::from_secs(120), Duration::from_secs(300), Duration::from_secs(600)];

/// Downloads the model if needed, loads it and warms it up.
fn prepare(pref: EngineChoice, events: &Sender<Event>, main: usize) -> Result<Engine, String> {
    if !pref.model.ready() {
        post(main, events, Event::Downloading(0.0));
        let progress = |done: u64, total: Option<u64>| {
            let p = total.map(|t| done as f32 / t as f32).unwrap_or(0.0);
            post(main, events, Event::Downloading(p));
        };
        match pref.model {
            SpeechModel::Whisper => crate::model::download(progress).map(|_| ())?,
            SpeechModel::Tiny => crate::model::download_tiny(progress)?,
        }
    }
    post(main, events, Event::Loading);
    let engine = load_engine(pref)?;
    engine.warm_up();
    post(main, events, Event::Ready { backend: engine.backend, gpu: engine.gpu_name.clone() });
    Ok(engine)
}

/// Writes one piece of a long dictation; on GPU trouble switches to the CPU
/// and tries once more, as for a whole dictation.
fn write_piece(engine: &mut Engine, pcm: &[f32], lang: Language, terms: &str, hint: Option<&str>, before: &str, main: usize, events: &Sender<Event>) -> Result<stt::Transcript, String> {
    let res = engine.transcribe_after(pcm, lang, terms, hint, before);
    if res.is_err() && engine.backend == Backend::Gpu {
        if let Ok(cpu) = Engine::load(&config::model_path(), Backend::Cpu) {
            *engine = cpu;
            post(main, events, Event::Ready { backend: Backend::Cpu, gpu: None });
            return engine.transcribe_after(pcm, lang, terms, hint, before);
        }
    }
    res
}

/// Without a dictation for this long, the model leaves memory (Free memory when idle).
const FREE_AFTER: Duration = Duration::from_secs(10 * 60);

/// Dictated text on its way out: filler words, question marks, then your dictionary.
/// `asked`: the voice went up at the end.
/// Returns it with how many words the dictionary changed.
fn finish_text(raw: &str, lang: &str, asked: bool, words: &Words) -> (String, u32) {
    if raw.is_empty() {
        return (String::new(), 0);
    }
    let clean = if Settings::load().fillers { crate::text::drop_fillers(raw, lang) } else { raw.to_string() };
    let clean = crate::text::mark_questions(&clean, lang, asked);
    let text = words.apply(&clean);
    let fixes = crate::words::changed_words(&clean, &text);
    (text, fixes)
}

/// `free_after`: how long without a dictation until the model leaves memory
/// (None = never), asked again each time.
fn worker(rx: Receiver<WorkerMsg>, events: Sender<Event>, main: usize, pref: EngineChoice, free_after: impl Fn() -> Option<Duration>) {
    let mut pref = pref;
    let mut failures = 0usize;
    // Pieces already written, kept across an engine reload.
    let mut streams = crate::stream::Streams::default();
    loop {
        let engine = match prepare(pref, &events, main) {
            Ok(e) => {
                failures = 0;
                e
            }
            Err(e) => {
                // Stay alive: show the error, answer dictations, try again later
                // (a failed download on a timer; a failed load when asked).
                let wait = (!pref.model.ready()).then(|| DOWNLOAD_RETRY[failures.min(DOWNLOAD_RETRY.len() - 1)]);
                failures += 1;
                let shown = match wait {
                    Some(w) => format!("{e} (trying again in {} min)", w.as_secs().div_ceil(60)),
                    None => e,
                };
                post(main, &events, Event::ModelError(shown));
                let until = wait.map(|w| Instant::now() + w);
                loop {
                    let got = match until {
                        Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
                        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    match got {
                        Ok(WorkerMsg::Audio { .. }) => {
                            post(main, &events, Event::Failed("The speech model isn't ready yet".into()))
                        }
                        // The final recording carries all the audio: pieces can wait.
                        Ok(WorkerMsg::Chunk(_) | WorkerMsg::Wake | WorkerMsg::Free) => {}
                        Ok(WorkerMsg::SetEngine(p)) => {
                            pref = p;
                            break;
                        }
                        Ok(WorkerMsg::Retry) | Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                continue;
            }
        };

        // None = freed while idle.
        let mut slot = Some(engine);
        loop {
            let wait = if slot.is_some() { free_after() } else { None };
            let msg = match wait {
                Some(w) => match rx.recv_timeout(w) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => {
                        // Still "ready" to the window: the next key press brings it back.
                        if free_after().is_some() {
                            slot = None;
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(m) => m,
                    Err(_) => return,
                },
            };
            if slot.is_none() && matches!(msg, WorkerMsg::Wake | WorkerMsg::Chunk(_) | WorkerMsg::Audio { .. }) {
                post(main, &events, Event::Loading);
                // No warm-up pass: your own words are next.
                match load_engine(pref) {
                    Ok(e) => {
                        post(main, &events, Event::Ready { backend: e.backend, gpu: e.gpu_name.clone() });
                        slot = Some(e);
                    }
                    Err(e) => {
                        // Answer the recording, then start over (the file may need a new download).
                        if let WorkerMsg::Audio { rec, .. } = msg {
                            streams.forget(rec.take);
                            post(main, &events, Event::Failed(e));
                        }
                        break;
                    }
                }
            }
            let engine = match (&msg, &mut slot) {
                (WorkerMsg::SetEngine(p), _) => {
                    if *p == pref {
                        continue;
                    }
                    pref = *p;
                    // Leaving the loop frees the old one (graphics memory) before loading the new one.
                    break;
                }
                (WorkerMsg::Free, s) => {
                    if free_after().is_some() {
                        *s = None;
                    }
                    continue;
                }
                (WorkerMsg::Retry | WorkerMsg::Wake, _) | (_, None) => continue,
                (_, Some(e)) => e,
            };
            match msg {
                WorkerMsg::Retry | WorkerMsg::Wake | WorkerMsg::Free | WorkerMsg::SetEngine(_) => {}
                // Quick enough to write it all at the end, which also reads better.
                WorkerMsg::Chunk(_) if engine.is_tiny() => {}
                WorkerMsg::Chunk(c) => {
                    let take = c.tag.take;
                    // Thrown away meanwhile: skip it, a new dictation shouldn't wait.
                    if crate::stream::is_cancelled(take) {
                        streams.forget(take);
                        continue;
                    }
                    let terms = Words::load().prompt_terms();
                    let app = c.tag.app.clone();
                    let mut write = |pcm: &[f32], l: Language, h: Option<&str>, before: &str| {
                        write_piece(engine, pcm, l, &terms, h, before, main, &events)
                    };
                    streams.piece(take, c.index, &c.samples_16k, c.tag.lang, || history::recent_lang(&app, 15 * 60 * 1000), &mut write);
                }
                WorkerMsg::Audio { rec, lang, hint } => {
                    if let Some(e) = rec.error {
                        streams.forget(rec.take);
                        post(main, &events, Event::Failed(e));
                        continue;
                    }
                    if !rec.cuts.is_empty() && !engine.is_tiny() {
                        // Written in pieces while you talked: only the tail is left.
                        let words = Words::load();
                        let terms = words.prompt_terms();
                        let mut write = |pcm: &[f32], l: Language, h: Option<&str>, before: &str| {
                            write_piece(engine, pcm, l, &terms, h, before, main, &events)
                        };
                        let res = streams.finish(rec.take, &rec.samples_16k, &rec.cuts, lang, hint.as_deref(), &mut write);
                        match res {
                            Ok(d) => {
                                let (text, fixes) = finish_text(&d.text, d.language, stt::sounds_asked(&rec.samples_16k), &words);
                                post(main, &events, Event::Text { text, lang: d.language.to_string(), pt_share: d.pt_share, fixes })
                            }
                            Err(e) => {
                                streams.forget(rec.take);
                                post(main, &events, Event::Failed(e))
                            }
                        }
                        continue;
                    }
                    // Pieces another model wrote before a switch mid-dictation.
                    streams.forget(rec.take);
                    if !stt::has_voice(&rec.samples_16k) {
                        post(main, &events, Event::Text { text: String::new(), lang: String::new(), pt_share: None, fixes: 0 });
                        continue;
                    }
                    let words = Words::load();
                    let terms = words.prompt_terms();
                    let mut res = engine.transcribe_hinted(&rec.samples_16k, lang, &terms, hint.as_deref());
                    if res.is_err() && engine.backend == Backend::Gpu {
                        // GPU trouble mid-session: switch to the CPU and try once more.
                        if let Ok(cpu) = Engine::load(&config::model_path(), Backend::Cpu) {
                            *engine = cpu;
                            post(main, &events, Event::Ready { backend: Backend::Cpu, gpu: None });
                            res = engine.transcribe_hinted(&rec.samples_16k, lang, &terms, hint.as_deref());
                        }
                    }
                    match res {
                        Ok(t) => {
                            let (text, fixes) = finish_text(&t.text, t.language, stt::sounds_asked(&rec.samples_16k), &words);
                            post(main, &events, Event::Text { text, lang: t.language.to_string(), pt_share: t.pt_share, fixes })
                        }
                        Err(e) => post(main, &events, Event::Failed(e)),
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ pill ----

pub struct Pill {
    pub hwnd: HWND,
    pub state: Option<PillState>,
    since: Instant,
    pub bars: [f32; BARS],
    opacity: f32,
    fading_out: bool,
    topmost: bool,
    /// Keep the round logo on screen between dictations.
    idle: bool,
    /// How far the logo has opened into the pill, 0..1 (linear; eased when drawn).
    open: f32,
    level: f32,
    clock: f32,
    last: Instant,
    shown: bool,
    /// 0 while you talk, 1 while it writes or shows a notice.
    flat: f32,
    /// The words on the right: their text, rasterised mask, and fade (dips to swap).
    label: String,
    label_mask: Option<render::TextMask>,
    label_fade: f32,
    /// The words' width, eased so the pill slides to fit a new label.
    text_w: f32,
    /// Closing straight from talking (a cancel): quicker, no bounce.
    closing_fast: bool,
    /// Mouse over the logo (it grows a little), eased.
    hover: bool,
    hov: f32,
    /// Gathering into one grey dot for a notice, eased.
    notice: f32,
    /// Where it was dragged to; None = bottom centre.
    spot: Option<crate::pillpos::Spot>,
    /// Being dragged right now.
    drag: Option<Drag>,
    /// The screen it was dropped on, until another window comes to the front.
    screen: Option<HMONITOR>,
    /// "Hide for 1 hour".
    hidden_until: Option<Instant>,
}

const TIMER_IDLE: usize = 2;
/// WM_MOUSELEAVE.
const PILL_MOUSE_LEAVE: u32 = 0x02A3;
/// The pill is drawn a bit smaller than 1:1.
const PILL_SIZE: f32 = 0.9;

/// The dots pill draws these; loading and downloading keep the capsule with a label.
fn is_liquid(state: &Option<PillState>) -> bool {
    !matches!(state, Some(PillState::Loading) | Some(PillState::Downloading(_)))
}

struct Drag {
    /// From the pointer to the pill's middle.
    grab: (f32, f32),
    blur: crate::pillpos::Blur,
}

impl Pill {
    pub fn create(instance: HINSTANCE, topmost: bool) -> Pill {
        unsafe {
            let class = wide("sussurro_pill");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(pill_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            RegisterClassExW(&wc);
            // Clickable (fully clear pixels still let clicks through to what's behind).
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            if topmost {
                ex |= WS_EX_TOPMOST;
            }
            let title = wide("Sussurro pill");
            let hwnd = CreateWindowExW(
                ex, class.as_ptr(), title.as_ptr(), WS_POPUP,
                0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
            );
            Pill { hwnd, state: None, since: Instant::now(), bars: [0.0; BARS], opacity: 0.0, fading_out: false, topmost, idle: false, open: 0.0, level: 0.0, clock: 0.0, last: Instant::now(), shown: false, flat: 0.0, label: String::new(), label_mask: None, label_fade: 0.0, text_w: 0.0, closing_fast: false, hover: false, hov: 0.0, notice: 0.0, hidden_until: None, spot: crate::pillpos::load(), drag: None, screen: None }
        }
    }

    pub fn show(&mut self, state: PillState) {
        if self.state.as_ref() != Some(&state) {
            let same_kind = std::mem::discriminant(self.state.as_ref().unwrap_or(&state)) == std::mem::discriminant(&state);
            if !same_kind || self.state.is_none() {
                self.since = Instant::now();
            }
            self.state = Some(state);
        }
        self.fading_out = false;
        self.last = Instant::now();
        self.stay_in_front();
        vsync::start(self.hwnd);
        self.frame(None);
    }

    pub fn hide(&mut self) {
        if self.state.is_some() {
            self.closing_fast = matches!(self.state, Some(PillState::Listening) | Some(PillState::HandsFree));
            self.fading_out = true;
            self.last = Instant::now();
            vsync::start(self.hwnd);
        }
    }

    /// "Hide for 1 hour" from the pill's menu.
    pub fn hide_for(&mut self, d: Duration) {
        self.hidden_until = Some(Instant::now() + d);
        self.idle_tick();
    }

    /// The mouse came onto or left the logo: it grows a little.
    pub fn set_hover(&mut self, on: bool) {
        if self.hover != on {
            self.hover = on;
            self.last = Instant::now();
            vsync::start(self.hwnd);
        }
    }

    /// Turns the always-on round logo on or off.
    pub fn set_idle(&mut self, on: bool) {
        self.idle = on;
        unsafe {
            if on {
                SetTimer(self.hwnd, TIMER_IDLE, 1000, None);
                follow_focus::watch(self.hwnd);
            } else {
                KillTimer(self.hwnd, TIMER_IDLE);
            }
        }
        if self.state.is_none() {
            self.idle_tick();
        }
    }

    /// Is another window lying over the pill? Not our own (its menu, the blur
    /// while dragging), and not a menu or tooltip, which goes by itself.
    fn covered(&self) -> bool {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
        let (_, _, me) = self.size();
        unsafe {
            let mut w = GetWindow(self.hwnd, GW_HWNDPREV);
            while !w.is_null() {
                let (mut r, mut both): (RECT, RECT) = (std::mem::zeroed(), std::mem::zeroed());
                if IsWindowVisible(w) != 0 && GetWindowRect(w, &mut r) != 0 && IntersectRect(&mut both, &me, &r) != 0 {
                    let mut cloaked = 0u32;
                    DwmGetWindowAttribute(w, DWMWA_CLOAKED as _, &mut cloaked as *mut u32 as *mut _, 4);
                    let mut buf = [0u16; 64];
                    let n = GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                    let class = String::from_utf16_lossy(&buf[..n]);
                    if cloaked == 0 && !class.starts_with("sussurro") && class != "#32768" && class != "tooltips_class32" {
                        return true;
                    }
                }
                w = GetWindow(w, GW_HWNDPREV);
            }
        }
        false
    }

    /// Windows puts whichever always-on-top window was raised last in front (the
    /// taskbar, a game's overlay), so the pill takes its place back when covered.
    fn stay_in_front(&self) {
        if !self.topmost || !self.shown {
            return;
        }
        unsafe {
            let lost = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0;
            if lost || self.covered() {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Once a second while idle: stay in front, follow the active monitor.
    pub fn idle_tick(&mut self) {
        self.stay_in_front();
        if self.state.is_some() {
            return;
        }
        if self.hidden_until.is_some_and(|t| Instant::now() >= t) {
            self.hidden_until = None;
        }
        if self.idle && self.hidden_until.is_none() {
            self.opacity = 1.0;
            self.open = 0.0;
            self.draw_liquid(0.0, 1.0);
        } else if self.shown {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            self.shown = false;
        }
    }

    fn draw_liquid(&mut self, shake: f32, pop: f32) {
        let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0 * PILL_SIZE;
        let label_alpha = ((self.open - 0.72) / 0.28).clamp(0.0, 1.0) * self.label_fade * if self.closing_fast && self.fading_out { 0.0 } else { 1.0 };
        let pop = pop * (1.0 + 0.08 * self.hov);
        let canvas = render::draw_liquid(&render::LiquidFrame {
            scale,
            open: self.open,
            level: self.level,
            time: self.clock,
            flat: self.flat,
            shake,
            pop,
            label: self.label_mask.as_ref(),
            label_alpha,
            text_w: self.text_w,
            notice: self.notice,
        });
        self.present(&canvas, 0);
        self.shown = true;
    }

    /// The label for what's showing; None keeps the last one (while closing).
    fn want_label(&self) -> Option<String> {
        match &self.state {
            Some(PillState::Listening) => Some("Listening".into()),
            Some(PillState::HandsFree) => Some("Hands-free · tap to stop".into()),
            Some(PillState::Transcribing) => Some("Transcribing".into()),
            Some(PillState::Notice(t)) => Some(t.clone()),
            _ => None,
        }
    }

    /// Advances one frame. Returns false once there is nothing left to animate.
    pub fn frame(&mut self, level: Option<&AtomicU32>) -> bool {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.clock += dt;
        if !is_liquid(&self.state) {
            return self.frame_label(level, dt);
        }
        let talking = matches!(self.state, Some(PillState::Listening) | Some(PillState::HandsFree)) && !self.fading_out;
        let on = self.state.is_some() && !self.fading_out;
        let close_time = if self.closing_fast { 0.28 } else { 0.5 };
        self.open = (self.open + if on { dt / 0.75 } else { -dt / close_time }).clamp(0.0, 1.0);
        let lvl = if talking { level.map(audio::level_of).unwrap_or(self.level) } else { 0.0 };
        if talking {
            crate::livelevel::publish(lvl);
        }
        self.level += (lvl - self.level) * (dt * 10.0).min(1.0);
        // Writing or a notice: the dots calm down to a slow wave.
        let calm = matches!(self.state, Some(PillState::Transcribing) | Some(PillState::Notice(_)));
        self.flat = if calm { (self.flat + dt / 0.25).min(1.0) } else { (self.flat - dt * 5.0).max(0.0) };
        // The label: fade out, swap, fade back in.
        match self.want_label() {
            Some(want) if want != self.label || self.label_mask.is_none() => {
                self.label_fade = (self.label_fade - dt / 0.09).max(0.0);
                if self.label_fade <= 0.0 || self.label_mask.is_none() {
                    let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0 * PILL_SIZE;
                    self.label_mask = Some(render::text_mask(&want, (13.0 * scale).round() as i32, 400));
                    self.label = want;
                    self.label_fade = 0.0;
                }
            }
            _ => self.label_fade = (self.label_fade + dt / 0.12).min(1.0),
        }
        if let Some(m) = &self.label_mask {
            let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0 * PILL_SIZE;
            let target = m.w as f32 / scale;
            self.text_w = if self.text_w <= 0.0 || self.open <= 0.0 { target } else { self.text_w + (target - self.text_w) * (dt * 12.0).min(1.0) };
        }
        // "Nothing heard": the dots gather into one still grey dot.
        let notice = matches!(self.state, Some(PillState::Notice(_)));
        // Any live state (a new dictation started before the pill finished closing)
        // spreads the grey dot back into five white dots straight away.
        let live = matches!(self.state, Some(PillState::Listening | PillState::HandsFree | PillState::Transcribing));
        self.notice = if notice {
            (self.notice + dt / 0.2).min(1.0)
        } else if live {
            (self.notice - dt / 0.12).max(0.0)
        } else if self.open <= 0.0 {
            0.0
        } else {
            self.notice
        };
        let shake = 0.0;
        self.hov = if self.hover { (self.hov + dt / 0.12).min(1.0) } else { (self.hov - dt / 0.15).max(0.0) };
        // The words went in: a small bounce as it lands back on the logo.
        let pop = if self.fading_out && !self.closing_fast { 1.0 + 0.06 * (std::f32::consts::PI * ((0.3 - self.open) / 0.3).clamp(0.0, 1.0)).sin() } else { 1.0 };
        if self.idle {
            self.opacity = 1.0;
        } else if on {
            self.opacity = (self.opacity + dt * 4.5).min(1.0);
        } else if self.open <= 0.25 {
            self.opacity -= dt * 5.0;
        }
        let settled = self.hov == 0.0 || self.hov == 1.0;
        let done = !on && self.open <= 0.0 && (self.idle || self.opacity <= 0.0) && settled;
        if done {
            self.state = None;
            self.fading_out = false;
            self.level = 0.0;
            vsync::stop();
            self.closing_fast = false;
            if self.idle && self.hidden_until.is_none() {
                self.draw_liquid(0.0, 1.0);
            } else {
                self.opacity = 0.0;
                unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                self.shown = false;
            }
            return false;
        }
        self.draw_liquid(shake, pop);
        true
    }

    /// Loading, downloading and notices: the capsule with a label.
    fn frame_label(&mut self, level: Option<&AtomicU32>, dt: f32) -> bool {
        let Some(state) = self.state.clone() else { return false };
        let t = self.since.elapsed().as_secs_f32();
        if self.fading_out {
            self.opacity -= dt * 5.0;
            if self.opacity <= 0.0 {
                self.opacity = 0.0;
                self.state = None;
                self.fading_out = false;
                self.bars = [0.0; BARS];
                vsync::stop();
                unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                self.shown = false;
                if self.idle {
                    self.idle_tick();
                }
                return false;
            }
        } else {
            self.opacity = (self.opacity + dt * 4.5).min(1.0);
        }
        let _ = level;
        let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        let canvas = render::draw_pill(&PillFrame { state: &state, scale, t, bars: &self.bars });
        // Ease-out slide up while appearing.
        let ease = 1.0 - (1.0 - self.opacity).powi(3);
        let slide = ((1.0 - ease) * 8.0 * scale) as i32;
        self.present(&canvas, slide);
        self.shown = true;
        true
    }

    fn dpi_scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    /// The work area of the screen it belongs on: the one it was just dropped
    /// on, or the one you are working on.
    fn area(&self) -> RECT {
        unsafe {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if self.screen.is_some_and(|m| GetMonitorInfoW(m, &mut mi) != 0) {
                return mi.rcWork;
            }
            let fg = GetForegroundWindow();
            let mon = MonitorFromWindow(if fg.is_null() { self.hwnd } else { fg }, MONITOR_DEFAULTTOPRIMARY);
            GetMonitorInfoW(mon, &mut mi);
            mi.rcWork
        }
    }

    /// The top left corner for a picture of `w` by `h`: where it was dragged
    /// to, or bottom centre above the taskbar.
    fn place(&self, w: i32, h: i32) -> (i32, i32) {
        let area = self.area();
        let Some(spot) = self.spot else {
            return ((area.left + area.right) / 2 - w / 2, area.bottom - h - (22.0 * self.dpi_scale()) as i32);
        };
        // The round logo may sit right at a side; the open pill needs more room.
        let r = render::LOGO_RADIUS * self.dpi_scale() * PILL_SIZE;
        let open = if is_liquid(&self.state) { self.open } else { 1.0 };
        let half = |full: i32| r + (full as f32 / 2.0 - r) * open;
        let (x, y) = crate::pillpos::from_spot(spot, &area, half(w), half(h));
        ((x - w as f32 / 2.0).round() as i32, (y - h as f32 / 2.0).round() as i32)
    }

    fn size(&self) -> (i32, i32, RECT) {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(self.hwnd, &mut r) };
        (r.right - r.left, r.bottom - r.top, r)
    }

    /// Picks the pill up with the pointer at `at`.
    fn drag_start(&mut self, at: POINT) {
        let (_, _, r) = self.size();
        let mid = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
        self.drag = Some(Drag { grab: (mid.0 - at.x as f32, mid.1 - at.y as f32), blur: crate::pillpos::Blur::new() });
    }

    /// The pointer moved to `at` with the pill in hand. Only moves the window:
    /// nothing is drawn again.
    fn drag_to(&mut self, at: POINT) {
        let Some(grab) = self.drag.as_ref().map(|d| d.grab) else { return };
        self.screen = Some(unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) });
        let (area, scale) = (self.area(), self.dpi_scale());
        let (w, h, now) = self.size();
        let (_, resting_h) = render::liquid_size(scale * PILL_SIZE, self.text_w);
        let home_y = area.bottom as f32 - (22.0 * scale).trunc() - resting_h as f32 / 2.0;
        let s = crate::pillpos::snap(at.x as f32 + grab.0, at.y as f32 + grab.1, &area, home_y, render::LOGO_RADIUS * scale * PILL_SIZE, scale);
        self.spot = if s.home { None } else { Some(crate::pillpos::to_spot(s.x, s.y, &area)) };
        let (x, y) = self.place(w, h);
        if let Some(d) = &mut self.drag {
            let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if self.screen.is_some_and(|m| unsafe { GetMonitorInfoW(m, &mut mi) } != 0) {
                d.blur.cover(&mi.rcMonitor, self.hwnd);
            }
        }
        if (x, y) != (now.left, now.top) {
            unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }

    /// Lets go: it stays here, also after a restart.
    fn drag_end(&mut self) {
        if self.drag.take().is_some() {
            crate::pillpos::save(self.spot);
        }
    }

    fn present(&self, c: &render::Canvas, slide: i32) {
        unsafe {
            let w = c.w as i32;
            let h = c.h as i32;
            let (x, y) = self.place(w, h);
            let y = y + slide;

            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB as u32;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                let src = c.to_bgra_premul();
                std::ptr::copy_nonoverlapping(src.as_ptr(), bits as *mut u8, src.len());
                let old = SelectObject(mem, bmp as HGDIOBJ);
                let pt_dst = POINT { x, y };
                let size = SIZE { cx: w, cy: h };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: (self.opacity.clamp(0.0, 1.0) * 255.0) as u8,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(self.hwnd, screen, &pt_dst, &size, mem, &pt_src, 0, &blend, ULW_ALPHA);
                SelectObject(mem, old);
                DeleteObject(bmp as HGDIOBJ);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            if IsWindowVisible(self.hwnd) == 0 {
                let after = if self.topmost { HWND_TOPMOST } else { HWND_BOTTOM };
                SetWindowPos(self.hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }
}

/// Runs `f` on the app unless something up the stack is already using it.
fn pill_app(f: &mut dyn FnMut(&mut App)) {
    APP.with(|a| {
        if let Ok(mut g) = a.try_borrow_mut() {
            if let Some(app) = g.as_mut() {
                f(app);
            }
        }
    });
}

unsafe extern "system" fn pill_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        // A hand over the pill (it's clickable); without this Windows keeps the busy cursor.
        WM_SETCURSOR => {
            unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND)) };
            1
        }
        WM_MOUSEMOVE => {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe { TrackMouseEvent(&mut tme) };
            pill_app(&mut |app| {
                app.pill.set_hover(true);
                app.on_pill_drag();
            });
            0
        }
        PILL_MOUSE_LEAVE => {
            pill_app(&mut |app| app.pill.set_hover(false));
            0
        }
        // Click: start talking hands-free, or stop if it's already listening.
        // Hold the mouse on the logo to talk, let go to write (like the talk key).
        WM_LBUTTONDOWN => {
            PILL_HELD.with(|h| h.set(true));
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd) };
            pill_app(&mut |app| app.on_pill_press(true));
            0
        }
        WM_LBUTTONUP => {
            PILL_HELD.with(|h| h.set(false));
            unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture() };
            pill_app(&mut |app| app.on_pill_press(false));
            0
        }
        // Something took the mouse while it was held on the pill (a popup):
        // the mouse-up will never come, so end the recording into history.
        WM_CAPTURECHANGED => {
            if PILL_HELD.with(|h| h.replace(false)) {
                pill_app(&mut |app| {
                    if app.press.take().is_some_and(|p| p.recording) || app.pill.drag.is_some() {
                        app.pill.drag_end();
                        return;
                    }
                    if app.flow.recording {
                        app.cut_recording();
                    }
                });
            }
            0
        }
        // Right-click: the menu, with Hide for 1 hour and Turn off the pill.
        WM_RBUTTONUP => {
            let main = APP.with(|a| a.try_borrow().ok().and_then(|g| g.as_ref().map(|app| app.main)));
            if let Some(main) = main {
                show_menu_from(main, true);
            }
            0
        }
        follow_focus::MOVED => {
            // Another window came to the front (maybe on another screen): move now.
            pill_app(&mut |app| {
                if app.pill.drag.is_none() {
                    app.pill.screen = None;
                }
                app.pill.idle_tick();
            });
            0
        }
        WM_TIMER if wp == TIMER_IDLE => {
            APP.with(|a| {
                if let Ok(mut g) = a.try_borrow_mut() {
                    if let Some(app) = g.as_mut() {
                        app.pill.idle_tick();
                    }
                }
            });
            0
        }
        vsync::FRAME_MSG => {
            vsync::frame_taken();
            APP.with(|a| {
                if let Ok(mut g) = a.try_borrow_mut() {
                    if let Some(app) = g.as_mut() {
                        let lvl = app.recorder.level.clone();
                        app.pill.frame(Some(&lvl));
                    }
                }
            });
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

// ------------------------------------------------------------------- app ----

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum Phase {
    Idle,
    Recording,
    Transcribing,
    Pasting,
}

/// Where dictation stands, kept as facts rather than one phase, so a new
/// recording can start while the last one is still being written, and no
/// answer can leave the microphone open or the phase stuck.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct Flow {
    /// The microphone is open.
    recording: bool,
    /// Recordings handed to the engine that have no answer yet.
    in_flight: u32,
}

impl Flow {
    fn phase(&self, paste_waiting: bool) -> Phase {
        if self.recording {
            Phase::Recording
        } else if self.in_flight > 0 {
            Phase::Transcribing
        } else if paste_waiting {
            Phase::Pasting
        } else {
            Phase::Idle
        }
    }

    /// False when already recording.
    fn start(&mut self) -> bool {
        !std::mem::replace(&mut self.recording, true)
    }

    /// Ends the recording; `keep` hands it to the engine. False when not recording.
    fn stop(&mut self, keep: bool) -> bool {
        if !std::mem::replace(&mut self.recording, false) {
            return false;
        }
        if keep {
            self.in_flight += 1;
        }
        true
    }

    /// The engine answered one recording.
    fn answered(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// The model is gone: nothing handed over will come back as text.
    fn model_failed(&mut self) {
        self.in_flight = 0;
    }
}

/// Where a recording came from, kept until its text is pasted (for history).
struct Take {
    app: String,
    spoke_ms: u64,
    /// Cut short (a popup, a stray key, the screen locking): written to
    /// history only, never pasted (the box you were in may not be in front).
    save_only: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum RestoreStep {
    Wait,
    Restore,
    /// Give up: something new was copied, or the target app never answered
    /// and a late Ctrl+V must not paste the old clipboard into it.
    Abandon,
}

/// When to put the clipboard back. `streak` = polls in a row the target app answered.
fn restore_step(elapsed_ms: u64, streak: u32, copied_meanwhile: bool) -> RestoreStep {
    if copied_meanwhile {
        // You copied something new: never overwrite it.
        return RestoreStep::Abandon;
    }
    if elapsed_ms >= RESTORE_MIN_MS && streak >= 2 {
        return RestoreStep::Restore;
    }
    if elapsed_ms >= RESTORE_MAX_MS {
        return if streak >= 1 { RestoreStep::Restore } else { RestoreStep::Abandon };
    }
    RestoreStep::Wait
}

enum Engine_ {
    Downloading(f32),
    Loading,
    Ready(Backend, Option<String>),
    Failed(String),
}

struct PendingPaste {
    text: String,
    since: Instant,
    lang: String,
    pt_share: Option<f32>,
    take: Take,
    /// Words the dictionary or snippets changed.
    fixes: u32,
}

struct PendingRestore {
    saved: paste::Saved,
    seq: u32,
    /// The window that got Ctrl+V, and since when.
    target: HWND,
    since: Instant,
    streak: u32,
}

/// The mouse went down on the pill.
struct Press {
    at: POINT,
    since: Instant,
    /// Already listening then (hands-free), so a drag doesn't stop it.
    recording: bool,
}

/// Moving this far with the button down is a drag (at 100% scale)...
const DRAG_AFTER_PX: f32 = 6.0;
/// ...if it starts this soon after pressing. Later, you're holding it to talk.
const DRAG_WITHIN: Duration = Duration::from_millis(700);

struct App {
    main: HWND,
    /// The mouse button is down on the pill.
    press: Option<Press>,
    pill: Pill,
    recorder: Recorder,
    worker: Sender<WorkerMsg>,
    events: Receiver<Event>,
    settings: Settings,
    flow: Flow,
    /// One per recording handed to the engine, oldest first.
    takes: VecDeque<Take>,
    rec_started: Instant,
    engine: Engine_,
    paste: Option<PendingPaste>,
    restore: Option<PendingRestore>,
    icon_idle: HICON,
    taskbar_created: u32,
    reload_msg: u32,
    /// Lets background threads (the update checker) send events to this window.
    events_tx: Sender<Event>,
    /// The app you were in when you started talking.
    target_app: String,
    /// Balloons already shown, so retries don't repeat them.
    download_announced: bool,
    failure_announced: bool,
    /// The last text written, for the tray menu when history is off.
    last_text: Option<String>,
    /// What went in last, so the next dictation can carry the sentence on.
    carry: Option<crate::carry::Last>,
    /// The window in front when the pill's menu opened: Paste last transcript goes there.
    menu_target: isize,
    /// Numbers each recording, so pieces of a cancelled one can be skipped.
    take: u64,
    /// The start tick played for the recording running now.
    ticked: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub fn make_icon(recording: bool) -> HICON {
    // The app icon built into the exe (assets/*.ico, resource 1 = normal, 2 = recording),
    // at the tray's own size so Windows picks the hand-tuned small version.
    unsafe {
        let small = GetSystemMetrics(SM_CXSMICON).max(16);
        let id = if recording { 2usize } else { 1usize };
        let h = LoadImageW(GetModuleHandleW(std::ptr::null()), id as *const u16, IMAGE_ICON, small, small, LR_DEFAULTCOLOR);
        if !h.is_null() {
            return h as HICON;
        }
    }
    drawn_icon(recording)
}

/// Fallback when the exe has no icon resource: draws the mark in code.
fn drawn_icon(recording: bool) -> HICON {
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16) as usize * 2;
        let c = render::draw_icon(size, recording);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let screen = GetDC(std::ptr::null_mut());
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        ReleaseDC(std::ptr::null_mut(), screen);
        let src = c.to_bgra_straight();
        std::ptr::copy_nonoverlapping(src.as_ptr(), bits as *mut u8, src.len());
        let mask_bits = vec![0u8; size * size / 8 + size];
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bits.as_ptr() as _);
        let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(color as HGDIOBJ);
        DeleteObject(mask as HGDIOBJ);
        icon
    }
}

fn tray(main: HWND, op: NOTIFY_ICON_MESSAGE, icon: HICON, tip: &str, balloon: Option<(&str, &str)>) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = main;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        copy_wide(&mut nid.szTip, tip);
        if let Some((title, body)) = balloon {
            nid.uFlags |= NIF_INFO;
            copy_wide(&mut nid.szInfoTitle, title);
            copy_wide(&mut nid.szInfo, body);
            nid.dwInfoFlags = NIIF_NONE | NIIF_NOSOUND;
        }
        Shell_NotifyIconW(op, &nid);
        if op == NIM_ADD {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
    }
}

impl App {
    fn status_line(&self) -> String {
        match &self.engine {
            Engine_::Downloading(p) => format!("Sussurro: downloading model {:.0}%", p * 100.0),
            Engine_::Loading => "Sussurro: loading model".into(),
            Engine_::Ready(b, gpu) => match gpu {
                Some(g) => format!("Sussurro: ready on {} ({g})", b.label()),
                None => format!("Sussurro: ready on {}", b.label()),
            },
            Engine_::Failed(e) => format!("Sussurro: {e}"),
        }
    }

    fn phase(&self) -> Phase {
        self.flow.phase(self.paste.is_some())
    }

    /// The status pill in the tray menu.
    fn menu_status(&self) -> traymenu::Status {
        match (self.phase(), &self.engine) {
            (Phase::Recording, _) => traymenu::Status::Listening,
            (Phase::Transcribing | Phase::Pasting, _) => traymenu::Status::Writing,
            (_, Engine_::Downloading(p)) => traymenu::Status::Downloading(*p),
            (_, Engine_::Loading) => traymenu::Status::Loading,
            (_, Engine_::Ready(..)) => traymenu::Status::Ready,
            (_, Engine_::Failed(_)) => traymenu::Status::Error,
        }
    }

    /// The tray menu's retry item, when the model failed.
    fn retry_label(&self) -> Option<String> {
        matches!(self.engine, Engine_::Failed(_))
            .then(|| if self.settings.model.ready() { "Retry loading the model" } else { "Retry download" }.to_string())
    }

    /// A choice made in the tray menu (posted by traymenu as WM_MENU_ACTION).
    fn on_menu(&mut self, item: traymenu::Item) {
        use traymenu::Item;
        match item {
            Item::Lang(l) => self.settings.language = l,
            Item::Insert(m) => self.settings.insert = m,
            Item::Open => open_window(),
            Item::HidePill => self.pill.hide_for(Duration::from_secs(3600)),
            Item::PasteLast => self.paste_last(),
            Item::History => {
                // The window opens on (or switches to) History.
                let _ = std::fs::write(config::data_dir().join("open-page.txt"), "history");
                open_window();
            }
            Item::PillOff => {
                self.settings.pill_idle = false;
                self.pill.set_idle(false);
            }
            Item::Retry => {
                let _ = self.worker.send(WorkerMsg::Retry);
            }
            // Posted, not DestroyWindow here: WM_DESTROY needs APP, which the
            // caller still holds, to remove the tray icon.
            Item::Quit => quit_all(self.main),
            Item::Copy => {}
        }
        // Same as the classic menu: settings.ini is written after every choice,
        // and the window picks it up from there.
        self.settings.save();
    }

    fn update_tray(&self, balloon: Option<(&str, &str)>) {
        // Same icon while recording: no red dot in the tray.
        let icon = self.icon_idle;
        let mut tip = self.status_line();
        tip.push_str(&format!("\nHold {} to talk", self.settings.talk_key.label()));
        tray(self.main, NIM_MODIFY, icon, &tip, balloon);
        traymenu::refresh(self.menu_status(), self.retry_label(), self.settings.language, self.settings.insert);
        let _ = std::fs::create_dir_all(config::data_dir());
        let phase = match self.phase() {
            Phase::Recording => "listening",
            Phase::Transcribing | Phase::Pasting => "working",
            Phase::Idle => "idle",
        };
        if phase != "listening" {
            crate::livelevel::publish(0.0);
        }
        let line = format!("{}\n{phase}", self.status_line().trim_start_matches("Sussurro: "));
        // Atomic, so the window never reads half a line.
        if crate::update::write_atomic(&config::status_path(), line.as_bytes()).is_err() {
            let _ = std::fs::write(config::status_path(), line);
        }
    }

    /// The pill once something finished: still working, or gone.
    fn settle_pill(&mut self) {
        match self.phase() {
            Phase::Recording => {}
            Phase::Transcribing => {
                let st = if matches!(self.engine, Engine_::Loading) { PillState::Loading } else { PillState::Transcribing };
                self.pill.show(st);
            }
            Phase::Idle | Phase::Pasting => self.pill.hide(),
        }
    }

    /// A short message on the pill, unless it is showing that you're talking.
    fn notice_unless_recording(&mut self, text: &str) {
        if !self.flow.recording {
            self.notice(text);
        }
    }

    /// The recording was cut short (a stray key, a popup taking the mouse, the
    /// screen locking): a real one is still written, to history only.
    fn cut_recording(&mut self) {
        if self.flow.recording && self.rec_started.elapsed() >= Duration::from_millis(SAVE_ON_CANCEL_MS) {
            self.finish_recording(true);
        } else {
            self.drop_recording();
        }
    }

    /// Ends the recording and throws it away.
    fn drop_recording(&mut self) {
        if self.flow.stop(false) {
            crate::duck::end();
            self.cancel_recorder();
            unsafe { KillTimer(self.main, TIMER_MAX_RECORD) };
            self.settle_pill();
            self.update_tray(None);
        }
    }

    /// Closes the microphone without keeping anything: its queued pieces are
    /// skipped, and if it ticked when it started, the cancel sound plays.
    fn cancel_recorder(&mut self) {
        self.recorder.cancel();
        crate::stream::cancel(self.take);
        unsafe { KillTimer(self.main, TIMER_START_SOUND) };
        if std::mem::take(&mut self.ticked) {
            crate::sounds::play(crate::sounds::Sound::Cancel);
        }
    }

    /// TIMER_START_SOUND: still listening, so the shortcut it might have been wasn't one.
    fn start_sound(&mut self) {
        unsafe { KillTimer(self.main, TIMER_START_SOUND) };
        if self.flow.recording && self.settings.sounds && !self.ticked {
            self.ticked = true;
            crate::sounds::play(crate::sounds::Sound::Start);
        }
    }

    fn notice(&mut self, text: &str) {
        self.pill.show(PillState::Notice(text.into()));
        unsafe { SetTimer(self.main, TIMER_NOTICE, NOTICE_MS, None) };
    }

    /// Double-tap: the recording already running keeps going without the key held.
    /// "Paste last transcript": the last dictation again, into the app you were in.
    fn paste_last(&mut self) {
        let last = if self.settings.keep_history { traymenu::last_dictation() } else { self.last_text.clone() };
        let Some(text) = last else { return };
        unsafe {
            let target = self.menu_target as HWND;
            if !target.is_null() {
                SetForegroundWindow(target);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
        if self.settings.insert == InsertMode::Type {
            paste::type_text(&text);
            return;
        }
        let saved = paste::save(self.main);
        let seq = paste::set_text(self.main, &text);
        paste::send_ctrl_v();
        // Put your own clipboard back once the app has taken the text.
        std::thread::sleep(Duration::from_millis(350));
        if let Some(saved) = saved {
            paste::restore(self.main, &saved, seq);
        }
    }

    /// Mouse held on the pill: talk while it's down, write when it comes up.
    /// Moved right after pressing, it's a drag instead.
    fn on_pill_press(&mut self, down: bool) {
        if down {
            let mut at = POINT { x: 0, y: 0 };
            unsafe { GetCursorPos(&mut at) };
            self.press = Some(Press { at, since: Instant::now(), recording: self.flow.recording });
        } else {
            self.press = None;
            if self.pill.drag.is_some() {
                self.pill.drag_end();
                return;
            }
        }
        if down && !self.flow.recording {
            self.on_hotkey(Action::Start);
        } else if !down && self.flow.recording {
            self.on_hotkey(Action::Stop);
        }
    }

    /// The mouse moved over the pill: with the button down it may be a drag.
    fn on_pill_drag(&mut self) {
        let Some(p) = &self.press else { return };
        let (from, recording) = (p.at, p.recording);
        let mut at = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut at) };
        if self.pill.drag.is_none() {
            let far = (DRAG_AFTER_PX * self.pill.dpi_scale()) as i32;
            if (at.x - from.x).abs().max((at.y - from.y).abs()) < far {
                return;
            }
            // Held still for a while first: you're talking, so the words are safe.
            if !recording && p.since.elapsed() > DRAG_WITHIN {
                return;
            }
            self.pill.drag_start(from);
            if !recording {
                // The press had started listening: it was never meant to.
                self.ticked = false;
                self.drop_recording();
            }
        }
        self.pill.drag_to(at);
    }

    fn on_lock(&mut self) {
        if !self.flow.recording {
            hotkey::unlock();
            return;
        }
        let left = MAX_LOCKED_MS.saturating_sub(self.rec_started.elapsed().as_millis() as u32).max(1000);
        unsafe { SetTimer(self.main, TIMER_MAX_RECORD, left, None) };
        self.pill.show(PillState::HandsFree);
    }

    fn on_hotkey(&mut self, action: Action) {
        match action {
            Action::Start => {
                // Allowed while the last one is still being written: it waits its turn.
                if self.flow.recording {
                    return;
                }
                match &self.engine {
                    Engine_::Downloading(p) => {
                        let p = *p;
                        self.pill.show(PillState::Downloading(p));
                        unsafe { SetTimer(self.main, TIMER_NOTICE, NOTICE_MS, None) };
                        return;
                    }
                    Engine_::Failed(e) => {
                        let e = e.clone();
                        self.notice(&short(&e));
                        return;
                    }
                    _ => {}
                }
                // Loads the model while you talk, if it left memory.
                let _ = self.worker.send(WorkerMsg::Wake);
                unsafe { KillTimer(self.main, TIMER_NOTICE) };
                // Stop watching the last dictation's box before this one is written.
                crate::uia::cancel();
                self.take += 1;
                self.ticked = false;
                self.target_app = foreground_app();
                // Write while I talk: the recorder hands out pieces of a long recording.
                let tag = self.settings.stream.then(|| audio::ChunkTag {
                    take: self.take,
                    lang: self.settings.language,
                    app: self.target_app.clone(),
                });
                self.recorder.start(self.settings.mic.clone(), tag);
                self.rec_started = Instant::now();
                self.flow.start();
                // Other apps' sound off while you talk (on its own thread: never delays the recording).
                if self.settings.mute_audio {
                    crate::duck::start();
                }
                unsafe { SetTimer(self.main, TIMER_MAX_RECORD, MAX_RECORD_MS, None) };
                if self.settings.sounds {
                    unsafe { SetTimer(self.main, TIMER_START_SOUND, START_SOUND_DELAY_MS, None) };
                }
                self.pill.show(PillState::Listening);
                self.update_tray(None);
            }
            Action::Stop => {
                if !self.flow.recording {
                    return;
                }
                if self.rec_started.elapsed() < Duration::from_millis(MIN_HOLD_MS) {
                    self.drop_recording();
                    return;
                }
                self.finish_recording(false);
            }
            Action::Cancel => self.cut_recording(),
            Action::None => {}
        }
    }

    /// Ends the recording and hands it to the engine. `save_only`: history, no paste.
    fn finish_recording(&mut self, save_only: bool) {
        unsafe { KillTimer(self.main, TIMER_MAX_RECORD) };
        self.flow.stop(true);
        crate::duck::end();
        unsafe { KillTimer(self.main, TIMER_START_SOUND) };
        // The stop tick follows a start tick (the sound thread lets the mic close first).
        if std::mem::take(&mut self.ticked) {
            crate::sounds::play(crate::sounds::Sound::Stop);
        }
        self.takes.push_back(Take {
            app: std::mem::take(&mut self.target_app),
            spoke_ms: self.rec_started.elapsed().as_millis() as u64,
            save_only,
        });
        let lang = self.settings.language;
        let app = self.takes.back().map(|t| t.app.clone()).unwrap_or_default();
        let worker = self.worker.clone();
        let rx = self.recorder.stop();
        // Hand the recording straight to the engine without blocking the UI thread.
        std::thread::spawn(move || {
            // On Auto, the language you just used in this app settles close calls.
            let hint = if lang == Language::Auto { history::recent_lang(&app, 15 * 60 * 1000) } else { None };
            if let Ok(rec) = rx.recv() {
                let _ = worker.send(WorkerMsg::Audio { rec, lang, hint });
            }
        });
        self.settle_pill();
        self.update_tray(None);
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Downloading(p) => {
                self.engine = Engine_::Downloading(p);
                if !self.download_announced {
                    self.download_announced = true;
                    self.update_tray(Some((
                        "Sussurro",
                        match self.settings.model {
                            SpeechModel::Whisper => "Downloading the speech model once (under 1 GB). It stays on this PC.",
                            SpeechModel::Tiny => "Downloading TinyASR once (38 MB). It stays on this PC.",
                        },
                    )));
                } else {
                    self.update_tray(None);
                }
                if matches!(self.pill.state, Some(PillState::Downloading(_))) {
                    self.pill.show(PillState::Downloading(p));
                }
            }
            Event::Loading => {
                self.engine = Engine_::Loading;
                self.update_tray(None);
            }
            Event::Ready { backend, gpu } => {
                let first = !matches!(self.engine, Engine_::Ready(..));
                self.engine = Engine_::Ready(backend, gpu);
                self.failure_announced = false;
                if self.pill.state == Some(PillState::Loading) {
                    self.pill.show(PillState::Transcribing);
                }
                // Once: the model also comes back after being freed while idle.
                if first && FIRST_RUN.with(|f| f.replace(false)) {
                    let how = format!("Hold {}, talk, let go.", self.settings.talk_key.label());
                    self.update_tray(Some(("Sussurro is ready", &how)));
                } else {
                    self.update_tray(None);
                }
                spawn_update_checker(self.main as usize, self.events_tx.clone());
            }
            Event::ModelError(err) => {
                self.engine = Engine_::Failed(err.clone());
                // Nothing already handed over will come back as text: don't stay "working".
                let was_working = self.flow.in_flight > 0;
                self.flow.model_failed();
                self.takes.clear();
                if was_working {
                    self.notice_unless_recording(&short(&err));
                }
                if self.failure_announced {
                    self.update_tray(None);
                } else {
                    self.failure_announced = true;
                    self.update_tray(Some(("Sussurro", &short(&err))));
                }
            }
            Event::Text { text, lang, pt_share, fixes } => {
                self.flow.answered();
                let take = self.takes.pop_front().unwrap_or(Take { app: String::new(), spoke_ms: 0, save_only: false });
                if take.save_only {
                    self.save_cut(text, lang, pt_share, take, fixes);
                    return;
                }
                if text.is_empty() {
                    self.notice_unless_recording("Nothing heard");
                    self.update_tray(None);
                    return;
                }
                match &mut self.paste {
                    // The last one is still waiting for the keys to come up: add to it.
                    Some(p) => {
                        p.text.push(' ');
                        p.text.push_str(&text);
                        p.fixes += fixes;
                    }
                    None => self.paste = Some(PendingPaste { text, since: Instant::now(), lang, pt_share, take, fixes }),
                }
                unsafe { SetTimer(self.main, TIMER_PASTE, 15, None) };
                self.update_tray(None);
            }
            Event::Learned(words) => {
                self.notice_unless_recording(&short(&format!("Learned: {}", words.join(", "))));
            }
            Event::UpdateAvailable(version) => {
                let title = format!("Sussurro {version} is available");
                self.update_tray(Some((&title, "Open Sussurro to update.")));
            }
            Event::Failed(err) => {
                self.flow.answered();
                self.takes.pop_front();
                self.notice_unless_recording(&short(&err));
                self.update_tray(None);
            }
            Event::MicError(err) => {
                // The microphone didn't open: end this recording.
                if self.flow.stop(false) {
                    crate::duck::end();
                    self.cancel_recorder();
                    unsafe { KillTimer(self.main, TIMER_MAX_RECORD) };
                }
                self.notice(&short(&err));
                self.update_tray(None);
            }
        }
    }

    /// A recording that was cut short: into history (when kept), never pasted.
    fn save_cut(&mut self, text: String, lang: String, pt_share: Option<f32>, take: Take, fixes: u32) {
        let kept = text.trim().to_string();
        if kept.is_empty() {
            self.update_tray(None);
            return;
        }
        self.last_text = Some(kept.clone());
        if self.settings.keep_history {
            history::append(&history::Entry {
                t: history::now_ms(),
                text: kept,
                lang,
                app: take.app,
                audio_ms: take.spoke_ms,
                lang_p: pt_share,
                fixes,
            });
            self.notice_unless_recording("Saved to history");
        }
        self.update_tray(None);
    }

    fn try_paste(&mut self) {
        let recording = self.flow.recording;
        let Some(p) = &mut self.paste else {
            unsafe { KillTimer(self.main, TIMER_PASTE) };
            return;
        };
        if recording {
            // You're holding the talk keys again: Ctrl+V now would land as
            // Ctrl+Win+V. Paste once you let go; the wait starts again then.
            p.since = Instant::now();
            return;
        }
        // Wait until the talk keys are up so Ctrl+V isn't read as Ctrl+Win+V.
        let held = paste::keys_physically_down(&[0x11, 0x5B, 0x5C, 0x12]);
        if held && p.since.elapsed() < Duration::from_millis(KEY_RELEASE_WAIT_MS) {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_PASTE) };
        let PendingPaste { text, lang, pt_share, take, fixes, .. } = self.paste.take().unwrap();
        // A trailing pause ("...") ends on "." but leaves the sentence open.
        let (text, open, dot) = crate::carry::finish(&text);
        let window = unsafe { GetForegroundWindow() } as isize;
        let now = Instant::now();
        let around = if self.settings.smart_text { crate::context::around_caret(crate::context::BUDGET) } else { None };
        let carries = self.settings.smart_text
            && crate::carry::carries(self.carry.as_ref(), window, now, crate::hotkey::typed_count())
            // A terminal's screen text wraps and has prompts: not comparable.
            && match (&around, &self.carry) {
                (Some(a), Some(l)) if !a.terminal => crate::carry::still_there(l, &a.before),
                _ => true,
            };
        // Carry on the sentence left open a moment ago (taking back its full
        // stop), or fit it to the text around the cursor.
        let take_back = carries && self.carry.as_ref().is_some_and(|l| l.dot);
        // Two sentences in one message: the full stop the style left out goes in now.
        let seen = around.as_ref().filter(|a| !a.terminal).map(|a| a.before.as_str());
        let stop_first = self.settings.smart_text && !carries && crate::carry::full_stop_first(self.carry.as_ref(), seen, window, now, crate::hotkey::typed_count());
        let keep = keep_words();
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        let text = if carries {
            crate::carry::continue_text(&text, &keep)
        } else if stop_first {
            text
        } else if let Some(a) = &around {
            fit_to_caret(text, a)
        } else {
            text
        };
        let strips = around.is_some_and(|a| a.strips_spaces);
        if text.trim().is_empty() {
            self.settle_pill();
            return;
        }
        if take_back {
            paste::send_backspace();
        }
        // How you write in this kind of app.
        let style = self.settings.style_for(crate::style::kind_of(&foreground_app(), &foreground_title()));
        let (text, cut) = crate::style::apply(&text, style, &keep);
        // History keeps what went in (without the spacing added around it).
        let kept = text.trim().to_string();
        let text = if stop_first { format!(". {}", text.trim_start()) } else { text };
        self.last_text = Some(kept.clone());
        self.carry = Some(crate::carry::Last { window, at: now, typed: crate::hotkey::typed_count(), open, dot: dot && !cut, cut: cut && !open, tail: crate::carry::tail(&kept) });
        self.settle_pill();
        if self.settings.keep_history {
            history::append(&history::Entry {
                t: history::now_ms(),
                text: kept,
                lang,
                app: take.app,
                audio_ms: take.spoke_ms,
                lang_p: pt_share,
                fixes,
            });
        }
        if self.settings.insert == InsertMode::Type {
            paste::type_text(&text);
        } else {
            // A restore still pending from the last dictation: finish it first.
            self.do_restore();
            let saved = paste::save(self.main);
            let (lead, trail) = (strips && text.starts_with(' '), strips && text.ends_with(' '));
            let body = if strips { text.trim() } else { text.as_str() };
            match paste::set_text(self.main, body) {
                Some(seq) if paste::send_ctrl_v_with_spaces(lead, trail) => {
                    if let Some(saved) = saved {
                        let target = unsafe { GetForegroundWindow() };
                        self.restore = Some(PendingRestore { saved, seq, target, since: Instant::now(), streak: 0 });
                        unsafe { SetTimer(self.main, TIMER_RESTORE, RESTORE_POLL_MS, None) };
                    }
                }
                _ => {
                    if let Some(saved) = &saved {
                        paste::restore(self.main, saved, None);
                    }
                    paste::type_text(&text);
                }
            }
        }
        self.watch_for_fixes(text);
        self.update_tray(None);
    }

    /// Learn from my corrections: watch the box the text went into for a few
    /// seconds (on its own thread). Never when learning or history is off.
    fn watch_for_fixes(&self, text: String) {
        if !self.settings.learn_words || !self.settings.keep_history {
            return;
        }
        let main = self.main as usize;
        let events = self.events_tx.clone();
        crate::uia::watch(text, move |words| post(main, &events, Event::Learned(words)));
    }

    /// TIMER_RESTORE: puts the clipboard back once the target app has had the paste.
    fn restore_tick(&mut self) {
        let Some(r) = &mut self.restore else {
            unsafe { KillTimer(self.main, TIMER_RESTORE) };
            return;
        };
        r.streak = if paste::responds(r.target) { r.streak + 1 } else { 0 };
        let copied = paste::clipboard_seq() != r.seq;
        match restore_step(r.since.elapsed().as_millis() as u64, r.streak, copied) {
            RestoreStep::Wait => {}
            RestoreStep::Restore => self.do_restore(),
            RestoreStep::Abandon => {
                unsafe { KillTimer(self.main, TIMER_RESTORE) };
                self.restore = None;
            }
        }
    }

    /// The window opened or closed: the model comes or goes with it.
    fn on_window(&mut self, open: bool) {
        if open {
            let _ = self.worker.send(WorkerMsg::Wake);
        } else if self.flow.phase(self.paste.is_some()) == Phase::Idle {
            // Mid-dictation it stays, and leaves after `FREE_AFTER` as usual.
            let _ = self.worker.send(WorkerMsg::Free);
        }
    }

    /// The window changed settings: pick them up without a restart.
    fn reload(&mut self) {
        let new = Settings::load();
        if new.engine_choice() != self.settings.engine_choice() {
            // Another model's download gets its own message.
            self.download_announced &= new.model == self.settings.model;
            let _ = self.worker.send(WorkerMsg::SetEngine(new.engine_choice()));
        }
        hotkey::set_mode(Mode::from_setting(new.talk_key));
        hotkey::set_hands_free(new.hands_free);
        self.pill.set_idle(new.pill_idle);
        self.settings = new;
        self.update_tray(None);
    }

    /// Puts the clipboard back now, unless something new was copied since.
    fn do_restore(&mut self) {
        unsafe { KillTimer(self.main, TIMER_RESTORE) };
        if let Some(r) = self.restore.take() {
            paste::restore(self.main, &r.saved, Some(r.seq));
        }
    }

    /// The PC was locked, unlocked or woke up: key-ups may have gone to the
    /// lock screen, so forget held keys and drop a recording in progress.
    fn on_session_change(&mut self) {
        hotkey::unlock();
        hotkey::reset();
        self.cut_recording();
    }
}

/// Smart text: reads the text around the caret (within a few tens of ms) and
/// fits the dictation to it. Unchanged when nothing could be read.
/// Your dictionary words and snippets: these keep their capitals.
fn keep_words() -> Vec<String> {
    let words = Words::load();
    words
        .words
        .iter()
        .map(|w| if w.replacement.is_empty() { w.phrase.clone() } else { w.replacement.clone() })
        .chain(words.snippets.iter().map(|s| s.text.clone()))
        .collect()
}

fn fit_to_caret(text: String, around: &crate::context::Around) -> String {
    if around.terminal {
        return crate::context::fit_space(&around.before, &text);
    }
    let keep = keep_words();
    let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
    crate::context::fit(&around.before, &around.after, &text, &keep)
}

fn short(s: &str) -> String {
    let s = s.lines().next().unwrap_or("Error");
    if s.chars().count() > 48 { s.chars().take(47).collect::<String>() + "…" } else { s.to_string() }
}

thread_local! {
    /// The left button went down on the pill and hasn't come up yet.
    static PILL_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FIRST_RUN: RefCell<bool> = const { RefCell::new(false) };
}

const ID_HIDE_PILL: usize = 130;
const ID_QUIT: usize = 199;
const ID_OPEN_WINDOW: usize = 140;
const ID_RETRY: usize = 150;

/// Brings the main window to the front, or starts it.
/// Quit from a menu: the open Sussurro window goes too, then the engine.
fn quit_all(main: HWND) {
    unsafe {
        if let Some(w) = crate::install::main_window() {
            PostMessageW(w, WM_CLOSE, 0, 0);
        }
        PostMessageW(main, WM_CLOSE, 0, 0);
    }
}

pub fn open_window() {
    unsafe {
        // Matched by process too, so an Explorer folder named "Sussurro" is never picked.
        if let Some(hwnd) = crate::install::main_window() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--window").spawn();
    }
}

/// Name of the app in front, e.g. "Discord" or "Chrome".
fn foreground_app() -> String {
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid == 0 {
            return String::new();
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let stem = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let mut c = stem.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => stem,
        }
    }
}

/// The title of the window in front: tells which site a browser is on.
fn foreground_title() -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Right-click on the tray icon: a plain Windows menu (Open, Hide for 1 hour, Quit).
fn show_menu(main: HWND) {
    show_classic_menu(main);
}

/// The rounded menu; from the pill it also offers hiding the pill.
fn show_menu_from(main: HWND, pill: bool) {
    let front = unsafe { GetForegroundWindow() } as isize;
    let mut state = APP.with(|a| {
        let mut g = a.borrow_mut();
        let app = g.as_mut().unwrap();
        app.menu_target = front;
        // From the history file when it's kept (so deletions in the window count), else from memory.
        let last = if app.settings.keep_history { traymenu::last_dictation() } else { app.last_text.clone() };
        traymenu::MenuState::new(app.menu_status(), last, app.settings.language, app.settings.insert, app.retry_label())
    });
    state.pill = pill;
    if !traymenu::open(main, state) {
        show_classic_menu(main);
    }
}

/// Lets plain Windows menus follow the dark/light app theme (uxtheme ordinal 135,
/// SetPreferredAppMode(AllowDark)). Without it they are always light.
fn allow_dark_menus() {
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if lib.is_null() {
            return;
        }
        if let Some(f) = GetProcAddress(lib, 135 as *const u8) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(1);
        }
    }
}

fn show_classic_menu(main: HWND) {
    let failed = APP.with(|a| {
        let g = a.borrow();
        let app = g.as_ref().unwrap();
        matches!(app.engine, Engine_::Failed(_))
    });
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let add = |m: HMENU, flags: u32, id: usize, text: &str| {
            let w = wide(text);
            AppendMenuW(m, flags, id, w.as_ptr());
        };
        add(menu, MF_STRING | MF_DEFAULT, ID_OPEN_WINDOW, "Open Sussurro");
        add(menu, MF_STRING, ID_HIDE_PILL, "Hide for 1 hour");
        if failed {
            let retry = if Settings::load().model.ready() { "Retry loading the model" } else { "Retry download" };
            add(menu, MF_STRING, ID_RETRY, retry);
        }
        add(menu, MF_SEPARATOR, 0, "");
        add(menu, MF_STRING, ID_QUIT, "Quit");
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(main);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, main, std::ptr::null());
        PostMessageW(main, WM_NULL, 0, 0);
        DestroyMenu(menu);
        id as usize
    };
    APP.with(|a| {
        let mut g = a.borrow_mut();
        let app = g.as_mut().unwrap();
        match chosen {
            ID_OPEN_WINDOW => open_window(),
            ID_HIDE_PILL => app.pill.hide_for(Duration::from_secs(3600)),
            ID_RETRY => {
                let _ = app.worker.send(WorkerMsg::Retry);
            }
            // Posted, not DestroyWindow here: WM_DESTROY needs APP, which this
            // closure still holds, to remove the tray icon.
            ID_QUIT => quit_all(main),
            _ => {}
        }
        app.settings.save();
    });
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let with_app = |f: &mut dyn FnMut(&mut App)| {
        APP.with(|a| {
            if let Ok(mut g) = a.try_borrow_mut() {
                if let Some(app) = g.as_mut() {
                    f(app);
                }
            }
        })
    };
    match msg {
        WM_HOTKEY_ACTION => {
            if wp == hotkey::LOCK_ON_CODE {
                with_app(&mut |app| app.on_lock());
            } else {
                let action = hotkey::action_from_code(wp);
                with_app(&mut |app| app.on_hotkey(action));
            }
            0
        }
        traymenu::WM_MENU_ACTION => {
            if let Some(item) = traymenu::item_from_code(wp) {
                with_app(&mut |app| app.on_menu(item));
            }
            0
        }
        WM_WTSSESSION_CHANGE => {
            with_app(&mut |app| app.on_session_change());
            0
        }
        WM_POWERBROADCAST => {
            if wp as u32 == PBT_APMRESUMEAUTOMATIC || wp as u32 == PBT_APMRESUMESUSPEND {
                with_app(&mut |app| app.on_session_change());
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_WORKER => {
            with_app(&mut |app| {
                while let Ok(e) = app.events.try_recv() {
                    app.on_event(e);
                }
            });
            0
        }
        WM_TRAY => {
            let ev = (lp as u32) & 0xFFFF;
            // NIN_BALLOONUSERCLICK: the "update available" (or any) balloon was clicked.
            if ev == WM_LBUTTONUP || ev == NIN_SELECT || ev == (NIN_SELECT | NINF_KEY) || ev == NIN_BALLOONUSERCLICK {
                open_window();
            } else if ev == WM_CONTEXTMENU {
                // NOTIFYICON_VERSION_4 sends WM_RBUTTONUP and then WM_CONTEXTMENU for one
                // right-click; reacting to both opened the menu and closed it again at once.
                // WM_CONTEXTMENU alone also covers Shift+F10 / the menu key.
                show_menu(hwnd);
            }
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_PASTE => with_app(&mut |app| app.try_paste()),
                TIMER_RESTORE => with_app(&mut |app| app.restore_tick()),
                TIMER_START_SOUND => with_app(&mut |app| app.start_sound()),
                TIMER_NOTICE => with_app(&mut |app| {
                    unsafe { KillTimer(app.main, TIMER_NOTICE) };
                    app.settle_pill();
                }),
                TIMER_MAX_RECORD => with_app(&mut |app| {
                    unsafe { KillTimer(app.main, TIMER_MAX_RECORD) };
                    hotkey::unlock();
                    // Safety cap: write what was said so far. Letting go of the keys later does nothing.
                    app.on_hotkey(Action::Stop);
                }),
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            traymenu::close();
            with_app(&mut |app| {
                app.do_restore();
                tray(app.main, NIM_DELETE, app.icon_idle, "", None);
            });
            // Quitting mid-dictation: give the other apps their sound back first.
            crate::duck::quit();
            unsafe { windows_sys::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification(hwnd) };
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => {
            let reload = APP.with(|a| a.try_borrow().ok().and_then(|g| g.as_ref().map(|x| x.reload_msg)));
            if reload == Some(msg) && msg != 0 {
                with_app(&mut |app| match wp {
                    config::WINDOW_OPENED => app.on_window(true),
                    config::WINDOW_CLOSED => app.on_window(false),
                    _ => app.reload(),
                });
                return 0;
            }
            let tb = APP.with(|a| a.try_borrow().ok().and_then(|g| g.as_ref().map(|x| x.taskbar_created)));
            if tb == Some(msg) && msg != 0 {
                // Explorer restarted: put the tray icon back.
                with_app(&mut |app| {
                    let tip = app.status_line();
                    tray(app.main, NIM_ADD, app.icon_idle, &tip, None);
                });
                return 0;
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
}

fn create_main_window(instance: HINSTANCE) -> HWND {
    unsafe {
        let class = wide("sussurro_main");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(main_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let title = wide("Sussurro engine");
        CreateWindowExW(
            WS_EX_TOOLWINDOW, class.as_ptr(), title.as_ptr(), WS_POPUP,
            0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
        )
    }
}

pub fn set_dpi_awareness() {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
}

use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

/// Runs the tray app until Quit.
pub fn run() -> i32 {
    unsafe {
        let name = wide("Local\\sussurro.single-instance");
        let _mutex = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return 0;
        }
    }
    set_dpi_awareness();
    whisper_rs::install_logging_hooks();
    FIRST_RUN.with(|f| *f.borrow_mut() = !Settings::load().model.ready());

    let instance = unsafe { GetModuleHandleW(std::ptr::null()) } as HINSTANCE;
    let main = create_main_window(instance);
    let pill = Pill::create(instance, true);

    let (ev_tx, ev_rx) = channel::<Event>();
    let mic_err_tx = Arc::new(Mutex::new(ev_tx.clone()));
    let main_usize = main as usize;
    let settings = Settings::load();
    let talk = Mode::from_setting(settings.talk_key);
    let events_tx = ev_tx.clone();
    let worker = spawn_worker(main, ev_tx, settings.engine_choice());
    // Pieces of a long recording go straight from the recorder to the engine.
    let chunk_tx = Mutex::new(worker.clone());
    let recorder = Recorder::spawn(
        move |e| {
            if let Ok(tx) = mic_err_tx.lock() {
                let _ = tx.send(Event::MicError(e));
            }
            unsafe { PostMessageW(main_usize as HWND, WM_WORKER, 0, 0) };
        },
        move |c| {
            if let Ok(tx) = chunk_tx.lock() {
                let _ = tx.send(WorkerMsg::Chunk(c));
            }
        },
    );
    let icon_idle = make_icon(false);
    allow_dark_menus();
    let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    let reload_msg = unsafe { RegisterWindowMessageW(wide(config::RELOAD_MESSAGE).as_ptr()) };
    // Let the window (a normal-privilege process) reach us even if we run elevated.
    unsafe { ChangeWindowMessageFilterEx(main, reload_msg, MSGFLT_ALLOW, std::ptr::null_mut()) };
    // Same for WM_CLOSE, which the updater and `--uninstall` send to stop the engine.
    // WM_CLOSE falls through to DefWindowProc -> DestroyWindow -> WM_DESTROY (tray icon removed, loop ends).
    unsafe { ChangeWindowMessageFilterEx(main, WM_CLOSE, MSGFLT_ALLOW, std::ptr::null_mut()) };

    let app = App {
        main,
        press: None,
        pill,
        recorder,
        worker,
        events: ev_rx,
        settings,
        flow: Flow::default(),
        takes: VecDeque::new(),
        rec_started: Instant::now(),
        engine: Engine_::Loading,
        paste: None,
        restore: None,
        icon_idle,
        taskbar_created,
        reload_msg,
        events_tx,
        target_app: String::new(),
        download_announced: false,
        failure_announced: false,
        last_text: None,
        carry: None,
        menu_target: 0,
        take: 0,
        ticked: false,
    };
    tray(main, NIM_ADD, icon_idle, &app.status_line(), None);
    app.update_tray(None);
    let idle = app.settings.pill_idle;
    APP.with(|a| *a.borrow_mut() = Some(app));
    APP.with(|a| {
        if let Some(app) = a.borrow_mut().as_mut() {
            app.pill.set_idle(idle);
        }
    });

    // Locking the PC, Ctrl+Alt+Del and sleep can swallow key-ups: hear about them.
    unsafe {
        use windows_sys::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
        WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);
    }
    hotkey::set_hands_free(Settings::load().hands_free);
    // A crash mid-dictation may have left other apps muted: unmute them.
    crate::duck::recover_on_startup();
    crate::context::warm_up();
    hotkey::spawn_hook_thread(main, WM_HOTKEY_ACTION, talk);
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    0
}

/// `--screenshot`: draws the pill for ~120 frames without taking focus (behind
/// other windows), then saves a picture of its states.
pub fn screenshot(path: &std::path::Path) -> Result<(), String> {
    set_dpi_awareness();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) } as HINSTANCE;
    let mut pill = Pill::create(instance, false);
    let level = AtomicU32::new(0);
    pill.show(PillState::Listening);
    let start = Instant::now();
    for i in 0..120 {
        let t = start.elapsed().as_secs_f32();
        let lvl = (0.55 + 0.4 * (t * 5.3).sin() * (t * 1.7).cos()).clamp(0.0, 1.0);
        level.store(lvl.to_bits(), std::sync::atomic::Ordering::Relaxed);
        pill.frame(Some(&level));
        pump();
        if i < 119 {
            std::thread::sleep(Duration::from_millis(16));
        }
    }
    let scale = unsafe { GetDpiForWindow(pill.hwnd) }.max(96) as f32 / 96.0;
    let sheet = state_sheet(scale.max(1.5), &pill.bars);
    unsafe { DestroyWindow(pill.hwnd) };
    render::save_png(&sheet, path)
}

/// The pill in each state on a desktop-grey background.
pub fn state_sheet(scale: f32, bars: &[f32; BARS]) -> render::Canvas {
    let states = [
        PillState::Listening,
        PillState::Transcribing,
        PillState::Downloading(0.42),
        PillState::Notice("Nothing heard".into()),
    ];
    let pills: Vec<render::Canvas> = states
        .iter()
        .map(|s| render::draw_pill(&PillFrame { state: s, scale, t: 0.35, bars }))
        .collect();
    let pad = (28.0 * scale) as usize;
    let w = pills.iter().map(|p| p.w).max().unwrap_or(100) + pad * 2;
    let w = w.max((360.0 * scale) as usize);
    let h = pills.iter().map(|p| p.h + pad / 2).sum::<usize>() + pad * 2;
    let mut sheet = render::Canvas::new(w, h);
    sheet.clear(render::Rgba(0.91, 0.91, 0.9, 1.0));
    let mut y = pad;
    for p in &pills {
        sheet.blit(p, (w - p.w) / 2, y, 1.0);
        y += p.h + pad / 2;
    }
    sheet
}

pub fn pump() {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn main_hwnd_for_tests(instance: HINSTANCE) -> HWND {
    create_main_window(instance)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another always-on-top window lands over the logo: it comes back in front
    /// by itself. Never focused, gone in a second.
    #[test]
    #[ignore]
    fn logo_comes_back_in_front() {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let mut pill = Pill::create(instance, true);
            pill.spot = None;
            pill.idle = true;
            pill.idle_tick();
            // A plain system class: treated like another app's window.
            let (_, _, r) = pill.size();
            let class = wide("STATIC");
            let over = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), std::ptr::null(), WS_POPUP,
                r.left, r.top, r.right - r.left, r.bottom - r.top, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
            );
            SetWindowPos(over, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let above = |a: HWND, b: HWND| {
                let mut w = GetWindow(b, GW_HWNDPREV);
                while !w.is_null() && w != a {
                    w = GetWindow(w, GW_HWNDPREV);
                }
                w == a
            };
            assert!(above(over, pill.hwnd), "the test window starts in front");
            pill.idle_tick();
            let fixed = above(pill.hwnd, over);
            DestroyWindow(over);
            // Something took "always on top" away from it altogether.
            SetWindowPos(pill.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            pill.idle_tick();
            let topmost = GetWindowLongPtrW(pill.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            DestroyWindow(pill.hwnd);
            assert!(fixed, "in front again");
            assert!(topmost, "always on top again");
        }
    }

    /// Drags a real pill window of its own around (never focused, gone in a
    /// second): it lands where asked, snaps, and stays there. SUSSURRO_DATA
    /// must point at a scratch folder. SUSSURRO_DRAG_HOLD=<ms> pauses at the middle.
    #[test]
    #[ignore]
    fn pill_drags_and_snaps() {
        let dir = std::env::var("SUSSURRO_DATA").expect("a scratch SUSSURRO_DATA");
        std::fs::create_dir_all(&dir).unwrap();
        let hold = std::env::var("SUSSURRO_DRAG_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        unsafe {
            windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut pill = Pill::create(GetModuleHandleW(std::ptr::null()), true);
            pill.spot = None;
            pill.idle = true;
            pill.idle_tick();
            let mid = |p: &Pill| {
                let (_, _, r) = p.size();
                ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
            };
            let (home, area) = (mid(&pill), pill.area());
            let (cx, cy) = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
            let near = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1;
            let to = |x, y| POINT { x, y };
            let pump = |ms: u64| {
                let end = Instant::now() + Duration::from_millis(ms);
                let mut m: MSG = std::mem::zeroed();
                while Instant::now() < end {
                    while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(3));
                }
            };
            pill.drag_start(to(home.0 + 4, home.1 - 3));
            pill.drag_to(to(area.left + 400, area.top + 300));
            assert!(near(mid(&pill), (area.left + 396, area.top + 303)), "follows the pointer: {:?}", mid(&pill));
            pill.drag_to(to(cx + 14, cy - 12));
            assert!(near(mid(&pill), (cx, cy)), "snaps to the middle: {:?}", mid(&pill));
            pump(hold);
            pill.drag_end();
            pump(400);
            let blur = FindWindowW(wide("sussurro_blur").as_ptr(), std::ptr::null());
            assert!(blur.is_null(), "the blur is gone after letting go");
            pill.idle_tick();
            assert!(near(mid(&pill), (cx, cy)), "stays after a redraw: {:?}", mid(&pill));
            assert!(crate::pillpos::load().is_some(), "remembered");
            pill.drag_start(to(cx, cy));
            pill.drag_to(to(home.0 + 9, home.1 - 9));
            pill.drag_end();
            pill.idle_tick();
            assert!(near(mid(&pill), home) && pill.spot.is_none(), "back home: {:?} vs {home:?}", mid(&pill));
            assert!(crate::pillpos::load().is_none(), "nothing left to remember");
            DestroyWindow(pill.hwnd);
        }
    }

    /// The real model leaves memory when idle and comes back on the talk key:
    /// SUSSURRO_TEST_WAV=<clip.wav>, needs the model file. Prints the timings.
    #[test]
    #[ignore]
    fn model_leaves_and_comes_back() {
        let Ok(wav) = std::env::var("SUSSURRO_TEST_WAV") else { return };
        let vram = || {
            std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
        };
        let (pcm, _) = audio::read_wav_16k(std::path::Path::new(&wav)).unwrap();
        // SUSSURRO_TEST_TINY=1 runs the same checks on TinyASR.
        let model = if std::env::var_os("SUSSURRO_TEST_TINY").is_some() { SpeechModel::Tiny } else { SpeechModel::Whisper };
        let choice = EngineChoice { model, pref: EnginePref::Auto };
        let (tx, rx) = channel::<WorkerMsg>();
        let (ev_tx, ev) = channel::<Event>();
        println!("before start     {}", vram());
        let h = std::thread::spawn(move || worker(rx, ev_tx, 0, choice, || Some(Duration::from_millis(1500))));
        let text = |tx: &Sender<WorkerMsg>| {
            let t0 = Instant::now();
            let rec = audio::Recording { samples_16k: pcm.clone(), error: None, take: 0, cuts: Vec::new() };
            tx.send(WorkerMsg::Audio { rec, lang: Language::English, hint: None }).unwrap();
            let mut loads = 0;
            loop {
                match ev.recv_timeout(Duration::from_secs(60)).expect("an answer") {
                    Event::Text { text, .. } => return (text, loads, t0.elapsed()),
                    Event::Loading => loads += 1,
                    Event::Failed(e) | Event::ModelError(e) => panic!("{e}"),
                    _ => {}
                }
            }
        };
        let (first, _, _) = text(&tx);
        assert!(!first.is_empty());
        let (warm, loads, took) = text(&tx);
        assert_eq!((&warm, loads), (&first, 0), "still loaded");
        println!("loaded           {}, answer in {took:?}", vram());
        for (name, talk) in [("instant clip", 0), ("0.5 s of talking", 500), ("1.4 s of talking", 1400)] {
            std::thread::sleep(Duration::from_millis(3000));
            println!("idle, freed      {}", vram());
            tx.send(WorkerMsg::Wake).unwrap();
            std::thread::sleep(Duration::from_millis(talk));
            let (again, loads, took) = text(&tx);
            assert_eq!((&again, loads), (&first, 1), "came back once, same text");
            println!("{name:<16} answer {took:?} after letting go, {}", vram());
        }
        // The window closing frees it at once, and opening brings it back.
        tx.send(WorkerMsg::Free).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        println!("window closed    {}", vram());
        tx.send(WorkerMsg::Wake).unwrap();
        std::thread::sleep(Duration::from_millis(1300));
        println!("window opened    {}", vram());
        // Changing the processor while freed still answers.
        std::thread::sleep(Duration::from_millis(3000));
        tx.send(WorkerMsg::SetEngine(choice)).unwrap();
        tx.send(WorkerMsg::Retry).unwrap();
        assert_eq!(text(&tx).0, first);
        drop(tx);
        h.join().unwrap();
        println!("closed           {}", vram());
    }

    #[test]
    fn flow_never_leaves_the_mic_open() {
        let mut f = Flow::default();
        assert_eq!(f.phase(false), Phase::Idle);
        assert!(f.start());
        assert!(!f.start()); // already recording
        assert!(f.stop(true));
        assert_eq!(f.phase(false), Phase::Transcribing);
        // Talking again while the first is still being written.
        assert!(f.start());
        assert_eq!(f.phase(true), Phase::Recording);
        // The first answer (and its paste) arriving now doesn't end the recording...
        f.answered();
        assert_eq!(f.phase(true), Phase::Recording);
        // ...so letting go still stops it.
        assert!(f.stop(true));
        assert_eq!(f.phase(false), Phase::Transcribing);
        f.answered();
        assert_eq!(f.phase(true), Phase::Pasting);
        assert_eq!(f.phase(false), Phase::Idle);
        assert!(!f.stop(true)); // not recording: nothing to stop
        f.answered(); // a stray answer never goes below zero
        assert_eq!(f.in_flight, 0);
    }

    #[test]
    fn model_failure_unsticks_transcribing() {
        let mut f = Flow::default();
        f.start();
        f.stop(true);
        f.start();
        f.stop(true);
        f.model_failed();
        assert_eq!(f.phase(false), Phase::Idle);
        // Cancelled recordings are never handed over.
        f.start();
        f.stop(false);
        assert_eq!(f.phase(false), Phase::Idle);
    }

    #[test]
    fn clipboard_restore_timing() {
        // Too early, even if the app answers.
        assert_eq!(restore_step(300, 3, false), RestoreStep::Wait);
        // After the minimum, once the app answered twice in a row.
        assert_eq!(restore_step(RESTORE_MIN_MS, 1, false), RestoreStep::Wait);
        assert_eq!(restore_step(RESTORE_MIN_MS, 2, false), RestoreStep::Restore);
        // At the limit: restore if it answers now, otherwise leave the text there.
        assert_eq!(restore_step(RESTORE_MAX_MS, 1, false), RestoreStep::Restore);
        assert_eq!(restore_step(RESTORE_MAX_MS, 0, false), RestoreStep::Abandon);
        // You copied something meanwhile: never overwrite it.
        assert_eq!(restore_step(RESTORE_MIN_MS, 5, true), RestoreStep::Abandon);
    }
}
