//! The tray app: keyboard hook, pill window, tray menu, and the
//! record -> transcribe -> paste loop.

use crate::audio::{self, Recorder, Recording};
use crate::config::{self, EnginePref, InsertMode, Language, Settings};
use crate::history;
use crate::words::Words;
use crate::hotkey::{Action, Chord, Mode};
use crate::paste;
use crate::render::{self, BARS, PillFrame, PillState};
use crate::stt::{self, Backend, Engine};
use std::cell::RefCell;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{Receiver, Sender, channel};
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

const TIMER_ANIM: usize = 1;
const TIMER_PASTE: usize = 2;
const TIMER_RESTORE: usize = 3;
const TIMER_NOTICE: usize = 4;

/// Holds shorter than this are treated as an accidental tap.
pub const MIN_HOLD_MS: u64 = 300;
/// How long the target app gets to read the clipboard before it is restored.
pub const RESTORE_DELAY_MS: u32 = 450;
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
    Audio { rec: Recording, lang: Language },
    /// Settings changed which processor runs the model: load it again.
    SetEngine(EnginePref),
}

pub enum Event {
    Downloading(f32),
    Loading,
    Ready { backend: Backend, gpu: Option<String> },
    ModelError(String),
    Text { text: String, lang: String },
    Failed(String),
    MicError(String),
    /// The update check found a newer release (version) not yet announced.
    UpdateAvailable(String),
}

fn spawn_worker(main: HWND, events: Sender<Event>, pref: EnginePref) -> Sender<WorkerMsg> {
    let (tx, rx) = channel::<WorkerMsg>();
    let main = main as usize;
    std::thread::Builder::new()
        .name("sussurro-engine".into())
        .spawn(move || worker(rx, events, main, pref))
        .expect("worker thread");
    tx
}

fn post(main: usize, events: &Sender<Event>, e: Event) {
    let _ = events.send(e);
    unsafe { PostMessageW(main as HWND, WM_WORKER, 0, 0) };
}

/// How often the engine looks for an update (update::check_if_due itself only
/// asks GitHub once a day; this just makes sure a PC left on gets checked).
const UPDATE_LOOP: Duration = Duration::from_secs(6 * 60 * 60);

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

fn load_engine(pref: EnginePref) -> Result<Engine, String> {
    match pref {
        EnginePref::Auto => Engine::load_best(&config::model_path()),
        EnginePref::CpuOnly => Engine::load(&config::model_path(), Backend::Cpu),
    }
}

fn worker(rx: Receiver<WorkerMsg>, events: Sender<Event>, main: usize, pref: EnginePref) {
    if !config::model_ready() {
        post(main, &events, Event::Downloading(0.0));
        let r = crate::model::download(|done, total| {
            let p = total.map(|t| done as f32 / t as f32).unwrap_or(0.0);
            post(main, &events, Event::Downloading(p));
        });
        if let Err(e) = r {
            post(main, &events, Event::ModelError(e));
            return;
        }
    }
    post(main, &events, Event::Loading);
    let mut pref = pref;
    let mut engine = match load_engine(pref) {
        Ok(e) => e,
        Err(e) => {
            post(main, &events, Event::ModelError(e));
            return;
        }
    };
    engine.warm_up();
    post(main, &events, Event::Ready { backend: engine.backend, gpu: engine.gpu_name.clone() });

    while let Ok(msg) = rx.recv() {
        match msg {
            WorkerMsg::SetEngine(p) => {
                if p == pref {
                    continue;
                }
                pref = p;
                post(main, &events, Event::Loading);
                drop(engine);
                engine = match load_engine(pref) {
                    Ok(e) => e,
                    Err(e) => {
                        post(main, &events, Event::ModelError(e));
                        return;
                    }
                };
                engine.warm_up();
                post(main, &events, Event::Ready { backend: engine.backend, gpu: engine.gpu_name.clone() });
            }
            WorkerMsg::Audio { rec, lang } => {
                if let Some(e) = rec.error {
                    post(main, &events, Event::MicError(e));
                    continue;
                }
                if !stt::has_speech(&rec.samples_16k) {
                    post(main, &events, Event::Text { text: String::new(), lang: String::new() });
                    continue;
                }
                let words = Words::load();
                let terms = words.prompt_terms();
                let mut res = engine.transcribe_with(&rec.samples_16k, lang, &terms);
                if res.is_err() && engine.backend == Backend::Gpu {
                    // GPU trouble mid-session: switch to the CPU and try once more.
                    if let Ok(cpu) = Engine::load(&config::model_path(), Backend::Cpu) {
                        engine = cpu;
                        post(main, &events, Event::Ready { backend: Backend::Cpu, gpu: None });
                        res = engine.transcribe_with(&rec.samples_16k, lang, &terms);
                    }
                }
                match res {
                    Ok(t) => {
                        let text = if t.text.is_empty() { t.text } else { words.apply(&t.text) };
                        post(main, &events, Event::Text { text, lang: t.language.to_string() })
                    }
                    Err(e) => post(main, &events, Event::Failed(e)),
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
            let mut ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            if topmost {
                ex |= WS_EX_TOPMOST;
            }
            let title = wide("Sussurro pill");
            let hwnd = CreateWindowExW(
                ex, class.as_ptr(), title.as_ptr(), WS_POPUP,
                0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
            );
            Pill { hwnd, state: None, since: Instant::now(), bars: [0.0; BARS], opacity: 0.0, fading_out: false, topmost }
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
        unsafe { SetTimer(self.hwnd, TIMER_ANIM, 16, None) };
        self.frame(None);
    }

    pub fn hide(&mut self) {
        if self.state.is_some() {
            self.fading_out = true;
        }
    }

    /// Advances one frame. Returns false once fully hidden.
    pub fn frame(&mut self, level: Option<&AtomicU32>) -> bool {
        let Some(state) = self.state.clone() else { return false };
        let t = self.since.elapsed().as_secs_f32();
        if self.fading_out {
            self.opacity -= 0.16;
            if self.opacity <= 0.0 {
                self.opacity = 0.0;
                self.state = None;
                self.fading_out = false;
                self.bars = [0.0; BARS];
                unsafe {
                    KillTimer(self.hwnd, TIMER_ANIM);
                    ShowWindow(self.hwnd, SW_HIDE);
                }
                return false;
            }
        } else {
            self.opacity = (self.opacity + 0.14).min(1.0);
        }
        if state == PillState::Listening {
            let lvl = level.map(audio::level_of).unwrap_or(0.0);
            const SHAPE: [f32; BARS] = [0.55, 0.85, 1.0, 0.8, 0.6];
            for i in 0..BARS {
                let wobble = 0.72 + 0.28 * (t * (7.0 + i as f32 * 1.7) + i as f32 * 1.3).sin();
                let target = lvl * SHAPE[i] * wobble;
                let k = if target > self.bars[i] { 0.45 } else { 0.18 };
                self.bars[i] += (target - self.bars[i]) * k;
            }
        }
        let scale = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0;
        let canvas = render::draw_pill(&PillFrame { state: &state, scale, t, bars: &self.bars });
        // Ease-out slide up while appearing.
        let ease = 1.0 - (1.0 - self.opacity).powi(3);
        let slide = ((1.0 - ease) * 8.0 * scale) as i32;
        self.present(&canvas, slide);
        true
    }

    fn present(&self, c: &render::Canvas, slide: i32) {
        unsafe {
            // Bottom centre of the screen you are working on, above the taskbar.
            let fg = GetForegroundWindow();
            let mon = MonitorFromWindow(if fg.is_null() { self.hwnd } else { fg }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mon, &mut mi);
            let scale = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0;
            let w = c.w as i32;
            let h = c.h as i32;
            let x = (mi.rcWork.left + mi.rcWork.right) / 2 - w / 2;
            let y = mi.rcWork.bottom - h - (22.0 * scale) as i32 + slide;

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

unsafe extern "system" fn pill_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_TIMER if wp == TIMER_ANIM => {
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
}

struct PendingRestore {
    saved: paste::Saved,
    seq: Option<u32>,
}

struct App {
    main: HWND,
    pill: Pill,
    recorder: Recorder,
    worker: Sender<WorkerMsg>,
    events: Receiver<Event>,
    settings: Settings,
    phase: Phase,
    rec_started: Instant,
    engine: Engine_,
    paste: Option<PendingPaste>,
    restore: Option<PendingRestore>,
    icon_idle: HICON,
    icon_rec: HICON,
    taskbar_created: u32,
    reload_msg: u32,
    /// Lets background threads (the update checker) send events to this window.
    events_tx: Sender<Event>,
    /// The app you were in when you started talking, and how long you spoke.
    target_app: String,
    spoke_ms: u64,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CHORD: RefCell<Chord> = RefCell::new(Chord::default());
    static MAIN_HWND: RefCell<usize> = const { RefCell::new(0) };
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

    fn update_tray(&self, balloon: Option<(&str, &str)>) {
        let icon = if self.phase == Phase::Recording { self.icon_rec } else { self.icon_idle };
        let mut tip = self.status_line();
        tip.push_str(&format!("\nHold {} to talk", self.settings.talk_key.label()));
        tray(self.main, NIM_MODIFY, icon, &tip, balloon);
        let _ = std::fs::create_dir_all(config::data_dir());
        let phase = match self.phase {
            Phase::Recording => "listening",
            Phase::Transcribing | Phase::Pasting => "working",
            Phase::Idle => "idle",
        };
        let _ = std::fs::write(config::status_path(), format!("{}\n{phase}", self.status_line().trim_start_matches("Sussurro: ")));
    }

    fn notice(&mut self, text: &str) {
        self.pill.show(PillState::Notice(text.into()));
        unsafe { SetTimer(self.main, TIMER_NOTICE, NOTICE_MS, None) };
    }

    fn on_hotkey(&mut self, action: Action) {
        match action {
            Action::Start => {
                if self.phase != Phase::Idle && self.phase != Phase::Pasting {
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
                unsafe { KillTimer(self.main, TIMER_NOTICE) };
                self.recorder.start(self.settings.mic.clone());
                self.rec_started = Instant::now();
                self.target_app = foreground_app();
                self.phase = Phase::Recording;
                self.pill.show(PillState::Listening);
                self.update_tray(None);
            }
            Action::Stop => {
                if self.phase != Phase::Recording {
                    return;
                }
                if self.rec_started.elapsed() < Duration::from_millis(MIN_HOLD_MS) {
                    self.recorder.cancel();
                    self.phase = Phase::Idle;
                    self.pill.hide();
                    self.update_tray(None);
                    return;
                }
                self.phase = Phase::Transcribing;
                self.spoke_ms = self.rec_started.elapsed().as_millis() as u64;
                let lang = self.settings.language;
                let worker = self.worker.clone();
                let rx = self.recorder.stop();
                // Hand the recording straight to the engine without blocking the UI thread.
                std::thread::spawn(move || {
                    if let Ok(rec) = rx.recv() {
                        let _ = worker.send(WorkerMsg::Audio { rec, lang });
                    }
                });
                let st = if matches!(self.engine, Engine_::Loading) { PillState::Loading } else { PillState::Transcribing };
                self.pill.show(st);
                self.update_tray(None);
            }
            Action::Cancel => {
                if self.phase == Phase::Recording {
                    self.recorder.cancel();
                    self.phase = Phase::Idle;
                    self.pill.hide();
                    self.update_tray(None);
                }
            }
            Action::None => {}
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Downloading(p) => {
                let first = !matches!(self.engine, Engine_::Downloading(_));
                self.engine = Engine_::Downloading(p);
                if first {
                    self.update_tray(Some((
                        "Sussurro",
                        "Downloading the speech model once (under 1 GB). It stays on this PC.",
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
                if self.pill.state == Some(PillState::Loading) {
                    self.pill.show(PillState::Transcribing);
                }
                if first && FIRST_RUN.with(|f| *f.borrow()) {
                    let how = format!("Hold {}, talk, let go.", self.settings.talk_key.label());
                    self.update_tray(Some(("Sussurro is ready", &how)));
                } else {
                    self.update_tray(None);
                }
                spawn_update_checker(self.main as usize, self.events_tx.clone());
            }
            Event::ModelError(err) => {
                self.engine = Engine_::Failed(err.clone());
                self.update_tray(Some(("Sussurro", &short(&err))));
            }
            Event::Text { text, lang } => {
                if text.is_empty() {
                    self.phase = Phase::Idle;
                    self.notice("Nothing heard");
                    self.update_tray(None);
                    return;
                }
                self.phase = Phase::Pasting;
                self.paste = Some(PendingPaste { text, since: Instant::now(), lang });
                unsafe { SetTimer(self.main, TIMER_PASTE, 15, None) };
            }
            Event::UpdateAvailable(version) => {
                let title = format!("Sussurro {version} is available");
                self.update_tray(Some((&title, "Open Sussurro to update.")));
            }
            Event::Failed(err) | Event::MicError(err) => {
                self.phase = Phase::Idle;
                self.notice(&short(&err));
                self.update_tray(None);
            }
        }
    }

    fn try_paste(&mut self) {
        let Some(p) = &self.paste else {
            unsafe { KillTimer(self.main, TIMER_PASTE) };
            return;
        };
        // Wait until the talk keys are up so Ctrl+V isn't read as Ctrl+Win+V.
        let held = paste::keys_physically_down(&[0x11, 0x5B, 0x5C, 0x12]);
        if held && p.since.elapsed() < Duration::from_millis(KEY_RELEASE_WAIT_MS) {
            return;
        }
        unsafe { KillTimer(self.main, TIMER_PASTE) };
        let PendingPaste { text, lang, .. } = self.paste.take().unwrap();
        self.pill.hide();
        if self.settings.keep_history {
            history::append(&history::Entry {
                t: history::now_ms(),
                text: text.clone(),
                lang,
                app: self.target_app.clone(),
                audio_ms: self.spoke_ms,
            });
        }
        if self.settings.insert == InsertMode::Type {
            paste::type_text(&text);
        } else {
            // A restore still pending from the last dictation: finish it first.
            if let Some(r) = self.restore.take() {
                paste::restore(self.main, &r.saved, r.seq);
            }
            let saved = paste::save(self.main);
            match paste::set_text(self.main, &text) {
                Some(seq) if paste::send_ctrl_v() => {
                    if let Some(saved) = saved {
                        self.restore = Some(PendingRestore { saved, seq: Some(seq) });
                        unsafe { SetTimer(self.main, TIMER_RESTORE, RESTORE_DELAY_MS, None) };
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
        self.phase = Phase::Idle;
        self.update_tray(None);
    }

    /// The window changed settings: pick them up without a restart.
    fn reload(&mut self) {
        let new = Settings::load();
        if new.engine != self.settings.engine {
            let _ = self.worker.send(WorkerMsg::SetEngine(new.engine));
        }
        CHORD.with(|c| c.borrow_mut().set_mode(Mode::from_setting(new.talk_key)));
        self.settings = new;
        self.update_tray(None);
    }

    fn do_restore(&mut self) {
        unsafe { KillTimer(self.main, TIMER_RESTORE) };
        if let Some(r) = self.restore.take() {
            paste::restore(self.main, &r.saved, r.seq);
        }
    }
}

fn short(s: &str) -> String {
    let s = s.lines().next().unwrap_or("Error");
    if s.chars().count() > 48 { s.chars().take(47).collect::<String>() + "…" } else { s.to_string() }
}

thread_local! {
    static FIRST_RUN: RefCell<bool> = const { RefCell::new(false) };
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        let injected = kb.flags & LLKHF_INJECTED != 0;
        if !injected {
            let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
            let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
            if down || up {
                let v = CHORD.with(|c| c.borrow_mut().key(kb.vkCode, down));
                if v.action.0 != Action::None {
                    let code = match v.action.0 {
                        Action::Start => 1,
                        Action::Stop => 2,
                        Action::Cancel => 3,
                        Action::None => 0,
                    };
                    let main = MAIN_HWND.with(|m| *m.borrow());
                    unsafe { PostMessageW(main as HWND, WM_HOTKEY_ACTION, code, 0) };
                }
                if let Some(win) = v.mask_win_up {
                    paste::masked_win_up(win);
                }
                if v.swallow {
                    return 1;
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) }
}

const ID_LANG_AUTO: usize = 110;
const ID_LANG_EN: usize = 111;
const ID_LANG_PT: usize = 112;
const ID_INSERT_PASTE: usize = 120;
const ID_INSERT_TYPE: usize = 121;
const ID_OPEN_MODELS: usize = 130;
const ID_QUIT: usize = 199;
const ID_OPEN_WINDOW: usize = 140;

/// Brings the main window to the front, or starts it.
pub fn open_window() {
    unsafe {
        let title = wide(config::WINDOW_TITLE);
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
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

fn show_menu(main: HWND) {
    let (settings, status) = APP.with(|a| {
        let g = a.borrow();
        let app = g.as_ref().unwrap();
        (app.settings.clone(), app.status_line())
    });
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let lang = CreatePopupMenu();
        let ins = CreatePopupMenu();
        let add = |m: HMENU, flags: u32, id: usize, text: &str| {
            let w = wide(text);
            AppendMenuW(m, flags, id, w.as_ptr());
        };
        let chk = |b: bool| if b { MF_CHECKED } else { MF_UNCHECKED };
        add(menu, MF_STRING | MF_DEFAULT, ID_OPEN_WINDOW, "Open Sussurro");
        add(menu, MF_SEPARATOR, 0, "");
        add(menu, MF_STRING | MF_GRAYED, 100, &status);
        let hold = format!("Hold {} to talk", settings.talk_key.label());
        add(menu, MF_STRING | MF_GRAYED, 101, &hold);
        add(menu, MF_SEPARATOR, 0, "");
        add(lang, MF_STRING | chk(settings.language == Language::Auto), ID_LANG_AUTO, "Auto (English or Português)");
        add(lang, MF_STRING | chk(settings.language == Language::English), ID_LANG_EN, "English");
        add(lang, MF_STRING | chk(settings.language == Language::Portuguese), ID_LANG_PT, "Português (Portugal)");
        add(menu, MF_POPUP, lang as usize, "Language");
        add(ins, MF_STRING | chk(settings.insert == InsertMode::Paste), ID_INSERT_PASTE, "Paste (keeps your clipboard)");
        add(ins, MF_STRING | chk(settings.insert == InsertMode::Type), ID_INSERT_TYPE, "Type it out");
        add(menu, MF_POPUP, ins as usize, "Insert text by");
        add(menu, MF_SEPARATOR, 0, "");
        add(menu, MF_STRING, ID_OPEN_MODELS, "Open models folder");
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
            ID_LANG_AUTO => app.settings.language = Language::Auto,
            ID_LANG_EN => app.settings.language = Language::English,
            ID_LANG_PT => app.settings.language = Language::Portuguese,
            ID_INSERT_PASTE => app.settings.insert = InsertMode::Paste,
            ID_INSERT_TYPE => app.settings.insert = InsertMode::Type,
            ID_OPEN_WINDOW => open_window(),
            ID_OPEN_MODELS => {
                let _ = std::fs::create_dir_all(config::models_dir());
                let p = wide(&config::models_dir().to_string_lossy());
                let op = wide("open");
                unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), p.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
            }
            ID_QUIT => unsafe {
                DestroyWindow(main);
            },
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
            let action = match wp {
                1 => Action::Start,
                2 => Action::Stop,
                3 => Action::Cancel,
                _ => Action::None,
            };
            with_app(&mut |app| app.on_hotkey(action));
            0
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
            } else if ev == WM_CONTEXTMENU || ev == WM_RBUTTONUP {
                show_menu(hwnd);
            }
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_PASTE => with_app(&mut |app| app.try_paste()),
                TIMER_RESTORE => with_app(&mut |app| app.do_restore()),
                TIMER_NOTICE => with_app(&mut |app| {
                    unsafe { KillTimer(app.main, TIMER_NOTICE) };
                    if app.phase == Phase::Idle || app.phase == Phase::Pasting {
                        app.pill.hide();
                    }
                }),
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            with_app(&mut |app| {
                app.do_restore();
                tray(app.main, NIM_DELETE, app.icon_idle, "", None);
            });
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => {
            let reload = APP.with(|a| a.try_borrow().ok().and_then(|g| g.as_ref().map(|x| x.reload_msg)));
            if reload == Some(msg) && msg != 0 {
                with_app(&mut |app| app.reload());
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
    FIRST_RUN.with(|f| *f.borrow_mut() = !config::model_ready());

    let instance = unsafe { GetModuleHandleW(std::ptr::null()) } as HINSTANCE;
    let main = create_main_window(instance);
    MAIN_HWND.with(|m| *m.borrow_mut() = main as usize);
    let pill = Pill::create(instance, true);

    let (ev_tx, ev_rx) = channel::<Event>();
    let mic_err_tx = Arc::new(Mutex::new(ev_tx.clone()));
    let main_usize = main as usize;
    let recorder = Recorder::spawn(move |e| {
        if let Ok(tx) = mic_err_tx.lock() {
            let _ = tx.send(Event::MicError(e));
        }
        unsafe { PostMessageW(main_usize as HWND, WM_WORKER, 0, 0) };
    });
    let settings = Settings::load();
    CHORD.with(|c| c.borrow_mut().set_mode(Mode::from_setting(settings.talk_key)));
    let events_tx = ev_tx.clone();
    let worker = spawn_worker(main, ev_tx, settings.engine);
    let icon_idle = make_icon(false);
    let icon_rec = make_icon(true);
    let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    let reload_msg = unsafe { RegisterWindowMessageW(wide(config::RELOAD_MESSAGE).as_ptr()) };
    // Let the window (a normal-privilege process) reach us even if we run elevated.
    unsafe { ChangeWindowMessageFilterEx(main, reload_msg, MSGFLT_ALLOW, std::ptr::null_mut()) };
    // Same for WM_CLOSE, which the updater and `--uninstall` send to stop the engine.
    // WM_CLOSE falls through to DefWindowProc -> DestroyWindow -> WM_DESTROY (tray icon removed, loop ends).
    unsafe { ChangeWindowMessageFilterEx(main, WM_CLOSE, MSGFLT_ALLOW, std::ptr::null_mut()) };

    let app = App {
        main,
        pill,
        recorder,
        worker,
        events: ev_rx,
        settings,
        phase: Phase::Idle,
        rec_started: Instant::now(),
        engine: Engine_::Loading,
        paste: None,
        restore: None,
        icon_idle,
        icon_rec,
        taskbar_created,
        reload_msg,
        events_tx,
        target_app: String::new(),
        spoke_ms: 0,
    };
    tray(main, NIM_ADD, icon_idle, &app.status_line(), None);
    app.update_tray(None);
    APP.with(|a| *a.borrow_mut() = Some(app));

    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), instance, 0) };
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    unsafe {
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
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
