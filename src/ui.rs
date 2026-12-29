//! The Sussurro window: Home, History, Dictionary, Snippets, Style, Settings.
//! Runs as its own process (`sussurro --window`); the engine keeps dictating
//! whether it's open or not. Both share the files in %LOCALAPPDATA%\sussurro.

use crate::style::{Kind, Style};
use crate::audio::BackgroundMeter;
use crate::config::{self, EnginePref, InsertMode, Language, Settings, SpeechModel, TalkKey, Theme, UiLang};
use crate::fix;
use crate::history::{self, Entry, Stats};
use crate::i18n::{self, t};
use crate::tf;
use crate::update::{self, Available};
use crate::words::{Snippet, Word, Words};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin, RichText,
    Sense, Stroke, TextEdit, pos2, vec2,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ look ----

#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    rail: Color32,
    /// Raised surfaces: cards, the settings groups.
    card: Color32,
    ink: Color32,
    muted: Color32,
    /// The quietest text (times, version). Still at least 4.5:1 on bg, card and rail.
    faint: Color32,
    /// Quiet non-text marks: disabled fills, hover outlines.
    subtle: Color32,
    line: Color32,
    hover: Color32,
    /// The pill: same object that appears above the taskbar while you talk.
    pill: Color32,
    pill_ink: Color32,
    live: Color32,
}

const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xF5, 0xF5, 0xF4),
    rail: Color32::from_rgb(0xEC, 0xEC, 0xEB),
    card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    ink: Color32::from_rgb(0x11, 0x11, 0x11),
    // On the rail (#ECECEB, the darkest light surface): muted 5.4:1, faint 4.5:1.
    muted: Color32::from_rgb(0x5F, 0x5F, 0x5C),
    faint: Color32::from_rgb(0x6B, 0x6B, 0x6B),
    subtle: Color32::from_rgb(0xA6, 0xA6, 0xA6),
    line: Color32::from_rgb(0xE4, 0xE4, 0xE2),
    hover: Color32::from_rgb(0xE6, 0xE6, 0xE5),
    pill: Color32::from_rgb(0x11, 0x11, 0x11),
    pill_ink: Color32::from_rgb(0xF5, 0xF5, 0xF5),
    live: Color32::from_rgb(0xE5, 0x48, 0x4D),
};

const DARK: Palette = Palette {
    bg: Color32::from_rgb(0x12, 0x12, 0x12),
    rail: Color32::from_rgb(0x0B, 0x0B, 0x0B),
    card: Color32::from_rgb(0x1A, 0x1A, 0x1A),
    ink: Color32::from_rgb(0xEC, 0xEC, 0xEC),
    // On the card (#1A1A1A, the lightest dark surface): muted 7.0:1, faint 4.7:1.
    muted: Color32::from_rgb(0xA3, 0xA3, 0xA3),
    faint: Color32::from_rgb(0x84, 0x84, 0x84),
    subtle: Color32::from_rgb(0x55, 0x55, 0x55),
    line: Color32::from_rgb(0x27, 0x27, 0x27),
    hover: Color32::from_rgb(0x22, 0x22, 0x22),
    pill: Color32::from_rgb(0xEC, 0xEC, 0xEC),
    pill_ink: Color32::from_rgb(0x11, 0x11, 0x11),
    live: Color32::from_rgb(0xE5, 0x48, 0x4D),
};

/// Dark or light for the theme setting: SUSSURRO_THEME=dark|light (screenshots)
/// wins, then the setting, then Windows' own app theme.
fn wants_dark(theme: Theme) -> bool {
    match std::env::var("SUSSURRO_THEME").as_deref() {
        Ok("dark") => return true,
        Ok("light") => return false,
        _ => {}
    }
    match theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => !windows_uses_light_theme(),
    }
}

fn windows_uses_light_theme() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize".encode_utf16().chain(Some(0)).collect();
    let val: Vec<u16> = "AppsUseLightTheme".encode_utf16().chain(Some(0)).collect();
    let mut data: u32 = 1;
    let mut size: u32 = 4;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size);
    }
    data != 0
}

const SEMI: &str = "semi";
const BOLD: &str = "bold";

/// The selected sidebar row: a neutral grey that reads on Mica and on the solid rail.
const SELECTED: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 36);
/// The window's close button when hovered (the Windows 11 red).
const CLOSE_RED: Color32 = Color32::from_rgb(0xC4, 0x2B, 0x1C);
/// Width of the sidebar and height of the strip with the window buttons.
const RAIL_W: f32 = 220.0;
const CAPTION_H: f32 = 40.0;
/// How long the small movements take (page change, hover, numbers).
const MOTION: f32 = 0.18;

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new("C:\\Windows\\Fonts");
    if let (Ok(regular), Ok(semi)) = (std::fs::read(dir.join("segoeui.ttf")), std::fs::read(dir.join("seguisb.ttf"))) {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(regular)));
        fonts.font_data.insert("segoe-semi".into(), Arc::new(FontData::from_owned(semi)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
        let base = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        let mut semi_stack = vec!["segoe-semi".to_string()];
        semi_stack.extend(base);
        fonts.families.insert(FontFamily::Name(SEMI.into()), semi_stack.clone());
        // Page titles: Segoe UI Bold, or semibold when it's missing.
        let mut bold_stack = semi_stack;
        if let Ok(b) = std::fs::read(dir.join("segoeuib.ttf")) {
            fonts.font_data.insert("segoe-bold".into(), Arc::new(FontData::from_owned(b)));
            bold_stack.insert(0, "segoe-bold".into());
        }
        fonts.families.insert(FontFamily::Name(BOLD.into()), bold_stack);
    } else {
        let p = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        fonts.families.insert(FontFamily::Name(SEMI.into()), p.clone());
        fonts.families.insert(FontFamily::Name(BOLD.into()), p);
    }
    ctx.set_fonts(fonts);
}

fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMI.into()))
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

fn style(ctx: &egui::Context, p: &Palette, dark: bool) {
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    ctx.style_mut_of(theme, |s| {
        s.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.bg;
        v.extreme_bg_color = p.bg;
        v.faint_bg_color = p.rail;
        v.override_text_color = Some(p.ink);
        v.selection.bg_fill = p.ink.gamma_multiply(0.18);
        v.selection.stroke = Stroke::new(1.0, p.ink);
        v.hyperlink_color = p.ink;
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(9);
            w.fg_stroke = Stroke::new(1.0, p.ink);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
        v.widgets.inactive.bg_fill = p.bg;
        v.widgets.inactive.weak_bg_fill = p.bg;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
        v.widgets.hovered.bg_fill = p.hover;
        v.widgets.hovered.weak_bg_fill = p.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.subtle);
        v.widgets.active.bg_fill = p.hover;
        v.widgets.active.weak_bg_fill = p.hover;
        v.widgets.active.bg_stroke = Stroke::new(1.0, p.ink);
        v.widgets.open.bg_fill = p.hover;
        v.widgets.open.weak_bg_fill = p.hover;
        v.text_cursor.stroke = Stroke::new(1.5, p.ink);
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.text_styles.insert(egui::TextStyle::Body, body(14.0));
        s.text_styles.insert(egui::TextStyle::Button, body(14.0));
        s.text_styles.insert(egui::TextStyle::Small, body(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, semi(22.0));
        s.animation_time = MOTION;
    });
}

// ------------------------------------------------------------- local time ----

#[derive(Clone, Copy, Debug)]
struct Local {
    year: u16,
    month: u16,
    day: u16,
    weekday: u16,
    hour: u16,
    minute: u16,
}

fn local(ms: i64) -> Local {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::*;
    let ft100 = (ms as u64 + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut loc: SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&ft, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc);
        Local { year: loc.wYear, month: loc.wMonth, day: loc.wDay, weekday: loc.wDayOfWeek, hour: loc.wHour, minute: loc.wMinute }
    }
}

/// Unix ms of local midnight on the day `ms` falls on.
fn local_midnight(ms: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::*;
    let l = local(ms);
    unsafe {
        let loc = SYSTEMTIME { wYear: l.year, wMonth: l.month, wDayOfWeek: 0, wDay: l.day, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        TzSpecificLocalTimeToSystemTime(std::ptr::null(), &loc, &mut utc);
        let mut ft: FILETIME = std::mem::zeroed();
        SystemTimeToFileTime(&utc, &mut ft);
        let v = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
        (v / 10_000) as i64 - 11_644_473_600_000
    }
}

fn clock(ms: i64) -> String {
    let l = local(ms);
    format!("{:02}:{:02}", l.hour, l.minute)
}

/// Days since 1970-01-01 for a calendar date (Howard Hinnant's days_from_civil).
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The local calendar day `ms` falls on, as a day number.
fn local_day(ms: i64) -> i64 {
    let l = local(ms);
    day_number(l.year as i64, l.month as i64, l.day as i64)
}

/// "Today", "Yesterday" or "Monday 3 Mar" ("Segunda-feira, 3 de março"), from local calendar dates (so a
/// 23 or 25 hour day around a clock change doesn't shift the labels).
fn day_label(ms: i64, today: i64) -> String {
    let l = local(ms);
    match today - day_number(l.year as i64, l.month as i64, l.day as i64) {
        ..=0 => t("Today").into(),
        1 => t("Yesterday").into(),
        _ => i18n::date_long(l.weekday as usize, l.day as u32, l.month as usize),
    }
}

fn thousands(n: usize) -> String {
    i18n::thousands(n as u64)
}

fn minutes_text(m: f64) -> String {
    if m < 1.0 {
        t("under a minute").into()
    } else if m < 1.5 {
        t("1 minute").into()
    } else if m < 90.0 {
        tf!("{n} minutes", n = format!("{m:.0}"))
    } else {
        tf!("{n} hours", n = i18n::decimal(m / 60.0, 1))
    }
}

// ------------------------------------------------------------------- app ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Home,
    Insights,
    History,
    Dictionary,
    Snippets,
    Style,
    Settings,
}

impl Page {
    const ALL: [Page; 7] = [Page::Home, Page::Insights, Page::History, Page::Dictionary, Page::Snippets, Page::Style, Page::Settings];
    /// The page's name in the sidebar, in the window's language.
    fn label(self) -> &'static str {
        match self {
            Page::Home => t("Home"),
            Page::Insights => t("Insights"),
            Page::History => t("History"),
            Page::Dictionary => t("Dictionary"),
            Page::Snippets => t("Snippets"),
            Page::Style => t("Style"),
            Page::Settings => t("Settings"),
        }
    }

    /// A name that never changes (ids, screenshot file names).
    fn key(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Insights => "insights",
            Page::History => "history",
            Page::Dictionary => "dictionary",
            Page::Snippets => "snippets",
            Page::Style => "style",
            Page::Settings => "settings",
        }
    }

    /// The page above (-1) or below (+1) in the sidebar, if there is one.
    fn step(self, dir: i32) -> Option<Page> {
        let i = Page::ALL.iter().position(|p| *p == self)? as i32 + dir;
        (0..Page::ALL.len() as i32).contains(&i).then(|| Page::ALL[i as usize])
    }
}

/// The sections of Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsTab {
    General,
    Text,
    Sound,
    App,
    Advanced,
}

impl SettingsTab {
    const ALL: [SettingsTab; 5] = [SettingsTab::General, SettingsTab::Text, SettingsTab::Sound, SettingsTab::App, SettingsTab::Advanced];

    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => t("General"),
            SettingsTab::Text => t("Text"),
            SettingsTab::Sound => t("Sound and pill"),
            SettingsTab::App => t("App"),
            SettingsTab::Advanced => t("Advanced"),
        }
    }

    /// For screenshot file names.
    fn key(self) -> &'static str {
        match self {
            SettingsTab::General => "general",
            SettingsTab::Text => "text",
            SettingsTab::Sound => "sound",
            SettingsTab::App => "app",
            SettingsTab::Advanced => "advanced",
        }
    }
}

/// The pages visited, for Back and Forward (Ctrl+[ and Ctrl+]).
#[derive(Default)]
struct PageHistory {
    back: Vec<Page>,
    forward: Vec<Page>,
}

impl PageHistory {
    const MAX: usize = 32;

    /// Going from `from` to `to` by any way but Back/Forward: forward is forgotten.
    fn visit(&mut self, from: Page, to: Page) {
        if from == to {
            return;
        }
        self.back.push(from);
        if self.back.len() > Self::MAX {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    fn back(&mut self, current: Page) -> Option<Page> {
        let p = self.back.pop()?;
        self.forward.push(current);
        Some(p)
    }

    fn forward(&mut self, current: Page) -> Option<Page> {
        let p = self.forward.pop()?;
        self.back.push(current);
        Some(p)
    }
}

struct Hub {
    page: Page,
    /// Back and Forward through the pages visited.
    nav: PageHistory,
    /// The window language in use (a change redraws the cached text).
    lang: i18n::Lang,
    /// When the page last changed (it fades and slides in from then).
    page_at: Instant,
    p: Palette,
    dark: bool,
    /// The window (for the rounded corners, dark frame and Mica backdrop), 0 when unknown.
    hwnd: usize,
    /// The sidebar shows the Windows Mica backdrop through it.
    mica: bool,
    maximized: bool,
    /// Window size last seen: Mica is set up again when it changes (after
    /// maximise and restore Windows could leave part of the backdrop black).
    last_size: egui::Vec2,
    /// When the window first drew: the contents fade and rise in from then.
    intro_at: Option<Instant>,
    intro_p: f32,
    intro_shown: u32,
    was_minimized: bool,
    restyle_at: Option<Instant>,
    /// Where the window is, saved a moment after it stops moving.
    geom_pending: Option<(String, Instant)>,
    geom_saved: String,
    settings: Settings,
    /// The settings as last read from or written to disk; saving merges only
    /// the fields changed since, so changes made from the tray survive.
    settings_base: Settings,
    settings_seen: Option<std::time::SystemTime>,
    words: Words,
    history: Vec<Entry>,
    history_seen: Option<std::time::SystemTime>,
    /// Bytes of history.jsonl already read; new lines are read from here.
    history_read: u64,
    /// Goes up whenever `history` changes (keys the caches below).
    history_version: u64,
    stats: Stats,
    stats_key: (u64, i64),
    insights: crate::insights::Insights,
    insights_state: crate::insights_page::InsightsState,
    insights_key: (u64, i64),
    /// Local midnight today (Unix ms) and today's calendar day number.
    today: i64,
    today_day: i64,
    status: String,
    phase: String,
    last_poll: Instant,
    engine_running: bool,
    autostart: bool,
    notice: Option<Notice>,
    /// When words.json was last read, to pick up words the engine learned.
    words_seen: Option<std::time::SystemTime>,
    /// When this window opened (Unix ms): only words learned since get a notice.
    opened_ms: i64,
    /// Window focus last frame (re-reads the startup setting when it comes back).
    focused: bool,
    minimized_now: bool,
    /// Minimized or in the background: repaint at most once a second.
    background: bool,
    // History page
    search: String,
    confirm_clear: bool,
    history_limit: usize,
    list: ListCache,
    // Dictionary page
    new_word: String,
    new_replacement: String,
    // Snippets page
    new_trigger: String,
    new_snippet: String,
    // Settings page
    mics: Vec<String>,
    meter: Option<BackgroundMeter>,
    meter_for: Option<Option<String>>,
    /// Whether the chosen mic was missing when the meter opened (reopen when that changes).
    mic_missing: Option<bool>,
    shot: Option<Shot>,
    // Brand mark in the sidebar
    /// The sidebar logo and the display scale it was made for.
    logo: Option<(egui::TextureHandle, f32)>,
    /// The big logo on the first welcome screen.
    big_logo: Option<(egui::TextureHandle, f32)>,
    mic_level: f32,
    // Home: the voice card listens to the microphone while you talk.
    live: Option<BackgroundMeter>,
    live_level: f32,
    /// Recent levels, oldest first, one per bar.
    wave: std::collections::VecDeque<f32>,
    /// The bar heights on screen (0..1), easing towards their targets.
    wave_shown: [f32; WAVE_N],
    wave_at: Instant,
    // First run
    welcome: Option<u8>,
    /// Lists the microphones (and meters the Windows default) on the microphone step.
    welcome_list: Option<BackgroundMeter>,
    welcome_meters: Vec<(String, BackgroundMeter)>,
    /// How many dictations there were when "Try it once" opened.
    welcome_base: usize,
    /// A field to give keyboard focus to next frame (from an empty page's button).
    focus_next: Option<egui::Id>,
    /// Settings shows the update log ("What's new") instead of the settings.
    /// The open section of Settings, and the kind of app open in Style.
    settings_tab: SettingsTab,
    style_tab: Kind,
    style_art: crate::style_page::State,
    whats_new: bool,
    releases: Vec<Release>,
    // Updates
    update: Option<Available>,
    update_polled: Instant,
    /// Why the last update failed; shown in the banner until it works or you try again.
    update_error: Option<String>,
    job: Arc<std::sync::Mutex<Job>>,
    // Fix a word from History (or Home's Recent)
    fixing: Option<FixPop>,
    fix_drag: Option<FixDrag>,
    /// Screenshots: draw this word (row time, word) as if the pointer were on it.
    shot_hover: Option<(i64, usize)>,
}

/// The small popover that fixes a word of a dictation.
struct FixPop {
    t: i64,
    /// The dictation's text when it opened (if it changes, the popover closes).
    text: String,
    /// Opened from History (true) or Home's Recent (false).
    deletable: bool,
    /// The words being fixed, first and last (at most 3).
    a: usize,
    b: usize,
    /// What you typed.
    field: String,
    /// The words on screen this frame (the popover hangs under them); None when
    /// the row wasn't drawn, which closes it.
    anchor: Option<egui::Rect>,
    /// The row's text, where Shift+click adds a neighbouring word.
    row: egui::Rect,
    /// Frames left to put the focus in the field with all of it selected (a new
    /// popover can't hold focus in the very first frame, while egui sizes it).
    fresh: u8,
}

/// Dragging across words to fix several at once ("git hub" -> "GitHub").
struct FixDrag {
    t: i64,
    deletable: bool,
    anchor: usize,
    cur: usize,
}

/// What a fix changed, so its notice can offer "Fix all" and Undo.
#[derive(Clone)]
struct FixUndo {
    /// (time, text before, text after) of every dictation changed.
    changed: Vec<(i64, String, String)>,
    /// The dictionary entry added, if any.
    added: Option<Word>,
    /// Other dictations with the same mistake, until "Fix all" fixes them.
    others: Vec<(i64, String, String)>,
}

/// The message at the bottom right. Info fades after 1.8 s; errors stay until dismissed.
#[derive(Clone)]
struct Notice {
    text: String,
    at: Instant,
    error: bool,
    /// Learned words this notice can take back ("Undo").
    undo: Vec<String>,
    /// A word fixed from History: "Fix all" and Undo.
    fix: Option<Box<FixUndo>>,
}

/// How long a "Learned" notice with Undo stays.
const UNDO_SECS: f32 = 6.0;
/// How long a "fixed" notice stays (it may offer "Fix all" too).
const FIX_SECS: f32 = 8.0;
/// The most words fixed in one go (drag or Shift+click).
const FIX_MAX_WORDS: usize = 3;
const FOCUS_TRIES: u8 = 6;

/// The History page's filtered list, grouped by day, rebuilt only when its key changes.
#[derive(Default)]
struct ListCache {
    /// (history version, search text, today, how many to show)
    key: Option<(u64, String, i64, usize)>,
    days: Vec<(String, Vec<Entry>)>,
    /// How many entries match in total (more than shown means "Show more").
    matches: usize,
}

const SEARCH_ID: &str = "history-search";
const WORD_FIELD: &str = "dict-word";
const TRIGGER_FIELD: &str = "snippet-trigger";
const PAGE_STEP: usize = 500;

/// A background update task: checking GitHub, or downloading the new version.
#[derive(Default)]
struct Job {
    running: Option<&'static str>,
    progress: f32,
    /// Ok(message) or Err(message), shown once as a notice.
    done: Option<Result<String, String>>,
    /// Installing the update failed: the banner shows this.
    failed: Option<String>,
    /// The new version is in place and started: this window should close.
    restart: bool,
}

/// `--shots`: draws each page in a hidden window and saves pictures (for checking the design).
struct Shot {
    dir: std::path::PathBuf,
    queue: Vec<ShotItem>,
    frames: u32,
    requested: bool,
    image: Arc<std::sync::Mutex<Option<Arc<egui::ColorImage>>>>,
}

/// One picture: a page, or a first-run step, optionally while "listening".
#[derive(Clone)]
struct ShotItem {
    name: String,
    page: Page,
    welcome: Option<u8>,
    listening: bool,
    whats_new: bool,
    tab: SettingsTab,
    kind: Kind,
    fix: FixShot,
    /// Window size for this picture (None: the default).
    size: Option<egui::Vec2>,
}

/// History pictures for "fix a word".
#[derive(Clone, Copy, PartialEq)]
enum FixShot {
    None,
    Hover,
    Popover,
    Toast,
    Tip,
}

const WAVE_N: usize = 30;
/// The voice card's bars at rest (from the design), in 64ths of the card's bar height.
const WAVE_REST: [f32; 22] = [14.0, 30.0, 52.0, 38.0, 22.0, 60.0, 44.0, 28.0, 18.0, 34.0, 56.0, 40.0, 24.0, 12.0, 30.0, 48.0, 62.0, 36.0, 20.0, 42.0, 54.0, 26.0];

impl Hub {
    fn new(cc: &eframe::CreationContext<'_>, want_mica: bool) -> Hub {
        timing("renderer ready");
        install_fonts(&cc.egui_ctx);
        timing("fonts");
        let settings = Settings::load();
        let lang = i18n::resolve(settings.ui_lang);
        i18n::set(lang);
        let dark = wants_dark(settings.theme);
        let p = if dark { DARK } else { LIGHT };
        style(&cc.egui_ctx, &p, dark);
        let hwnd = chrome::own_window();
        // Mica needs the DirectComposition surface, which only DX12 gives (see `run`).
        let dx12 = cc.wgpu_render_state.as_ref().is_some_and(|r| r.adapter.get_info().backend == eframe::wgpu::Backend::Dx12);
        let mica = chrome::style_window(hwnd, dark, want_mica && dx12);
        let mut h = Hub {
            page: Page::Home,
            nav: PageHistory::default(),
            lang,
            page_at: Instant::now() - Duration::from_secs(1),
            p,
            dark,
            hwnd,
            mica,
            maximized: false,
            last_size: egui::Vec2::ZERO,
            intro_at: None,
            intro_p: 0.0,
            intro_shown: 0,
            was_minimized: false,
            restyle_at: None,
            geom_pending: None,
            geom_saved: std::fs::read_to_string(config::data_dir().join("window.txt")).unwrap_or_default().trim().to_string(),
            settings_base: settings.clone(),
            settings,
            settings_seen: config::settings_modified(),
            words: Words::load(),
            words_seen: Words::modified(),
            opened_ms: history::now_ms(),
            history: Vec::new(),
            history_seen: None,
            history_read: 0,
            history_version: 0,
            stats: Stats::default(),
            stats_key: (u64::MAX, 0),
            insights: Default::default(),
            insights_state: Default::default(),
            insights_key: (u64::MAX, 0),
            today: 0,
            today_day: 0,
            status: String::new(),
            phase: "idle".into(),
            last_poll: Instant::now() - Duration::from_secs(5),
            engine_running: false,
            autostart: config::autostart_enabled(),
            notice: None,
            focused: true,
            minimized_now: false,
            background: false,
            search: String::new(),
            confirm_clear: false,
            history_limit: PAGE_STEP,
            list: ListCache::default(),
            new_word: String::new(),
            new_replacement: String::new(),
            new_trigger: String::new(),
            new_snippet: String::new(),
            mics: Vec::new(),
            meter: None,
            meter_for: None,
            mic_missing: None,
            shot: None,
            logo: None,
            big_logo: None,
            mic_level: 0.0,
            live: None,
            live_level: 0.0,
            wave: std::collections::VecDeque::from(vec![0.0; WAVE_N]),
            wave_shown: rest_wave(),
            wave_at: Instant::now(),
            welcome: None,
            welcome_list: None,
            welcome_meters: Vec::new(),
            welcome_base: 0,
            focus_next: None,
            whats_new: false,
            settings_tab: SettingsTab::General,
            style_tab: Kind::Chat,
            style_art: Default::default(),
            releases: parse_changelog(CHANGELOG),
            update: None,
            update_polled: Instant::now() - Duration::from_secs(60),
            update_error: None,
            job: Default::default(),
            fixing: None,
            fix_drag: None,
            shot_hover: None,
        };
        h.poll(&cc.egui_ctx, true);
        // First run: nothing dictated yet and the welcome never finished.
        if h.history.is_empty() && !h.settings.welcomed {
            h.welcome = Some(0);
        }
        // Opening the window looks for a new version (unless checked in the last 5 minutes);
        // poll_update shows the banner as soon as the answer lands in update.json.
        if h.shot.is_none() {
            std::thread::spawn(|| update::check_if_older_than(5 * 60));
        }
        timing("app state ready");
        h
    }

    /// Re-reads what the engine and the tray write (status line, history,
    /// settings) and the Windows theme, a few times a second.
    fn poll(&mut self, ctx: &egui::Context, force: bool) {
        if !force && self.last_poll.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_poll = Instant::now();
        // The pill's menu asked for a page ("Transcript history").
        let ask = config::data_dir().join("open-page.txt");
        if let Ok(k) = std::fs::read_to_string(&ask) {
            let _ = std::fs::remove_file(&ask);
            if let Some(pg) = Page::ALL.into_iter().find(|p| p.key() == k.trim()) {
                self.go(pg);
            }
        }
        // Screenshots run with no engine: show it as running so the pictures match real use.
        self.engine_running = engine_running() || std::env::var_os("SUSSURRO_SHOTS_ENGINE").is_some();
        let st = std::fs::read_to_string(config::status_path()).unwrap_or_default();
        let mut lines = st.lines();
        self.status = lines.next().unwrap_or("").to_string();
        self.phase = lines.next().unwrap_or("idle").to_string();
        if !self.engine_running {
            self.status = NOT_RUNNING.into();
            self.phase = "idle".into();
        }
        // Settings changed elsewhere (the tray menu): pick them up, but not while
        // a drop-down is open, so the list doesn't change under the pointer.
        let seen = config::settings_modified();
        if seen != self.settings_seen && !egui::Popup::is_any_open(ctx) {
            self.settings_seen = seen;
            let s = Settings::load();
            self.settings = s.clone();
            self.settings_base = s;
        }
        self.refresh_history(force);
        self.refresh_words();
        let now = history::now_ms();
        let today = local_midnight(now);
        if today != self.today {
            self.today = today;
            self.today_day = local_day(now);
        }
        if self.stats_key != (self.history_version, self.today) {
            self.stats_key = (self.history_version, self.today);
            // Local midnight six calendar days ago (noon of that day, then back to its midnight).
            let week_start = local_midnight(self.today - 6 * 86_400_000 + 12 * 3_600_000);
            self.stats = history::stats(&self.history, self.today, week_start);
        }
        self.poll_insights();
        self.apply_look(ctx);
    }

    /// Theme and language from the settings (System: follow Windows, also when
    /// it changes while the window is open). Applies at once.
    fn apply_look(&mut self, ctx: &egui::Context) {
        let dark = wants_dark(self.settings.theme);
        if dark != self.dark {
            self.dark = dark;
            self.p = if dark { DARK } else { LIGHT };
            style(ctx, &self.p, dark);
            chrome::set_dark(self.hwnd, dark);
            ctx.request_repaint();
        }
        let lang = i18n::resolve(self.settings.ui_lang);
        if lang != self.lang {
            self.lang = lang;
            i18n::set(lang);
            // Cached text: day headings in History, comparisons in Insights.
            self.list.key = None;
            self.insights_key = (u64::MAX, 0);
            self.poll_insights();
            ctx.request_repaint();
        }
    }

    fn poll_insights(&mut self) {
        if self.insights_key != (self.history_version, self.today) {
            self.insights_key = (self.history_version, self.today);
            let now = history::now_ms();
            self.insights = crate::insights::compute(&self.history, now, local_day, |e| crate::insights::Fixes { dictionary: e.fixes as u64, corrected: 0 });
        }
    }

    /// Reads only the lines the engine appended since last time; reads the
    /// whole file again when it shrank or was rewritten (a delete or a clear).
    fn refresh_history(&mut self, force: bool) {
        let seen = history::modified();
        if !force && seen == self.history_seen {
            return;
        }
        self.history_seen = seen;
        let more = if force { None } else { history::read_from(self.history_read) };
        match more {
            Some((new, at)) => {
                self.history_read = at;
                if !new.is_empty() {
                    self.history.extend(new);
                    self.history_version += 1;
                }
            }
            None => {
                let (all, at) = history::read_from(0).unwrap_or_default();
                self.history = all;
                self.history_read = at;
                self.history_version += 1;
            }
        }
    }

    /// Re-reads words.json when it changed on disk (the engine learned a word):
    /// the Dictionary stays current and a "Learned" notice offers Undo.
    fn refresh_words(&mut self) {
        let seen = Words::modified();
        if seen == self.words_seen {
            return;
        }
        self.words_seen = seen;
        let fresh = Words::load();
        let new: Vec<String> = fresh
            .words
            .iter()
            .filter(|w| w.learned && w.added >= self.opened_ms && !self.words.words.iter().any(|o| o.phrase == w.phrase))
            .map(|w| w.phrase.clone())
            .collect();
        if !new.is_empty() && self.shot.is_none() {
            let shown: Vec<&str> = fresh
                .words
                .iter()
                .filter(|w| new.contains(&w.phrase))
                .map(|w| if w.replacement.is_empty() { w.phrase.as_str() } else { w.replacement.as_str() })
                .collect();
            let text = tf!("Learned: {words}", words = shown.join(", "));
            self.notice = Some(Notice { text, at: Instant::now(), error: false, undo: new, fix: None });
        }
        self.words = fresh;
    }

    /// Takes back words just learned (the notice's Undo).
    fn undo_learned(&mut self, phrases: &[String]) {
        let mut w = Words::load();
        w.words.retain(|x| !(x.learned && phrases.contains(&x.phrase)));
        w.save();
        self.words_seen = Words::modified();
        self.words = w;
        self.flash(if phrases.len() == 1 { t("Word removed") } else { t("Words removed") });
    }

    /// Saves what changed here on top of what's on disk now (the tray may have
    /// changed another setting since this window read the file).
    fn save_settings(&mut self) {
        self.save_settings_quietly();
        self.flash(t("Saved"));
    }

    fn save_settings_quietly(&mut self) {
        let merged = Settings::merged(&self.settings_base, &self.settings, Settings::load());
        merged.save();
        self.settings_seen = config::settings_modified();
        self.settings = merged.clone();
        self.settings_base = merged;
        config::notify_engine();
    }

    /// Opens a page: its content fades and slides in. Remembered for Back.
    fn go(&mut self, page: Page) {
        self.nav.visit(self.page, page);
        self.show(page);
    }

    /// Opens a page without touching Back/Forward.
    fn show(&mut self, page: Page) {
        self.whats_new = false;
        if page != self.page {
            self.page = page;
            self.page_at = if self.shot.is_some() { Instant::now() - Duration::from_secs(1) } else { Instant::now() };
        }
        self.confirm_clear = false;
    }

    /// The talk key as the keys to draw: "Left Ctrl" and "Win", or one key.
    fn talk_keys(&self) -> Vec<&'static str> {
        match self.settings.talk_key {
            TalkKey::CtrlWin => vec![t("Left Ctrl"), "Win"],
            TalkKey::RightCtrl => vec![t("Right Ctrl")],
            TalkKey::CapsLock => vec!["Caps Lock"],
            TalkKey::Custom(k) => k.list().iter().map(|&vk| t(config::key_name(vk as u32))).collect(),
        }
    }

    fn flash(&mut self, s: &str) {
        self.notice = Some(Notice { text: s.to_string(), at: Instant::now(), error: false, undo: Vec::new(), fix: None });
    }

    /// An error message: stays until you dismiss it.
    fn flash_error(&mut self, s: &str) {
        self.notice = Some(Notice { text: s.to_string(), at: Instant::now(), error: true, undo: Vec::new(), fix: None });
    }

    fn talk_hint(&self) -> String {
        tf!("Hold {keys} anywhere, talk, and let go.", keys = self.talk_keys().join(" + "))
    }
}

impl Hub {
    /// Picks up what the latest check found (it writes update.json).
    fn poll_update(&mut self) {
        if self.update_polled.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.update_polled = Instant::now();
        // SUSSURRO_DEMO_UPDATE=1.1.0 shows the banner with sample notes (screenshots only).
        self.update = match std::env::var("SUSSURRO_DEMO_UPDATE") {
            Ok(v) => Some(Available {
                version: v,
                notes: "Faster on long dictations, and the microphone list now updates when you plug one in.".into(),
                page_url: String::new(),
            }),
            Err(_) => update::available(),
        };
    }

    /// Starts a background job unless one is already running. Returns false if refused.
    fn begin_job(&self, name: &'static str) -> bool {
        let mut j = self.job.lock().unwrap();
        if j.running.is_some() {
            return false;
        }
        j.running = Some(name);
        j.progress = 0.0;
        true
    }

    fn job_running(&self) -> Option<&'static str> {
        self.job.lock().unwrap().running
    }

    fn check_for_updates(&mut self) {
        if !self.begin_job("checking") {
            return;
        }
        let job = self.job.clone();
        std::thread::spawn(move || {
            let r = match update::check_now() {
                Ok(Some(a)) => Ok(tf!("Sussurro {v} is available", v = a.version)),
                Ok(None) => Ok(t("You have the latest version").into()),
                Err(e) => Err(tf!("Couldn't check: {e}", e = e)),
            };
            let mut j = job.lock().unwrap();
            j.running = None;
            j.done = Some(r);
        });
    }

    fn start_update(&mut self) {
        if !self.begin_job("updating") {
            return;
        }
        self.update_error = None;
        let job = self.job.clone();
        std::thread::spawn(move || {
            let r = update::apply(|f| job.lock().unwrap().progress = f);
            let mut j = job.lock().unwrap();
            j.running = None;
            match r {
                Ok(()) => j.restart = true,
                Err(e) => j.failed = Some(e),
            }
        });
    }

    /// Finished background work: show its message, close the window after an update.
    fn settle_job(&mut self, ctx: &egui::Context) {
        let (done, failed, restart) = {
            let mut j = self.job.lock().unwrap();
            (j.done.take(), j.failed.take(), std::mem::take(&mut j.restart))
        };
        if restart {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if let Some(e) = failed {
            self.update_error = Some(e);
        }
        if let Some(r) = done {
            match r {
                Ok(m) => self.flash(&m),
                Err(m) => self.flash_error(&m),
            }
            self.update_polled = Instant::now() - Duration::from_secs(60);
        }
    }

    /// The strip at the top of every page when a newer version is out.
    fn update_banner(&mut self, ui: &mut egui::Ui, a: &Available) {
        let p = self.p;
        let (running, progress) = {
            let j = self.job.lock().unwrap();
            (j.running, j.progress)
        };
        let error = self.update_error.clone();
        let soft = p.bg.gamma_multiply(0.62);
        let inv = p.inverted();
        let notes = a.notes.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("").trim_start_matches(['-', '*', ' ']).to_string();
        Frame::new().fill(p.ink).corner_radius(CornerRadius::same(12)).inner_margin(Margin { left: 20, right: 14, top: 14, bottom: 14 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Room for the buttons on the right, measured, so they never overlap the text.
                let (b1, b2) = if error.is_some() { (t("Try again"), t("Release notes")) } else { (t("Update now"), t("Later")) };
                let measure = |t: &str, f: FontId| ui.painter().layout_no_wrap(t.to_string(), f, p.bg).size().x;
                let buttons = measure(b1, semi(13.5)) + 28.0 + measure(b2, body(13.0)) + 14.0 + ui.spacing().item_spacing.x;
                let reserve = if running == Some("updating") { 160.0 } else { buttons } + 24.0;
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - reserve).max(160.0));
                    let title = if error.is_some() { tf!("Sussurro {v} didn't install", v = a.version) } else { tf!("Sussurro {v} is ready to install", v = a.version) };
                    ui.label(RichText::new(title).font(semi(14.5)).color(p.bg));
                    if running == Some("updating") {
                        let line = tf!("Downloading the new version… {pct}%", pct = format!("{:.0}", progress * 100.0));
                        ui.add(egui::Label::new(RichText::new(line).font(body(13.0)).color(soft)).truncate());
                    } else if let Some(e) = &error {
                        // The reason stays readable in full: it's what you'd search for or report.
                        ui.add(egui::Label::new(RichText::new(e).font(body(13.0)).color(soft)).wrap());
                    } else {
                        let line = if notes.is_empty() { tf!("You have {v}. It takes a few seconds and keeps your settings.", v = update::current()) } else { notes.clone() };
                        ui.add(egui::Label::new(RichText::new(line).font(body(13.0)).color(soft)).truncate());
                    }
                    if running.is_none() && error.is_none() && link(ui, t("Skip this version"), soft, 12.0).clicked() {
                        update::skip(&a.version);
                        self.update = None;
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match running {
                    Some("updating") => {
                        let (rect, _) = ui.allocate_exact_size(vec2(160.0, 4.0), Sense::hover());
                        ui.painter().rect_filled(rect, CornerRadius::same(2), p.bg.gamma_multiply(0.25));
                        let mut done = rect;
                        done.set_width(rect.width() * progress.clamp(0.0, 1.0));
                        ui.painter().rect_filled(done, CornerRadius::same(2), p.bg);
                        if !self.background {
                            ui.ctx().request_repaint_after(Duration::from_millis(50));
                        }
                    }
                    // Another job (a check) is running: no buttons until it's done.
                    Some(_) => {
                        ui.label(RichText::new(t("Checking…")).font(body(13.0)).color(soft));
                    }
                    None if error.is_some() => {
                        if solid(ui, t("Try again"), p.bg, p.ink) {
                            self.start_update();
                        }
                        if text_button(ui, &inv, t("Release notes"), soft) {
                            let url = if a.page_url.is_empty() { format!("https://github.com/{}/releases", update::REPO) } else { a.page_url.clone() };
                            let _ = std::process::Command::new("explorer").arg(url).spawn();
                        }
                    }
                    None => {
                        if solid(ui, t("Update now"), p.bg, p.ink) {
                            self.start_update();
                        }
                        if text_button(ui, &inv, t("Later"), soft) {
                            update::remind_later(&a.version);
                            self.update = None;
                        }
                    }
                });
            });
        });
        ui.add_space(26.0);
    }
}

impl Palette {
    /// Colours for controls drawn on an ink-filled surface.
    fn inverted(&self) -> Palette {
        Palette { hover: self.bg.gamma_multiply(0.14), ..*self }
    }
}

/// The sidebar's line icons (the design's 24-unit drawings), 18 px around `c`.
fn nav_icon(painter: &egui::Painter, page: Page, c: egui::Pos2, color: Color32) {
    let k = 18.0 / 24.0;
    let at = |x: f32, y: f32| c + vec2((x - 12.0) * k, (y - 12.0) * k);
    let st = Stroke::new(1.35, color);
    let poly = |pts: &[(f32, f32)], closed: bool| {
        let pts: Vec<egui::Pos2> = pts.iter().map(|&(x, y)| at(x, y)).collect();
        if closed {
            painter.add(egui::Shape::closed_line(pts, st));
        } else {
            painter.add(egui::Shape::line(pts, st));
        }
    };
    match page {
        Page::Home => poly(&[(3.0, 10.5), (12.0, 3.0), (21.0, 10.5), (21.0, 20.0), (20.0, 21.0), (15.0, 21.0), (15.0, 15.0), (9.0, 15.0), (9.0, 21.0), (4.0, 21.0), (3.0, 20.0)], true),
        Page::Insights => {
            poly(&[(5.0, 20.0), (5.0, 13.0)], false);
            poly(&[(10.0, 20.0), (10.0, 7.0)], false);
            poly(&[(15.0, 20.0), (15.0, 11.0)], false);
            poly(&[(20.0, 20.0), (20.0, 4.0)], false);
        }
        Page::History => {
            painter.circle_stroke(at(12.0, 12.0), 9.0 * k, st);
            poly(&[(12.0, 7.0), (12.0, 12.0), (15.0, 14.0)], false);
        }
        Page::Dictionary => {
            poly(&[(5.0, 20.0), (5.0, 5.0), (5.6, 3.6), (7.0, 3.0), (19.0, 3.0), (19.0, 18.0), (7.0, 18.0), (5.6, 18.6), (5.0, 20.0)], false);
            poly(&[(5.0, 20.0), (5.6, 20.7), (7.0, 21.0), (19.0, 21.0), (19.0, 18.0)], false);
        }
        Page::Snippets => {
            painter.rect_stroke(egui::Rect::from_min_max(at(4.0, 4.0), at(20.0, 20.0)), CornerRadius::same(2), st, egui::StrokeKind::Middle);
            poly(&[(8.0, 9.0), (16.0, 9.0)], false);
            poly(&[(8.0, 13.0), (16.0, 13.0)], false);
            poly(&[(8.0, 17.0), (13.0, 17.0)], false);
        }
        // "Aa".
        Page::Style => {
            poly(&[(2.5, 19.0), (8.0, 5.0), (13.5, 19.0)], false);
            poly(&[(4.6, 14.0), (11.4, 14.0)], false);
            painter.circle_stroke(at(18.0, 15.6), 3.2 * k, st);
            poly(&[(21.4, 12.0), (21.4, 19.0)], false);
        }
        Page::Settings => {
            poly(&[(4.0, 7.0), (13.0, 7.0)], false);
            poly(&[(17.0, 7.0), (20.0, 7.0)], false);
            poly(&[(4.0, 17.0), (7.0, 17.0)], false);
            poly(&[(11.0, 17.0), (20.0, 17.0)], false);
            painter.circle_stroke(at(15.0, 7.0), 2.0 * k, st);
            painter.circle_stroke(at(9.0, 17.0), 2.0 * k, st);
        }
    }
}

/// How far a hover fill has faded in (0..1) for the control with this id.
/// The small "Learned" tag on words Sussurro added from your corrections.
fn learned_tag(ui: &mut egui::Ui, p: &Palette) {
    Frame::new()
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(t("Learned")).font(body(11.5)).color(p.muted));
        })
        .response
        .on_hover_text(t("Added by Sussurro after you corrected it"));
}

/// Where each word of `spans` sits in a laid-out text (offset by `origin`): one
/// box per line it covers (two only when a long word breaks). None when the
/// layout doesn't line up with the text, so the row just shows it plainly.
fn word_boxes(galley: &egui::Galley, origin: egui::Pos2, spans: &[fix::Span]) -> Option<Vec<Vec<egui::Rect>>> {
    let mut out: Vec<Vec<egui::Rect>> = vec![Vec::new(); spans.len()];
    let mut ci = 0usize;
    let mut w = 0usize;
    for row in &galley.rows {
        for g in &row.glyphs {
            while w < spans.len() && spans[w].chars.end <= ci {
                w += 1;
            }
            if w < spans.len() && spans[w].chars.contains(&ci) {
                let x = origin.x + row.pos.x + g.pos.x;
                let top = origin.y + row.pos.y;
                let r = egui::Rect::from_min_max(pos2(x, top), pos2(x + g.advance_width, top + row.size.y));
                match out[w].last_mut() {
                    Some(last) if (last.top() - r.top()).abs() < 0.5 => *last = last.union(r),
                    _ => out[w].push(r),
                }
            }
            ci += 1;
        }
        if row.ends_with_newline {
            ci += 1;
        }
    }
    (ci == galley.job.text.chars().count()).then_some(out)
}

/// The boxes of words `a..=b` joined line by line (with the spaces between them).
fn line_boxes(boxes: &[Vec<egui::Rect>], a: usize, b: usize) -> Vec<egui::Rect> {
    let mut out: Vec<egui::Rect> = Vec::new();
    for r in boxes.iter().take(b + 1).skip(a).flatten() {
        match out.last_mut() {
            Some(last) if (last.top() - r.top()).abs() < 0.5 => *last = last.union(*r),
            _ => out.push(*r),
        }
    }
    out
}

/// The notice after a fix: what was added, how many other dictations have the
/// same mistake, then "Fix all" and Undo.
fn fix_notice(added: Option<&str>, rec: FixUndo) -> Notice {
    let text = match added {
        Some(w) => tf!("Added {word} to your Dictionary", word = w),
        None => t("Fixed").to_string(),
    };
    Notice { text, at: Instant::now(), error: false, undo: Vec::new(), fix: Some(Box::new(rec)) }
}

fn hover_fade(ui: &egui::Ui, id: egui::Id, hovered: bool) -> f32 {
    ui.ctx().animate_bool_with_time_and_easing(id.with("hover"), hovered, 0.15, egui::emath::easing::cubic_out)
}

/// Ease-out over [`MOTION`] seconds since `at` (1 when done).
fn settle(at: Instant) -> f32 {
    let t = (at.elapsed().as_secs_f32() / MOTION).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// One key drawn as a keycap (thicker bottom edge). Returns its width.
fn keycap(painter: &egui::Painter, p: &Palette, label: &str, left_center: egui::Pos2) -> f32 {
    let g = painter.layout_no_wrap(label.to_string(), semi(13.0), p.ink);
    let size = vec2(g.size().x + 18.0 + 2.0, g.size().y + 8.0 + 4.0);
    let rect = egui::Rect::from_min_size(pos2(left_center.x, left_center.y - size.y / 2.0), size);
    painter.rect_filled(rect, CornerRadius::same(7), p.line);
    let face = egui::Rect::from_min_max(rect.min + vec2(1.0, 1.0), rect.max - vec2(1.0, 3.0));
    painter.rect_filled(face, CornerRadius::same(6), p.card);
    painter.galley(pos2(face.center().x - g.size().x / 2.0, face.center().y - g.size().y / 2.0), g, p.ink);
    size.x
}

/// "Hold [Left Ctrl] [Win] talk, let go": text and keycaps on one line, left-aligned
/// at `left_center`. Returns the width it took (`measure_only` draws nothing).
fn key_sentence(painter: &egui::Painter, p: &Palette, before: &str, keys: &[&str], after: &str, left_center: egui::Pos2, measure_only: bool) -> f32 {
    let font = body(14.0);
    let gap = 6.0;
    let mut x = left_center.x;
    let draw = |text: &str, x: f32| -> f32 {
        let g = painter.layout_no_wrap(text.to_string(), font.clone(), p.muted);
        let w = g.size().x;
        if !measure_only {
            painter.galley(pos2(x, left_center.y - g.size().y / 2.0), g, p.muted);
        }
        w
    };
    if !before.is_empty() {
        x += draw(before, x) + gap;
    }
    for k in keys {
        if measure_only {
            x += painter.layout_no_wrap(k.to_string(), semi(13.0), p.ink).size().x + 20.0 + gap;
        } else {
            x += keycap(painter, p, k, pos2(x, left_center.y)) + gap;
        }
    }
    if !after.is_empty() {
        x += draw(after, x);
    } else {
        x -= gap;
    }
    x - left_center.x
}

#[derive(Clone, Copy, PartialEq)]
enum Caption {
    Minimize,
    Maximize,
    Close,
}

/// The window buttons at the top right (46 x 40, like Windows 11). Returns the one clicked.
fn caption_buttons(ui: &mut egui::Ui, p: &Palette, right_top: egui::Pos2, maximized: bool) -> Option<Caption> {
    let mut clicked = None;
    for (i, which) in [Caption::Minimize, Caption::Maximize, Caption::Close].into_iter().enumerate() {
        let rect = egui::Rect::from_min_size(pos2(right_top.x - 46.0 * (3 - i) as f32, right_top.y), vec2(46.0, CAPTION_H));
        let id = egui::Id::NULL.with(("caption", i));
        let resp = ui.interact(rect, id, Sense::click());
        let t = hover_fade(ui, id, resp.hovered());
        let close = which == Caption::Close;
        let (fill, glyph) = if close {
            (CLOSE_RED.gamma_multiply(t), lerp_color(p.ink, Color32::WHITE, t))
        } else {
            (p.ink.gamma_multiply(0.09 * t), p.ink)
        };
        let fill = if resp.is_pointer_button_down_on() && !close { p.ink.gamma_multiply(0.14) } else { fill };
        // The top right corner follows the window's rounding.
        let radius = if close && !maximized { CornerRadius { ne: 8, ..CornerRadius::ZERO } } else { CornerRadius::ZERO };
        ui.painter().rect_filled(rect, radius, fill);
        let c = rect.center();
        let st = Stroke::new(1.0, glyph);
        match which {
            Caption::Minimize => {
                ui.painter().line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], st);
            }
            Caption::Maximize if maximized => {
                ui.painter().rect_stroke(egui::Rect::from_min_size(c + vec2(-5.0, -3.0), vec2(8.0, 8.0)), CornerRadius::same(1), st, egui::StrokeKind::Middle);
                ui.painter().line(vec![c + vec2(-3.0, -3.0), c + vec2(-3.0, -5.0), c + vec2(5.0, -5.0), c + vec2(5.0, 3.0), c + vec2(3.0, 3.0)], st);
            }
            Caption::Maximize => {
                ui.painter().rect_stroke(egui::Rect::from_center_size(c, vec2(10.0, 10.0)), CornerRadius::same(2), st, egui::StrokeKind::Middle);
            }
            Caption::Close => {
                ui.painter().line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
                ui.painter().line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], st);
            }
        }
        let tip = match which {
            Caption::Minimize => i18n::t("Minimise"),
            Caption::Maximize if maximized => i18n::t("Restore"),
            Caption::Maximize => i18n::t("Maximise"),
            Caption::Close => i18n::t("Close"),
        };
        if resp.on_hover_text(tip).clicked() {
            clicked = Some(which);
        }
    }
    clicked
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

/// The bars of the voice card: `heights` are 0..1, drawn 4 px wide, 4 px apart,
/// centred on `rect`'s height, ending at its right edge. All in the ink colour.
fn wave_bars(painter: &egui::Painter, p: &Palette, rect: egui::Rect, heights: &[f32], _red_tail: bool) {
    let n = heights.len();
    for (i, h) in heights.iter().enumerate() {
        let x = rect.right() - (n - i) as f32 * 8.0 + 4.0;
        let bh = (h.clamp(0.0, 1.0) * rect.height()).max(4.0);
        let color = p.ink;
        painter.rect_filled(egui::Rect::from_min_size(pos2(x, rect.center().y - bh / 2.0), vec2(4.0, bh)), CornerRadius::same(2), color);
    }
}

fn rest_wave() -> [f32; WAVE_N] {
    std::array::from_fn(|i| WAVE_REST[i % WAVE_REST.len()] / 64.0)
}

/// An empty page: a small drawing, a title, a line and one button that does something.
fn empty_state(ui: &mut egui::Ui, p: &Palette, draw: impl FnOnce(&egui::Painter, egui::Pos2), draw_h: f32, title: &str, line: &str, button: &str) -> bool {
    let w = ui.available_width();
    ui.add_space(36.0);
    let (art, _) = ui.allocate_exact_size(vec2(w, draw_h), Sense::hover());
    draw(ui.painter(), art.center());
    ui.add_space(14.0);
    let centred = |ui: &mut egui::Ui, text: &str, font: FontId, color: Color32| {
        let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, (w - 80.0).clamp(200.0, 420.0));
        job.halign = Align::Center;
        let g = ui.painter().layout_job(job);
        let (rect, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
        ui.painter().galley(pos2(rect.center().x, rect.top()), g, color);
    };
    centred(ui, title, semi(20.0), p.ink);
    ui.add_space(6.0);
    centred(ui, line, body(14.0), p.muted);
    ui.add_space(16.0);
    let g = ui.painter().layout_no_wrap(button.to_string(), semi(13.0), p.ink);
    let size = g.size() + vec2(28.0, 16.0);
    let (row, _) = ui.allocate_exact_size(vec2(w, size.y), Sense::hover());
    let rect = egui::Rect::from_center_size(row.center(), size);
    let id = egui::Id::NULL.with(("empty-button", button));
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = hover_fade(ui, id, resp.hovered());
    ui.painter().rect(rect, CornerRadius::same(9), p.hover.gamma_multiply(t), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, p.ink);
    focus_ring(ui, &resp, rect, 11, p.ink);
    ui.add_space(24.0);
    resp.clicked()
}

/// The engine wrote something other than its known states: that's its error message
/// (it writes "ready on…", "downloading…", "loading…" or the reason it stopped).
/// What `status` holds when the engine isn't running.
const NOT_RUNNING: &str = "Not running";

fn engine_failed(status: &str) -> bool {
    !status.is_empty()
        && status != NOT_RUNNING
        && !["ready on", "downloading", "loading"].iter().any(|k| status.starts_with(k))
}

/// "model load failed…" -> "Model load failed…".
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn engine_running() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class: Vec<u16> = config::ENGINE_CLASS.encode_utf16().chain(Some(0)).collect();
    unsafe { !FindWindowW(class.as_ptr(), std::ptr::null()).is_null() }
}

// -------------------------------------------------------------- widgets ----


/// A page's sections: names in a row, the open one underlined. True when it changed.
fn tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    const H: f32 = 36.0;
    let before = *value;
    let avail = ui.available_width();
    // Closer together when the window is narrow or the names are long.
    let names: f32 = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), semi(14.5), p.ink).size().x).sum();
    let gap = ((avail - names) / (options.len().max(2) - 1) as f32).clamp(10.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(vec2(avail, H), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let mut x = rect.left();
    for (v, l) in options {
        let on = before == *v;
        // As wide as in bold, so nothing moves when another one opens.
        let w = ui.painter().layout_no_wrap(l.to_string(), semi(14.5), p.ink).size().x;
        let r = egui::Rect::from_min_size(pos2(x, rect.top()), vec2(w, H));
        let id = ui.scope_id().with(("tab", *l));
        let resp = ui.interact(r.expand2(vec2(gap / 2.0, 0.0)), id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, *l));
        let color = if on { p.ink } else { lerp_color(p.muted, p.ink, hover_fade(ui, id, resp.hovered())) };
        ui.painter().text(pos2(r.center().x, r.center().y - 3.0), egui::Align2::CENTER_CENTER, *l, if on { semi(14.5) } else { body(14.5) }, color);
        if on {
            ui.painter().rect_filled(egui::Rect::from_min_max(pos2(r.left(), r.bottom() - 2.5), r.max), CornerRadius::same(1), p.ink);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r.expand2(vec2(5.0, -4.0)), CornerRadius::same(6), Stroke::new(1.5, p.ink), egui::StrokeKind::Middle);
        }
        if resp.clicked() {
            *value = *v;
        }
        x += w + gap;
    }
    *value != before
}

/// The small (i) after a setting's name: the full story, on hover or keyboard focus.
fn info_mark(ui: &mut egui::Ui, p: &Palette, detail: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::Help);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, detail));
    let color = lerp_color(p.faint, p.ink, hover_fade(ui, resp.id, resp.hovered() || resp.has_focus()));
    let c = rect.center() + vec2(0.0, 1.0);
    ui.painter().circle_stroke(c, 6.5, Stroke::new(1.2, color));
    ui.painter().circle_filled(c + vec2(0.0, -2.9), 0.9, color);
    ui.painter().line_segment([c + vec2(0.0, -0.7), c + vec2(0.0, 3.4)], Stroke::new(1.3, color));
    focus_ring(ui, &resp, rect.shrink(2.0), 9, p.ink);
    let show = |ui: &mut egui::Ui| {
        ui.set_max_width(300.0);
        ui.label(RichText::new(detail).font(body(13.0)));
    };
    // Screenshots: the first one on the page is open.
    let shot = ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("shot-tip"))).is_some();
    if resp.has_focus() || shot {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), resp.id, &resp).show(show);
    } else {
        // At once: you pointed at it to read it.
        let mut tip = egui::Tooltip::for_enabled(&resp);
        tip.popup = tip.popup.open(resp.hovered());
        tip.show(show);
    }
}

/// A row of choices; the chosen one is filled.
fn segmented<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let before = *value;
    segmented_clicked(ui, p, value, options);
    *value != before
}

/// Like [`segmented`], but returns the option clicked, even the one already chosen.
fn segmented_clicked<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> Option<usize> {
    let mut clicked = None;
    let font = body(13.5);
    let pad = 14.0;
    let h = 30.0;
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), p.ink).size().x + pad * 2.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, h), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(rect, CornerRadius::same(8), p.bg, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let mut x = rect.left() + 2.0;
    for (i, ((v, l), w)) in options.iter().zip(widths).enumerate() {
        let r = egui::Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(w, h - 4.0));
        let id = ui.scope_id().with(("seg", l));
        let resp = ui.interact(r, id, Sense::click());
        let on = *value == *v;
        let t = hover_fade(ui, id, resp.hovered() && !on);
        if on {
            painter.rect_filled(r, CornerRadius::same(6), p.ink);
        } else if t > 0.0 {
            painter.rect_filled(r, CornerRadius::same(6), p.hover.gamma_multiply(t));
        }
        let color = if on { p.bg } else { p.ink };
        painter.text(r.center(), egui::Align2::CENTER_CENTER, *l, font.clone(), color);
        if resp.has_focus() {
            // Inside the control's outline, so it isn't clipped; on the filled one, in its own ink.
            painter.rect_stroke(r.shrink(1.5), CornerRadius::same(5), Stroke::new(1.5, if on { p.bg } else { p.ink }), egui::StrokeKind::Middle);
        }
        if resp.clicked() {
            *value = *v;
            clicked = Some(i);
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = resp;
        x += w;
    }
    clicked
}

fn switch(ui: &mut egui::Ui, p: &Palette, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
    }
    // The knob slides and the track colour follows it.
    let t = ui.ctx().animate_bool_with_time_and_easing(resp.id, *on, MOTION, egui::emath::easing::cubic_out);
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, CornerRadius::same(11), lerp_color(p.line, p.ink, t));
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    painter.circle_filled(pos2(x, rect.center().y), 8.0, lerp_color(Color32::WHITE, p.bg, t));
    focus_ring(ui, &resp, rect, 13, p.ink);
    resp.clicked()
}

/// A small round play button (a drawn triangle, so it never depends on the font).
fn play_button(ui: &mut egui::Ui, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter_at(rect.expand(1.0));
    if resp.hovered() {
        painter.circle_filled(rect.center(), 13.0, p.line);
    }
    let c = rect.center() + vec2(1.0, 0.0);
    let tri = vec![pos2(c.x - 4.0, c.y - 5.5), pos2(c.x + 5.5, c.y), pos2(c.x - 4.0, c.y + 5.5)];
    painter.add(egui::Shape::convex_polygon(tri, p.ink, Stroke::NONE));
    focus_ring(ui, &resp, rect, 13, p.ink);
    resp
}

/// Keyboard focus: a thin ring just outside the control.
fn focus_ring(ui: &egui::Ui, resp: &egui::Response, rect: egui::Rect, radius: u8, color: Color32) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.5), CornerRadius::same(radius), Stroke::new(1.5, color), egui::StrokeKind::Middle);
    }
}

/// Plain text button: quiet until hovered.
fn text_button(ui: &mut egui::Ui, p: &Palette, label: &str, color: Color32) -> bool {
    text_button_ex(ui, p, label, color, 13.0, true).clicked()
}

/// [`text_button`] at any size. When not `visible` it still takes its place and
/// can be reached with Tab: it draws itself only once it has keyboard focus.
fn text_button_ex(ui: &mut egui::Ui, p: &Palette, label: &str, color: Color32, size: f32, visible: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), body(size), color);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 8.0), Sense::click());
    let show = visible || resp.has_focus();
    if !show {
        return resp;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = hover_fade(ui, resp.id, resp.hovered());
    if t > 0.0 {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.hover.gamma_multiply(t));
    }
    ui.painter().galley(rect.min + vec2(7.0, 4.0), galley, color);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.shrink(0.5), CornerRadius::same(6), Stroke::new(1.5, color), egui::StrokeKind::Middle);
    }
    resp
}

/// Small text link with no padding (lines up with the text above it); underlined on hover.
fn link(ui: &mut egui::Ui, label: &str, color: Color32, size: f32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), body(size), color);
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().galley(rect.min, galley, color);
    if resp.hovered() || resp.has_focus() {
        ui.painter().line_segment([rect.left_bottom() + vec2(0.0, 0.5), rect.right_bottom() + vec2(0.0, 0.5)], Stroke::new(1.0, color));
    }
    focus_ring(ui, &resp, rect, 4, color);
    resp
}

/// Solid button for the one main action on a page.
fn primary(ui: &mut egui::Ui, p: &Palette, label: &str, enabled: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), semi(13.5), p.bg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    let t = hover_fade(ui, resp.id, enabled && resp.hovered());
    let fill = if !enabled { p.subtle } else { lerp_color(p.ink, p.ink.gamma_multiply(0.85), t) };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.bg);
    focus_ring(ui, &resp, rect, 10, p.ink);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn field(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32, id: &str) -> egui::Response {
    ui.add(
        TextEdit::singleline(text)
            .id(egui::Id::NULL.with(id))
            .hint_text(hint)
            .desired_width(width)
            .margin(Margin::symmetric(12, 9))
            .font(body(14.0)),
    )
}

/// A filled, rounded button in any two colours (used on the inverted update banner).
fn solid(ui: &mut egui::Ui, label: &str, fill: Color32, ink: Color32) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), semi(13.5), ink);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(rect, CornerRadius::same(8), if resp.hovered() { fill.gamma_multiply(0.88) } else { fill });
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    focus_ring(ui, &resp, rect, 10, fill);
    resp.clicked()
}

fn page_title(ui: &mut egui::Ui, p: &Palette, title: &str, line: &str) {
    ui.label(RichText::new(title).font(bold(28.0)).color(p.ink));
    if !line.is_empty() {
        ui.add_space(0.0);
        ui.add(egui::Label::new(RichText::new(line).font(body(14.0)).color(p.muted)).wrap());
        ui.add_space(20.0);
    } else {
        ui.add_space(8.0);
    }
}

fn hairline(ui: &mut egui::Ui, p: &Palette) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, p.line);
}

/// A raised, rounded surface that takes the full width.
fn card<R>(ui: &mut egui::Ui, p: &Palette, margin: Margin, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Settings that belong together: a small heading (if any) and one card holding the rows.
fn group(ui: &mut egui::Ui, p: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    if !title.is_empty() {
        ui.label(RichText::new(title).font(semi(13.0)).color(p.muted));
        ui.add_space(2.0);
    }
    card(ui, p, Margin::symmetric(20, 0), add);
    ui.add_space(26.0);
}

/// A settings row inside a group: name and one short line on the left, the
/// control on the right. `detail` is the full story, behind an (i); "" for none. Rows after the first get a divider above them.
/// When the window is too narrow for both side by side, the control goes under
/// the text. (The control's width is measured each frame and used the next.)
fn setting_row(ui: &mut egui::Ui, p: &Palette, first: bool, name: &str, help: &str, detail: &str, control: impl FnOnce(&mut egui::Ui)) {
    if !first {
        hairline(ui, p);
    }
    ui.add_space(14.0);
    let id = egui::Id::NULL.with(("setting-row-width", name));
    let control_w: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let avail = ui.available_width();
    let text_w = (avail - control_w - 24.0).min(380.0);
    let stacked = control_w > 0.0 && text_w < 180.0;
    let text = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            // Only as tall as the name, so its line sits close under it.
            ui.spacing_mut().interact_size.y = 18.0;
            ui.label(RichText::new(name).font(semi(14.5)).color(p.ink));
            if !detail.is_empty() {
                info_mark(ui, p, detail);
            }
        });
        ui.add(egui::Label::new(RichText::new(help).font(body(13.0)).color(p.muted)).wrap());
    };
    let measured = if stacked {
        ui.vertical(|ui| {
            ui.set_width(avail);
            text(ui);
        });
        ui.add_space(4.0);
        ui.horizontal(control).response.rect.width()
    } else {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(text_w.max(120.0));
                text(ui);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), control).response.rect.width()
        })
        .inner
    };
    if (measured - control_w).abs() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, measured));
        ui.ctx().request_repaint();
    }
    ui.add_space(14.0);
}

/// Whether a row's actions should show: the pointer was over it, or one of its
/// controls had keyboard focus, last frame.
fn row_active(ui: &egui::Ui, id: egui::Id) -> bool {
    ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false)
}

fn set_row_active(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, focus: bool) {
    // Up to the right edge of the card, so moving to the buttons doesn't hide them.
    let over = ui.rect_contains_pointer(egui::Rect::from_min_max(rect.min, pos2(ui.max_rect().right(), rect.max.y)));
    let active = over || focus;
    if active != row_active(ui, id) {
        ui.ctx().data_mut(|d| d.insert_temp(id, active));
        ui.ctx().request_repaint();
    }
}

// ---------------------------------------------------------------- pages ----

impl Hub {
    /// The engine stopped on an error: say so at the top of Home, in its words.
    fn engine_error(&self, ui: &mut egui::Ui) {
        let p = self.p;
        if !engine_failed(&self.status) {
            return;
        }
        card(ui, &p, Margin { left: 24, right: 18, top: 18, bottom: 18 }, |ui| {
            ui.label(RichText::new(t("Sussurro can't dictate right now")).font(semi(15.0)).color(p.ink));
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(sentence(&self.status)).font(body(13.5)).color(p.muted)).wrap());
        });
        ui.add_space(14.0);
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, t("Home"), "");
        self.engine_error(ui);
        self.voice_card(ui);
        ui.add_space(16.0);

        // Three numbers; each counts up from its old value when it changes.
        let s = self.stats;
        let gap = 12.0;
        let w = (ui.available_width() - gap * 2.0) / 3.0;
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 86.0), Sense::hover());
        for (i, (n, label)) in [(s.today as f32, t("words today")), (s.week as f32, t("this week")), (s.wpm.round() as f32, t("words a minute"))].into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(row.min + vec2(i as f32 * (w + gap), 0.0), vec2(w, row.height()));
            let shown = ui.ctx().animate_value_with_time(egui::Id::NULL.with(("stat", i)), n, 0.2);
            ui.painter().rect(rect, CornerRadius::same(14), p.card, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            let num = ui.painter().layout_no_wrap(thousands(shown.round().max(0.0) as usize), semi(30.0), p.ink);
            let lab = ui.painter().layout_no_wrap(label.to_string(), body(13.0), p.muted);
            let top = rect.top() + (rect.height() - num.size().y - 2.0 - lab.size().y) / 2.0;
            ui.painter().galley(pos2(rect.left() + 16.0, top), num.clone(), p.ink);
            ui.painter().galley(pos2(rect.left() + 16.0, top + num.size().y + 2.0), lab, p.muted);
        }
        ui.add_space(12.0);
        if s.total > 0 {
            let mut line = if s.total == 1 { t("1 word in total.").to_string() } else { tf!("{n} words in total.", n = thousands(s.total)) };
            if s.wpm > 0.0 {
                line += &tf!(" Compared with typing at {wpm} words a minute, that's {time} saved.", wpm = format!("{:.0}", history::TYPING_WPM), time = minutes_text(s.minutes_saved));
            }
            ui.add(egui::Label::new(RichText::new(line).font(body(14.0)).color(p.muted)).wrap());
        }
        ui.add_space(14.0);
        ui.label(RichText::new(t("Recent")).font(semi(13.0)).color(p.muted));
        ui.add_space(0.0);
        // The newest first: click a row (or its Copy) to copy what you said.
        let recent: Vec<Entry> = self.history.iter().rev().take(5).cloned().collect();
        if recent.is_empty() {
            ui.label(RichText::new(t("What you dictate will show up here. Click a line to copy it.")).font(body(13.5)).color(p.muted));
        } else {
            card(ui, &p, Margin::symmetric(16, 0), |ui| {
                for (i, e) in recent.iter().enumerate() {
                    self.history_row(ui, e, false, i == 0);
                }
            });
        }
        ui.add_space(12.0);
    }

    /// The card at the top of Home: the talk key as keycaps and a row of bars that
    /// move with your voice while you hold the key, and rest in a calm shape otherwise.
    fn voice_card(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
        let painter = ui.painter_at(rect.expand(1.0));
        painter.rect(rect, CornerRadius::same(16), p.card, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        let listening = self.phase == "listening";
        let talk_keys = self.talk_keys();
        let (title, before, keys, after): (&str, &str, &[&str], &str) = if !self.engine_running {
            (t("Sussurro is off"), t("Open Sussurro from the Start menu to dictate."), &[], "")
        } else if listening {
            (t("Listening"), t("Let go of"), &talk_keys, t("when you're done"))
        } else if self.phase == "working" {
            (t("Writing it down"), t("It goes where your cursor is."), &[], "")
        } else if engine_failed(&self.status) {
            (t("Something went wrong"), t("Sussurro couldn't start. Restart it from the Start menu."), &[], "")
        } else if self.status.starts_with("downloading") || self.status.starts_with("loading") || self.status.is_empty() {
            (t("Getting ready"), t("The speech model is loading. It takes a moment the first time."), &[], "")
        } else {
            (t("Ready when you are"), t("Hold"), &talk_keys, t("talk, let go"))
        };
        let tg = painter.layout_no_wrap(title.to_string(), semi(26.0), p.ink);
        let line_h = 30.0;
        let block = tg.size().y + 10.0 + line_h;
        let left = rect.left() + 22.0;
        let top = rect.center().y - block / 2.0;
        let text_w = tg.size().x.max(key_sentence(&painter, &p, before, keys, after, pos2(left, 0.0), true));
        painter.galley(pos2(left, top), tg, p.ink);
        key_sentence(&painter, &p, before, keys, after, pos2(left, top + block - line_h / 2.0), false);
        // As many bars as fit next to the text (all 30 at the usual width).
        let room = rect.right() - 22.0 - (left + text_w + 24.0);
        let n = ((room + 4.0) / 8.0).floor().clamp(0.0, WAVE_N as f32) as usize;
        if n >= 8 {
            let bars = egui::Rect::from_min_max(pos2(rect.right() - 22.0 - n as f32 * 8.0, rect.center().y - 28.0), pos2(rect.right() - 22.0, rect.center().y + 28.0));
            wave_bars(&painter, &p, bars, &self.wave_shown[WAVE_N - n..], listening);
        }
    }

    /// One dictation. Click (or Enter on) the row to copy it; click a word to fix
    /// it. The app it went to sits on the right; Copy (and Delete) take its place
    /// while the pointer is over the row or one of them has keyboard focus.
    fn history_row(&mut self, ui: &mut egui::Ui, e: &Entry, deletable: bool, first: bool) {
        let p = self.p;
        ui.spacing_mut().item_spacing.y = 0.0;
        if !first {
            hairline(ui, &p);
        }
        let row_id = egui::Id::NULL.with(("history-row", e.t, deletable));
        let show = row_active(ui, row_id) || self.shot_hover.is_some_and(|(t, _)| t == e.t);
        let mut copy = false;
        let mut delete = false;
        let mut focus = false;
        let right_w = if deletable { 124.0 } else { 70.0 };
        let resp = ui
            .scope_builder(egui::UiBuilder::new().id_salt(row_id).sense(Sense::click()), |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.vertical(|ui| {
                        ui.set_width(38.0);
                        ui.add_space(13.0);
                        ui.add(egui::Label::new(RichText::new(clock(e.t)).font(body(13.0)).color(p.muted)).selectable(false));
                    });
                    let w = (ui.available_width() - right_w - 16.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        ui.add_space(12.0);
                        self.row_text(ui, e, deletable, row_id, w);
                        ui.add_space(12.0);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(right_w);
                        ui.add_space(if show { 9.0 } else { 14.0 });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if deletable {
                                let d = text_button_ex(ui, &p, t("Delete"), p.muted, 13.0, show);
                                focus |= d.has_focus();
                                delete |= d.clicked();
                            }
                            let c = text_button_ex(ui, &p, t("Copy"), p.ink, 13.0, show);
                            focus |= c.has_focus();
                            copy |= c.clicked();
                            if !show && !e.app.is_empty() {
                                // Under the (invisible) buttons' place: the app's name, right-aligned.
                                let g = ui.painter().layout_no_wrap(e.app.clone(), body(12.0), p.muted);
                                let rect = ui.max_rect();
                                let x = (rect.right() - g.size().x).max(rect.left());
                                ui.painter().with_clip_rect(rect).galley(pos2(x, rect.top() + 1.0), g, p.muted);
                            }
                        });
                    });
                });
            })
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.has_focus() {
            ui.painter().rect_stroke(resp.rect.expand2(vec2(8.0, -1.0)), CornerRadius::same(6), Stroke::new(1.5, p.ink), egui::StrokeKind::Middle);
        }
        set_row_active(ui, row_id, resp.rect, focus || resp.has_focus());
        if copy || resp.clicked() {
            ui.ctx().copy_text(e.text.clone());
            self.flash(t("Copied"));
        }
        if delete {
            history::delete(e.t, &e.text);
            let ctx = ui.ctx().clone();
            self.poll(&ctx, true);
            self.flash(t("Deleted"));
        }
    }

    /// A dictation's text, each word clickable without changing how it looks or
    /// wraps: the word under the pointer gets a soft rounded mark, a click opens
    /// the fix popover under it, and dragging across words (or Shift+click with
    /// the popover open) takes in up to three neighbours. Space around the words
    /// stays the row's, so clicking it still copies.
    fn row_text(&mut self, ui: &mut egui::Ui, e: &Entry, deletable: bool, row_id: egui::Id, width: f32) {
        let p = self.p;
        let galley = ui.painter().layout_job(egui::text::LayoutJob::simple(e.text.clone(), body(14.0), p.ink, width));
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        let open = self.fixing.as_ref().filter(|f| f.t == e.t && f.deletable == deletable && f.text == e.text).map(|f| (f.a, f.b));
        let drag = self.fix_drag.as_ref().filter(|d| d.t == e.t && d.deletable == deletable).map(|d| (d.anchor, d.cur));
        let shot_word = self.shot_hover.filter(|(t, _)| *t == e.t).map(|(_, w)| w);
        // Words are measured only for the row under the pointer (or one being fixed).
        let busy = open.is_some() || drag.is_some() || shot_word.is_some();
        let boxes = if ui.is_rect_visible(rect) && (busy || ui.rect_contains_pointer(rect.expand(4.0))) { word_boxes(&galley, rect.min, &fix::spans(&e.text)) } else { None };
        let Some(boxes) = boxes else {
            ui.painter().galley(rect.min, galley, p.ink);
            return;
        };
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let under = pointer.and_then(|q| boxes.iter().position(|b| b.iter().any(|r| r.expand2(vec2(2.0, 0.0)).contains(q))));
        // Interactive only where needed: the word under the pointer and, while
        // dragging, the word it started on (so the press stays with it).
        let mut live: Vec<usize> = under.into_iter().collect();
        if let Some((anchor, _)) = drag {
            if !live.contains(&anchor) {
                live.push(anchor);
            }
        }
        let mut hovered = shot_word;
        let mut clicked = None;
        let mut pressed_on = None;
        for &k in &live {
            for (j, r) in boxes[k].iter().enumerate() {
                let resp = ui.interact(r.expand2(vec2(2.0, 0.0)), row_id.with(("word", k, j)), Sense::CLICK | Sense::DRAG);
                if resp.hovered() {
                    hovered = Some(k);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    clicked = Some(k);
                }
                if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
                    pressed_on = Some(k);
                }
            }
        }
        let (down, released, shift) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_released(), i.modifiers.shift));
        let reach = FIX_MAX_WORDS - 1;
        // Dragging: the selection runs from where it started to the word under the pointer.
        let mut dragged = None;
        if let Some(k) = pressed_on {
            self.fix_drag = Some(FixDrag { t: e.t, deletable, anchor: k, cur: k });
        } else if let Some((anchor, _)) = drag {
            let cur = under.map(|u| u.clamp(anchor.saturating_sub(reach), anchor + reach)).unwrap_or(drag.map(|d| d.1).unwrap_or(anchor));
            if down {
                if let Some(d) = self.fix_drag.as_mut() {
                    d.cur = cur;
                }
            } else if released {
                self.fix_drag = None;
                if cur != anchor {
                    dragged = Some((anchor.min(cur), anchor.max(cur)));
                }
            }
        }
        // Marks under the text: the words being fixed, then the one under the pointer.
        let card = p.card;
        let sel_fill = lerp_color(card, p.ink, if self.dark { 0.17 } else { 0.12 });
        let hover_fill = lerp_color(card, p.ink, if self.dark { 0.10 } else { 0.07 });
        let live_drag = self.fix_drag.as_ref().filter(|d| d.t == e.t && d.deletable == deletable && d.cur != d.anchor).map(|d| (d.anchor.min(d.cur), d.anchor.max(d.cur)));
        let selected = live_drag.or(open);
        if let Some((a, b)) = selected {
            for r in line_boxes(&boxes, a, b) {
                ui.painter().rect_filled(r.expand2(vec2(3.0, 0.0)), CornerRadius::same(5), sel_fill);
            }
        }
        let fade_id = row_id.with("word-hover");
        let t = ui.ctx().animate_bool_with_time(fade_id, hovered.is_some(), 0.12);
        if let Some(k) = hovered.or(ui.ctx().data(|d| d.get_temp::<usize>(fade_id))) {
            if hovered.is_some() {
                ui.ctx().data_mut(|d| d.insert_temp(fade_id, k));
            }
            let in_sel = selected.is_some_and(|(a, b)| (a..=b).contains(&k));
            if !in_sel && k < boxes.len() && t > 0.0 {
                for r in &boxes[k] {
                    ui.painter().rect_filled(r.expand2(vec2(3.0, 0.0)), CornerRadius::same(5), lerp_color(card, hover_fill, t));
                }
            }
        }
        ui.painter().galley(rect.min, galley, p.ink);
        // Keep the popover under its words while the page scrolls.
        if let (Some((a, b)), Some(f)) = (open, self.fixing.as_mut()) {
            f.anchor = line_boxes(&boxes, a, b).last().copied();
            f.row = rect;
        }
        let words = fix::spans(&e.text);
        if let Some(k) = clicked {
            match (open, shift) {
                // Shift+click a neighbour: fix it together with the words already picked.
                (Some((a, b)), true) => {
                    let (a, b) = if k < a { (k, b.min(k + reach)) } else { (a.max(k.saturating_sub(reach)), b.max(k)) };
                    self.open_fix(e, deletable, &words, a, b, rect);
                }
                _ => self.open_fix(e, deletable, &words, k, k, rect),
            }
        } else if let Some((a, b)) = dragged {
            self.open_fix(e, deletable, &words, a, b, rect);
        }
        // Just opened: place it now, or fix_popover (later this frame) finds no
        // anchor, takes the row for scrolled away and closes it at once.
        if let Some(f) = self.fixing.as_mut().filter(|f| f.t == e.t && f.deletable == deletable && f.anchor.is_none()) {
            f.anchor = line_boxes(&boxes, f.a, f.b).last().copied();
            f.row = rect;
        }
    }

    fn open_fix(&mut self, e: &Entry, deletable: bool, words: &[fix::Span], a: usize, b: usize, row: egui::Rect) {
        let Some(range) = fix::selection(words, a, b) else { return };
        self.fixing = Some(FixPop { t: e.t, text: e.text.clone(), deletable, a, b, field: e.text[range].to_string(), anchor: None, row, fresh: FOCUS_TRIES });
    }

    /// The popover that fixes the picked words: a field holding them, selected,
    /// so you just type the right spelling; Enter or "Fix" applies it, Esc or a
    /// click elsewhere closes it.
    fn fix_popover(&mut self, ctx: &egui::Context, page_rect: egui::Rect) {
        let p = self.p;
        let dark = self.dark;
        let Some(f) = self.fixing.as_mut() else { return };
        // The row wasn't drawn (another page) or scrolled out of sight: close.
        let anchor = match f.anchor.take() {
            Some(a) if page_rect.intersects(a) => a,
            _ => {
                self.fixing = None;
                return;
            }
        };
        let field_id = egui::Id::NULL.with("fix-field");
        if f.fresh > 0 {
            let mut st = egui::text_edit::TextEditState::load(ctx, field_id).unwrap_or_default();
            let n = f.field.chars().count();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
            st.store(ctx, field_id);
            if ctx.memory(|m| m.has_focus(field_id)) && f.fresh < FOCUS_TRIES {
                f.fresh = 0;
            } else {
                f.fresh -= 1;
                ctx.memory_mut(|m| m.request_focus(field_id));
            }
        }
        let words = fix::spans(&f.text);
        let misheard = fix::selection(&words, f.a, f.b).map(|r| f.text[r].to_string()).unwrap_or_default();
        let correct = fix::clean(&f.field);
        let changed = !correct.is_empty() && correct != misheard;
        let known = self.words.words.iter().any(|w| w.phrase.eq_ignore_ascii_case(&correct) || w.replacement.eq_ignore_ascii_case(&correct));
        let hint = if !changed || known || fix::dictionary_entry(&misheard, &correct, &self.words).is_some() {
            t("Sussurro will spell it this way from now on.")
        } else {
            t("Fixes this dictation only: it's an everyday word.")
        };
        // Under the words, or above them when there's no room below.
        let size_id = egui::Id::NULL.with("fix-pop-size");
        let size: egui::Vec2 = ctx.data(|d| d.get_temp(size_id)).unwrap_or(vec2(322.0, 96.0));
        let screen = ctx.content_rect();
        let below = anchor.bottom() + 8.0;
        let above = anchor.top() - 8.0 - size.y;
        let y = if below + size.y > screen.bottom() - 10.0 && above > page_rect.top() { above } else { below };
        // The typed text starts right under the word (frame margin + field margin + the mark's pad).
        let x = (anchor.left() - 25.0).min(screen.right() - size.x - 12.0).max(page_rect.left() + 8.0);
        let mut apply = false;
        let field_w = 296.0;
        let area = egui::Area::new(egui::Id::NULL.with("fix-pop"))
            .order(egui::Order::Foreground)
            // Opens at full strength: a half-faded card would let the list show through it.
            .fade_in(false)
            .fixed_pos(pos2(x, y))
            .show(ctx, |ui| {
                Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(12))
                    .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(if dark { 110 } else { 30 }) })
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(field_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let button_w = ui.painter().layout_no_wrap(t("Fix").into(), semi(13.5), p.bg).size().x + 28.0;
                            let resp = ui.add(
                                TextEdit::singleline(&mut f.field)
                                    .id(field_id)
                                    .desired_width(field_w - button_w - 8.0 - 20.0)
                                    .margin(Margin::symmetric(10, 7))
                                    .font(body(14.0)),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                apply = true;
                            }
                            if primary(ui, &p, t("Fix"), changed) {
                                apply = true;
                            }
                        });
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(RichText::new(hint).font(body(12.5)).color(p.muted)).wrap());
                    });
            });
        let pop = area.response.rect;
        ctx.data_mut(|d| d.insert_temp(size_id, pop.size()));
        let row = f.row;
        let (escape, pressed, at, shift) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.pointer.any_pressed(), i.pointer.interact_pos(), i.modifiers.shift));
        // A press outside closes it, except Shift on the same text (adds a word).
        let outside = pressed && at.is_some_and(|q| !pop.contains(q) && !(shift && row.contains(q)));
        if apply && changed {
            self.apply_fix(ctx);
        } else if apply || escape || outside {
            self.fixing = None;
        }
    }

    /// Fixes the words in the dictation (in place), adds the right spelling to the
    /// dictionary when the rules allow, and says so with Undo (and "Fix all" when
    /// other dictations have the same mistake).
    fn apply_fix(&mut self, ctx: &egui::Context) {
        let Some(f) = self.fixing.take() else { return };
        let words = fix::spans(&f.text);
        let Some(range) = fix::selection(&words, f.a, f.b) else { return };
        let misheard = f.text[range.clone()].to_string();
        let correct = fix::clean(&f.field);
        if correct.is_empty() || correct == misheard {
            return;
        }
        let new_text = fix::apply(&f.text, range, &correct);
        if history::replace_texts(&[(f.t, f.text.clone(), new_text.clone())]) == 0 {
            self.poll(ctx, true);
            self.flash_error(t("Couldn't fix it: that dictation changed meanwhile. Try again."));
            return;
        }
        // From disk first: the engine may have learned a word since.
        let mut dict = Words::load();
        let added = fix::dictionary_entry(&misheard, &correct, &dict);
        if let Some(w) = &added {
            dict.words.insert(0, w.clone());
            dict.save();
            self.words_seen = Words::modified();
        }
        self.words = dict;
        self.poll(ctx, true);
        let others = fix::others(self.history.iter().map(|e| (e.t, e.text.as_str())), f.t, &misheard, &correct);
        if !self.settings.tip_fix_seen {
            self.settings.tip_fix_seen = true;
            self.save_settings_quietly();
        }
        let shown = added.as_ref().map(|_| correct.clone());
        self.notice = Some(fix_notice(shown.as_deref(), FixUndo { changed: vec![(f.t, f.text, new_text)], added, others }));
    }

    /// "Fix all": the same fix in the other dictations that have the mistake.
    fn fix_all(&mut self, ctx: &egui::Context, mut rec: FixUndo) {
        let n = history::replace_texts(&rec.others);
        rec.changed.append(&mut rec.others);
        self.poll(ctx, true);
        let text = if n == 1 { t("Fixed 1 more dictation").to_string() } else { tf!("Fixed {n} more dictations", n = n) };
        self.notice = Some(Notice { text, at: Instant::now(), error: false, undo: Vec::new(), fix: Some(Box::new(rec)) });
    }

    /// Undo: the dictations get their old text back and the dictionary entry goes.
    fn undo_fix(&mut self, ctx: &egui::Context, rec: &FixUndo) {
        let back: Vec<(i64, String, String)> = rec.changed.iter().map(|(t, before, after)| (*t, after.clone(), before.clone())).collect();
        history::replace_texts(&back);
        if let Some(w) = &rec.added {
            let mut dict = Words::load();
            if let Some(i) = dict.words.iter().position(|x| x == w) {
                dict.words.remove(i);
                dict.save();
                self.words_seen = Words::modified();
            }
            self.words = dict;
        }
        self.poll(ctx, true);
        self.flash(t("Undone"));
    }

    /// The one-time tip above the History list.
    fn fix_tip(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let mut dismiss = false;
        Frame::new()
            .stroke(Stroke::new(1.0, p.line))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin { left: 14, right: 6, top: 4, bottom: 4 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t("Tip: click any word to fix how it's spelled.")).font(body(13.0)).color(p.muted));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        dismiss = text_button(ui, &p, t("Got it"), p.ink);
                    });
                });
            });
        ui.add_space(18.0);
        if dismiss {
            self.settings.tip_fix_seen = true;
            self.save_settings_quietly();
        }
    }

    fn history_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let n = self.history.len();
        let line = if !self.settings.keep_history {
            t("History is switched off in Settings, so new dictations aren't saved.").to_string()
        } else if n == 0 {
            t("Everything you dictate is kept here, on this PC only.").to_string()
        } else if n == 1 {
            t("1 dictation, kept on this PC only.").to_string()
        } else {
            tf!("{n} dictations, kept on this PC only.", n = thousands(n))
        };
        page_title(ui, &p, t("History"), &line);
        if n == 0 {
            let keys = self.talk_keys();
            let draw = |painter: &egui::Painter, c: egui::Pos2| {
                let w = key_sentence(painter, &p, "", &keys, "", pos2(0.0, 0.0), true);
                key_sentence(painter, &p, "", &keys, "", pos2(c.x - w / 2.0, c.y), false);
            };
            let line = if keys.len() > 1 {
                t("Hold the keys anywhere and talk. Everything you dictate shows up here, on this PC only.")
            } else {
                t("Hold the key anywhere and talk. Everything you dictate shows up here, on this PC only.")
            };
            if empty_state(ui, &p, draw, 32.0, t("Nothing said yet"), line, t("Try it now")) {
                // Home shows the key and moves with your voice; the toast says what to do.
                self.go(Page::Home);
                self.flash(&self.talk_hint());
            }
            return;
        }
        if self.confirm_clear && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_clear = false;
        }
        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 200.0).clamp(160.0, 320.0);
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .id(egui::Id::NULL.with(SEARCH_ID))
                    .hint_text(t("Search what you said"))
                    .desired_width(search_w)
                    .margin(Margin::symmetric(12, 9))
                    .font(body(14.0)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if n > 0 {
                    if self.confirm_clear {
                        if text_button(ui, &p, t("Cancel"), p.muted) {
                            self.confirm_clear = false;
                        }
                        if text_button(ui, &p, t("Yes, delete everything"), p.live) {
                            history::clear();
                            self.confirm_clear = false;
                            let ctx = ui.ctx().clone();
                            self.poll(&ctx, true);
                            self.flash(t("History cleared"));
                        }
                    } else if text_button(ui, &p, t("Clear history"), p.muted) {
                        self.confirm_clear = true;
                    }
                }
            });
        });
        ui.add_space(20.0);
        if !self.settings.tip_fix_seen {
            self.fix_tip(ui);
        }
        // The filtered, day-grouped list is rebuilt only when the history, the
        // search, the day or the page size changes.
        let q = self.search.trim().to_lowercase();
        let key = (self.history_version, q.clone(), self.today_day, self.history_limit);
        if self.list.key.as_ref() != Some(&key) {
            let mut matches = 0;
            let mut days: Vec<(String, Vec<Entry>)> = Vec::new();
            for e in self.history.iter().rev() {
                if !(q.is_empty() || e.text.to_lowercase().contains(&q) || e.app.to_lowercase().contains(&q)) {
                    continue;
                }
                matches += 1;
                if matches > self.history_limit {
                    continue;
                }
                // Consecutive entries from the same day share one card.
                let d = day_label(e.t, self.today_day);
                match days.last_mut() {
                    Some((day, items)) if *day == d => items.push(e.clone()),
                    _ => days.push((d, vec![e.clone()])),
                }
            }
            self.list = ListCache { key: Some(key), days, matches };
        }
        if self.list.matches == 0 && n > 0 {
            ui.label(RichText::new(tf!("Nothing you said matches “{q}”.", q = self.search.trim())).color(p.muted));
        }
        let list = std::mem::take(&mut self.list);
        ui.scope(|ui| {
            for (day, items) in &list.days {
                ui.label(RichText::new(day).font(semi(13.0)).color(p.muted));
                ui.add_space(2.0);
                card(ui, &p, Margin::symmetric(18, 0), |ui| {
                    for (i, e) in items.iter().enumerate() {
                        self.history_row(ui, e, true, i == 0);
                    }
                });
                ui.add_space(22.0);
            }
        });
        let shown = list.matches.min(self.history_limit);
        if list.matches > shown {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("Showing the newest {shown} of {total}.", shown = thousands(shown), total = thousands(list.matches))).font(body(13.0)).color(p.muted));
                if text_button(ui, &p, t("Show more"), p.ink) {
                    self.history_limit += PAGE_STEP;
                }
            });
            ui.add_space(12.0);
        }
        // After a delete or "Show more" its key no longer matches, so it's rebuilt next frame.
        self.list = list;
    }

    fn dictionary(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(
            ui,
            &p,
            t("Dictionary"),
            t("Names, slang and rare words, spelled the way you want them. Sussurro gives these to the speech model and fixes them after."),
        );
        let mut add = false;
        card(ui, &p, Margin::same(16), |ui| {
            ui.horizontal(|ui| {
                let button_w = ui.painter().layout_no_wrap(t("Add word").into(), semi(13.5), p.bg).size().x + 28.0;
                let w = ((ui.available_width() - button_w - ui.spacing().item_spacing.x * 2.0) / 2.0).max(100.0);
                let r1 = field(ui, &mut self.new_word, t("Word or phrase, e.g. Kubernetes"), w, WORD_FIELD);
                let r2 = field(ui, &mut self.new_replacement, t("Write instead (optional)"), w, "dict-replacement");
                let enter = (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if primary(ui, &p, t("Add word"), !self.new_word.trim().is_empty()) || (enter && !self.new_word.trim().is_empty()) {
                    add = true;
                }
            });
        });
        if add {
            let phrase = self.new_word.trim().to_string();
            // From disk first: the engine may have learned a word since.
            self.words = Words::load();
            self.words.words.retain(|w| !w.phrase.eq_ignore_ascii_case(&phrase));
            self.words.words.insert(0, Word { phrase, replacement: self.new_replacement.trim().to_string(), ..Default::default() });
            self.words.save();
            self.words_seen = Words::modified();
            self.new_word.clear();
            self.new_replacement.clear();
            self.flash(t("Word added"));
        }
        ui.add_space(16.0);
        if self.words.words.is_empty() {
            let draw = |painter: &egui::Painter, c: egui::Pos2| {
                let wrong = painter.layout_no_wrap("kubernetes".into(), body(15.0), p.muted);
                let right = painter.layout_no_wrap("Kubernetes".into(), semi(15.0), p.ink);
                let total = wrong.size().x + 10.0 + 22.0 + 10.0 + right.size().x;
                let mut x = c.x - total / 2.0;
                let y = c.y - wrong.size().y / 2.0;
                let ww = wrong.size().x;
                painter.galley(pos2(x, y), wrong, p.muted);
                painter.line_segment([pos2(x, c.y + 1.0), pos2(x + ww, c.y + 1.0)], Stroke::new(1.0, p.muted));
                x += ww + 10.0;
                let st = Stroke::new(1.5, p.muted);
                painter.line_segment([pos2(x, c.y), pos2(x + 20.0, c.y)], st);
                painter.line(vec![pos2(x + 16.0, c.y - 4.0), pos2(x + 20.0, c.y), pos2(x + 16.0, c.y + 4.0)], st);
                x += 32.0;
                painter.galley(pos2(x, c.y - right.size().y / 2.0), right, p.ink);
            };
            if empty_state(ui, &p, draw, 24.0, t("Teach it a word"), t("Names, brands or slang it gets wrong. Add the word once and it is spelled right from then on."), t("Add a word")) {
                self.focus_next = Some(egui::Id::NULL.with(WORD_FIELD));
            }
        }
        let mut remove = None;
        ui.scope(|ui| {
            if self.words.words.is_empty() {
                return;
            }
            card(ui, &p, Margin::symmetric(18, 0), |ui| {
            for (i, w) in self.words.words.iter().enumerate() {
                if i > 0 {
                    hairline(ui, &p);
                }
                let id = egui::Id::NULL.with(("word-row", &w.phrase));
                let show = row_active(ui, id);
                let mut focus = false;
                let row = ui.horizontal_top(|ui| {
                    // Long words and replacements wrap inside their column; Remove keeps its place.
                    let text_w = (ui.available_width() - 90.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_width(text_w);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.add(egui::Label::new(RichText::new(&w.phrase).font(body(14.5)).color(p.ink)).wrap());
                            if !w.replacement.is_empty() {
                                ui.label(RichText::new("→").color(p.faint));
                                ui.add(egui::Label::new(RichText::new(&w.replacement).font(body(14.5)).color(p.muted)).wrap());
                            }
                            if w.learned {
                                ui.add_space(4.0);
                                learned_tag(ui, &p);
                            }
                        });
                        ui.add_space(8.0);
                    });
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            let r = text_button_ex(ui, &p, t("Remove"), p.muted, 13.0, show);
                            focus = r.has_focus();
                            if r.clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                });
                set_row_active(ui, id, row.response.rect, focus);
            }
            });
        });
        if let Some(i) = remove {
            let phrase = self.words.words[i].phrase.clone();
            self.words = Words::load();
            self.words.words.retain(|w| w.phrase != phrase);
            self.words.save();
            self.words_seen = Words::modified();
            self.flash(t("Word removed"));
        }
    }

    fn snippets(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, t("Snippets"), t("Say a short phrase and Sussurro types the full text: an address, a sign-off, a link."));
        let mut add = false;
        card(ui, &p, Margin::same(16), |ui| {
            let ok = !self.new_trigger.trim().is_empty() && !self.new_snippet.trim().is_empty();
            // Wide: both fields and the button on one line. Narrow: the button
            // goes on its own line under the fields, so it's never cut off.
            let avail = ui.available_width();
            let wide = avail >= 620.0;
            let button_w = ui.painter().layout_no_wrap(t("Add snippet").into(), semi(13.5), p.bg).size().x + 28.0;
            let gap = ui.spacing().item_spacing.x;
            let trigger_w = if wide { 240.0 } else { ((avail - gap) * 0.4).max(110.0) };
            let snippet_w = if wide { avail - trigger_w - button_w - gap * 2.0 } else { avail - trigger_w - gap };
            ui.horizontal_top(|ui| {
                field(ui, &mut self.new_trigger, t("When I say…  e.g. o meu email"), trigger_w, TRIGGER_FIELD);
                ui.add(
                    TextEdit::multiline(&mut self.new_snippet)
                        .hint_text(t("…type this"))
                        .desired_width(snippet_w)
                        .desired_rows(2)
                        .margin(Margin::symmetric(10, 7))
                        .font(body(14.0)),
                );
                if wide {
                    add = primary(ui, &p, t("Add snippet"), ok);
                }
            });
            if !wide {
                ui.add_space(4.0);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| add = primary(ui, &p, t("Add snippet"), ok));
            }
        });
        if add {
            let trigger = self.new_trigger.trim().to_string();
            self.words = Words::load();
            self.words.snippets.retain(|s| !s.trigger.eq_ignore_ascii_case(&trigger));
            self.words.snippets.insert(0, Snippet { trigger, text: self.new_snippet.trim_end().to_string() });
            self.words.save();
            self.words_seen = Words::modified();
            self.new_trigger.clear();
            self.new_snippet.clear();
            self.flash(t("Snippet added"));
        }
        ui.add_space(16.0);
        if self.words.snippets.is_empty() {
            let draw = |painter: &egui::Painter, c: egui::Pos2| {
                let said = painter.layout_no_wrap(format!("\u{201C}{}\u{201D}", t("sign off")), body(15.0), p.muted);
                let typed = painter.layout_no_wrap(t("Best regards,").into(), semi(15.0), p.ink);
                let total = said.size().x + 42.0 + typed.size().x;
                let mut x = c.x - total / 2.0;
                let sw = said.size().x;
                painter.galley(pos2(x, c.y - said.size().y / 2.0), said, p.muted);
                x += sw + 10.0;
                let st = Stroke::new(1.5, p.muted);
                painter.line_segment([pos2(x, c.y), pos2(x + 20.0, c.y)], st);
                painter.line(vec![pos2(x + 16.0, c.y - 4.0), pos2(x + 20.0, c.y), pos2(x + 16.0, c.y + 4.0)], st);
                x += 32.0;
                painter.galley(pos2(x, c.y - typed.size().y / 2.0), typed, p.ink);
            };
            if empty_state(ui, &p, draw, 24.0, t("Say less, type more"), t("Pick a short phrase to say and the text it should type: an address, a sign-off, a link."), t("Add a snippet")) {
                self.focus_next = Some(egui::Id::NULL.with(TRIGGER_FIELD));
            }
        }
        let mut remove = None;
        ui.scope(|ui| {
            if self.words.snippets.is_empty() {
                return;
            }
            card(ui, &p, Margin::symmetric(18, 0), |ui| {
            for (i, s) in self.words.snippets.iter().enumerate() {
                if i > 0 {
                    hairline(ui, &p);
                }
                let id = egui::Id::NULL.with(("snippet-row", &s.trigger));
                let show = row_active(ui, id);
                let mut focus = false;
                let row = ui.horizontal_top(|ui| {
                    ui.set_min_height(44.0);
                    let trigger_w = (ui.available_width() * 0.32).min(220.0);
                    ui.vertical(|ui| {
                        ui.set_width(trigger_w);
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(RichText::new(format!("\u{201C}{}\u{201D}", s.trigger)).font(semi(14.5)).color(p.ink)).wrap());
                        ui.add_space(10.0);
                    });
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 90.0).max(100.0));
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(RichText::new(&s.text).font(body(14.0)).color(p.muted)).wrap());
                        ui.add_space(10.0);
                    });
                    ui.vertical(|ui| {
                        ui.add_space(6.0);
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            let r = text_button_ex(ui, &p, t("Remove"), p.muted, 13.0, show);
                            focus = r.has_focus();
                            if r.clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                });
                set_row_active(ui, id, row.response.rect, focus);
            }
            });
        });
        if let Some(i) = remove {
            let trigger = self.words.snippets[i].trigger.clone();
            self.words = Words::load();
            self.words.snippets.retain(|s| s.trigger != trigger);
            self.words.save();
            self.words_seen = Words::modified();
            self.flash(t("Snippet removed"));
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, t("Settings"), t("Changes apply straight away."));
        let names = SettingsTab::ALL.map(|tab| (tab, tab.label()));
        tabs(ui, &p, &mut self.settings_tab, &names);
        ui.add_space(22.0);
        let changed = match self.settings_tab {
            SettingsTab::General => self.settings_general(ui),
            SettingsTab::Text => self.settings_text(ui),
            SettingsTab::Sound => self.settings_sound(ui),
            SettingsTab::App => self.settings_app(ui),
            SettingsTab::Advanced => self.settings_advanced(ui),
        };
        if changed {
            self.save_settings();
        }
    }

    /// Talk key, hands-free, microphone and language. True when something changed.
    fn settings_general(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.p;
        let mut changed = false;
        // The level meter listens only while this tab is open. It opens on its own
        // thread (opening a device can take a moment) and lists the mics every few seconds.
        if self.meter_for.as_ref() != Some(&self.settings.mic) {
            self.meter = Some(BackgroundMeter::spawn(self.settings.mic.clone()));
            self.meter_for = Some(self.settings.mic.clone());
            self.mic_missing = None;
        }
        let info = self.meter.as_ref().map(|m| m.info()).unwrap_or_default();
        if let Some(names) = &info.names {
            if *names != self.mics {
                self.mics = names.clone();
            }
            let missing = self.settings.mic.as_ref().is_some_and(|m| !names.contains(m));
            // The chosen mic was unplugged or plugged back in: reopen on the right device.
            if self.mic_missing.is_some_and(|was| was != missing) {
                self.meter_for = None;
            }
            self.mic_missing = Some(missing);
        }
        let mic_help = if self.mic_missing == Some(true) {
            t("Microphone not found, using Windows default.").to_string()
        } else {
            info.error.clone().unwrap_or_else(|| t("Talk to check the level.").into())
        };
        let level = self.mic_level;

        group(ui, &p, t("Talking"), |ui| {
            // A combination just recorded for "Custom".
            match crate::keycapture::poll() {
                Some(crate::keycapture::Outcome::Keys(list)) => match config::Keys::new(&list) {
                    Some(k) => match k.problem() {
                        Some(why) => self.flash_error(t(why)),
                        None => {
                            self.settings.talk_key = TalkKey::Custom(k);
                            changed = true;
                        }
                    },
                    None => self.flash_error(t("Use up to four keys.")),
                },
                Some(crate::keycapture::Outcome::Cancelled) | None => {}
            }
            let capturing = crate::keycapture::active();
            if capturing {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
            let mut key = self.settings.talk_key;
            let custom = match key {
                TalkKey::Custom(k) => TalkKey::Custom(k),
                _ => TalkKey::Custom(config::Keys::default()),
            };
            let custom_label = match key {
                TalkKey::Custom(k) => k.list().iter().map(|&vk| t(config::key_name(vk as u32))).collect::<Vec<_>>().join(" + "),
                _ => t("Custom").to_string(),
            };
            let help = if capturing {
                t("Hold the keys you want, then let go. Esc cancels.")
            } else {
                match key {
                    TalkKey::Custom(_) => t("Hold it, talk, let go. Click your keys to pick others."),
                    TalkKey::CapsLock => t("Hold it, talk, let go. Caps Lock stops working as Caps Lock."),
                    _ => t("Hold it, talk, let go."),
                }
            };
            let mut record = false;
            setting_row(ui, &p, true, t("Talk key"), help, "", |ui| {
                if capturing {
                    ui.label(RichText::new(t("Press your keys…")).font(semi(14.0)).color(p.ink));
                } else {
                    let before = key;
                    let clicked = segmented_clicked(ui, &p, &mut key, &[(TalkKey::CtrlWin, t("Left Ctrl + Win")), (TalkKey::RightCtrl, t("Right Ctrl")), (TalkKey::CapsLock, "Caps Lock"), (custom, &custom_label)]);
                    if clicked == Some(3) {
                        // Custom: record new keys (also when it's already chosen).
                        key = before;
                        record = true;
                    } else if key != before {
                        changed = true;
                    }
                }
            });
            self.settings.talk_key = key;
            if record {
                crate::keycapture::start();
                ui.ctx().request_repaint();
            }

            setting_row(ui, &p, false, t("Hands-free"), t("Double-tap the talk key to keep recording. Tap again to stop."), "", |ui| {
                changed |= switch(ui, &p, &mut self.settings.hands_free);
            });
        });

        group(ui, &p, t("Your voice"), |ui| {
            let mut mic = self.settings.mic.clone();
            let mics = self.mics.clone();
            setting_row(ui, &p, true, t("Microphone"), &mic_help, "", |ui| {
                let shown = mic.clone().unwrap_or_else(|| t("Windows default").into());
                egui::ComboBox::from_id_salt("mic").width(260.0).selected_text(shown).show_ui(ui, |ui| {
                    if ui.selectable_label(mic.is_none(), t("Windows default")).clicked() {
                        mic = None;
                    }
                    for m in &mics {
                        if ui.selectable_label(mic.as_deref() == Some(m.as_str()), m).clicked() {
                            mic = Some(m.clone());
                        }
                    }
                });
                ui.add_space(10.0);
                level_meter(ui, &p, level);
            });
            if mic != self.settings.mic {
                self.settings.mic = mic;
                changed = true;
            }

            setting_row(ui, &p, false, t("Dictation language"), t("The language you speak."), t("Auto picks English or Portuguese each time. Portuguese is always written the European way."), |ui| {
                changed |= segmented(ui, &p, &mut self.settings.language, &[(Language::Auto, t("Auto")), (Language::English, t("English")), (Language::Portuguese, "Português")]);
            });
        });
        changed
    }

    /// What happens to the words before they go in.
    fn settings_text(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.p;
        let mut changed = false;
        group(ui, &p, "", |ui| {
            setting_row(ui, &p, true, t("Smart spacing and capitals"), t("Fits the text to where your cursor is."), t("Adds a space when needed, starts lowercase mid-sentence, and skips the full stop if the sentence carries on."), |ui| {
                changed |= switch(ui, &p, &mut self.settings.smart_text);
            });
            setting_row(ui, &p, false, t("Leave out filler words"), t("Drops um, uh and hum."), t("Also like, you know and tipo when they're only filler. Your other words stay as you said them."), |ui| {
                changed |= switch(ui, &p, &mut self.settings.fillers);
            });
            let help = if self.settings.keep_history { t("Remembers the words you fix after a dictation.") } else { t("Paused while Keep history is off.") };
            setting_row(ui, &p, false, t("Learn from my corrections"), help, t("After a dictation, Sussurro reads back the text box for a few seconds to spot words you fix. Nothing leaves this PC."), |ui| {
                changed |= switch(ui, &p, &mut self.settings.learn_words);
            });
        });
        changed
    }

    /// What you hear and see while dictating.
    fn settings_sound(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.p;
        let mut changed = false;
        group(ui, &p, t("Sound"), |ui| {
            setting_row(ui, &p, true, t("Start and stop sounds"), t("A soft tap when listening starts and stops."), "", |ui| {
                changed |= switch(ui, &p, &mut self.settings.sounds);
                ui.add_space(6.0);
                if play_button(ui, &p).on_hover_text(t("Hear it")).clicked() {
                    crate::sounds::preview();
                }
            });
            setting_row(ui, &p, false, t("Mute other audio while I talk"), t("Other apps go quiet, then come back when you stop."), "", |ui| {
                changed |= switch(ui, &p, &mut self.settings.mute_audio);
            });
        });
        group(ui, &p, t("Pill"), |ui| {
            setting_row(ui, &p, true, t("Keep the pill on screen"), t("Shows the small round logo when you're not talking."), "", |ui| {
                changed |= switch(ui, &p, &mut self.settings.pill_idle);
            });
        });
        changed
    }

    /// The app itself: startup, looks, your data, updates.
    fn settings_app(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.p;
        let mut changed = false;
        let mut look = false;
        group(ui, &p, t("Startup and look"), |ui| {
            let mut auto = self.autostart;
            let mut auto_changed = false;
            setting_row(ui, &p, true, t("Start with Windows"), t("Runs quietly in the tray."), "", |ui| {
                auto_changed = switch(ui, &p, &mut auto);
            });
            if auto_changed {
                match config::set_autostart(auto) {
                    Ok(()) => {
                        self.autostart = auto;
                        self.flash(if auto { t("Starts with Windows") } else { t("Won't start with Windows") });
                    }
                    Err(e) => self.flash_error(&e),
                }
            }
            setting_row(ui, &p, false, t("Appearance"), t("System follows Windows."), "", |ui| {
                look |= segmented(ui, &p, &mut self.settings.theme, &[(Theme::System, t("System")), (Theme::Light, i18n::pick("Light", "Claro")), (Theme::Dark, t("Dark"))]);
            });
            setting_row(ui, &p, false, t("Window language"), t("This window and the pill's menu."), "", |ui| {
                // Each language under its own name, whatever the window is in.
                look |= segmented(ui, &p, &mut self.settings.ui_lang, &[(UiLang::System, t("System")), (UiLang::English, "English"), (UiLang::Portuguese, "Português")]);
            });
        });
        if look {
            changed = true;
            let ctx = ui.ctx().clone();
            self.apply_look(&ctx);
        }

        group(ui, &p, t("Your data"), |ui| {
            setting_row(ui, &p, true, t("Keep history"), t("Saves what you dictate, only on this PC."), "", |ui| {
                changed |= switch(ui, &p, &mut self.settings.keep_history);
            });
            let mut open = false;
            setting_row(ui, &p, false, t("Your files"), t("Settings, history, dictionary and the speech model."), "", |ui| {
                open = text_button(ui, &p, t("Open folder"), p.ink);
            });
            if open {
                let _ = std::process::Command::new("explorer").arg(config::data_dir()).spawn();
            }
        });

        group(ui, &p, t("About"), |ui| {
            let running = self.job_running();
            let mut check = false;
            let mut log = false;
            let line = tf!("Version {v}", v = update::current());
            setting_row(ui, &p, true, t("Updates"), &line, t("Checks for new versions while it runs. Nothing is installed until you say so."), |ui| {
                if let Some(job) = running {
                    let what = if job == "updating" { t("Updating…") } else { t("Checking…") };
                    ui.label(RichText::new(what).font(body(13.0)).color(p.muted));
                } else {
                    check = text_button(ui, &p, t("Check now"), p.ink);
                }
                log = text_button(ui, &p, t("What's new"), p.ink);
            });
            if check {
                self.check_for_updates();
            }
            if log {
                self.whats_new = true;
                self.page_at = Instant::now();
            }
            let mut site = false;
            setting_row(ui, &p, false, t("Source code"), t("Free and open source under the MIT license."), "", |ui| {
                site = text_button(ui, &p, t("Open on GitHub"), p.ink);
            });
            if site {
                let _ = std::process::Command::new("explorer").arg(format!("https://github.com/{}", update::REPO)).spawn();
            }
        });
        changed
    }

    /// Settings most people never touch.
    fn settings_advanced(&mut self, ui: &mut egui::Ui) -> bool {
        let p = self.p;
        let mut changed = false;
        let status = self.status.clone();
        let now = if status.starts_with("ready on GPU") {
            t("running on your graphics card").to_string()
        } else if status.starts_with("ready on CPU") {
            t("running on your processor").to_string()
        } else if status.is_empty() {
            t("starting").to_string()
        } else if status.starts_with("downloading") {
            t("downloading the speech model").to_string()
        } else if status.starts_with("loading") {
            t("loading the speech model").to_string()
        } else if status == NOT_RUNNING {
            t("not running").to_string()
        } else if engine_failed(&status) {
            t("stopped by an error (see Home)").to_string()
        } else {
            status.to_lowercase()
        };
        group(ui, &p, "", |ui| {
            setting_row(ui, &p, true, t("Insert text by"), t("Try Typing if an app blocks pasting."), t("Pasting is instant and puts your clipboard back. Typing works in apps that block pasting."), |ui| {
                changed |= segmented(ui, &p, &mut self.settings.insert, &[(InsertMode::Paste, t("Pasting")), (InsertMode::Type, t("Typing"))]);
            });
        });
        group(ui, &p, t("Speech engine"), |ui| {
            let tiny = self.settings.model == SpeechModel::Tiny;
            let line = if tiny { tf!("Now {now}.", now = now) } else { t("Whisper is the most accurate.").to_string() };
            setting_row(ui, &p, true, t("Speech model"), &line, t("TinyASR is experimental. It's a 38 MB download, very fast on any processor and leaves the graphics card free, but it gets more words wrong, mostly names and technical words."), |ui| {
                changed |= segmented(ui, &p, &mut self.settings.model, &[(SpeechModel::Whisper, "Whisper"), (SpeechModel::Tiny, t("TinyASR (experimental)"))]);
            });
            // TinyASR always runs on the processor and writes everything at the end.
            if !tiny {
                setting_row(ui, &p, false, t("Run on"), &tf!("Now {now}.", now = now), t("The processor works on any PC but is slower."), |ui| {
                    changed |= segmented(ui, &p, &mut self.settings.engine, &[(EnginePref::Auto, t("Graphics card")), (EnginePref::CpuOnly, t("Processor only"))]);
                });
                setting_row(ui, &p, false, t("Write while I talk"), t("Long dictations are ready the moment you let go."), t("Long dictations are written in pieces while you talk, so they're ready the moment you let go."), |ui| {
                    changed |= switch(ui, &p, &mut self.settings.stream);
                });
            }
            setting_row(ui, &p, false, t("Free memory when idle"), t("Unloads the speech model after 10 minutes."), t("After 10 minutes without dictating, the speech model leaves memory. It loads again when you press the talk key, so the first dictation can take a second or two longer."), |ui| {
                changed |= switch(ui, &p, &mut self.settings.free_idle);
            });
        });
        changed
    }

    /// Writing style: where you're writing, then a card for each way to write.
    fn style_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, t("Style"), t("How your words look in each kind of app."));
        tabs(ui, &p, &mut self.style_tab, &[(Kind::Chat, t("Chats")), (Kind::Work, t("Work chat")), (Kind::Email, t("Email")), (Kind::Other, t("Everything else"))]);
        ui.add_space(18.0);
        let look = crate::style_page::Look { dark: self.dark, card: p.card, ink: p.ink, muted: p.muted, line: p.line, title: bold(20.0), name: semi(15.5), small: body(13.0), sample: body(14.5) };
        let kind = self.style_tab;
        let (title, line) = match kind {
            Kind::Chat => (t("For chats with friends"), "Discord, WhatsApp, Instagram, Telegram, Messenger, Signal"),
            Kind::Work => (t("For work chat"), "Slack, Teams"),
            Kind::Email => (t("For your email"), "Gmail, Outlook, Proton Mail, Thunderbird"),
            Kind::Other => (t("For everything else"), t("All other apps and sites.")),
        };
        let still = self.shot.is_some();
        self.style_art.banner(ui, &look, kind, title, line, still);
        ui.add_space(14.0);
        let now = match kind {
            Kind::Chat => &mut self.settings.style_chat,
            Kind::Work => &mut self.settings.style_work,
            Kind::Email => &mut self.settings.style_email,
            Kind::Other => &mut self.settings.style_other,
        };
        let cards = [
            (Style::Formal, t("Formal"), t("Capitals and punctuation"), t("Hey, are you free tomorrow? Let's do 12, if that works.")),
            (Style::Casual, t("Casual"), t("Capitals, less punctuation"), t("Hey are you free tomorrow? Let's do 12 if that works")),
            (Style::VeryCasual, t("Very casual"), t("No capitals, less punctuation"), t("hey are you free tomorrow? let's do 12 if that works")),
        ];
        if self.style_art.cards(ui, &look, kind, now, &cards) {
            self.save_settings();
        }
    }
}

impl Hub {
    /// The update log: every version from CHANGELOG.md, newest first, with a newer
    /// release (when the update check found one) on top. Esc or Back returns to Settings.
    fn whats_new_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        if link(ui, t("← Settings"), p.muted, 13.0).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.whats_new = false;
            self.page_at = Instant::now();
        }
        ui.add_space(6.0);
        page_title(ui, &p, t("What's new"), t("What changed in each version of Sussurro."));
        let tag = |ui: &mut egui::Ui, text: &str, filled: bool| {
            let g = ui.painter().layout_no_wrap(text.to_string(), semi(11.5), if filled { p.bg } else { p.ink });
            let (rect, _) = ui.allocate_exact_size(g.size() + vec2(16.0, 6.0), Sense::hover());
            if filled {
                ui.painter().rect_filled(rect, CornerRadius::same(10), p.ink);
            } else {
                ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            }
            ui.painter().galley(rect.center() - g.size() / 2.0, g, if filled { p.bg } else { p.ink });
        };
        let bullet = |ui: &mut egui::Ui, text: &str| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_sized(vec2(16.0, 18.0), egui::Label::new(RichText::new("\u{2022}").font(body(14.0)).color(p.muted)));
                ui.add(egui::Label::new(RichText::new(text).font(body(14.0)).color(p.ink)).wrap());
            });
        };
        if let Some(a) = self.update.clone() {
            let running = self.job_running();
            let progress = self.job.lock().unwrap().progress;
            let mut go = false;
            card(ui, &p, Margin::same(20), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tf!("Version {v}", v = a.version)).font(semi(16.0)).color(p.ink));
                    tag(ui, t("Available"), true);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match running {
                        Some("updating") => {
                            ui.label(RichText::new(tf!("Downloading… {pct}%", pct = format!("{:.0}", progress * 100.0))).font(body(13.0)).color(p.muted));
                        }
                        Some(_) => {
                            ui.label(RichText::new(t("Checking…")).font(body(13.0)).color(p.muted));
                        }
                        None => go = primary(ui, &p, t("Update now"), true),
                    });
                });
                ui.add_space(8.0);
                for line in a.notes.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                    match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                        Some(b) => bullet(ui, &b.replace('`', "")),
                        None => {
                            ui.add(egui::Label::new(RichText::new(line.replace('`', "")).font(body(14.0)).color(p.muted)).wrap());
                        }
                    }
                }
                if let Some(e) = &self.update_error {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(tf!("The last try didn't install: {e}", e = e)).font(body(13.0)).color(p.live)).wrap());
                }
            });
            if go {
                self.start_update();
            }
            ui.add_space(14.0);
        }
        let current = update::current();
        for rel in &self.releases {
            card(ui, &p, Margin { left: 20, right: 20, top: 18, bottom: 14 }, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tf!("Version {v}", v = rel.version)).font(semi(16.0)).color(p.ink));
                    if !rel.date.is_empty() {
                        ui.label(RichText::new(&rel.date).font(body(13.0)).color(p.muted));
                    }
                    if rel.version == current {
                        tag(ui, t("Installed"), false);
                    }
                });
                for line in &rel.intro {
                    ui.add(egui::Label::new(RichText::new(line).font(body(14.0)).color(p.muted)).wrap());
                }
                for (kind, items) in &rel.sections {
                    ui.add_space(8.0);
                    ui.label(RichText::new(section_name(kind)).font(semi(12.0)).color(p.muted));
                    ui.add_space(2.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for b in items {
                        bullet(ui, b);
                    }
                }
            });
            ui.add_space(14.0);
        }
    }
}

/// A changelog section heading ("Added", "Fixed"…) in the window's language;
/// the notes under it stay in English.
fn section_name(kind: &str) -> &str {
    match kind {
        "Added" => t("Added"),
        "Changed" => t("Changed"),
        "Fixed" => t("Fixed"),
        "Removed" => t("Removed"),
        other => other,
    }
}

/// The changelog, built into the program.
const CHANGELOG: &str = include_str!("../CHANGELOG.md");

/// One version in CHANGELOG.md.
#[derive(Debug, Clone, PartialEq)]
struct Release {
    version: String,
    date: String,
    /// Plain lines under the version heading, before its first section.
    intro: Vec<String>,
    /// ("Added" | "Changed" | "Fixed" | …, bullets).
    sections: Vec<(String, Vec<String>)>,
}

/// Reads a Keep a Changelog file: `## [x.y.z] - date` headings, `### Added` style
/// sections and `- ` bullets (indented lines continue a bullet). Skips [Unreleased],
/// empty versions and the link definitions at the bottom. Backticks are dropped.
fn parse_changelog(text: &str) -> Vec<Release> {
    let mut out: Vec<Release> = Vec::new();
    let mut skipping = true;
    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if let Some(head) = trimmed.strip_prefix("## ") {
            let head = head.trim();
            let (name, date) = match head.split_once(" - ") {
                Some((n, d)) => (n.trim(), d.trim()),
                None => (head, ""),
            };
            let version = name.trim_start_matches('[').trim_end_matches(']').trim().to_string();
            skipping = version.eq_ignore_ascii_case("unreleased") || version.is_empty();
            if !skipping {
                out.push(Release { version, date: date.to_string(), intro: Vec::new(), sections: Vec::new() });
            }
            continue;
        }
        if skipping || trimmed.is_empty() {
            continue;
        }
        // Link definitions: "[1.0.2]: https://…".
        if trimmed.starts_with('[') && trimmed.contains("]: ") {
            continue;
        }
        let Some(rel) = out.last_mut() else { continue };
        let clean = trimmed.replace('`', "");
        if let Some(kind) = trimmed.strip_prefix("### ") {
            rel.sections.push((kind.trim().to_string(), Vec::new()));
        } else if let Some(b) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let b = b.trim().replace('`', "");
            match rel.sections.last_mut() {
                Some((_, items)) => items.push(b),
                None => rel.intro.push(b),
            }
        } else if line.starts_with(char::is_whitespace) && rel.sections.last().is_some_and(|(_, i)| !i.is_empty()) {
            // A bullet that goes on over more lines.
            if let Some(last) = rel.sections.last_mut().and_then(|(_, i)| i.last_mut()) {
                last.push(' ');
                last.push_str(&clean);
            }
        } else if trimmed.starts_with('#') {
            continue;
        } else {
            rel.intro.push(clean);
        }
    }
    out.retain(|r| !r.intro.is_empty() || r.sections.iter().any(|(_, i)| !i.is_empty()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changelog_parses() {
        let text = "# Changelog\n\nIntro text.\n\n## [Unreleased]\n\n### Added\n\n- Not yet\n\n## [1.1.0] - 2026-12-20\n\n### Added\n\n- A `new` thing\n  that wraps\n- Another\n\n### Fixed\n\n- A bug\n\n## [1.0.0] - 2026-12-15\n\nFirst public release.\n\n### Added\n\n- Everything\n\n[Unreleased]: https://example.com/compare\n[1.0.0]: https://example.com/tag\n";
        let r = parse_changelog(text);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].version, "1.1.0");
        assert_eq!(r[0].date, "2026-12-20");
        assert_eq!(r[0].sections.len(), 2);
        assert_eq!(r[0].sections[0], ("Added".to_string(), vec!["A new thing that wraps".to_string(), "Another".to_string()]));
        assert_eq!(r[0].sections[1].1, vec!["A bug".to_string()]);
        assert_eq!(r[1].version, "1.0.0");
        assert_eq!(r[1].intro, vec!["First public release.".to_string()]);
        assert!(r.iter().all(|x| x.sections.iter().flat_map(|s| &s.1).all(|b| !b.contains("https://"))));
    }

    #[test]
    fn back_and_forward_through_pages() {
        let mut h = PageHistory::default();
        assert_eq!(h.back(Page::Home), None);
        h.visit(Page::Home, Page::History);
        h.visit(Page::History, Page::Settings);
        // Staying on a page adds nothing.
        h.visit(Page::Settings, Page::Settings);
        assert_eq!(h.back(Page::Settings), Some(Page::History));
        assert_eq!(h.back(Page::History), Some(Page::Home));
        assert_eq!(h.back(Page::Home), None);
        assert_eq!(h.forward(Page::Home), Some(Page::History));
        assert_eq!(h.forward(Page::History), Some(Page::Settings));
        assert_eq!(h.forward(Page::Settings), None);
        // A new visit after going back forgets what was ahead.
        assert_eq!(h.back(Page::Settings), Some(Page::History));
        h.visit(Page::History, Page::Snippets);
        assert_eq!(h.forward(Page::Snippets), None);
        assert_eq!(h.back(Page::Snippets), Some(Page::History));
        // It stays small.
        let mut h = PageHistory::default();
        for i in 0..100 {
            let (a, b) = if i % 2 == 0 { (Page::Home, Page::Insights) } else { (Page::Insights, Page::Home) };
            h.visit(a, b);
        }
        assert_eq!(h.back.len(), PageHistory::MAX);
    }

    #[test]
    fn alt_arrows_stop_at_the_ends() {
        assert_eq!(Page::Home.step(-1), None);
        assert_eq!(Page::Home.step(1), Some(Page::Insights));
        assert_eq!(Page::Settings.step(1), None);
        assert_eq!(Page::Settings.step(-1), Some(Page::Style));
        assert_eq!(Page::Style.step(-1), Some(Page::Snippets));
    }

    #[test]
    fn real_changelog_parses() {
        let r = parse_changelog(CHANGELOG);
        assert!(r.len() >= 3);
        assert!(r.iter().all(|x| !x.version.eq_ignore_ascii_case("unreleased")));
        assert!(r.iter().any(|x| x.version == "1.0.0"));
    }
}

fn level_meter(ui: &mut egui::Ui, p: &Palette, level: f32) {
    let n = 12;
    let (rect, _) = ui.allocate_exact_size(vec2(n as f32 * 6.0, 18.0), Sense::hover());
    let lit = (level.clamp(0.0, 1.0) * n as f32).round() as usize;
    for i in 0..n {
        let x = rect.right() - (n - i) as f32 * 6.0 + 2.0;
        let h = 6.0 + i as f32;
        let r = egui::Rect::from_min_max(pos2(x, rect.center().y - h / 2.0), pos2(x + 3.0, rect.center().y + h / 2.0));
        ui.painter().rect_filled(r, CornerRadius::same(1), if i < lit { p.ink } else { p.line });
    }
}

// ------------------------------------------------------------------ frame ----

impl Hub {
    fn drive_shots(&mut self, ctx: &egui::Context) {
        let Some(shot) = self.shot.as_mut() else { return };
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
        let Some(item) = shot.queue.first().cloned() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        if shot.frames == 0 {
            self.page = item.page;
            self.page_at = Instant::now() - Duration::from_secs(1);
            self.welcome = item.welcome;
            self.whats_new = item.whats_new;
            self.settings_tab = item.tab;
            self.style_tab = item.kind;
            if item.welcome == Some(2) {
                self.welcome_base = self.history.len();
            }
            // Every picture at its own size (the default unless it asks for another).
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(item.size.unwrap_or(vec2(980.0, 660.0))));
            self.shot_fix(item.fix);
        }
        if item.name == "settings-text" {
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("shot-tip"), true));
        }
        let shot = self.shot.as_mut().unwrap();
        shot.frames += 1;
        if shot.frames == 12 && !shot.requested {
            shot.requested = true;
            let slot = shot.image.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                *slot.lock().unwrap() = Some(img);
            })));
        }
        let got = shot.image.lock().unwrap().take();
        if let Some(img) = got {
            let theme = if self.dark { "dark" } else { "light" };
            let lang = if self.lang == i18n::Lang::Pt { "pt" } else { "en" };
            let path = shot.dir.join(format!("{}-{}-{}.png", item.name, lang, theme));
            let [w, h] = img.resolution();
            let mut rgba = Vec::with_capacity(w * h * 4);
            for c in img.pixels() {
                rgba.extend_from_slice(&c.to_array());
            }
            if let Ok(f) = std::fs::File::create(&path) {
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                if let Ok(mut wr) = enc.write_header() {
                    let _ = wr.write_image_data(&rgba);
                }
            }
            shot.queue.remove(0);
            shot.frames = 0;
            shot.requested = false;
        }
    }

    /// Sets up a "fix a word" picture on the newest dictation with a misheard
    /// word ("Higsfield" in the sample data, else its longest word).
    fn shot_fix(&mut self, what: FixShot) {
        self.shot_hover = None;
        self.fixing = None;
        if what == FixShot::None {
            return;
        }
        self.notice = None;
        self.settings.tip_fix_seen = what != FixShot::Tip;
        let Some(e) = self.history.last().cloned() else { return };
        let words = fix::spans(&e.text);
        let k = words
            .iter()
            .position(|s| e.text[s.bytes.clone()].eq_ignore_ascii_case("higsfield"))
            .or_else(|| (0..words.len()).max_by_key(|&i| words[i].bytes.len()))
            .unwrap_or(0);
        match what {
            FixShot::Hover => self.shot_hover = Some((e.t, k)),
            FixShot::Popover => {
                let field = words.get(k).map(|s| e.text[s.bytes.clone()].to_string()).unwrap_or_default();
                self.fixing = Some(FixPop { t: e.t, text: e.text.clone(), deletable: true, a: k, b: k, field, anchor: None, row: egui::Rect::NOTHING, fresh: FOCUS_TRIES });
            }
            FixShot::Toast => {
                let rec = FixUndo {
                    changed: Vec::new(),
                    added: Some(Word { phrase: "Higsfield".into(), replacement: "Higgsfield".into(), ..Default::default() }),
                    others: vec![(0, String::new(), String::new()); 3],
                };
                self.notice = Some(fix_notice(Some("Higgsfield"), rec));
            }
            FixShot::Tip | FixShot::None => {}
        }
    }

    /// The picture being taken shows Home while you talk.
    fn shot_listening(&self) -> bool {
        self.shot.as_ref().and_then(|s| s.queue.first()).is_some_and(|i| i.listening)
    }

    /// Feeds the voice card: one new bar every 60 ms from the live level while
    /// listening; otherwise the bars ease back to their resting shape. Returns
    /// whether they're still moving.
    fn tick_wave(&mut self) -> bool {
        let listening = self.phase == "listening";
        if self.shot_listening() {
            for (i, v) in self.wave.iter_mut().enumerate() {
                *v = 0.2 + 0.7 * ((i as f32 * 1.7).sin() * (i as f32 * 0.37).cos()).abs();
            }
        } else if listening {
            if self.wave_at.elapsed() >= Duration::from_millis(60) {
                self.wave_at = Instant::now();
                self.wave.pop_front();
                self.wave.push_back(self.live_level);
            }
        } else if self.wave.iter().any(|v| *v != 0.0) {
            self.wave.iter_mut().for_each(|v| *v = 0.0);
        }
        let rest = rest_wave();
        let snap = self.shot.is_some();
        let mut moving = false;
        for i in 0..WAVE_N {
            let goal = if listening { 0.07 + 0.93 * self.wave[i] } else { rest[i] };
            let d = goal - self.wave_shown[i];
            if snap || d.abs() < 0.003 {
                self.wave_shown[i] = goal;
            } else {
                self.wave_shown[i] += d * 0.35;
                moving = true;
            }
        }
        moving
    }

    /// The microphone step of the first run: a meter on every microphone, so the
    /// one that hears you shows it. Closed on every other screen.
    fn tick_welcome_meters(&mut self) {
        if self.welcome != Some(1) || self.shot.is_some() {
            self.welcome_list = None;
            self.welcome_meters.clear();
            return;
        }
        let list = self.welcome_list.get_or_insert_with(|| BackgroundMeter::spawn(None));
        if let Some(names) = list.info().names {
            for n in names.into_iter().take(5) {
                if !self.welcome_meters.iter().any(|(m, _)| *m == n) {
                    let meter = BackgroundMeter::spawn_level_only(Some(n.clone()));
                    self.welcome_meters.push((n, meter));
                }
            }
        }
    }

    fn finish_welcome(&mut self) {
        self.settings.welcomed = true;
        self.save_settings_quietly();
        self.welcome = None;
        self.welcome_list = None;
        self.welcome_meters.clear();
        self.page = Page::Home;
        self.page_at = Instant::now();
    }

    /// The three first-run screens, in the middle of the window.
    fn welcome_screen(&mut self, ui: &mut egui::Ui, step: u8, full: egui::Rect) {
        let p = self.p;
        let size = vec2((full.width() - 80.0).min(520.0), (full.height() - CAPTION_H * 2.0).clamp(300.0, 440.0));
        let panel = egui::Rect::from_center_size(full.center(), size);
        let k = settle(self.page_at);
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
        let footer_h = 44.0;
        let body_rect = egui::Rect::from_min_max(panel.min + vec2(0.0, 8.0 * (1.0 - k)), pos2(panel.right(), panel.bottom() - footer_h - 12.0));
        let mut next = false;
        let mut skip = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect).layout(Layout::top_down(Align::Min)), |ui| {
            ui.multiply_opacity(k);
            ui.spacing_mut().item_spacing.y = 0.0;
            match step {
                0 => {
                    let ppp = ui.ctx().pixels_per_point();
                    if self.big_logo.as_ref().map(|l| l.1) != Some(ppp) {
                        self.big_logo = load_logo(ui.ctx(), (64.0 * ppp).round() as usize).map(|t| (t, ppp));
                    }
                    if let Some((logo, _)) = &self.big_logo {
                        ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(64.0, 64.0)));
                    }
                    ui.add_space(22.0);
                    ui.label(RichText::new(t("Talk anywhere.\nIt types for you.")).font(bold(32.0)).color(p.ink).line_height(Some(36.0)));
                    ui.add_space(16.0);
                    let line = if self.talk_keys().len() > 1 {
                        t("Hold two keys, say what you want to write, let go. Everything stays on this PC.")
                    } else {
                        t("Hold one key, say what you want to write, let go. Everything stays on this PC.")
                    };
                    ui.add(egui::Label::new(RichText::new(line).font(body(15.0)).color(p.muted)).wrap());
                }
                1 => {
                    ui.label(RichText::new(t("Which microphone?")).font(bold(26.0)).color(p.ink));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(t("Say something: the bars move on the one that hears you.")).font(body(14.0)).color(p.muted)).wrap());
                    ui.add_space(18.0);
                    self.welcome_mics(ui);
                }
                _ => {
                    ui.label(RichText::new(t("Try it once")).font(bold(26.0)).color(p.ink));
                    ui.add_space(14.0);
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                    key_sentence(ui.painter(), &p, t("Hold"), &self.talk_keys(), t("and say anything."), pos2(row.left(), row.center().y), false);
                    ui.add_space(16.0);
                    let said = (self.history.len() > self.welcome_base).then(|| self.history.last().map(|e| e.text.clone())).flatten();
                    card(ui, &p, Margin::same(14), |ui| {
                        ui.set_min_height(44.0);
                        match &said {
                            Some(t) => ui.add(egui::Label::new(RichText::new(t).font(body(16.0)).color(p.ink)).wrap()),
                            None => ui.label(RichText::new(t("Your words will show up here.")).font(body(16.0)).color(p.muted)),
                        };
                    });
                    ui.add_space(14.0);
                    let (line, color) = if said.is_some() {
                        (t("It works. You are set up.").to_string(), p.ink)
                    } else if !self.engine_running {
                        (t("Sussurro isn't running. Open it from the Start menu, then try again.").to_string(), p.muted)
                    } else if !self.settings.keep_history {
                        (t("History is off, so your words won't show here. They still go where your cursor is.").to_string(), p.muted)
                    } else {
                        (String::new(), p.muted)
                    };
                    if !line.is_empty() {
                        ui.add(egui::Label::new(RichText::new(line).font(body(14.0)).color(color)).wrap());
                    }
                }
            }
        });
        // Footer: where you are, Skip, and the next step.
        let foot = egui::Rect::from_min_max(pos2(panel.left(), panel.bottom() - footer_h), panel.max);
        let mut x = foot.left();
        for i in 0..3u8 {
            let w = ui.ctx().animate_value_with_time(egui::Id::NULL.with(("welcome-dot", i)), if i == step { 18.0 } else { 6.0 }, MOTION);
            let r = egui::Rect::from_min_size(pos2(x, foot.center().y - 3.0), vec2(w, 6.0));
            ui.painter().rect_filled(r, CornerRadius::same(3), if i == step { p.ink } else { p.line });
            x += w + 6.0;
        }
        let label = [t("Get started"), t("Next"), t("Done")][step.min(2) as usize];
        let g = ui.painter().layout_no_wrap(label.to_string(), semi(14.0), p.pill_ink);
        let b = egui::Rect::from_min_size(pos2(foot.right() - g.size().x - 40.0, foot.center().y - 20.0), vec2(g.size().x + 40.0, 40.0));
        let resp = ui.interact(b, egui::Id::NULL.with("welcome-next"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let t = hover_fade(ui, resp.id, resp.hovered());
        ui.painter().rect_filled(b, CornerRadius::same(10), lerp_color(p.pill, p.pill.gamma_multiply(0.85), t));
        ui.painter().galley(b.center() - g.size() / 2.0, g, p.pill_ink);
        focus_ring(ui, &resp, b, 12, p.ink);
        next |= resp.clicked();
        if step < 2 {
            let s = ui.painter().layout_no_wrap(i18n::t("Skip").into(), body(14.0), p.muted);
            let r = egui::Rect::from_min_size(pos2(b.left() - 16.0 - s.size().x - 16.0, foot.center().y - 16.0), vec2(s.size().x + 16.0, 32.0));
            let resp = ui.interact(r, egui::Id::NULL.with("welcome-skip"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let t = hover_fade(ui, resp.id, resp.hovered());
            ui.painter().rect_filled(r, CornerRadius::same(8), p.hover.gamma_multiply(t));
            ui.painter().galley(r.center() - s.size() / 2.0, s, p.muted);
            focus_ring(ui, &resp, r, 10, p.ink);
            skip |= resp.clicked();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !ui.ctx().memory(|m| m.focused().is_some()) {
            next = true;
        }
        if skip || (next && step >= 2) {
            self.finish_welcome();
        } else if next {
            self.welcome = Some(step + 1);
            self.page_at = Instant::now();
            if step + 1 == 2 {
                self.welcome_base = self.history.len();
            }
        }
    }

    /// The microphone list on the first run: click one to use it.
    fn welcome_mics(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let fake = self.shot.is_some();
        let mut rows: Vec<(Option<String>, f32)> = if fake {
            vec![(Some(t("Headset microphone").into()), 0.7), (Some(t("Webcam microphone").into()), 0.05)]
        } else {
            self.welcome_meters.iter().map(|(n, m)| (Some(n.clone()), m.level())).collect()
        };
        let default_level = if fake { 0.0 } else { self.welcome_list.as_ref().map(BackgroundMeter::level).unwrap_or(0.0) };
        rows.push((None, default_level));
        let mut pick = None;
        for (name, level) in &rows {
            let on = self.settings.mic == *name;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let t = hover_fade(ui, resp.id, resp.hovered() && !on);
            let fill = lerp_color(p.card, p.hover, t * 0.6);
            ui.painter().rect(rect, CornerRadius::same(10), fill, Stroke::new(1.0, if on { p.ink } else { p.line }), egui::StrokeKind::Inside);
            mic_icon(ui.painter(), pos2(rect.left() + 14.0 + 8.0, rect.center().y), if on { p.ink } else { p.muted });
            let label = name.clone().unwrap_or_else(|| i18n::t("Windows default").into());
            let bars_w = 8.0 * 5.0;
            let g = ui.painter().layout(label, body(14.0), p.ink, rect.width() - 14.0 - 16.0 - 12.0 - bars_w - 28.0);
            let g = if g.rows.len() > 1 { ui.painter().layout_no_wrap(truncate_chars(&g.text().replace('\n', " "), 48), body(14.0), p.ink) } else { g };
            ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - g.size().y / 2.0), g, p.ink);
            // Eight small bars that follow this microphone's level.
            const SHAPE: [f32; 8] = [4.0, 8.0, 12.0, 9.0, 6.0, 11.0, 7.0, 5.0];
            let lit = level.clamp(0.0, 1.0);
            for (i, h) in SHAPE.iter().enumerate() {
                let bh = (h * lit.powf(0.7) * 1.3).max(3.0).min(14.0);
                let x = rect.right() - 14.0 - (8 - i) as f32 * 5.0;
                let r = egui::Rect::from_min_size(pos2(x, rect.center().y - bh / 2.0), vec2(3.0, bh));
                ui.painter().rect_filled(r, CornerRadius::same(1), if lit > 0.04 { p.ink } else { p.line });
            }
            focus_ring(ui, &resp, rect, 12, p.ink);
            if resp.clicked() && !on {
                pick = Some(name.clone());
            }
            ui.add_space(8.0);
        }
        if rows.len() == 1 && !fake && self.welcome_list.as_ref().is_some_and(|m| m.info().names.is_none()) {
            ui.label(RichText::new(t("Looking for microphones…")).font(body(13.0)).color(p.muted));
        }
        if let Some(m) = pick {
            self.settings.mic = m;
            self.save_settings_quietly();
        }
    }

    /// The sidebar: logo (drag it to move the window) and the pages.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        ui.spacing_mut().item_spacing.y = 6.0;
        let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
        self.drag_window(ui, &resp);
        let ppp = ui.ctx().pixels_per_point();
        if self.logo.as_ref().map(|l| l.1) != Some(ppp) {
            self.logo = load_logo(ui.ctx(), (26.0 * ppp).round() as usize).map(|t| (t, ppp));
        }
        if let Some((logo, _)) = &self.logo {
            let r = egui::Rect::from_min_size(pos2(row.left() + 6.0, row.center().y - 13.0), vec2(26.0, 26.0));
            egui::Image::new(logo).paint_at(ui, r);
        }
        let g = ui.painter().layout_no_wrap("Sussurro".into(), semi(16.0), p.ink);
        ui.painter().galley(pos2(row.left() + 6.0 + 26.0 + 10.0, row.center().y - g.size().y / 2.0), g, p.ink);
        ui.add_space(14.0);
        for page in Page::ALL {
            let on = self.page == page;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let h = hover_fade(ui, resp.id, resp.hovered() && !on);
            let fill = if on { SELECTED } else { SELECTED.gamma_multiply(0.65 * h) };
            ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
            if on {
                // The Windows 11 marker: a short rounded bar at the left edge.
                let m = egui::Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0));
                ui.painter().rect_filled(m, CornerRadius::same(2), p.ink);
            }
            if resp.has_focus() {
                ui.painter().rect_stroke(rect.shrink(1.0), CornerRadius::same(8), Stroke::new(1.5, p.ink), egui::StrokeKind::Middle);
            }
            let color = if on { p.ink } else { p.muted };
            nav_icon(ui.painter(), page, pos2(rect.left() + 12.0 + 9.0, rect.center().y), color);
            let galley = ui.painter().layout_no_wrap(page.label().to_string(), if on { semi(14.0) } else { body(14.0) }, color);
            ui.painter().galley(pos2(rect.left() + 12.0 + 18.0 + 12.0, rect.center().y - galley.size().y / 2.0), galley, color);
            if resp.clicked() {
                self.go(page);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(tf!("Version {v}", v = update::current())).font(body(12.0)).color(p.muted));
            });
            if !self.engine_running {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(t("The engine isn't running. Open Sussurro from the Start menu.")).font(body(12.5)).color(p.muted)).wrap());
                });
            }
        });
    }

    /// Opening ("Zoom"): the contents grow from 96% to full size around the
    /// window's centre while fading in from its background, ease-out, 0.28 s.
    fn intro(&mut self, ctx: &egui::Context) {
        const SECS: f32 = 0.28;
        if self.shot.is_some() {
            return;
        }
        // Counted in frames actually shown (each step at most 1/60 s), so a slow
        // first frame or the window appearing late can't skip the animation.
        let p = self.intro_p;
        if p >= 1.0 {
            return;
        }
        let now = Instant::now();
        let dt = self.intro_at.map_or(0.0, |t| (now - t).as_secs_f32()).min(1.0 / 60.0);
        self.intro_at = Some(now);
        // Held at the start until the window is really on screen (Windows can
        // show it a few frames after the first one is drawn).
        if chrome::on_screen(self.hwnd) {
            self.intro_shown += 1;
        }
        if self.intro_shown >= 2 {
            self.intro_p = (p + dt / SECS).min(1.0);
        }
        let e = 1.0 - (1.0 - self.intro_p).powi(3);
        timing(&format!("intro {:.2}", self.intro_p));
        let scale = 0.96 + 0.04 * e;
        let c = ctx.content_rect().center().to_vec2();
        let zoom = egui::emath::TSTransform::new(c * (1.0 - scale), scale);
        ctx.set_transform_layer(egui::LayerId::background(), zoom);
        let veil = (1.0 - e) * 255.0;
        let bg = self.p.bg;
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("intro-veil")));
        painter.rect_filled(ctx.content_rect(), 0.0, Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), veil as u8));
        ctx.request_repaint();
    }

    /// Re-applies Mica after a size change, and remembers where the window is
    /// (saved half a second after it stops moving) so it opens there next time.
    fn track_geometry(&mut self, ctx: &egui::Context, maximized: bool, minimized: bool) {
        if minimized {
            return;
        }
        let (outer, inner, closing) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().close_requested()));
        let Some(inner) = inner else { return };
        if inner.size() != self.last_size {
            if self.last_size != egui::Vec2::ZERO && self.mica {
                // Once, a moment after the size settles (not on every frame of a drag).
                self.restyle_at = Some(Instant::now() + Duration::from_millis(250));
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            self.last_size = inner.size();
        }
        if self.restyle_at.is_some_and(|t| Instant::now() >= t) {
            self.restyle_at = None;
            chrome::style_window(self.hwnd, self.dark, true);
            ctx.request_repaint();
        }
        let line = if maximized {
            // Keep the last normal size and place; just note it was maximised.
            let base = self.geom_saved.split_whitespace().take(4).collect::<Vec<_>>().join(" ");
            if base.is_empty() { return } else { format!("{base} max") }
        } else {
            let o = outer.unwrap_or(inner);
            format!("{:.0} {:.0} {:.0} {:.0}", o.min.x, o.min.y, inner.width(), inner.height())
        };
        if line == self.geom_saved {
            self.geom_pending = None;
            return;
        }
        if closing {
            let _ = std::fs::write(config::data_dir().join("window.txt"), &line);
            self.geom_saved = line;
            return;
        }
        match &self.geom_pending {
            Some((l, at)) if *l == line && at.elapsed() >= Duration::from_millis(500) => {
                let _ = std::fs::write(config::data_dir().join("window.txt"), &line);
                self.geom_saved = line;
                self.geom_pending = None;
            }
            Some((l, _)) if *l == line => ctx.request_repaint_after(Duration::from_millis(200)),
            _ => {
                self.geom_pending = Some((line, Instant::now()));
                ctx.request_repaint_after(Duration::from_millis(600));
            }
        }
    }

    /// Dragging a title area moves the window; double-clicking it maximises or restores.
    fn drag_window(&self, ui: &egui::Ui, resp: &egui::Response) {
        if resp.double_clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!self.maximized));
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    /// With no Windows frame, the window resizes from a thin band along its edges
    /// (wider at the corners): the cursor changes there and pressing starts the resize.
    fn resize_edges(&self, ctx: &egui::Context) {
        use egui::viewport::ResizeDirection as D;
        if self.maximized || self.shot.is_some() {
            return;
        }
        let r = ctx.content_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let (edge, corner) = (5.0, 14.0);
        let near = |d: f32, w: f32| d >= 0.0 && d < w;
        let (l, rt, t, b) = (pos.x - r.left(), r.right() - pos.x, pos.y - r.top(), r.bottom() - pos.y);
        let dir = if (near(l, corner) && near(t, edge)) || (near(l, edge) && near(t, corner)) {
            D::NorthWest
        } else if (near(rt, corner) && near(t, edge)) || (near(rt, edge) && near(t, corner)) {
            D::NorthEast
        } else if (near(l, corner) && near(b, edge)) || (near(l, edge) && near(b, corner)) {
            D::SouthWest
        } else if (near(rt, corner) && near(b, edge)) || (near(rt, edge) && near(b, corner)) {
            D::SouthEast
        } else if near(l, edge) {
            D::West
        } else if near(rt, edge) {
            D::East
        } else if near(t, edge) {
            D::North
        } else if near(b, edge) {
            D::South
        } else {
            return;
        };
        ctx.set_cursor_icon(match dir {
            D::North => egui::CursorIcon::ResizeNorth,
            D::South => egui::CursorIcon::ResizeSouth,
            D::East => egui::CursorIcon::ResizeEast,
            D::West => egui::CursorIcon::ResizeWest,
            D::NorthEast => egui::CursorIcon::ResizeNorthEast,
            D::SouthEast => egui::CursorIcon::ResizeSouthEast,
            D::NorthWest => egui::CursorIcon::ResizeNorthWest,
            D::SouthWest => egui::CursorIcon::ResizeSouthWest,
        });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}

/// A microphone, 16 px, around `c` (the design's 24-unit drawing).
fn mic_icon(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    let k = 16.0 / 24.0;
    let at = |x: f32, y: f32| c + vec2((x - 12.0) * k, (y - 12.0) * k);
    let st = Stroke::new(1.3, color);
    painter.rect_stroke(egui::Rect::from_min_max(at(9.0, 3.0), at(15.0, 14.0)), CornerRadius::same(2), st, egui::StrokeKind::Middle);
    let arc: Vec<egui::Pos2> = (0..=12).map(|i| {
        let a = std::f32::consts::PI * i as f32 / 12.0;
        at(12.0 - 7.0 * a.cos(), 11.0 + 7.0 * a.sin())
    }).collect();
    painter.add(egui::Shape::line(arc, st));
    painter.line_segment([at(12.0, 18.0), at(12.0, 21.0)], st);
}

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

impl eframe::App for Hub {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // With Mica the window starts see-through; everything but the sidebar paints over it.
        if self.mica { [0.0; 4] } else { self.p.bg.to_normalized_gamma_f32() }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.cumulative_frame_nr() < 2 {
            timing("frame");
        }
        self.drive_shots(&ctx);
        // Back from the taskbar after being minimised: open with the zoom again.
        let minimized_now = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.was_minimized && !minimized_now {
            self.intro_p = 0.0;
            self.intro_shown = 0;
            self.intro_at = None;
        }
        self.was_minimized = minimized_now;
        self.intro(&ctx);
        let (focused, minimized, maximized) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false), i.viewport().maximized.unwrap_or(false)));
        // Back in the window: the startup switch may have been changed in Task Manager.
        if focused && !self.focused {
            self.autostart = config::autostart_enabled();
            // Brought back to the front (the window process stays alive when hidden):
            // look for a new version too, at most every 5 minutes.
            if self.shot.is_none() {
                std::thread::spawn(|| update::check_if_older_than(5 * 60));
            }
        }
        self.focused = focused;
        self.maximized = maximized;
        if self.shot.is_none() {
            self.track_geometry(&ctx, maximized, minimized);
        }
        self.background = self.shot.is_none() && (minimized || !focused);
        self.minimized_now = self.shot.is_none() && minimized;
        self.poll(&ctx, false);
        if self.shot_listening() {
            self.phase = "listening".into();
        }
        self.poll_update();
        self.settle_job(&ctx);
        if self.welcome.is_none() {
            self.shortcuts(&ctx);
        }
        if let Some(id) = self.focus_next.take() {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if (self.page != Page::Settings || self.settings_tab != SettingsTab::General || self.welcome.is_some() || self.whats_new) && self.meter.is_some() {
            self.meter = None;
            self.meter_for = None;
        }
        // The voice card listens only while you talk, with Home open and the window not minimized.
        let shared = crate::livelevel::read();
        let want_live = shared.is_none() && self.shot.is_none() && self.welcome.is_none() && self.page == Page::Home && self.phase == "listening" && !minimized;
        if want_live && self.live.is_none() {
            self.live = Some(BackgroundMeter::spawn_level_only(self.settings.mic.clone()));
        } else if !want_live && self.live.is_some() {
            self.live = None;
        }
        self.tick_welcome_meters();
        // Mic level for the Settings meter: jumps up at once, falls back gently.
        let raw = self.meter.as_ref().map(BackgroundMeter::level).unwrap_or(0.0);
        self.mic_level = if raw > self.mic_level { raw } else { self.mic_level * 0.88 + raw * 0.12 };
        // The engine's own level (shared memory) when it has one: instant, no second microphone.
        let live_raw = match shared {
            Some(v) if self.phase == "listening" => v,
            _ => self.live.as_ref().map(BackgroundMeter::level).unwrap_or(0.0),
        };
        self.live_level = if live_raw > self.live_level { live_raw } else { self.live_level * 0.8 + live_raw * 0.2 };
        let wave_moving = self.tick_wave();
        let p = self.p;

        let full = ctx.content_rect();
        let content_left = if let Some(step) = self.welcome {
            ui.painter().rect_filled(full, CornerRadius::ZERO, p.bg);
            self.welcome_screen(ui, step, full);
            full.left()
        } else {
            // With Mica the rail is partly see-through so the backdrop shows; otherwise solid.
            let rail = if self.mica { Color32::from_rgba_unmultiplied(p.rail.r(), p.rail.g(), p.rail.b(), if self.dark { 228 } else { 214 }) } else if self.dark {
                // Without Mica: the grey the dark sidebar shows over Mica, so every PC looks the same.
                Color32::from_rgb(0x25, 0x25, 0x25)
            } else {
                p.rail
            };
            egui::Panel::left("nav")
                .exact_size(RAIL_W)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(rail).inner_margin(Margin { left: 14, right: 14, top: 18, bottom: 16 }))
                .show(ui, |ui| self.sidebar(ui));
            let edge = full.left() + RAIL_W - 0.5;
            ui.painter().line_segment([pos2(edge, full.top()), pos2(edge, full.bottom())], Stroke::new(1.0, p.line));

            // The page area: everything right of the rail, under the strip with the window buttons.
            let area = egui::Rect::from_min_max(pos2(full.left() + RAIL_W, full.top()), full.max);
            ui.painter().rect_filled(area, CornerRadius::ZERO, p.bg);
            let page_rect = egui::Rect::from_min_max(pos2(area.left(), area.top() + CAPTION_H), area.max);
            // One scroll area for the whole page, so its bar sits on the window's right edge;
            // the content inside stays a readable column (max 760 px). Each page keeps its own position.
            let k = settle(self.page_at);
            if k < 1.0 {
                ctx.request_repaint();
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(page_rect), |ui| {
                ui.set_clip_rect(page_rect);
                egui::ScrollArea::vertical().id_salt((self.page.key(), self.settings_tab.key())).auto_shrink([false, false]).show(ui, |ui| {
                    let width = (page_rect.width() - 80.0).clamp(200.0, 760.0);
                    // A new page fades in and slides up 8 px.
                    ui.multiply_opacity(k);
                    Frame::new().inner_margin(Margin { left: 40, right: 40, top: 4, bottom: 28 }).show(ui, |ui| {
                        ui.set_width(width);
                        ui.add_space(8.0 * (1.0 - k));
                        if let Some(a) = self.update.clone() {
                            self.update_banner(ui, &a);
                        }
                        match self.page {
                            Page::Home => self.home(ui),
                            Page::Insights => {
                                let p = self.p;
                                let look = crate::insights_page::Look { card: p.card, ink: p.ink, muted: p.muted, faint: p.faint, subtle: p.subtle, line: p.line, hover: p.hover };
                                crate::insights_page::draw(ui, &look, &self.insights, &mut self.insights_state);
                            }
                            Page::History => self.history_page(ui),
                            Page::Dictionary => self.dictionary(ui),
                            Page::Snippets => self.snippets(ui),
                            Page::Settings if self.whats_new => self.whats_new_page(ui),
                            Page::Style => self.style_page(ui),
                            Page::Settings => self.settings_page(ui),
                        }
                    });
                });
            });
            self.fix_popover(&ctx, page_rect);
            area.left()
        };
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.fix_drag = None;
        }

        // The top strip: drag it to move the window, double-click to maximise; the
        // window buttons sit at its right end.
        let strip = egui::Rect::from_min_max(pos2(content_left, full.top()), pos2(full.right() - 46.0 * 3.0, full.top() + CAPTION_H));
        let drag = ui.interact(strip, egui::Id::NULL.with("title-drag"), Sense::click_and_drag());
        self.drag_window(ui, &drag);
        match caption_buttons(ui, &p, full.right_top(), self.maximized) {
            Some(Caption::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(Caption::Maximize) => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!self.maximized)),
            Some(Caption::Close) => {
                // A move not saved yet (closed within half a second of it) is saved now.
                if let Some((line, _)) = self.geom_pending.take() {
                    let _ = std::fs::write(config::data_dir().join("window.txt"), &line);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            None => {}
        }

        // A short confirmation at the bottom right ("Saved", "Copied"). Errors stay
        // until dismissed with their x.
        if let Some(n) = self.notice.clone() {
            let age = n.at.elapsed().as_secs_f32();
            let life = if n.fix.is_some() { FIX_SECS } else if n.undo.is_empty() { 1.8 } else { UNDO_SECS };
            let actions = n.error || !n.undo.is_empty() || n.fix.is_some();
            if !n.error && age > life {
                self.notice = None;
            } else {
                let alpha = if n.error { 1.0 } else { (1.0 - ((age - (life - 0.4)).max(0.0) / 0.4)).clamp(0.0, 1.0) };
                let inv = p.inverted();
                let mut close = false;
                let mut undo = false;
                let mut fix_all = false;
                let others = n.fix.as_ref().map_or(0, |f| f.others.len());
                let shown = egui::Area::new(egui::Id::NULL.with("notice"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0))
                    .fade_in(self.shot.is_none())
                    .interactable(actions)
                    .show(&ctx, |ui| {
                        let right = if n.error { 6 } else { 14 };
                        Frame::new()
                            .fill(p.pill.gamma_multiply(alpha))
                            .corner_radius(CornerRadius::same(15))
                            .inner_margin(Margin { left: 14, right, top: if n.error { 4 } else { 8 }, bottom: if n.error { 4 } else { 8 } })
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let label = egui::Label::new(RichText::new(&n.text).font(semi(13.0)).color(p.pill_ink.gamma_multiply(alpha)));
                                    if n.error {
                                        ui.set_max_width(440.0);
                                        ui.add(label.wrap());
                                        close = text_button_ex(ui, &inv, "\u{00D7}", p.pill_ink, 15.0, true).on_hover_text(t("Dismiss")).clicked();
                                    } else {
                                        if others > 0 {
                                            // "Added X to your Dictionary. Also in 3 other dictations", the second part quieter.
                                            let more = if others == 1 { t(". Also in 1 other dictation").to_string() } else { tf!(". Also in {n} other dictations", n = others) };
                                            let mut job = egui::text::LayoutJob::default();
                                            job.append(&n.text, 0.0, egui::TextFormat::simple(semi(13.0), p.pill_ink.gamma_multiply(alpha)));
                                            job.append(&more, 0.0, egui::TextFormat::simple(body(13.0), p.pill_ink.gamma_multiply(alpha * 0.62)));
                                            ui.add(egui::Label::new(job).extend());
                                            ui.add_space(8.0);
                                            fix_all = text_button_ex(ui, &inv, t("Fix all"), p.pill_ink.gamma_multiply(alpha), 13.0, true).clicked();
                                        }
                                        else {
                                            ui.add(label.extend());
                                        }
                                        if !n.undo.is_empty() || n.fix.is_some() {
                                            ui.add_space(if others > 0 { 0.0 } else { 8.0 });
                                            undo = text_button_ex(ui, &inv, t("Undo"), p.pill_ink.gamma_multiply(alpha), 13.0, true).clicked();
                                        }
                                    }
                                });
                            });
                    });
                // Hovering keeps it from fading while you decide.
                if actions && !n.error && shown.response.contains_pointer() && age > life - 2.0 {
                    if let Some(m) = self.notice.as_mut() {
                        m.at = Instant::now() - Duration::from_secs_f32(life - 2.0);
                    }
                }
                if close {
                    self.notice = None;
                }
                if fix_all {
                    if let Some(rec) = n.fix.clone() {
                        self.fix_all(&ctx, *rec);
                    }
                } else if undo {
                    match &n.fix {
                        Some(rec) => self.undo_fix(&ctx, rec),
                        None => self.undo_learned(&n.undo),
                    }
                }
            }
        }

        // Keep animating while something moves; otherwise check the engine a few times a
        // second. Minimized or in the background: at most once a second.
        self.resize_edges(&ctx);
        let moving = self.phase != "idle"
            || (self.page == Page::Settings && self.settings_tab == SettingsTab::General)
            || self.notice.as_ref().is_some_and(|n| !n.error)
            || self.job_running().is_some()
            || self.welcome == Some(1)
            || self.live.is_some()
            || wave_moving;
        // Minimized: once a second. Behind another app (you're dictating into it): keep
        // up with the engine, so "Listening" shows the moment you press the keys.
        let every = if self.minimized_now {
            Duration::from_secs(1)
        } else if moving {
            Duration::from_millis(16)
        } else if self.background {
            Duration::from_millis(250)
        } else {
            Duration::from_millis(300)
        };
        ui.ctx().request_repaint_after(every);
    }
}

impl Hub {
    /// Keyboard shortcuts (they work from inside text fields too):
    /// Ctrl+1..6 open a page, Alt+Up / Alt+Down the page above or below,
    /// Ctrl+[ / Ctrl+] (or Alt+Left / Alt+Right) go back and forward through
    /// the pages visited, Ctrl+F jumps to the History search.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
        let (go, find, step, hist) = ctx.input_mut(|i| {
            let go = keys.iter().position(|k| i.consume_key(Modifiers::COMMAND, *k));
            let find = i.consume_key(Modifiers::COMMAND, Key::F);
            let step = if i.consume_key(Modifiers::ALT, Key::ArrowUp) {
                -1
            } else if i.consume_key(Modifiers::ALT, Key::ArrowDown) {
                1
            } else {
                0
            };
            // Ctrl+[ and Ctrl+] by the key or by its place on the keyboard (on
            // layouts where [ needs AltGr, the key right of P).
            let mut hist = 0;
            i.events.retain(|e| match e {
                egui::Event::Key { key, physical_key, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift => {
                    let is = |k: Key| *key == k || *physical_key == Some(k);
                    if is(Key::OpenBracket) {
                        hist = -1;
                        false
                    } else if is(Key::CloseBracket) {
                        hist = 1;
                        false
                    } else {
                        true
                    }
                }
                _ => true,
            });
            if hist == 0 && i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                hist = -1;
            } else if hist == 0 && i.consume_key(Modifiers::ALT, Key::ArrowRight) {
                hist = 1;
            }
            (go, find, step, hist)
        });
        if let Some(n) = go {
            self.go(Page::ALL[n]);
        }
        if let Some(page) = (step != 0).then(|| self.page.step(step)).flatten() {
            self.go(page);
        }
        let to = match hist {
            -1 => self.nav.back(self.page),
            1 => self.nav.forward(self.page),
            _ => None,
        };
        if let Some(page) = to {
            self.show(page);
        }
        if find {
            self.go(Page::History);
            ctx.memory_mut(|m| m.request_focus(egui::Id::NULL.with(SEARCH_ID)));
        }
    }
}

/// The app icon (assets/icon-256.png), built into the exe.
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

fn decode_png(png: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some((rgba, info.width, info.height))
}

fn window_icon() -> egui::IconData {
    match decode_png(ICON_PNG) {
        Some((rgba, width, height)) => egui::IconData { rgba, width, height },
        None => egui::IconData::default(),
    }
}

/// Box weights for shrinking `from` pixels to `to`: for each output pixel, the
/// source pixels it covers and how much of each.
fn area_weights(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = from as f32 / to as f32;
    (0..to)
        .map(|o| {
            let (a, b) = (o as f32 * scale, (o + 1) as f32 * scale);
            (a.floor() as usize..(b.ceil() as usize).min(from))
                .map(|i| (i, ((i + 1) as f32).min(b) - (i as f32).max(a)))
                .filter(|&(_, w)| w > 0.0)
                .collect()
        })
        .collect()
}

/// The app icon shrunk on the CPU to exactly `px` screen pixels (averaging every
/// source pixel), so the sidebar logo has smooth edges at any display scale.
fn load_logo(ctx: &egui::Context, px: usize) -> Option<egui::TextureHandle> {
    Some(ctx.load_texture("logo", shrink_png(ICON_PNG, px)?, egui::TextureOptions::LINEAR))
}

/// A square PNG at exactly `px` by `px`.
pub(crate) fn shrink_png(png: &[u8], px: usize) -> Option<egui::ColorImage> {
    let (rgba, w, h) = decode_png(png)?;
    let (w, h, px) = (w as usize, h as usize, px.clamp(8, 256));
    let (wx, wy) = (area_weights(w, px), area_weights(h, px));
    let norm = (w as f32 / px as f32) * (h as f32 / px as f32);
    let mut out = Vec::with_capacity(px * px * 4);
    for row in &wy {
        for col in &wx {
            let mut acc = [0f32; 4];
            for &(y, fy) in row {
                for &(x, fx) in col {
                    let i = (y * w + x) * 4;
                    let a = rgba[i + 3] as f32 / 255.0;
                    let k = fx * fy;
                    // Premultiplied, so transparent pixels don't darken the edge.
                    acc[0] += rgba[i] as f32 * a * k;
                    acc[1] += rgba[i + 1] as f32 * a * k;
                    acc[2] += rgba[i + 2] as f32 * a * k;
                    acc[3] += rgba[i + 3] as f32 * k;
                }
            }
            out.extend(acc.iter().map(|v| (v / norm).round().clamp(0.0, 255.0) as u8));
        }
    }
    Some(egui::ColorImage::from_rgba_premultiplied([px, px], &out))
}

/// Saves a picture of every page into `dir` without showing a window: each page,
/// Home while listening, and (when nothing was dictated yet) the three first-run steps.
pub fn shots(dir: &std::path::Path) -> i32 {
    let _ = std::fs::create_dir_all(dir);
    let dir = dir.to_path_buf();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sussurro shots")
            .with_inner_size([980.0, 660.0])
            .with_decorations(false)
            .with_visible(false)
            .with_active(false)
            .with_taskbar(false),
        ..Default::default()
    };
    let mut options = options;
    options.wgpu_options.wgpu_setup = gpu_setup(false);
    let r = eframe::run_native(
        "Sussurro shots",
        options,
        Box::new(move |cc| {
            let mut h = Hub::new(cc, false);
            let first_run = h.welcome.is_some();
            // SUSSURRO_SHOTS_SIZE=760x500 takes every picture at that size (e.g. the narrowest window).
            let base = std::env::var("SUSSURRO_SHOTS_SIZE").ok().and_then(|v| {
                let (w, h) = v.split_once('x')?;
                Some(vec2(w.trim().parse().ok()?, h.trim().parse().ok()?))
            });
            let item = |name: &str, page: Page, welcome: Option<u8>, listening: bool| ShotItem { name: name.into(), page, welcome, listening, whats_new: false, tab: SettingsTab::General, kind: Kind::Chat, fix: FixShot::None, size: base };
            let mut queue: Vec<ShotItem> = Page::ALL.iter().map(|&pg| item(pg.key(), pg, None, false)).collect();
            queue.push(item("home-listening", Page::Home, None, true));
            queue.push(ShotItem { size: Some(vec2(980.0, 1120.0)), ..item("insights-tall", Page::Insights, None, false) });
            // Every section of Settings, and Style: as usual, and in the narrowest window (760 wide).
            for tab in SettingsTab::ALL {
                queue.push(ShotItem { tab, size: Some(vec2(980.0, 860.0)), ..item(&format!("settings-{}", tab.key()), Page::Settings, None, false) });
                queue.push(ShotItem { tab, size: Some(vec2(760.0, 1000.0)), ..item(&format!("settings-{}-narrow", tab.key()), Page::Settings, None, false) });
            }
            queue.push(ShotItem { size: Some(vec2(760.0, 860.0)), ..item("style-narrow", Page::Style, None, false) });
            for (name, kind) in [("style-work", Kind::Work), ("style-email", Kind::Email), ("style-other", Kind::Other)] {
                queue.push(ShotItem { kind, ..item(name, Page::Style, None, false) });
            }
            queue.push(ShotItem { whats_new: true, ..item("whats-new", Page::Settings, None, false) });
            queue.push(ShotItem { size: Some(vec2(760.0, 1400.0)), ..item("insights-narrow-tall", Page::Insights, None, false) });
            // Fix a word: the tip, a word under the pointer, the popover, the notice after.
            if !first_run {
                for (name, fix) in [("history-tip", FixShot::Tip), ("history-hover", FixShot::Hover), ("history-popover", FixShot::Popover), ("history-toast", FixShot::Toast)] {
                    queue.push(ShotItem { fix, ..item(name, Page::History, None, false) });
                }
                queue.push(ShotItem { fix: FixShot::Popover, size: Some(vec2(700.0, 560.0)), ..item("history-popover-narrow", Page::History, None, false) });
            }
            if first_run {
                for step in 0..3 {
                    queue.push(item(&format!("welcome-{}", step + 1), Page::Home, Some(step), false));
                }
            }
            h.shot = Some(Shot { dir, queue, frames: 0, requested: false, image: Default::default() });
            Ok(Box::new(h))
        }),
    );
    if r.is_ok() { 0 } else { 1 }
}

/// The window frame: no Windows title bar, rounded corners on Windows 11, a dark
/// frame in dark mode, and the Mica backdrop behind the sidebar where it works.
/// dwmapi is loaded at run time, so nothing here stops the window on older Windows.
mod chrome {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    const DWMWCP_ROUND: u32 = 2;
    const DWMSBT_MAINWINDOW: u32 = 2;

    #[repr(C)]
    struct Margins {
        left: i32,
        right: i32,
        top: i32,
        bottom: i32,
    }

    type SetAttribute = unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32;
    type ExtendFrame = unsafe extern "system" fn(HWND, *const Margins) -> i32;

    fn dwm(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
        let lib: Vec<u16> = "dwmapi.dll".encode_utf16().chain(Some(0)).collect();
        unsafe {
            let m = LoadLibraryW(lib.as_ptr());
            if m.is_null() {
                return None;
            }
            GetProcAddress(m, name.as_ptr())
        }
    }

    fn set_attribute(hwnd: usize, attr: u32, value: u32) -> bool {
        let Some(f) = dwm(b"DwmSetWindowAttribute\0") else { return false };
        unsafe {
            let f: SetAttribute = std::mem::transmute(f);
            f(hwnd as HWND, attr, &value as *const u32 as *const _, 4) == 0
        }
    }

    /// The Windows build number (22621 = Windows 11 22H2, the first with Mica for apps).
    #[allow(dead_code)]
    pub fn windows_build() -> u32 {
        use windows_sys::Win32::System::Registry::*;
        let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion".encode_utf16().chain(Some(0)).collect();
        let val: Vec<u16> = "CurrentBuildNumber".encode_utf16().chain(Some(0)).collect();
        let mut buf = [0u16; 16];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as *mut _, &mut size) };
        if r != 0 {
            return 0;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n]).trim().parse().unwrap_or(0)
    }

    /// Whether to ask for Mica: Windows 11 22H2 or later, unless SUSSURRO_NO_MICA is set.
    #[allow(dead_code)]
    pub fn mica_supported() -> bool {
        std::env::var_os("SUSSURRO_NO_MICA").is_none() && windows_build() >= 22621
    }

    /// This process's main window: the top-level winit window on this thread.
    pub fn own_window() -> usize {
        unsafe extern "system" fn each(h: HWND, found: LPARAM) -> windows_sys::core::BOOL {
            unsafe {
                let mut buf = [0u16; 64];
                let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
                if String::from_utf16_lossy(&buf[..n]) != "Window Class" || !GetWindow(h, GW_OWNER).is_null() {
                    return 1;
                }
                *(found as *mut usize) = h as usize;
                0
            }
        }
        let mut found = 0usize;
        unsafe { EnumThreadWindows(windows_sys::Win32::System::Threading::GetCurrentThreadId(), Some(each), &mut found as *mut usize as LPARAM) };
        found
    }

    pub fn set_dark(hwnd: usize, dark: bool) {
        if hwnd != 0 {
            set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
        }
    }

    /// Whether the window is really on screen: visible and not cloaked
    /// (Windows keeps a new window cloaked for a moment before showing it).
    pub fn on_screen(hwnd: usize) -> bool {
        if hwnd == 0 {
            return true;
        }
        let mut cloaked: u32 = 0;
        if let Some(f) = dwm(b"DwmGetWindowAttribute\0") {
            type Get = unsafe extern "system" fn(HWND, u32, *mut core::ffi::c_void, u32) -> i32;
            unsafe {
                let f: Get = std::mem::transmute(f);
                f(hwnd as HWND, 14, (&mut cloaked as *mut u32).cast(), 4);
            }
        }
        unsafe { IsWindowVisible(hwnd as HWND) != 0 && IsIconic(hwnd as HWND) == 0 && cloaked == 0 }
    }

    /// Rounded corners and the dark frame; with `mica`, the Mica backdrop. Returns
    /// whether Mica was switched on (Windows accepted it).
    pub fn style_window(hwnd: usize, dark: bool, mica: bool) -> bool {
        if hwnd == 0 {
            return false;
        }
        set_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_dark(hwnd, dark);
        if !mica {
            return false;
        }
        // The backdrop is drawn in the frame; extending the frame over the whole
        // window lets it show wherever the window paints with transparency.
        if let Some(f) = dwm(b"DwmExtendFrameIntoClientArea\0") {
            let m = Margins { left: -1, right: -1, top: -1, bottom: -1 };
            unsafe {
                let f: ExtendFrame = std::mem::transmute(f);
                f(hwnd as HWND, &m);
            }
        }
        let ok = set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW);
        // Again after the backdrop, so Windows draws its dark Mica under a dark app.
        set_dark(hwnd, dark);
        ok
    }
}

/// The open Sussurro window of another process: a top-level window titled
/// "Sussurro" whose process is a sussurro*.exe. (Matching the title alone also
/// finds an Explorer window open on a folder called "sussurro".)
fn find_open_window() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(h: HWND, found: LPARAM) -> windows_sys::core::BOOL {
        unsafe {
            let mut buf = [0u16; 64];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            if String::from_utf16_lossy(&buf[..n]) != config::WINDOW_TITLE || !GetWindow(h, GW_OWNER).is_null() {
                return 1;
            }
            let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            if String::from_utf16_lossy(&buf[..n]) == config::ENGINE_CLASS {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, &mut pid);
            if pid == std::process::id() || !process_is_sussurro(pid) {
                return 1;
            }
            *(found as *mut HWND) = h;
            0
        }
    }
    let mut found: HWND = std::ptr::null_mut();
    unsafe { EnumWindows(Some(each), &mut found as *mut HWND as LPARAM) };
    found
}

/// Whether process `pid` runs an exe named sussurro*.exe.
fn process_is_sussurro(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size) != 0;
        CloseHandle(h);
        if !ok {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase();
        let name = path.rsplit(['\\', '/']).next().unwrap_or("");
        name.starts_with("sussurro") && name.ends_with(".exe")
    }
}

/// Opens the window; returns when it's closed. Only one window at a time.
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// SUSSURRO_TIMING=1: prints how long after the window started each step took.
fn timing(what: &str) {
    if std::env::var_os("SUSSURRO_TIMING").is_some() {
        if let Some(t) = START.get() {
            eprintln!("{:>5} ms  {what}", t.elapsed().as_millis());
        }
    }
}

pub fn run() -> i32 {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow};
    unsafe {
        let name: Vec<u16> = "Local\\sussurro.window".encode_utf16().chain(Some(0)).collect();
        let _m = windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let h = find_open_window();
            if !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            return 0;
        }
    }
    // The model is in memory while the window is open, and leaves when it closes.
    config::tell_engine(config::WINDOW_OPENED);
    let code = run_window();
    config::tell_engine(config::WINDOW_CLOSED);
    code
}

fn run_window() -> i32 {
    // Mica needs a see-through window, and wgpu only gives one on Windows through
    // DX12 drawing into a DirectComposition visual. If that can't start, open the
    // window the usual way with a solid sidebar.
    // Solid window, no Mica: Windows drops the Mica backdrop from part (or all) of
    // a frameless window after maximise and restore, which left the sidebar in two
    // greys. The solid sidebar uses the grey it had over Mica, so it looks the same.
    if open_window(false) {
        return 0;
    }
    // OpenGL didn't start on this PC: DirectX 12 instead.
    USE_DX12.store(true, std::sync::atomic::Ordering::Relaxed);
    if open_window(false) { 0 } else { 1 }
}

/// Where the window was last time ("x y w h" and "max" if maximised), if that
/// spot is still on a screen.
fn saved_geometry() -> Option<(egui::Pos2, egui::Vec2, bool)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
    let s = std::fs::read_to_string(config::data_dir().join("window.txt")).ok()?;
    let v: Vec<f32> = s.split_whitespace().take(4).filter_map(|x| x.parse().ok()).collect();
    let [x, y, w, h] = v[..] else { return None };
    if w < 300.0 || h < 200.0 {
        return None;
    }
    // The title strip must be on a screen (a monitor may have been unplugged).
    let probe = POINT { x: (x + w / 2.0) as i32, y: (y + 20.0) as i32 };
    if unsafe { MonitorFromPoint(probe, MONITOR_DEFAULTTONULL) }.is_null() {
        return None;
    }
    Some((egui::pos2(x, y), egui::vec2(w, h), s.contains("max")))
}

static USE_DX12: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One graphics backend, not all: wgpu otherwise starts DirectX 12, Vulkan and
/// OpenGL to compare them. OpenGL starts in about half the time (~150 ms vs
/// ~330 ms on an RTX 3070 Ti); DirectX 12 is the fallback if it fails.
/// SUSSURRO_BACKEND=dx12|vulkan|gl picks one (testing).
fn gpu_setup(mica: bool) -> eframe::egui_wgpu::WgpuSetup {
    use eframe::{egui_wgpu, wgpu};
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = match std::env::var("SUSSURRO_BACKEND").as_deref() {
        Ok("vulkan") => wgpu::Backends::VULKAN,
        Ok("dx12") => wgpu::Backends::DX12,
        Ok("gl") => wgpu::Backends::GL,
        _ if mica || USE_DX12.load(std::sync::atomic::Ordering::Relaxed) => wgpu::Backends::DX12,
        _ => wgpu::Backends::GL,
    };
    if mica {
        setup.instance_descriptor.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    egui_wgpu::WgpuSetup::CreateNew(setup)
}

fn open_window(mica: bool) -> bool {
    let _ = START.set(Instant::now());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(config::WINDOW_TITLE)
        .with_inner_size([980.0, 660.0])
        .with_min_inner_size([760.0, 500.0])
        .with_decorations(false)
        .with_transparent(mica)
        .with_icon(Arc::new(window_icon()));
    if let Some((pos, size, max)) = saved_geometry() {
        viewport = viewport.with_position(pos).with_inner_size(size).with_maximized(max);
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    options.wgpu_options.wgpu_setup = gpu_setup(mica);
    eframe::run_native(config::WINDOW_TITLE, options, Box::new(move |cc| Ok(Box::new(Hub::new(cc, mica))))).is_ok()
}
