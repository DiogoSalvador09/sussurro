//! Records a key combination for the custom talk key (Settings > Talk key).
//!
//! While recording, a low-level keyboard hook on its own thread keeps every key
//! from the apps (so Win doesn't open Start and Alt doesn't open a menu) and
//! notes which keys are held. The keys down at the first release are the
//! combination; Esc cancels. The hook goes away once every key is up, or after
//! a time limit so a lost key-up (Win+L) can't leave the keyboard blocked.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The keys held together (virtual-key codes, left/right told apart).
    Keys(Vec<u32>),
    Cancelled,
}

struct State {
    held: Vec<u32>,
    outcome: Option<Outcome>,
    thread: u32,
}

static STATE: Mutex<State> = Mutex::new(State { held: Vec::new(), outcome: None, thread: 0 });
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Gives up waiting for keys after this long.
const WAIT_MS: u32 = 15_000;
/// After the combination is known, stops blocking keys after this long even if
/// a key-up never came.
const RELEASE_MS: u32 = 2_000;
const VK_ESCAPE: u32 = 0x1B;
const VK_LCONTROL: u32 = 0xA2;

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Recording is on (keys are being blocked).
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// The result, once, when recording finished.
pub fn poll() -> Option<Outcome> {
    state().outcome.take()
}

/// Starts recording. Does nothing if it is already on.
pub fn start() {
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return;
    }
    {
        let mut s = state();
        s.held.clear();
        s.outcome = None;
    }
    let _ = std::thread::Builder::new().name("sussurro-keycapture".into()).spawn(|| unsafe {
        state().thread = GetCurrentThreadId();
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0);
        if hook.is_null() {
            state().outcome = Some(Outcome::Cancelled);
            ACTIVE.store(false, Ordering::Release);
            return;
        }
        let limit = SetTimer(std::ptr::null_mut(), 0, WAIT_MS, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.message == WM_TIMER {
                // Out of time (or a key-up got lost): finish with what we have.
                let mut s = state();
                if s.outcome.is_none() {
                    s.outcome = Some(Outcome::Cancelled);
                }
                break;
            }
            DispatchMessageW(&m);
        }
        KillTimer(std::ptr::null_mut(), limit);
        UnhookWindowsHookEx(hook);
        state().held.clear();
        ACTIVE.store(false, Ordering::Release);
    });
}

unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) };
    }
    let kb = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
    // Our own masked keys and the fake Left Ctrl that comes with AltGr: not real presses.
    if kb.flags & LLKHF_INJECTED != 0 || (kb.vkCode == VK_LCONTROL && kb.scanCode == 0x21D) {
        return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) };
    }
    let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
    let vk = kb.vkCode;
    let mut s = state();
    if down {
        if s.outcome.is_none() {
            if vk == VK_ESCAPE {
                s.outcome = Some(Outcome::Cancelled);
                unsafe { SetTimer(std::ptr::null_mut(), 0, RELEASE_MS, None) };
            } else if !s.held.contains(&vk) {
                s.held.push(vk);
            }
        }
    } else {
        if s.outcome.is_none() && s.held.contains(&vk) {
            s.outcome = Some(Outcome::Keys(s.held.clone()));
            unsafe { SetTimer(std::ptr::null_mut(), 0, RELEASE_MS, None) };
        }
        s.held.retain(|&k| k != vk);
    }
    if s.outcome.is_some() && s.held.is_empty() {
        unsafe { PostThreadMessageW(s.thread, WM_QUIT, 0, 0) };
    }
    // Every key stays with us while recording.
    1
}
