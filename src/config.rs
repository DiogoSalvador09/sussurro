//! Where Sussurro keeps its files, and the settings it remembers.
//! The tray engine and the window are separate processes; they share these files.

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
}

impl TalkKey {
    pub fn label(self) -> &'static str {
        match self {
            TalkKey::CtrlWin => "Left Ctrl + Win",
            TalkKey::RightCtrl => "Right Ctrl",
            TalkKey::CapsLock => "Caps Lock",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnginePref {
    /// Graphics card when there is one, processor otherwise.
    Auto,
    CpuOnly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub language: Language,
    pub insert: InsertMode,
    pub talk_key: TalkKey,
    /// Microphone by name; None = the Windows default.
    pub mic: Option<String>,
    pub engine: EnginePref,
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
    /// The window's colours.
    pub theme: Theme,
    /// The window's language.
    pub ui_lang: UiLang,
    /// Experimental: beam search (5 candidate sentences) instead of greedy decoding.
    pub beam: bool,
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
            theme: Theme::System,
            ui_lang: UiLang::System,
            beam: false,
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
                ("mic", "") => s.mic = None,
                ("mic", name) => s.mic = Some(name.to_string()),
                ("engine", "auto") => s.engine = EnginePref::Auto,
                ("engine", "cpu") => s.engine = EnginePref::CpuOnly,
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
                ("theme", "system") => s.theme = Theme::System,
                ("theme", "light") => s.theme = Theme::Light,
                ("theme", "dark") => s.theme = Theme::Dark,
                ("ui_lang", "system") => s.ui_lang = UiLang::System,
                ("ui_lang", "en") => s.ui_lang = UiLang::English,
                ("ui_lang", "pt") => s.ui_lang = UiLang::Portuguese,
                ("beam", "on") => s.beam = true,
                ("beam", "off") => s.beam = false,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(settings_path(), self.to_ini());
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
            TalkKey::CtrlWin => "ctrl_win",
            TalkKey::RightCtrl => "right_ctrl",
            TalkKey::CapsLock => "caps_lock",
        };
        let engine = match self.engine {
            EnginePref::Auto => "auto",
            EnginePref::CpuOnly => "cpu",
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
        format!("language={lang}\ninsert={insert}\ntalk_key={key}\nmic={mic}\nengine={engine}\nhistory={history}\nwelcomed={welcomed}\nlearn={learn}\nhands_free={hands_free}\ntip_fix={tip_fix}\nstream={stream}\nsounds={sounds}\nmute_audio={mute_audio}\nsmart_text={smart_text}\ntheme={theme}\nui_lang={ui_lang}\nbeam={beam}\npill_idle={pill_idle}\n", beam = if self.beam { "on" } else { "off" }, pill_idle = if self.pill_idle { "on" } else { "off" })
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
        if mine.theme != base.theme {
            out.theme = mine.theme;
        }
        if mine.ui_lang != base.ui_lang {
            out.ui_lang = mine.ui_lang;
        }
        if mine.beam != base.beam {
            out.beam = mine.beam;
        }
        out
    }
}

/// Tells a running engine to re-read settings and words. Returns false when none is running.
pub fn notify_engine() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, RegisterWindowMessageW};
    let class: Vec<u16> = ENGINE_CLASS.encode_utf16().chain(Some(0)).collect();
    let msg: Vec<u16> = RELOAD_MESSAGE.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if hwnd.is_null() {
            return false;
        }
        let id = RegisterWindowMessageW(msg.as_ptr());
        PostMessageW(hwnd, id, 0, 0);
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