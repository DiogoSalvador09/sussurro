//! Push-to-talk chord: hold Left Ctrl + Win. Pure state machine, fed by the
//! low-level keyboard hook (and by the self-test with scripted keys).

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
}
