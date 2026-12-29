//! Where Sussurro keeps its files, and the settings it remembers.
//! The tray engine and the window are separate processes; they share these files.

use crate::style::{Kind, Style};
use std::path::PathBuf;

/// The speech model. Same Whisper large-v3-turbo in every case; the compressed
/// versions use less graphics memory. SUSSURRO_MODEL=f16|q8_0|q5_0 overrides (for benchmarks).
pub const DEFAULT_MODEL: &str = "q8_0";

/// (name, file, size in bytes of the published file)
const MODELS: [(&str, &str, u64); 3] = [
    ("f16", "ggml-large-v3-turbo.bin", 1_624_555_275),
    ("q8_0", "ggml-large-v3-turbo-q8_0.bin", 874_188_075),
    ("q5_0", "ggml-large-v3-turbo-q5_0.bin", 574_041_195),
];

fn model_entry() -> (&'static str, &'static str, u64) {
    let want = std::env::var("SUSSURRO_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
    MODELS.iter().copied().find(|m| m.0 == want).unwrap_or(MODELS[1])
}

pub fn model_file() -> &'static str {
    model_entry().1
}

pub fn model_url() -> String {
    format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}", model_file())
}

/// Anything far smaller than the published file is a broken download.
pub fn model_min_bytes() -> u64 {
    model_entry().2 * 95 / 100
}

/// Registered window message the window sends the engine after changing settings or words.
pub const RELOAD_MESSAGE: &str = "Sussurro.Reload";
/// Class name of the engine's hidden window (the window finds the engine with it).
pub const ENGINE_CLASS: &str = "sussurro_main";
/// Title of the main window (the engine finds an open window with it).
pub const WINDOW_TITLE: &str = "Sussurro";

pub fn data_dir() -> PathBuf {
    // Screenshots and tests point this at a scratch folder so your real files are untouched.
    if let Some(d) = std::env::var_os("SUSSURRO_DATA") {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    base.join("sussurro")
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn model_path() -> PathBuf {
    models_dir().join(model_file())
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.jsonl")
}

pub fn words_path() -> PathBuf {
    data_dir().join("words.json")
}

/// One line the engine rewrites whenever its state changes, read by the window.
pub fn status_path() -> PathBuf {
    data_dir().join("status.txt")
}

pub fn model_ready() -> bool {
    std::fs::metadata(model_path())
        .map(|m| m.len() >= model_min_bytes())
        .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    /// Detect, but only ever choose between English and Portuguese.
    Auto,
    English,
    Portuguese,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InsertMode {
    /// Clipboard + Ctrl+V, then the previous clipboard is put back.
    Paste,
    /// Send the text as typed characters.
    Type,
}

/// What you hold to talk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TalkKey {
    CtrlWin,
    RightCtrl,
    CapsLock,
    /// Any keys you picked, held together.
    Custom(Keys),
}

impl TalkKey {
    pub fn label(self) -> String {
        match self {
            TalkKey::CtrlWin => "Left Ctrl + Win".into(),
            TalkKey::RightCtrl => "Right Ctrl".into(),
            TalkKey::CapsLock => "Caps Lock".into(),
            TalkKey::Custom(k) => k.names().join(" + "),
        }
    }
}

/// A custom talk key: up to four keys (Windows virtual-key codes, left and
/// right Ctrl/Shift/Alt told apart) that are held together.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Keys {
    vks: [u8; Keys::MAX],
    n: u8,
}

impl Keys {
    pub const MAX: usize = 4;

    /// The keys in a fixed order (Ctrl, Win, Alt, Shift, then the rest);
    /// None when empty, too many, or a key is repeated.
    pub fn new(list: &[u32]) -> Option<Keys> {
        if list.is_empty() || list.len() > Keys::MAX {
            return None;
        }
        let mut v: Vec<u8> = Vec::with_capacity(list.len());
        for &vk in list {
            if vk == 0 || vk > 0xFE || v.contains(&(vk as u8)) {
                return None;
            }
            v.push(vk as u8);
        }
        v.sort_by_key(|&vk| (key_rank(vk as u32), vk));
        let mut vks = [0u8; Keys::MAX];
        vks[..v.len()].copy_from_slice(&v);
        Some(Keys { vks, n: v.len() as u8 })
    }

    pub fn list(&self) -> &[u8] {
        &self.vks[..self.n as usize]
    }

    pub fn len(&self) -> usize {
        self.n as usize
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    pub fn contains(&self, vk: u32) -> bool {
        self.list().iter().any(|&k| k as u32 == vk)
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.list().iter().map(|&vk| key_name(vk as u32)).collect()
    }

    /// settings.ini form: `custom:a2+20`.
    pub fn to_setting(&self) -> String {
        let hex: Vec<String> = self.list().iter().map(|vk| format!("{vk:02x}")).collect();
        format!("custom:{}", hex.join("+"))
    }

    pub fn parse(s: &str) -> Option<Keys> {
        let rest = s.strip_prefix("custom:")?;
        let mut list = Vec::new();
        for part in rest.split('+') {
            list.push(u32::from_str_radix(part.trim(), 16).ok()?);
        }
        Keys::new(&list)
    }

    /// Why these keys can't be the talk key, or None if they can.
    pub fn problem(&self) -> Option<&'static str> {
        let l = self.list();
        if l.iter().any(|&vk| vk as u32 == 0x1B) {
            return Some("Escape cancels a dictation, so it can't be part of the talk key.");
        }
        // A key that types (a letter, Space, Enter...) needs Ctrl, Alt or Win with it,
        // or you could never type it again. Shift alone isn't enough (Shift+A is "A").
        let types = l.iter().any(|&vk| is_typing_key(vk as u32));
        let strong = l.iter().any(|&vk| matches!(vk, 0x11 | 0x12 | 0x5B | 0x5C | 0xA2..=0xA5));
        if types && !strong {
            return Some("Add Ctrl, Alt or Win to that key, or pick an F-key, so you can still type it.");
        }
        None
    }
}

/// Keys that type something or move the cursor when pressed on their own.
fn is_typing_key(vk: u32) -> bool {
    matches!(vk, 0x08 | 0x09 | 0x0D | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

/// Shift, Ctrl, Alt and Win (either side). Caps Lock is not one: it toggles.
pub fn is_modifier_key(vk: u32) -> bool {
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn key_rank(vk: u32) -> u8 {
    match vk {
        0x11 | 0xA2 | 0xA3 => 0,
        0x5B | 0x5C => 1,
        0x12 | 0xA4 | 0xA5 => 2,
        0x10 | 0xA0 | 0xA1 => 3,
        _ => 4,
    }
}

/// A key's name as it is written on the keyboard.
pub fn key_name(vk: u32) -> &'static str {
    let fixed = match vk {
        0xA0 => "Left Shift",
        0xA1 => "Right Shift",
        0x10 => "Shift",
        0xA2 => "Left Ctrl",
        0xA3 => "Right Ctrl",
        0x11 => "Ctrl",
        0xA4 => "Left Alt",
        0xA5 => "Right Alt",
        0x12 => "Alt",
        0x5B => "Win",
        0x5C => "Right Win",
        0x14 => "Caps Lock",
        0x20 => "Space",
        0x09 => "Tab",
        0x0D => "Enter",
        0x08 => "Backspace",
        0x1B => "Esc",
        0x2D => "Insert",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x13 => "Pause",
        0x91 => "Scroll Lock",
        0x90 => "Num Lock",
        0x2C => "Print Screen",
        0x5D => "Menu",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed;
    }
    // Everything else: built once and kept (there are only 255 keys).
    static NAMES: std::sync::Mutex<[Option<&'static str>; 256]> = std::sync::Mutex::new([None; 256]);
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let slot = &mut names[(vk & 0xFF) as usize];
    if let Some(n) = slot {
        return n;
    }
    let name = match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        _ => windows_key_name(vk).unwrap_or_else(|| format!("Key {vk:02X}")),
    };
    let leaked: &'static str = Box::leak(name.into_boxed_str());
    *slot = Some(leaked);
    leaked
}

/// The name Windows gives the key on this keyboard layout (punctuation keys).
fn windows_key_name(vk: u32) -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC};
    unsafe {
        let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        if sc == 0 {
            return None;
        }
        let mut buf = [0u16; 64];
        let n = GetKeyNameTextW((sc << 16) as i32, buf.as_mut_ptr(), buf.len() as i32);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize])).filter(|s| !s.trim().is_empty())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnginePref {
    /// Graphics card when there is one, processor otherwise.
    Auto,
    CpuOnly,
}

/// Which speech model writes your words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpeechModel {
    /// Whisper large-v3-turbo: the most accurate.
    Whisper,
    /// Experimental: small and quick on any processor, with more mistakes.
    Tiny,
}

impl SpeechModel {
    /// Its files are on this PC.
    pub fn ready(self) -> bool {
        match self {
            SpeechModel::Whisper => model_ready(),
            SpeechModel::Tiny => crate::tiny::ready(),
        }
    }
}

/// What the engine loads: the model, and what it runs on (Whisper only).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EngineChoice {
    pub model: SpeechModel,
    pub pref: EnginePref,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub language: Language,
    pub insert: InsertMode,
    pub talk_key: TalkKey,
    /// Microphone by name; None = the Windows default.
    pub mic: Option<String>,
    pub engine: EnginePref,
    pub model: SpeechModel,
    pub keep_history: bool,
    /// The first-run screens in the window were finished or skipped.
    pub welcomed: bool,
    /// After a dictation, read the text box back to learn words you correct.
    pub learn_words: bool,
    /// Double-tap the talk key to keep recording without holding it.
    pub hands_free: bool,
    /// The History tip "click any word to fix how it's spelled" was dismissed.
    pub tip_fix_seen: bool,
    /// Write while I talk: long dictations are written in pieces while recording.
    pub stream: bool,
    /// A soft tick when listening starts and stops.
    pub sounds: bool,
    /// Mute other apps' sound while you talk (only ones playing), put back after.
    pub mute_audio: bool,
    /// Keep the small round logo on screen when not dictating.
    pub pill_idle: bool,
    /// Fit the text to where the cursor is: spacing, a lowercase start
    /// mid-sentence, no closing full stop when the sentence carries on.
    pub smart_text: bool,
    /// Leave out "um", "uh", "hum" and filler "like", "you know", "tipo".
    pub fillers: bool,
    /// How to write in chats, work chat, email and everything else.
    pub style_chat: Style,
    pub style_work: Style,
    pub style_email: Style,
    pub style_other: Style,
    /// Free the model's memory after a while without dictating; it loads again
    /// the moment you press the talk key.
    pub free_idle: bool,
    /// The window's colours.
    pub theme: Theme,
    /// The window's language.
    pub ui_lang: UiLang,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// Follow Windows' light or dark setting.
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    /// Portuguese when Windows is in Portuguese, English otherwise.
    System,
    English,
    Portuguese,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: Language::Auto,
            insert: InsertMode::Paste,
            talk_key: TalkKey::CtrlWin,
            mic: None,
            engine: EnginePref::Auto,
            model: SpeechModel::Whisper,
            keep_history: true,
            welcomed: false,
            learn_words: true,
            hands_free: true,
            tip_fix_seen: false,
            stream: true,
            sounds: false,
            mute_audio: true,
            pill_idle: false,
            smart_text: true,
            fillers: true,
            style_chat: Style::Casual,
            style_work: Style::Formal,
            style_email: Style::Formal,
            style_other: Style::Formal,
            free_idle: true,
            theme: Theme::System,
            ui_lang: UiLang::System,
        }
    }
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.ini")
}

/// When settings.ini last changed, so the window notices changes made from the tray.
pub fn settings_modified() -> Option<std::time::SystemTime> {
    std::fs::metadata(settings_path()).and_then(|m| m.modified()).ok()
}

impl Settings {
    pub fn engine_choice(&self) -> EngineChoice {
        EngineChoice { model: self.model, pref: self.engine }
    }

    pub fn load() -> Settings {
        Settings::parse(&std::fs::read_to_string(settings_path()).unwrap_or_default())
    }

    /// Reads settings.ini's text; unknown or missing lines keep their defaults.
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match (k.trim(), v.trim()) {
                ("language", "auto") => s.language = Language::Auto,
                ("language", "en") => s.language = Language::English,
                ("language", "pt") => s.language = Language::Portuguese,
                ("insert", "paste") => s.insert = InsertMode::Paste,
                ("insert", "type") => s.insert = InsertMode::Type,
                ("talk_key", "ctrl_win") => s.talk_key = TalkKey::CtrlWin,
                ("talk_key", "right_ctrl") => s.talk_key = TalkKey::RightCtrl,
                ("talk_key", "caps_lock") => s.talk_key = TalkKey::CapsLock,
                ("talk_key", v) if v.starts_with("custom:") => {
                    if let Some(k) = Keys::parse(v).filter(|k| k.problem().is_none()) {
                        s.talk_key = TalkKey::Custom(k);
                    }
                }
                ("mic", "") => s.mic = None,
                ("mic", name) => s.mic = Some(name.to_string()),
                ("engine", "auto") => s.engine = EnginePref::Auto,
                ("engine", "cpu") => s.engine = EnginePref::CpuOnly,
                ("model", "whisper") => s.model = SpeechModel::Whisper,
                ("model", "tinyasr") => s.model = SpeechModel::Tiny,
                ("history", "on") => s.keep_history = true,
                ("history", "off") => s.keep_history = false,
                ("welcomed", "yes") => s.welcomed = true,
                ("welcomed", "no") => s.welcomed = false,
                ("learn", "on") => s.learn_words = true,
                ("learn", "off") => s.learn_words = false,
                ("hands_free", "yes") => s.hands_free = true,
                ("hands_free", "no") => s.hands_free = false,
                ("tip_fix", "seen") => s.tip_fix_seen = true,
                ("tip_fix", "new") => s.tip_fix_seen = false,
                ("stream", "on") => s.stream = true,
                ("stream", "off") => s.stream = false,
                ("sounds", "on") => s.sounds = true,
                ("sounds", "off") => s.sounds = false,
                ("mute_audio", "on") => s.mute_audio = true,
                ("mute_audio", "off") => s.mute_audio = false,
                ("pill_idle", "on") => s.pill_idle = true,
                ("pill_idle", "off") => s.pill_idle = false,
                ("smart_text", "on") => s.smart_text = true,
                ("smart_text", "off") => s.smart_text = false,
                ("fillers", "on") => s.fillers = true,
                ("fillers", "off") => s.fillers = false,
                ("style_chat", v) => s.style_chat = Style::from_key(v).unwrap_or(s.style_chat),
                ("style_work", v) => s.style_work = Style::from_key(v).unwrap_or(s.style_work),
                ("style_email", v) => s.style_email = Style::from_key(v).unwrap_or(s.style_email),
                ("style_other", v) => s.style_other = Style::from_key(v).unwrap_or(s.style_other),
                ("free_idle", "on") => s.free_idle = true,
                ("free_idle", "off") => s.free_idle = false,
                ("theme", "system") => s.theme = Theme::System,
                ("theme", "light") => s.theme = Theme::Light,
                ("theme", "dark") => s.theme = Theme::Dark,
                ("ui_lang", "system") => s.ui_lang = UiLang::System,
                ("ui_lang", "en") => s.ui_lang = UiLang::English,
                ("ui_lang", "pt") => s.ui_lang = UiLang::Portuguese,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        // Atomic, so the engine and the window never read half a file.
        let ini = self.to_ini();
        if crate::update::write_atomic(&settings_path(), ini.as_bytes()).is_err() {
            let _ = std::fs::write(settings_path(), ini);
        }
    }

    pub fn style_for(&self, kind: Kind) -> Style {
        match kind {
            Kind::Chat => self.style_chat,
            Kind::Work => self.style_work,
            Kind::Email => self.style_email,
            Kind::Other => self.style_other,
        }
    }

    fn to_ini(&self) -> String {
        let lang = match self.language {
            Language::Auto => "auto",
            Language::English => "en",
            Language::Portuguese => "pt",
        };
        let insert = match self.insert {
            InsertMode::Paste => "paste",
            InsertMode::Type => "type",
        };
        let key = match self.talk_key {
            TalkKey::CtrlWin => "ctrl_win".to_string(),
            TalkKey::RightCtrl => "right_ctrl".to_string(),
            TalkKey::CapsLock => "caps_lock".to_string(),
            TalkKey::Custom(k) => k.to_setting(),
        };
        let engine = match self.engine {
            EnginePref::Auto => "auto",
            EnginePref::CpuOnly => "cpu",
        };
        let model = match self.model {
            SpeechModel::Whisper => "whisper",
            SpeechModel::Tiny => "tinyasr",
        };
        let mic = self.mic.clone().unwrap_or_default().replace(['\r', '\n'], " ");
        let history = if self.keep_history { "on" } else { "off" };
        let welcomed = if self.welcomed { "yes" } else { "no" };
        let learn = if self.learn_words { "on" } else { "off" };
        let hands_free = if self.hands_free { "yes" } else { "no" };
        let tip_fix = if self.tip_fix_seen { "seen" } else { "new" };
        let stream = if self.stream { "on" } else { "off" };
        let sounds = if self.sounds { "on" } else { "off" };
        let mute_audio = if self.mute_audio { "on" } else { "off" };
        let smart_text = if self.smart_text { "on" } else { "off" };
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let ui_lang = match self.ui_lang {
            UiLang::System => "system",
            UiLang::English => "en",
            UiLang::Portuguese => "pt",
        };
        format!("language={lang}\ninsert={insert}\ntalk_key={key}\nmic={mic}\nengine={engine}\nmodel={model}\nhistory={history}\nwelcomed={welcomed}\nlearn={learn}\nhands_free={hands_free}\ntip_fix={tip_fix}\nstream={stream}\nsounds={sounds}\nmute_audio={mute_audio}\nsmart_text={smart_text}\ntheme={theme}\nui_lang={ui_lang}\npill_idle={pill_idle}\nfillers={fillers}\nfree_idle={free_idle}\nstyle_chat={}\nstyle_work={}\nstyle_email={}\nstyle_other={}\n", self.style_chat.key(), self.style_work.key(), self.style_email.key(), self.style_other.key(), pill_idle = if self.pill_idle { "on" } else { "off" }, fillers = if self.fillers { "on" } else { "off" }, free_idle = if self.free_idle { "on" } else { "off" })
    }

    /// `disk` with only the fields that differ between `base` (what this copy
    /// last loaded) and `mine` (what it holds now) taken from `mine`. Saving
    /// the result keeps changes another process made to the other fields.
    pub fn merged(base: &Settings, mine: &Settings, disk: Settings) -> Settings {
        let mut out = disk;
        if mine.language != base.language {
            out.language = mine.language;
        }
        if mine.insert != base.insert {
            out.insert = mine.insert;
        }
        if mine.talk_key != base.talk_key {
            out.talk_key = mine.talk_key;
        }
        if mine.mic != base.mic {
            out.mic = mine.mic.clone();
        }
        if mine.engine != base.engine {
            out.engine = mine.engine;
        }
        if mine.model != base.model {
            out.model = mine.model;
        }
        if mine.keep_history != base.keep_history {
            out.keep_history = mine.keep_history;
        }
        if mine.welcomed != base.welcomed {
            out.welcomed = mine.welcomed;
        }
        if mine.learn_words != base.learn_words {
            out.learn_words = mine.learn_words;
        }
        if mine.hands_free != base.hands_free {
            out.hands_free = mine.hands_free;
        }
        if mine.tip_fix_seen != base.tip_fix_seen {
            out.tip_fix_seen = mine.tip_fix_seen;
        }
        if mine.stream != base.stream {
            out.stream = mine.stream;
        }
        if mine.sounds != base.sounds {
            out.sounds = mine.sounds;
        }
        if mine.pill_idle != base.pill_idle {
            out.pill_idle = mine.pill_idle;
        }
        if mine.mute_audio != base.mute_audio {
            out.mute_audio = mine.mute_audio;
        }
        if mine.smart_text != base.smart_text {
            out.smart_text = mine.smart_text;
        }
        if mine.fillers != base.fillers {
            out.fillers = mine.fillers;
        }
        if mine.style_chat != base.style_chat {
            out.style_chat = mine.style_chat;
        }
        if mine.style_work != base.style_work {
            out.style_work = mine.style_work;
        }
        if mine.style_email != base.style_email {
            out.style_email = mine.style_email;
        }
        if mine.style_other != base.style_other {
            out.style_other = mine.style_other;
        }
        if mine.free_idle != base.free_idle {
            out.free_idle = mine.free_idle;
        }
        if mine.theme != base.theme {
            out.theme = mine.theme;
        }
        if mine.ui_lang != base.ui_lang {
            out.ui_lang = mine.ui_lang;
        }
        out
    }
}

/// What the reload message says in WPARAM.
pub const RELOAD_SETTINGS: usize = 0;
/// The window opened: have the model in memory.
pub const WINDOW_OPENED: usize = 1;
/// The window closed: the model can leave memory now.
pub const WINDOW_CLOSED: usize = 2;

/// Tells a running engine to re-read settings and words. Returns false when none is running.
pub fn notify_engine() -> bool {
    tell_engine(RELOAD_SETTINGS)
}

/// Sends a running engine one of the messages above. Returns false when none is running.
pub fn tell_engine(what: usize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, RegisterWindowMessageW};
    let class: Vec<u16> = ENGINE_CLASS.encode_utf16().chain(Some(0)).collect();
    let msg: Vec<u16> = RELOAD_MESSAGE.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if hwnd.is_null() {
            return false;
        }
        let id = RegisterWindowMessageW(msg.as_ptr());
        PostMessageW(hwnd, id, what, 0);
    }
    true
}

// ------------------------------------------------------- start with Windows --

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "Sussurro";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Where Task Manager's Startup tab and Settings > Apps > Startup record that you
/// switched an entry off. Each value is 12 bytes: a flag, then the FILETIME of the
/// change. Observed flags: 0x02 (and 0x06) = enabled, 0x03 (and 0x07) = disabled,
/// i.e. an odd first byte means off. No value means enabled.
const APPROVED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

/// True when the Run entry exists and Windows hasn't been told to skip it.
pub fn autostart_enabled() -> bool {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut size: u32 = 0;
        let listed = RegGetValueW(HKEY_CURRENT_USER, w(RUN_KEY).as_ptr(), w(RUN_VALUE).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) == 0;
        if !listed {
            return false;
        }
        let mut data = [0u8; 32];
        let mut size = data.len() as u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, w(APPROVED_KEY).as_ptr(), w(RUN_VALUE).as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), data.as_mut_ptr() as *mut _, &mut size);
        r != 0 || size == 0 || approved_flag_on(data[0])
    }
}

/// The first byte of a StartupApproved value: odd = switched off.
fn approved_flag_on(b: u8) -> bool {
    b & 1 == 0
}

/// Forgets a "switched off" mark so turning it on here really turns it on.
fn clear_startup_approved() {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w(APPROVED_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key) == 0 {
            RegDeleteValueW(key, w(RUN_VALUE).as_ptr());
            RegCloseKey(key);
        }
    }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w(RUN_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key) != 0 {
            return Err("Couldn't open the Windows startup list".into());
        }
        let r = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --tray", exe.display());
            let data = w(&cmd);
            RegSetValueExW(key, w(RUN_VALUE).as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32)
        } else {
            let r = RegDeleteValueW(key, w(RUN_VALUE).as_ptr());
            if r == 2 { 0 } else { r } // already absent is fine
        };
        RegCloseKey(key);
        if r == 0 && on {
            clear_startup_approved();
        }
        if r == 0 { Ok(()) } else { Err(format!("Windows refused the change (code {r})")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_other_fields() {
        let base = Settings::default();
        let mut mine = base.clone();
        mine.language = Language::Portuguese;
        let mut disk = base.clone();
        disk.talk_key = TalkKey::CapsLock; // changed from the tray meanwhile
        let out = Settings::merged(&base, &mine, disk);
        assert_eq!(out.language, Language::Portuguese);
        assert_eq!(out.talk_key, TalkKey::CapsLock);
    }

    #[test]
    fn merge_keeps_welcomed() {
        let base = Settings::default();
        let mut mine = base.clone();
        mine.welcomed = true;
        let mut disk = base.clone();
        disk.language = Language::English; // the tray changed the language meanwhile
        let out = Settings::merged(&base, &mine, disk);
        assert!(out.welcomed);
        assert_eq!(out.language, Language::English);
    }

    #[test]
    fn learn_setting_round_trip_and_merge() {
        assert!(Settings::default().learn_words);
        let base = Settings::default();
        let mut mine = base.clone();
        mine.learn_words = false;
        let mut disk = base.clone();
        disk.keep_history = false; // changed elsewhere meanwhile
        let out = Settings::merged(&base, &mine, disk);
        assert!(!out.learn_words);
        assert!(!out.keep_history);
    }

    #[test]
    fn fix_tip_round_trip_and_merge() {
        // Files from before 1.2.1 have no tip_fix line: the tip shows.
        assert!(!Settings::parse("language=en\nhands_free=no\n").tip_fix_seen);
        let mut seen = Settings::default();
        seen.tip_fix_seen = true;
        assert_eq!(Settings::parse(&seen.to_ini()), seen);
        assert_eq!(Settings::parse(&Settings::default().to_ini()), Settings::default());
        // Dismissing the tip here keeps a change the tray made meanwhile.
        let base = Settings::default();
        let mut disk = base.clone();
        disk.hands_free = false;
        let out = Settings::merged(&base, &seen, disk);
        assert!(out.tip_fix_seen);
        assert!(!out.hands_free);
    }

    #[test]
    fn stream_and_sounds_round_trip_and_merge() {
        // Files from before 1.3.0 have neither line: the defaults apply.
        let old = Settings::parse("language=en\nhands_free=no\ntip_fix=seen\n");
        assert!(old.stream);
        assert!(!old.sounds);
        let mut mine = Settings::default();
        mine.stream = false;
        mine.sounds = true;
        assert_eq!(Settings::parse(&mine.to_ini()), mine);
        // Switching them here keeps a change the tray made meanwhile, and the other way round.
        let base = Settings::default();
        let mut disk = base.clone();
        disk.language = Language::Portuguese;
        let out = Settings::merged(&base, &mine, disk);
        assert!(!out.stream && out.sounds);
        assert_eq!(out.language, Language::Portuguese);
        let mut disk = mine.clone();
        disk.sounds = false;
        let out = Settings::merged(&mine, &mine, disk);
        assert!(!out.sounds);
    }

    #[test]
    fn approved_flags() {
        assert!(approved_flag_on(0x02));
        assert!(approved_flag_on(0x06));
        assert!(!approved_flag_on(0x03));
        assert!(!approved_flag_on(0x07));
    }

    #[test]
    fn fillers_and_free_idle_round_trip_and_merge() {
        let d = Settings::parse("");
        assert!(d.fillers && d.free_idle);
        let mut mine = d.clone();
        mine.fillers = false;
        let back = Settings::parse(&mine.to_ini());
        assert!(!back.fillers && back.free_idle);
        let mut disk = d.clone();
        disk.free_idle = false;
        let out = Settings::merged(&d, &mine, disk);
        assert!(!out.fillers && !out.free_idle);
    }

    #[test]
    fn speech_model_round_trip_and_merge() {
        // Files from before the choice existed, and unknown values, mean Whisper.
        let d = Settings::parse("engine=cpu\nmodel=other\n");
        assert_eq!(d.model, SpeechModel::Whisper);
        let mut mine = d.clone();
        mine.model = SpeechModel::Tiny;
        assert_eq!(Settings::parse(&mine.to_ini()).model, SpeechModel::Tiny);
        assert_eq!(Settings::merged(&d, &mine, d.clone()).model, SpeechModel::Tiny);
        assert_eq!(Settings::merged(&d, &d, mine.clone()).model, SpeechModel::Tiny);
    }

    #[test]
    fn styles_round_trip_and_merge() {
        // Files from before 1.9.0 have no style lines; a bad one keeps the default.
        let d = Settings::parse("fillers=on\nstyle_other=loud\n");
        assert_eq!((d.style_chat, d.style_work, d.style_email, d.style_other), (Style::Casual, Style::Formal, Style::Formal, Style::Formal));
        let mut mine = d.clone();
        mine.style_chat = Style::VeryCasual;
        mine.style_other = Style::Casual;
        assert_eq!(Settings::parse(&mine.to_ini()), mine);
        let mut disk = d.clone();
        disk.style_email = Style::Casual;
        let out = Settings::merged(&d, &mine, disk);
        assert_eq!((out.style_chat, out.style_work, out.style_email, out.style_other), (Style::VeryCasual, Style::Formal, Style::Casual, Style::Casual));
        assert_eq!(out.style_for(Kind::Chat), Style::VeryCasual);
    }

    #[test]
    fn new_14_settings_round_trip_and_merge() {
        let d = Settings::default();
        assert!(d.mute_audio && d.smart_text && d.theme == Theme::System && d.ui_lang == UiLang::System);
        let mut mine = d.clone();
        mine.mute_audio = false;
        mine.theme = Theme::Dark;
        mine.ui_lang = UiLang::Portuguese;
        let back = Settings::parse(&mine.to_ini());
        assert!(!back.mute_audio && back.smart_text && back.theme == Theme::Dark && back.ui_lang == UiLang::Portuguese);
        let mut disk = d.clone();
        disk.smart_text = false;
        let out = Settings::merged(&d, &mine, disk);
        assert!(!out.mute_audio && !out.smart_text && out.theme == Theme::Dark && out.ui_lang == UiLang::Portuguese);
    }
}