//! Push-to-talk chord: hold Left Ctrl + Win. A pure state machine, fed by the
//! low-level keyboard hook (and by the self-test with scripted keys).
//!
//! The hook lives on its own thread ([`spawn_hook_thread`]) that does nothing
//! else, so Windows never finds it slow and drops it, however long the main
//! thread spends pasting or typing.

pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_ESCAPE: u32 = 0x1B;
/// Unassigned virtual key, sent before Win is released so the Start menu stays shut.
pub const VK_MASK: u16 = 0xE8;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    None,
    Start,
    Stop,
    Cancel,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Verdict {
    pub action: ActionOpt,
    /// Swallow this key event (Escape used to cancel, Win-up replaced by a masked Win-up).
    pub swallow: bool,
    /// Re-send Win-up behind a mask key so Windows doesn't open Start.
    pub mask_win_up: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionOpt(pub Action);
impl Default for ActionOpt {
    fn default() -> Self {
        ActionOpt(Action::None)
    }
}

pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_CAPITAL: u32 = 0x14;

#[derive(Default)]
pub struct Chord {
    /// Which key you hold to talk.
    pub mode: Mode,
    ctrl: bool,
    win: bool,
    active: bool,
    /// Another key was pressed with the chord: it's a Windows shortcut, not dictation.
    poisoned: bool,
    /// The chord was used since Win went down, so releasing Win must not open Start.
    used_since_win: bool,
    /// Single-key modes: the talk key is down (ignores auto-repeat).
    single_down: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    #[default]
    CtrlWin,
    /// Hold one key on its own (Right Ctrl, Caps Lock).
    Single(u32),
}

impl Mode {
    pub fn from_setting(k: crate::config::TalkKey) -> Mode {
        match k {
            crate::config::TalkKey::CtrlWin => Mode::CtrlWin,
            crate::config::TalkKey::RightCtrl => Mode::Single(VK_RCONTROL),
            crate::config::TalkKey::CapsLock => Mode::Single(VK_CAPITAL),
        }
    }
}

impl Chord {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Switches the talk key; anything in progress is dropped.
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            *self = Chord { mode, ..Chord::default() };
        }
    }

    /// Forgets every key it thought was down (after the PC was locked or woke up:
    /// the key-ups went to the lock screen, not to us).
    pub fn reset(&mut self) {
        *self = Chord { mode: self.mode, ..Chord::default() };
    }

    /// Nothing held and nothing in progress.
    pub fn is_idle(&self) -> bool {
        !self.active && !self.ctrl && !self.win && !self.single_down
    }

    /// Drops keys it thinks are down that `is_down` (the physical state) says are
    /// up: their key-up went to the secure desktop (Win+L, Ctrl+Alt+Del, a UAC
    /// prompt), and without this the chord would form on one key next time.
    /// Called before a talk key goes down, so the chord only forms when the
    /// other key really is held.
    pub fn forget_released(&mut self, is_down: impl Fn(u32) -> bool) {
        if self.active {
            return;
        }
        if self.ctrl && !is_down(VK_LCONTROL) {
            self.ctrl = false;
        }
        if self.win && !is_down(VK_LWIN) && !is_down(VK_RWIN) {
            self.win = false;
            self.used_since_win = false;
        }
        if !self.ctrl && !self.win {
            self.poisoned = false;
        }
        if let Mode::Single(talk) = self.mode {
            if self.single_down && !is_down(talk) {
                self.single_down = false;
            }
        }
    }

    /// True for the keys whose press can start dictation.
    fn is_talk_key(&self, vk: u32) -> bool {
        match self.mode {
            Mode::CtrlWin => vk == VK_LCONTROL || vk == VK_LWIN || vk == VK_RWIN,
            Mode::Single(talk) => vk == talk,
        }
    }

    fn single(&mut self, talk: u32, vk: u32, down: bool) -> Verdict {
        let mut v = Verdict::default();
        // Caps Lock is swallowed so the caps light never toggles.
        let swallow_own = talk == VK_CAPITAL;
        if vk == talk {
            v.swallow = swallow_own;
            if down {
                if !self.single_down {
                    self.single_down = true;
                    self.active = true;
                    v.action = ActionOpt(Action::Start);
                }
            } else {
                self.single_down = false;
                if self.active {
                    self.active = false;
                    v.action = ActionOpt(Action::Stop);
                }
            }
        } else if down && self.active {
            // Another key with the talk key held: a shortcut (Ctrl+C) or Escape.
            if vk == VK_ESCAPE {
                v.swallow = true;
            }
            self.active = false;
            v.action = ActionOpt(Action::Cancel);
        }
        v
    }

    pub fn key(&mut self, vk: u32, down: bool) -> Verdict {
        if let Mode::Single(talk) = self.mode {
            return self.single(talk, vk, down);
        }
        let mut v = Verdict::default();
        let is_win = vk == VK_LWIN || vk == VK_RWIN;
        let is_ctrl = vk == VK_LCONTROL;
        if down {
            if is_ctrl {
                self.ctrl = true;
            } else if is_win {
                self.win = true;
            } else if self.active {
                if vk == VK_ESCAPE {
                    v.swallow = true;
                }
                self.active = false;
                self.poisoned = true;
                v.action = ActionOpt(Action::Cancel);
                return v;
            } else if self.ctrl && self.win {
                self.poisoned = true;
            }
            if self.ctrl && self.win && !self.active && !self.poisoned {
                self.active = true;
                self.used_since_win = true;
                v.action = ActionOpt(Action::Start);
            }
        } else {
            if is_ctrl || is_win {
                if self.active {
                    self.active = false;
                    v.action = ActionOpt(Action::Stop);
                }
                if is_ctrl {
                    self.ctrl = false;
                }
                if is_win {
                    self.win = false;
                    if self.used_since_win {
                        v.swallow = true;
                        v.mask_win_up = Some(vk);
                    }
                    self.used_since_win = false;
                }
                if !self.ctrl && !self.win {
                    self.poisoned = false;
                }
            }
        }
        v
    }
}

// ------------------------------------------------------------ the hook --

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// The hook's state. Locked only for a moment, by the hook and by the main
/// thread (talk key changed, PC locked).
static CHORD: LazyLock<Mutex<Chord>> = LazyLock::new(|| Mutex::new(Chord::default()));
/// Where decisions go: the engine window and its message id.
static TARGET: AtomicUsize = AtomicUsize::new(0);
static TARGET_MSG: AtomicU32 = AtomicU32::new(0);

/// Windows removes a low-level hook that is slow to answer, without saying so.
/// Ours answers at once, but it is put back this often anyway (when no key is held).
const REINSTALL_MS: u32 = 60_000;

fn chord() -> MutexGuard<'static, Chord> {
    CHORD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Changes the talk key.
pub fn set_mode(mode: Mode) {
    chord().set_mode(mode);
}

/// Forgets every held key (see [`Chord::reset`]).
pub fn reset() {
    chord().reset();
}

/// The code posted as WPARAM with the target message.
pub fn action_code(a: Action) -> usize {
    match a {
        Action::None => 0,
        Action::Start => 1,
        Action::Stop => 2,
        Action::Cancel => 3,
    }
}

pub fn action_from_code(code: usize) -> Action {
    match code {
        1 => Action::Start,
        2 => Action::Stop,
        3 => Action::Cancel,
        _ => Action::None,
    }
}

fn physically_down(vk: u32) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

thread_local! {
    /// The last event seen, so one event reaching both the old and the new hook
    /// while it is being put back is only counted once.
    static LAST: Cell<(u32, u32, u32, usize)> = const { Cell::new((0, 0, 0, 0)) };
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        let injected = kb.flags & LLKHF_INJECTED != 0;
        let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
        let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
        let event = (kb.time, kb.vkCode, kb.flags, wp);
        if !injected && (down || up) && LAST.with(|l| l.replace(event)) != event {
            let v = {
                let mut c = chord();
                if down && c.is_talk_key(kb.vkCode) {
                    c.forget_released(physically_down);
                }
                c.key(kb.vkCode, down)
            };
            if v.action.0 != Action::None {
                let main = TARGET.load(Ordering::Relaxed) as HWND;
                unsafe { PostMessageW(main, TARGET_MSG.load(Ordering::Relaxed), action_code(v.action.0), 0) };
            }
            if let Some(win) = v.mask_win_up {
                crate::paste::masked_win_up(win);
            }
            if v.swallow {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) }
}

fn install() -> HHOOK {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), GetModuleHandleW(std::ptr::null()), 0) }
}

/// Starts the keyboard hook on its own thread. Start/Stop/Cancel are posted to
/// `main` as `msg` with [`action_code`] in WPARAM. The hook proc only decides
/// and posts, so it stays fast no matter what the main thread is doing.
pub fn spawn_hook_thread(main: HWND, msg: u32, mode: Mode) {
    TARGET.store(main as usize, Ordering::Relaxed);
    TARGET_MSG.store(msg, Ordering::Relaxed);
    set_mode(mode);
    let _ = std::thread::Builder::new().name("sussurro-hook".into()).spawn(|| unsafe {
        let mut hook = install();
        SetTimer(std::ptr::null_mut(), 0, REINSTALL_MS, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.message == WM_TIMER && (hook.is_null() || chord().is_idle()) {
                // New one first, then the old one out, so no key goes unseen.
                let fresh = install();
                if !fresh.is_null() {
                    if !hook.is_null() {
                        UnhookWindowsHookEx(hook);
                    }
                    hook = fresh;
                }
            }
            DispatchMessageW(&m);
        }
        if !hook.is_null() {
            UnhookWindowsHookEx(hook);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chord() {
        let mut c = Chord::default();
        assert_eq!(c.key(VK_LCONTROL, true).action.0, Action::None);
        assert_eq!(c.key(VK_LWIN, true).action.0, Action::Start);
        assert_eq!(c.key(VK_LWIN, true).action.0, Action::None); // auto-repeat
        let v = c.key(VK_LWIN, false);
        assert_eq!(v.action.0, Action::Stop);
        assert!(v.mask_win_up.is_some());
        assert_eq!(c.key(VK_LCONTROL, false).action.0, Action::None);
        // Ctrl+Win+D is a Windows shortcut: cancel
        c.key(VK_LCONTROL, true);
        c.key(VK_LWIN, true);
        assert_eq!(c.key(0x44, true).action.0, Action::Cancel);
    }

    #[test]
    fn single_key() {
        let mut c = Chord::default();
        c.set_mode(Mode::Single(VK_CAPITAL));
        let v = c.key(VK_CAPITAL, true);
        assert_eq!(v.action.0, Action::Start);
        assert!(v.swallow);
        assert_eq!(c.key(VK_CAPITAL, true).action.0, Action::None); // auto-repeat
        assert_eq!(c.key(VK_CAPITAL, false).action.0, Action::Stop);
        c.set_mode(Mode::Single(VK_RCONTROL));
        assert_eq!(c.key(VK_RCONTROL, true).action.0, Action::Start);
        assert_eq!(c.key(0x43, true).action.0, Action::Cancel); // Right Ctrl + C
        assert_eq!(c.key(VK_RCONTROL, false).action.0, Action::None);
    }

    #[test]
    fn stuck_key_after_lock_screen() {
        // Ctrl+Win held, then Win+L: the key-ups never arrive.
        let mut c = Chord::default();
        c.key(VK_LCONTROL, true);
        c.key(VK_LWIN, true);
        c.key(VK_LWIN, false);
        c.key(VK_LWIN, true);
        c.key(0x4C, true); // L
        // Back at the desktop with nothing held: pressing Win alone must not talk.
        c.forget_released(|_| false);
        assert_eq!(c.key(VK_LWIN, true).action.0, Action::None);
        c.key(VK_LWIN, false);
        // A real chord still works.
        c.forget_released(|vk| vk == VK_LCONTROL);
        assert_eq!(c.key(VK_LCONTROL, true).action.0, Action::None);
        c.forget_released(|vk| vk == VK_LCONTROL);
        assert_eq!(c.key(VK_LWIN, true).action.0, Action::Start);
        // Physically held keys are kept.
        let mut c = Chord::default();
        c.key(VK_LCONTROL, true);
        c.forget_released(|vk| vk == VK_LCONTROL);
        assert_eq!(c.key(VK_LWIN, true).action.0, Action::Start);
    }

    #[test]
    fn reset_keeps_mode() {
        let mut c = Chord::default();
        c.set_mode(Mode::Single(VK_CAPITAL));
        assert_eq!(c.key(VK_CAPITAL, true).action.0, Action::Start);
        assert!(!c.is_idle());
        c.reset();
        assert!(c.is_idle());
        assert_eq!(c.mode, Mode::Single(VK_CAPITAL));
        assert_eq!(c.key(VK_CAPITAL, true).action.0, Action::Start);
        // A stale talk key that is physically up is forgotten.
        let mut c = Chord::default();
        c.set_mode(Mode::Single(VK_RCONTROL));
        c.key(VK_RCONTROL, true);
        c.key(0x43, true); // cancelled, but the talk key is still "down"
        c.forget_released(|_| false);
        assert_eq!(c.key(VK_RCONTROL, true).action.0, Action::Start);
        assert_eq!(action_from_code(action_code(Action::Cancel)), Action::Cancel);
    }
}
