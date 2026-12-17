//! Reads back the text box a dictation went into (Microsoft UI Automation),
//! for "Learn from my corrections". Everything here runs on its own thread,
//! one per dictation; nothing read is stored or logged, only the words learned.

use crate::learn::Tracker;
use crate::words::Words;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

/// Longest text read from a box (characters).
const MAX_CHARS: i32 = 20_000;
/// In a longer document, this much on each side of the caret.
const AROUND_CARET: i32 = 6_000;
/// How long to wait for the paste to show up in the box.
const LAND_WAIT: Duration = Duration::from_millis(2500);
/// How long to keep watching for fixes.
const WATCH_FOR: Duration = Duration::from_secs(20);
/// Read the box this often: once a second, so a chat message fixed and sent
/// within a couple of seconds is still caught (sending clears the box).
const READ_EVERY: Duration = Duration::from_millis(1000);
/// Check whether focus moved (cheap) this often.
const TICK: Duration = Duration::from_millis(250);
/// Any single UI Automation call gives up after this.
const CALL_TIMEOUT_MS: u32 = 1500;

/// Bumped by every new dictation: a watch with an older number stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// A new dictation started: stop watching the last one (after one last read).
pub fn cancel() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// Watches the focused text box for fixes to `text` (just written there) and
/// adds them to the dictionary. `done` gets the words learned, if any.
pub fn watch(text: String, done: impl FnOnce(Vec<String>) + Send + 'static) {
    let id = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = std::thread::Builder::new().name("sussurro-learn".into()).spawn(move || {
        // Never let a misbehaving app's accessibility take the engine down.
        let learned = std::panic::catch_unwind(move || run(&text, id)).ok().flatten();
        if let Some(words) = learned {
            done(words);
        }
    });
}

fn current(id: u64) -> bool {
    GENERATION.load(Ordering::SeqCst) == id
}

fn run(text: &str, id: u64) -> Option<Vec<String>> {
    let reader = Reader::new()?;
    std::thread::sleep(Duration::from_millis(120));
    let el = reader.focused()?;
    if !allowed(&el) {
        return None;
    }
    // Snapshot: the first read that contains what we wrote.
    let start = Instant::now();
    let mut tracker = loop {
        if !current(id) || start.elapsed() > LAND_WAIT {
            return None;
        }
        if let Some(t) = reader.text(&el).and_then(|s| Tracker::start(&s, text)) {
            break t;
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let until = Instant::now() + WATCH_FOR;
    let mut next_read = Instant::now() + READ_EVERY;
    loop {
        std::thread::sleep(TICK);
        // A new dictation, focus moved, or time's up: one last read, then stop.
        // (A new dictation only pastes after it is transcribed, so this read is still ours.)
        let last = !current(id) || !reader.still_focused(&el) || Instant::now() >= until;
        if last || Instant::now() >= next_read {
            if let Some(s) = reader.text(&el) {
                tracker.read(&s);
            }
            next_read = Instant::now() + READ_EVERY;
        }
        if last {
            break;
        }
    }
    let mut found = tracker.result();
    // A real word you corrected once ("security" -> a project name) must not be
    // replaced in every dictation: learn only the spelling.
    if found.iter().any(|f| f.misheard.is_some()) {
        if let Some(sp) = crate::spell::Speller::new() {
            for f in &mut found {
                if f.misheard.as_deref().is_some_and(|m| sp.is_real(m)) {
                    f.misheard = None;
                }
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    let mut words = Words::load();
    let added = words.learn(&found, crate::history::now_ms());
    if added.is_empty() {
        return None;
    }
    words.save();
    Some(added)
}

struct Reader {
    uia: IUIAutomation,
    _com: ComGuard,
}

impl Reader {
    fn new() -> Option<Reader> {
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return None;
            }
            let com = ComGuard;
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .ok()?;
            // A hung app must not hang this thread for long.
            if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                let _ = u2.SetConnectionTimeout(CALL_TIMEOUT_MS);
                let _ = u2.SetTransactionTimeout(CALL_TIMEOUT_MS);
            }
            Some(Reader { uia, _com: com })
        }
    }

    fn focused(&self) -> Option<IUIAutomationElement> {
        unsafe { self.uia.GetFocusedElement().ok() }
    }

    fn still_focused(&self, el: &IUIAutomationElement) -> bool {
        unsafe {
            match self.uia.GetFocusedElement() {
                Ok(now) => self.uia.CompareElements(el, &now).map(|b| b.as_bool()).unwrap_or(false),
                Err(_) => false,
            }
        }
    }

    /// The box's text: the whole of it when short, else the part around the caret.
    fn text(&self, el: &IUIAutomationElement) -> Option<String> {
        unsafe {
            // Checked on every read: a field can turn into a password field.
            if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true) {
                return None;
            }
            if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                let all = tp.DocumentRange().ok()?.GetText(MAX_CHARS).ok()?.to_string();
                if all.encode_utf16().count() < MAX_CHARS as usize {
                    return Some(all);
                }
                let sel = tp.GetSelection().ok()?;
                if sel.Length().ok()? < 1 {
                    return None;
                }
                let r = sel.GetElement(0).ok()?;
                r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -AROUND_CARET).ok()?;
                r.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, AROUND_CARET).ok()?;
                return Some(r.GetText(MAX_CHARS).ok()?.to_string());
            }
            if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                let v = vp.CurrentValue().ok()?.to_string();
                return Some(v.chars().take(MAX_CHARS as usize).collect());
            }
            None
        }
    }
}

/// Ends COM on this thread when dropped (after the automation object, which
/// is declared before it in `Reader`, so it is released first).
struct ComGuard;

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Never read a password field, Sussurro's own window, an app running as
/// administrator, or an app we can't identify.
fn allowed(el: &IUIAutomationElement) -> bool {
    unsafe {
        if el.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true) {
            return false;
        }
        match el.CurrentProcessId() {
            Ok(pid) if pid > 0 => process_ok(pid as u32),
            _ => false,
        }
    }
}

fn process_ok(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        if pid == GetCurrentProcessId() {
            return false;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        let mut token: HANDLE = std::ptr::null_mut();
        let mut elevated = true;
        if OpenProcessToken(h, TOKEN_QUERY, &mut token) != 0 {
            let mut e = TOKEN_ELEVATION { TokenIsElevated: 1 };
            let mut got = 0u32;
            let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
            if GetTokenInformation(token, TokenElevation, &mut e as *mut _ as *mut _, size, &mut got) != 0 {
                elevated = e.TokenIsElevated != 0;
            }
            CloseHandle(token);
        }
        CloseHandle(h);
        if !named || elevated {
            return false;
        }
        // The Sussurro window is another process of the same exe.
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let ours = std::env::current_exe().ok().and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase()));
        let theirs = std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().to_lowercase());
        ours.is_none() || ours != theirs
    }
}

/// `--uia-probe`: checks the whole read-back on a text box of its own, never
/// shown and never focused (so nothing else on screen is disturbed): writes a
/// "dictation", reads it through UI Automation like a watch does, "fixes" a
/// word, reads again and prints what would be learned. Saves nothing.
pub fn probe() -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let dictated = "I generated the video with Higsfield yesterday.";
    let fixed = "Hi! I generated the video with Higgsfield yesterday.";
    unsafe {
        let class = wide("EDIT");
        let edit = CreateWindowExW(
            0, class.as_ptr(), wide(dictated).as_ptr(), WS_POPUP | (ES_MULTILINE as u32),
            0, 0, 400, 200, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null(),
        );
        if edit.is_null() {
            println!("could not create the test box");
            return 1;
        }
        let h = edit as usize;
        // UI Automation must not be called from the thread that owns the box:
        // read on another thread and keep this one pumping messages.
        let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            let Some(reader) = Reader::new() else {
                let _ = tx.send(None);
                return;
            };
            let el = reader.uia.ElementFromHandle(HWND(h as *mut _)).ok();
            for _ in 0..2 {
                let _ = tx.send(el.as_ref().and_then(|e| reader.text(e)));
                if go_rx.recv().is_err() {
                    break;
                }
            }
        });
        let wait = |rx: &std::sync::mpsc::Receiver<Option<String>>| loop {
            crate::app::pump();
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(v) => break v,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break None,
            }
        };
        let first = wait(&rx);
        SetWindowTextW(edit, wide(fixed).as_ptr());
        let _ = go_tx.send(());
        let second = wait(&rx);
        drop(go_tx);
        while !worker.is_finished() {
            crate::app::pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        DestroyWindow(edit);
        println!("snapshot read: {:?} chars", first.as_ref().map(|t| t.chars().count()));
        println!("later read:    {:?} chars", second.as_ref().map(|t| t.chars().count()));
        let (Some(a), Some(b)) = (first, second) else {
            println!("FAIL: could not read the box");
            return 1;
        };
        let Some(mut t) = Tracker::start(&a, dictated) else {
            println!("FAIL: dictation not found in the read");
            return 1;
        };
        t.read(&b);
        let got = t.result();
        println!("would learn: {got:?}");
        if got.first().map(|l| l.word.as_str()) == Some("Higgsfield") { 0 } else { 1 }
    }
}
