//! Push-to-talk chord: hold Left Ctrl + Win. A pure state machine, fed by the
//! low-level keyboard hook (and by the self-test with scripted keys).
//!
//! Hands-free (when switched on with [`set_hands_free`]): two quick taps of the
//! talk key lock recording on; the next tap stops it. The recording starts on
//! the first tap and simply keeps going through the second, so nothing said
//! right after the double-tap is lost and no tiny junk recording is made: if
//! the second tap never comes, the first one is cancelled ([`Chord::tick`]).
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

/// A press released within this long is a tap, not a hold.
pub const TAP_MS: u32 = 250;
/// Two taps whose presses are this close together lock recording on.
pub const DOUBLE_TAP_MS: u32 = 350;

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
    /// The recording that is running was just locked on (hands-free). Posted to
    /// the engine as [`LOCK_ON_CODE`]; `action` is None when this is set.
    pub lock_on: bool,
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

/// Where the talk key is in its press / tap / lock cycle.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Talk {
    #[default]
    Idle,
    /// Talk key held (recording). `since` = when it went down; `second` = this
    /// press is the second of a possible double-tap.
    Held { since: u32, second: bool },
    /// One quick tap done, recording still running, waiting for the second
    /// press until `first_down + DOUBLE_TAP_MS`.
    TapWait { first_down: u32 },
    /// Hands-free: recording runs with nothing held.
    Locked,
    /// Locked, and the talk key is down again: its release stops.
    LockedStopping,
}

pub struct Chord {
    /// Which key you hold to talk.
    pub mode: Mode,
    /// Double-tap locks recording on.
    hands_free: bool,
    ctrl: bool,
    win: bool,
    talk: Talk,
    /// Another key was pressed with the chord: it's a Windows shortcut, not dictation.
    poisoned: bool,
    /// The chord was used since Win went down, so releasing Win must not open Start.
    used_since_win: bool,
    /// Single-key modes: the talk key is down (ignores auto-repeat).
    single_down: bool,
    /// Time of the last event (ms, the keyboard hook's clock), for untimed calls.
    now: u32,
    /// Custom keys: which of them are down (bit i = the i-th key).
    combo_down: u8,
    /// Custom keys: all of them came down together (recording was asked for).
    combo_formed: bool,
    /// Custom keys: presses that were kept from the app, so their release is too.
    combo_swallowed: u8,
}

impl Default for Chord {
    fn default() -> Self {
        Chord {
            mode: Mode::default(),
            hands_free: false,
            ctrl: false,
            win: false,
            talk: Talk::Idle,
            poisoned: false,
            used_since_win: false,
            single_down: false,
            now: 0,
            combo_down: 0,
            combo_formed: false,
            combo_swallowed: 0,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    #[default]
    CtrlWin,
    /// Hold one key on its own (Right Ctrl, Caps Lock).
    Single(u32),
    /// Keys you picked yourself, held together.
    Combo(crate::config::Keys),
}

impl Mode {
    pub fn from_setting(k: crate::config::TalkKey) -> Mode {
        match k {
            crate::config::TalkKey::CtrlWin => Mode::CtrlWin,
            crate::config::TalkKey::RightCtrl => Mode::Single(VK_RCONTROL),
            crate::config::TalkKey::CapsLock => Mode::Single(VK_CAPITAL),
            crate::config::TalkKey::Custom(k) => Mode::Combo(k),
        }
    }
}

/// `a` is at or after `b` on the wrapping millisecond clock.
fn reached(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

impl Chord {
    /// Recording is running as far as the keys are concerned (held, between
    /// the taps of a double-tap, or locked hands-free).
    pub fn is_active(&self) -> bool {
        self.talk != Talk::Idle
    }

    /// Locked on hands-free.
    #[cfg(test)]
    pub fn is_locked(&self) -> bool {
        matches!(self.talk, Talk::Locked | Talk::LockedStopping)
    }

    /// Switches the talk key; anything in progress is dropped.
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            *self = Chord { mode, hands_free: self.hands_free, ..Chord::default() };
        }
    }

    /// Turns double-tap-to-lock on or off. Turning it off unlocks.
    pub fn set_hands_free(&mut self, on: bool) {
        self.hands_free = on;
        if !on {
            self.unlock();
        }
    }

    /// The engine stopped the recording on its own (time cap, tray, error):
    /// forget a lock or a pending tap so the next press starts afresh.
    pub fn unlock(&mut self) {
        if matches!(self.talk, Talk::Locked | Talk::LockedStopping | Talk::TapWait { .. }) {
            self.talk = Talk::Idle;
        }
    }

    /// Forgets every key it thought was down (after the PC was locked or woke up:
    /// the key-ups went to the lock screen, not to us).
    pub fn reset(&mut self) {
        *self = Chord { mode: self.mode, hands_free: self.hands_free, now: self.now, ..Chord::default() };
    }

    /// Nothing held and nothing in progress.
    pub fn is_idle(&self) -> bool {
        self.talk == Talk::Idle && !self.ctrl && !self.win && !self.single_down && self.combo_down == 0
    }

    /// When [`Chord::tick`] must be called (hook clock, ms), if at all: the
    /// second tap of a double-tap didn't come by then.
    pub fn deadline(&self) -> Option<u32> {
        match self.talk {
            Talk::TapWait { first_down } => Some(first_down.wrapping_add(DOUBLE_TAP_MS)),
            _ => None,
        }
    }

    /// Time passing with no key: a lone quick tap whose second tap never came is
    /// cancelled (it was too short to be dictation anyway).
    pub fn tick(&mut self, t: u32) -> Action {
        if let Some(d) = self.deadline() {
            if reached(t, d) {
                self.talk = Talk::Idle;
                return Action::Cancel;
            }
        }
        Action::None
    }

    /// Drops keys it thinks are down that `is_down` (the physical state) says are
    /// up: their key-up went to the secure desktop (Win+L, Ctrl+Alt+Del, a UAC
    /// prompt), and without this the chord would form on one key next time.
    /// Called before a talk key goes down, so the chord only forms when the
    /// other key really is held.
    pub fn forget_released(&mut self, is_down: impl Fn(u32) -> bool) {
        if matches!(self.talk, Talk::Held { .. } | Talk::LockedStopping) {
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
        if let Mode::Combo(k) = self.mode {
            for (i, &vk) in k.list().iter().enumerate() {
                if self.combo_down & (1 << i) != 0 && !is_down(vk as u32) {
                    self.combo_down &= !(1 << i);
                    self.combo_swallowed &= !(1 << i);
                }
            }
            if self.combo_down == 0 {
                self.combo_formed = false;
                self.poisoned = false;
                self.used_since_win = false;
            }
        }
    }

    /// True for the keys whose press can start dictation.
    pub(crate) fn is_talk_key(&self, vk: u32) -> bool {
        match self.mode {
            Mode::CtrlWin => vk == VK_LCONTROL || vk == VK_LWIN || vk == VK_RWIN,
            Mode::Single(talk) => vk == talk,
            Mode::Combo(k) => k.contains(vk),
        }
    }

    /// The talk key (or the full chord) went down at `t`.
    fn talk_down(&mut self, t: u32, v: &mut Verdict) {
        match self.talk {
            Talk::Idle => {
                self.talk = Talk::Held { since: t, second: false };
                v.action = ActionOpt(Action::Start);
            }
            Talk::TapWait { first_down } => {
                // Still recording from the first tap: carry on, no new Start.
                let second = t.wrapping_sub(first_down) <= DOUBLE_TAP_MS;
                self.talk = Talk::Held { since: t, second };
            }
            Talk::Locked => self.talk = Talk::LockedStopping,
            Talk::Held { .. } | Talk::LockedStopping => {}
        }
    }

    /// The talk key (or the chord) came up at `t`.
    fn talk_up(&mut self, t: u32, v: &mut Verdict) {
        match self.talk {
            Talk::Held { since, second } => {
                let tap = self.hands_free && t.wrapping_sub(since) <= TAP_MS;
                if tap && second {
                    self.talk = Talk::Locked;
                    v.lock_on = true;
                } else if tap {
                    self.talk = Talk::TapWait { first_down: since };
                } else {
                    self.talk = Talk::Idle;
                    v.action = ActionOpt(Action::Stop);
                }
            }
            Talk::LockedStopping => {
                self.talk = Talk::Idle;
                v.action = ActionOpt(Action::Stop);
            }
            Talk::Idle | Talk::TapWait { .. } | Talk::Locked => {}
        }
    }

    /// Any key that isn't the talk key went down. Returns true when it was handled.
    fn other_down(&mut self, vk: u32, v: &mut Verdict) -> bool {
        match self.talk {
            // With the talk key held (or between taps): a shortcut, or Escape.
            Talk::Held { .. } | Talk::LockedStopping | Talk::TapWait { .. } => {
                if vk == VK_ESCAPE {
                    v.swallow = true;
                }
                self.talk = Talk::Idle;
                v.action = ActionOpt(Action::Cancel);
                true
            }
            // Hands-free with nothing held: only Escape cancels; you may type,
            // click and switch windows meanwhile.
            Talk::Locked if vk == VK_ESCAPE => {
                v.swallow = true;
                self.talk = Talk::Idle;
                v.action = ActionOpt(Action::Cancel);
                true
            }
            _ => false,
        }
    }

    fn single(&mut self, talk: u32, vk: u32, down: bool, t: u32) -> Verdict {
        let mut v = Verdict::default();
        // Caps Lock is swallowed so the caps light never toggles.
        let swallow_own = talk == VK_CAPITAL;
        if vk == talk {
            v.swallow = swallow_own;
            if down {
                if !self.single_down {
                    self.single_down = true;
                    self.talk_down(t, &mut v);
                }
            } else {
                self.single_down = false;
                self.talk_up(t, &mut v);
            }
        } else if down {
            self.other_down(vk, &mut v);
        }
        v
    }

    /// Custom keys: recording starts when all of them are down and stops when
    /// one comes up. Another key pressed while any of them is held makes it a
    /// shortcut (nothing starts until they are all let go). A key that would
    /// type or toggle (Space, F8, Caps Lock) is kept from the app only when it
    /// completes the chord; Win and Alt released after use are masked so Start
    /// and the menu bar don't open.
    fn combo(&mut self, k: crate::config::Keys, vk: u32, down: bool, t: u32) -> Verdict {
        let mut v = Verdict::default();
        let all: u8 = ((1u16 << k.len()) - 1) as u8;
        let Some(i) = k.list().iter().position(|&x| x as u32 == vk) else {
            if down {
                if self.combo_down != 0 {
                    self.poisoned = true;
                }
                self.other_down(vk, &mut v);
            }
            return v;
        };
        let bit = 1u8 << i;
        let quiet = crate::config::is_modifier_key(vk);
        if down {
            if self.combo_down & bit != 0 {
                // Auto-repeat: keep hiding it if its first press was hidden.
                v.swallow = self.combo_swallowed & bit != 0;
                return v;
            }
            self.combo_down |= bit;
            if self.combo_down == all && !self.poisoned {
                if !quiet {
                    v.swallow = true;
                    self.combo_swallowed |= bit;
                }
                self.combo_formed = true;
                self.used_since_win = true;
                self.talk_down(t, &mut v);
            }
        } else {
            self.combo_down &= !bit;
            if self.combo_swallowed & bit != 0 {
                self.combo_swallowed &= !bit;
                v.swallow = true;
            }
            if self.combo_formed {
                self.combo_formed = false;
                self.talk_up(t, &mut v);
            }
            let masks = matches!(vk, 0x5B | 0x5C | 0x12 | 0xA4 | 0xA5);
            if masks && self.used_since_win {
                v.swallow = true;
                v.mask_win_up = Some(vk);
            }
            if self.combo_down == 0 {
                self.poisoned = false;
                self.used_since_win = false;
            }
        }
        v
    }

    /// A key event without a time (self-test, old callers): uses the last time seen.
    pub fn key(&mut self, vk: u32, down: bool) -> Verdict {
        self.key_at(vk, down, self.now)
    }

    /// A key event at `t` (ms on the keyboard hook's wrapping clock).
    pub fn key_at(&mut self, vk: u32, down: bool, t: u32) -> Verdict {
        self.now = t;
        if let Mode::Single(talk) = self.mode {
            return self.single(talk, vk, down, t);
        }
        if let Mode::Combo(k) = self.mode {
            return self.combo(k, vk, down, t);
        }
        let mut v = Verdict::default();
        let is_win = vk == VK_LWIN || vk == VK_RWIN;
        let is_ctrl = vk == VK_LCONTROL;
        let formed = self.ctrl && self.win && !self.poisoned;
        if down {
            if is_ctrl {
                self.ctrl = true;
            } else if is_win {
                self.win = true;
            } else {
                if self.ctrl && self.win {
                    // Ctrl+Win+key: a Windows shortcut. It never starts dictation
                    // until both are let go.
                    self.poisoned = true;
                }
                if self.other_down(vk, &mut v) {
                    return v;
                }
            }
            if self.ctrl && self.win && !self.poisoned && !formed {
                self.used_since_win = true;
                self.talk_down(t, &mut v);
            }
        } else if is_ctrl || is_win {
            if formed {
                self.talk_up(t, &mut v);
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
/// Real key presses that type or move (not modifiers, not the talk keys).
/// A dictation only carries on the last one if this hasn't changed.
static TYPED: AtomicU32 = AtomicU32::new(0);

/// How many typing keys you have pressed so far (see `TYPED`).
pub fn typed_count() -> u32 {
    TYPED.load(Ordering::Relaxed)
}

/// Shift, Ctrl, Alt, Win and Caps Lock: holding these types nothing.
fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0xA0..=0xA5)
}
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

/// Switches double-tap-to-lock (hands-free) on or off.
pub fn set_hands_free(on: bool) {
    chord().set_hands_free(on);
}

/// The engine ended the recording itself (time cap, tray, error): drop a
/// hands-free lock so the next tap starts a new one instead of "stopping".
pub fn unlock() {
    chord().unlock();
}

/// Posted as WPARAM (instead of an [`Action`] code) when a double-tap locks
/// the running recording on. Older engines map it to `Action::None` and keep
/// recording, which is harmless.
pub const LOCK_ON_CODE: usize = 4;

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
    /// The thread timer waiting for a double-tap's second press (0 = none).
    static TAP_TIMER: Cell<usize> = const { Cell::new(0) };
}

fn post(code: usize) {
    let main = TARGET.load(Ordering::Relaxed) as HWND;
    unsafe { PostMessageW(main, TARGET_MSG.load(Ordering::Relaxed), code, 0) };
}

/// Keeps one thread timer armed while the chord waits for a second tap.
/// Runs on the hook thread (the hook proc and its message loop).
fn arm_tap_timer(c: &Chord, now: u32) {
    let old = TAP_TIMER.with(|t| t.replace(0));
    if old != 0 {
        unsafe { KillTimer(std::ptr::null_mut(), old) };
    }
    if let Some(d) = c.deadline() {
        let wait = if reached(now, d) { 1 } else { d.wrapping_sub(now).min(DOUBLE_TAP_MS) + 5 };
        let id = unsafe { SetTimer(std::ptr::null_mut(), 0, wait, None) };
        TAP_TIMER.with(|t| t.set(id));
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lp as *const KBDLLHOOKSTRUCT) };
        let injected = kb.flags & LLKHF_INJECTED != 0;
        let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
        let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
        let event = (kb.time, kb.vkCode, kb.flags, wp);
        // Right Alt on AltGr layouts also sends a Left Ctrl with this scan code: not a real key.
        let altgr_ctrl = kb.vkCode == VK_LCONTROL && kb.scanCode == 0x21D;
        if !injected && !altgr_ctrl && (down || up) && LAST.with(|l| l.replace(event)) != event {
            let v = {
                let mut c = chord();
                if down && c.is_talk_key(kb.vkCode) {
                    c.forget_released(physically_down);
                }
                if down && !c.is_talk_key(kb.vkCode) && !is_modifier(kb.vkCode) {
                    TYPED.fetch_add(1, Ordering::Relaxed);
                }
                let v = c.key_at(kb.vkCode, down, kb.time);
                arm_tap_timer(&c, kb.time);
                v
            };
            if v.action.0 != Action::None {
                post(action_code(v.action.0));
            }
            if v.lock_on {
                post(LOCK_ON_CODE);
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
        let reinstall = SetTimer(std::ptr::null_mut(), 0, REINSTALL_MS, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            let tap = TAP_TIMER.with(|t| t.get());
            if m.message == WM_TIMER && tap != 0 && m.wParam == tap {
                // The second tap didn't come: cancel the first one's recording.
                let a = {
                    let mut c = chord();
                    let a = c.tick(m.time);
                    arm_tap_timer(&c, m.time);
                    a
                };
                if a != Action::None {
                    post(action_code(a));
                }
                continue;
            }
            if m.message == WM_TIMER && m.wParam == reinstall && (hook.is_null() || chord().is_idle()) {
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

    /// Presses (`true`) and releases of the chord at given times; returns what
    /// each event produced: Start/Stop/Cancel, or "Lock".
    fn chord_taps(c: &mut Chord, events: &[(bool, u32)]) -> Vec<String> {
        let mut out = Vec::new();
        for &(down, t) in events {
            let mut vs = Vec::new();
            if down {
                vs.push(c.key_at(VK_LCONTROL, true, t));
                vs.push(c.key_at(VK_LWIN, true, t));
            } else {
                vs.push(c.key_at(VK_LWIN, false, t));
                vs.push(c.key_at(VK_LCONTROL, false, t));
            }
            for v in vs {
                if v.lock_on {
                    out.push("Lock".to_string());
                } else if v.action.0 != Action::None {
                    out.push(format!("{:?}", v.action.0));
                }
            }
        }
        out
    }

    fn hands_free(mode: Mode) -> Chord {
        let mut c = Chord::default();
        c.set_mode(mode);
        c.set_hands_free(true);
        c
    }

    #[test]
    fn double_tap_locks_and_tap_stops() {
        let mut c = hands_free(Mode::CtrlWin);
        // tap (0-100), tap (250-330): one Start, then locked; no Stop in between.
        assert_eq!(chord_taps(&mut c, &[(true, 0), (false, 100)]), vec!["Start"]);
        assert_eq!(c.deadline(), Some(DOUBLE_TAP_MS));
        assert_eq!(chord_taps(&mut c, &[(true, 250), (false, 330)]), vec!["Lock"]);
        assert!(c.is_locked() && c.deadline().is_none());
        // Typing and switching windows while locked changes nothing.
        assert_eq!(c.key_at(0x41, true, 1000).action.0, Action::None);
        assert_eq!(c.key_at(VK_LCONTROL, true, 1100).action.0, Action::None); // Ctrl+C
        assert_eq!(c.key_at(0x43, true, 1110).action.0, Action::None);
        c.key_at(VK_LCONTROL, false, 1120);
        assert!(c.is_locked());
        assert_eq!(c.tick(99_000), Action::None);
        // The next tap stops (on release).
        assert_eq!(chord_taps(&mut c, &[(true, 60_000)]), Vec::<String>::new());
        assert_eq!(chord_taps(&mut c, &[(false, 60_080)]), vec!["Stop"]);
        assert!(c.is_idle());
        // And it all works again from scratch.
        assert_eq!(chord_taps(&mut c, &[(true, 70_000), (false, 72_000)]), vec!["Start", "Stop"]);
    }

    #[test]
    fn single_quick_tap_is_cancelled_after_the_window() {
        let mut c = hands_free(Mode::CtrlWin);
        assert_eq!(chord_taps(&mut c, &[(true, 1000), (false, 1100)]), vec!["Start"]);
        assert_eq!(c.tick(1000 + DOUBLE_TAP_MS - 1), Action::None);
        assert_eq!(c.tick(1000 + DOUBLE_TAP_MS), Action::Cancel);
        assert!(c.is_idle());
        assert_eq!(c.tick(5000), Action::None);
    }

    #[test]
    fn holds_are_unchanged_with_hands_free_on() {
        let mut c = hands_free(Mode::CtrlWin);
        // A normal hold: Start, Stop.
        assert_eq!(chord_taps(&mut c, &[(true, 0), (false, 1500)]), vec!["Start", "Stop"]);
        // Just over a tap: Stop at once (the engine drops it as too short).
        assert_eq!(chord_taps(&mut c, &[(true, 5000), (false, 5000 + TAP_MS + 1)]), vec!["Start", "Stop"]);
        // Quick tap then a real hold: one recording, stopped on release, not locked.
        assert_eq!(chord_taps(&mut c, &[(true, 9000), (false, 9080), (true, 9200), (false, 12_000)]), vec!["Start", "Stop"]);
        assert!(c.is_idle());
        // Second press too late (timer slow): still one recording, a plain hold.
        assert_eq!(chord_taps(&mut c, &[(true, 20_000), (false, 20_050), (true, 20_500), (false, 20_560)]), vec!["Start"]);
        assert!(!c.is_locked());
        assert_eq!(c.deadline(), Some(20_500 + DOUBLE_TAP_MS));
        assert_eq!(c.tick(21_000), Action::Cancel);
    }

    #[test]
    fn hands_free_off_is_the_old_behaviour() {
        let mut c = Chord::default();
        assert_eq!(chord_taps(&mut c, &[(true, 0), (false, 80), (true, 200), (false, 280)]), vec!["Start", "Stop", "Start", "Stop"]);
        assert!(c.deadline().is_none() && !c.is_locked());
        // Switching it off while locked unlocks.
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, 0), (false, 80), (true, 200), (false, 280)]);
        assert!(c.is_locked());
        c.set_hands_free(false);
        assert!(!c.is_locked());
    }

    #[test]
    fn cancels_while_hands_free() {
        // Escape while locked: Cancel, swallowed.
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, 0), (false, 80), (true, 200), (false, 280)]);
        let v = c.key_at(VK_ESCAPE, true, 900);
        assert_eq!(v.action.0, Action::Cancel);
        assert!(v.swallow && c.is_idle());
        // Ctrl+Win+D while locked: the chord's release must not transcribe.
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, 0), (false, 80), (true, 200), (false, 280)]);
        c.key_at(VK_LCONTROL, true, 900);
        assert_eq!(c.key_at(VK_LWIN, true, 910).action.0, Action::None);
        assert_eq!(c.key_at(0x44, true, 920).action.0, Action::Cancel);
        assert_eq!(c.key_at(VK_LWIN, false, 950).action.0, Action::None);
        c.key_at(VK_LCONTROL, false, 960);
        assert!(c.is_idle());
        // A key typed between the two taps cancels the first tap's recording.
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, 0), (false, 80)]);
        assert_eq!(c.key_at(0x41, true, 120).action.0, Action::Cancel);
        assert!(c.deadline().is_none());
        // The engine stopped on its own (time cap): unlock, next tap starts afresh.
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, 0), (false, 80), (true, 200), (false, 280)]);
        c.unlock();
        assert_eq!(chord_taps(&mut c, &[(true, 400_000)]), vec!["Start"]);
    }

    #[test]
    fn single_key_hands_free() {
        let mut c = hands_free(Mode::Single(VK_CAPITAL));
        assert_eq!(c.key_at(VK_CAPITAL, true, 0).action.0, Action::Start);
        assert_eq!(c.key_at(VK_CAPITAL, true, 30).action.0, Action::None); // auto-repeat
        assert_eq!(c.key_at(VK_CAPITAL, false, 90).action.0, Action::None);
        assert_eq!(c.key_at(VK_CAPITAL, true, 200).action.0, Action::None);
        let v = c.key_at(VK_CAPITAL, false, 260);
        assert!(v.lock_on && v.swallow);
        assert!(c.is_locked());
        assert_eq!(c.key_at(VK_CAPITAL, true, 5000).action.0, Action::None);
        assert_eq!(c.key_at(VK_CAPITAL, false, 5100).action.0, Action::Stop);
        // Mode change keeps the setting.
        c.set_mode(Mode::Single(VK_RCONTROL));
        assert!(c.hands_free);
        c.reset();
        assert!(c.hands_free);
    }

    #[test]
    fn clock_wraps() {
        let mut c = hands_free(Mode::CtrlWin);
        let t0 = u32::MAX - 100;
        assert_eq!(chord_taps(&mut c, &[(true, t0), (false, t0.wrapping_add(80))]), vec!["Start"]);
        assert_eq!(chord_taps(&mut c, &[(true, t0.wrapping_add(200)), (false, t0.wrapping_add(280))]), vec!["Lock"]);
        let mut c = hands_free(Mode::CtrlWin);
        chord_taps(&mut c, &[(true, t0), (false, t0.wrapping_add(80))]);
        assert_eq!(c.tick(t0.wrapping_add(100)), Action::None);
        assert_eq!(c.tick(t0.wrapping_add(400)), Action::Cancel);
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

    fn combo(list: &[u32]) -> Chord {
        let mut c = Chord::default();
        c.set_mode(Mode::Combo(crate::config::Keys::new(list).unwrap()));
        c
    }

    #[test]
    fn custom_combo_holds_and_releases() {
        // Ctrl + Shift + Space: starts when all three are down, in any order.
        let mut c = combo(&[0x20, 0xA2, 0xA0]);
        assert_eq!(c.key(0xA0, true).action.0, Action::None);
        assert_eq!(c.key(0xA2, true).action.0, Action::None);
        let v = c.key(0x20, true);
        assert_eq!(v.action.0, Action::Start);
        assert!(v.swallow, "Space that completes the chord must not type a space");
        let v = c.key(0x20, true); // auto-repeat
        assert_eq!(v.action.0, Action::None);
        assert!(v.swallow);
        let v = c.key(0x20, false);
        assert_eq!(v.action.0, Action::Stop);
        assert!(v.swallow);
        assert_eq!(c.key(0xA2, false).action.0, Action::None);
        assert_eq!(c.key(0xA0, false).action.0, Action::None);
        assert!(c.is_idle());
        // Space on its own still types.
        let v = c.key(0x20, true);
        assert_eq!(v.action.0, Action::None);
        assert!(!v.swallow);
        c.key(0x20, false);
    }

    #[test]
    fn custom_combo_shortcut_does_not_start() {
        // Ctrl + Shift held, then S (Ctrl+Shift+S): a shortcut, then Space must not start.
        let mut c = combo(&[0xA2, 0xA0, 0x20]);
        c.key(0xA2, true);
        c.key(0xA0, true);
        assert_eq!(c.key(0x53, true).action.0, Action::None);
        c.key(0x53, false);
        let v = c.key(0x20, true);
        assert_eq!(v.action.0, Action::None);
        assert!(!v.swallow);
        c.key(0x20, false);
        c.key(0xA2, false);
        c.key(0xA0, false);
        // All let go: works again.
        c.key(0xA2, true);
        c.key(0xA0, true);
        assert_eq!(c.key(0x20, true).action.0, Action::Start);
        // A key pressed while recording cancels.
        assert_eq!(c.key(0x41, true).action.0, Action::Cancel);
    }

    #[test]
    fn custom_single_key_and_alt_mask() {
        let mut c = combo(&[0x77]); // F8
        let v = c.key(0x77, true);
        assert_eq!(v.action.0, Action::Start);
        assert!(v.swallow);
        let v = c.key(0x77, false);
        assert_eq!(v.action.0, Action::Stop);
        assert!(v.swallow);
        // Right Alt alone: its release is masked so the menu bar doesn't open.
        let mut c = combo(&[0xA5]);
        let v = c.key(0xA5, true);
        assert_eq!(v.action.0, Action::Start);
        assert!(!v.swallow);
        let v = c.key(0xA5, false);
        assert_eq!(v.action.0, Action::Stop);
        assert_eq!(v.mask_win_up, Some(0xA5));
    }

    #[test]
    fn custom_combo_hands_free() {
        let mut c = combo(&[0xA3, 0xA0]); // Right Ctrl + Left Shift
        c.set_hands_free(true);
        c.key_at(0xA3, true, 0);
        assert_eq!(c.key_at(0xA0, true, 10).action.0, Action::Start);
        c.key_at(0xA0, false, 80);
        c.key_at(0xA3, false, 90);
        c.key_at(0xA3, true, 200);
        c.key_at(0xA0, true, 210);
        let v = c.key_at(0xA0, false, 280);
        assert!(v.lock_on);
        c.key_at(0xA3, false, 290);
        assert!(c.is_locked());
        // Typing meanwhile is fine; the chord again stops.
        assert_eq!(c.key_at(0x41, true, 2000).action.0, Action::None);
        c.key_at(0x41, false, 2010);
        c.key_at(0xA3, true, 5000);
        c.key_at(0xA0, true, 5010);
        assert_eq!(c.key_at(0xA0, false, 5100).action.0, Action::Stop);
    }

    #[test]
    fn custom_keys_setting_and_rules() {
        use crate::config::Keys;
        let k = Keys::new(&[0x20, 0xA2]).unwrap();
        assert_eq!(k.list(), &[0xA2, 0x20]);
        assert_eq!(k.to_setting(), "custom:a2+20");
        assert_eq!(Keys::parse("custom:a2+20"), Some(k));
        assert_eq!(k.names().join(" + "), "Left Ctrl + Space");
        assert!(k.problem().is_none());
        assert!(Keys::new(&[0x41]).unwrap().problem().is_some(), "A alone");
        assert!(Keys::new(&[0xA0, 0x41]).unwrap().problem().is_some(), "Shift+A");
        assert!(Keys::new(&[0xA2, 0x1B]).unwrap().problem().is_some(), "Esc");
        assert!(Keys::new(&[0x77]).unwrap().problem().is_none(), "F8");
        assert!(Keys::new(&[0xA5]).unwrap().problem().is_none(), "Right Alt");
        assert!(Keys::new(&[0xA2, 0xA2]).is_none());
        assert!(Keys::new(&[1, 2, 3, 4, 5]).is_none());
    }
}
