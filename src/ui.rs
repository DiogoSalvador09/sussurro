//! The Sussurro window: Home, History, Dictionary, Snippets, Settings.
//! Runs as its own process (`sussurro --window`); the engine keeps dictating
//! whether it's open or not. Both share the files in %LOCALAPPDATA%\sussurro.

use crate::audio::BackgroundMeter;
use crate::config::{self, EnginePref, InsertMode, Language, Settings, TalkKey};
use crate::history::{self, Entry, Stats};
use crate::update::{self, Available};
use crate::words::{Snippet, Word, Words};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Layout, Margin, RichText,
    Sense, Stroke, TextEdit, Vec2, pos2, vec2,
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
    // On the rail (#ECECEB, the darkest light surface): muted 4.8:1, faint 4.5:1.
    muted: Color32::from_rgb(0x67, 0x67, 0x67),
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
    // On the card (#1A1A1A, the lightest dark surface): muted 5.3:1, faint 4.7:1.
    muted: Color32::from_rgb(0x8E, 0x8E, 0x8E),
    faint: Color32::from_rgb(0x84, 0x84, 0x84),
    subtle: Color32::from_rgb(0x55, 0x55, 0x55),
    line: Color32::from_rgb(0x27, 0x27, 0x27),
    hover: Color32::from_rgb(0x22, 0x22, 0x22),
    pill: Color32::from_rgb(0xEC, 0xEC, 0xEC),
    pill_ink: Color32::from_rgb(0x11, 0x11, 0x11),
    live: Color32::from_rgb(0xE5, 0x48, 0x4D),
};

fn windows_uses_light_theme() -> bool {
    match std::env::var("SUSSURRO_THEME").as_deref() {
        Ok("dark") => return false,
        Ok("light") => return true,
        _ => {}
    }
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

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::path::Path::new("C:\\Windows\\Fonts");
    if let (Ok(regular), Ok(semi)) = (std::fs::read(dir.join("segoeui.ttf")), std::fs::read(dir.join("seguisb.ttf"))) {
        fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(regular)));
        fonts.font_data.insert("segoe-semi".into(), Arc::new(FontData::from_owned(semi)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
        let mut semi_stack = vec!["segoe-semi".to_string()];
        semi_stack.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(FontFamily::Name(SEMI.into()), semi_stack);
    } else {
        let p = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
        fonts.families.insert(FontFamily::Name(SEMI.into()), p);
    }
    ctx.set_fonts(fonts);
}

fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMI.into()))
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

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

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

/// "Today", "Yesterday" or "Monday 3 Mar", from local calendar dates (so a
/// 23 or 25 hour day around a clock change doesn't shift the labels).
fn day_label(ms: i64, today: i64) -> String {
    let l = local(ms);
    match today - day_number(l.year as i64, l.month as i64, l.day as i64) {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => format!("{} {} {}", DAYS[l.weekday as usize % 7], l.day, MONTHS[(l.month as usize).saturating_sub(1) % 12]),
    }
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn minutes_text(m: f64) -> String {
    if m < 1.0 {
        "under a minute".into()
    } else if m < 90.0 {
        format!("{:.0} minutes", m)
    } else {
        format!("{:.1} hours", m / 60.0)
    }
}

// ------------------------------------------------------------------- app ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    History,
    Dictionary,
    Snippets,
    Settings,
}

impl Page {
    const ALL: [Page; 5] = [Page::Home, Page::History, Page::Dictionary, Page::Snippets, Page::Settings];
    fn label(self) -> &'static str {
        match self {
            Page::Home => "Home",
            Page::History => "History",
            Page::Dictionary => "Dictionary",
            Page::Snippets => "Snippets",
            Page::Settings => "Settings",
        }
    }
}

struct Hub {
    page: Page,
    p: Palette,
    dark: bool,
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
    /// Local midnight today (Unix ms) and today's calendar day number.
    today: i64,
    today_day: i64,
    status: String,
    phase: String,
    last_poll: Instant,
    started: Instant,
    engine_running: bool,
    autostart: bool,
    notice: Option<Notice>,
    /// Window focus last frame (re-reads the startup setting when it comes back).
    focused: bool,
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
    bars: [f32; 5],
    shot: Option<Shot>,
    // Brand mark in the sidebar
    /// The sidebar logo and the display scale it was made for.
    logo: Option<(egui::TextureHandle, f32)>,
    mic_level: f32,
    // Updates
    update: Option<Available>,
    update_polled: Instant,
    /// Why the last update failed; shown in the banner until it works or you try again.
    update_error: Option<String>,
    job: Arc<std::sync::Mutex<Job>>,
}

/// The message at the bottom right. Info fades after 1.8 s; errors stay until dismissed.
#[derive(Clone)]
struct Notice {
    text: String,
    at: Instant,
    error: bool,
}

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
    queue: Vec<Page>,
    frames: u32,
    requested: bool,
    image: Arc<std::sync::Mutex<Option<Arc<egui::ColorImage>>>>,
}

impl Hub {
    fn new(cc: &eframe::CreationContext<'_>) -> Hub {
        install_fonts(&cc.egui_ctx);
        let dark = !windows_uses_light_theme();
        let p = if dark { DARK } else { LIGHT };
        style(&cc.egui_ctx, &p, dark);
        let settings = Settings::load();
        let mut h = Hub {
            page: Page::Home,
            p,
            dark,
            settings_base: settings.clone(),
            settings,
            settings_seen: config::settings_modified(),
            words: Words::load(),
            history: Vec::new(),
            history_seen: None,
            history_read: 0,
            history_version: 0,
            stats: Stats::default(),
            stats_key: (u64::MAX, 0),
            today: 0,
            today_day: 0,
            status: String::new(),
            phase: "idle".into(),
            last_poll: Instant::now() - Duration::from_secs(5),
            started: Instant::now(),
            engine_running: false,
            autostart: config::autostart_enabled(),
            notice: None,
            focused: true,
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
            bars: [0.0; 5],
            shot: None,
            logo: None,
            mic_level: 0.0,
            update: None,
            update_polled: Instant::now() - Duration::from_secs(60),
            update_error: None,
            job: Default::default(),
        };
        h.poll(&cc.egui_ctx, true);
        // Opening the window looks for a new version (unless checked in the last 5 minutes);
        // poll_update shows the banner as soon as the answer lands in update.json.
        if h.shot.is_none() {
            std::thread::spawn(|| update::check_if_older_than(5 * 60));
        }
        h
    }

    /// Re-reads what the engine and the tray write (status line, history,
    /// settings) and the Windows theme, a few times a second.
    fn poll(&mut self, ctx: &egui::Context, force: bool) {
        if !force && self.last_poll.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_poll = Instant::now();
        // Screenshots run with no engine: show it as running so the pictures match real use.
        self.engine_running = engine_running() || std::env::var_os("SUSSURRO_SHOTS_ENGINE").is_some();
        let st = std::fs::read_to_string(config::status_path()).unwrap_or_default();
        let mut lines = st.lines();
        self.status = lines.next().unwrap_or("").to_string();
        self.phase = lines.next().unwrap_or("idle").to_string();
        if !self.engine_running {
            self.status = "Not running".into();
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
        // Follow Windows if light/dark changes while open.
        let dark = !windows_uses_light_theme();
        if dark != self.dark {
            self.dark = dark;
            self.p = if dark { DARK } else { LIGHT };
            style(ctx, &self.p, dark);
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

    /// Saves what changed here on top of what's on disk now (the tray may have
    /// changed another setting since this window read the file).
    fn save_settings(&mut self) {
        let merged = Settings::merged(&self.settings_base, &self.settings, Settings::load());
        merged.save();
        self.settings_seen = config::settings_modified();
        self.settings = merged.clone();
        self.settings_base = merged;
        config::notify_engine();
        self.flash("Saved");
    }

    fn flash(&mut self, s: &str) {
        self.notice = Some(Notice { text: s.to_string(), at: Instant::now(), error: false });
    }

    /// An error message: stays until you dismiss it.
    fn flash_error(&mut self, s: &str) {
        self.notice = Some(Notice { text: s.to_string(), at: Instant::now(), error: true });
    }

    fn talk_hint(&self) -> String {
        format!("Hold {} anywhere, talk, and let go.", self.settings.talk_key.label())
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
                Ok(Some(a)) => Ok(format!("Sussurro {} is available", a.version)),
                Ok(None) => Ok("You have the latest version".into()),
                Err(e) => Err(format!("Couldn't check: {e}")),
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
                let (b1, b2) = if error.is_some() { ("Try again", "Release notes") } else { ("Update now", "Later") };
                let measure = |t: &str, f: FontId| ui.painter().layout_no_wrap(t.to_string(), f, p.bg).size().x;
                let buttons = measure(b1, semi(13.5)) + 28.0 + measure(b2, body(13.0)) + 14.0 + ui.spacing().item_spacing.x;
                let reserve = if running == Some("updating") { 160.0 } else { buttons } + 24.0;
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - reserve).max(160.0));
                    let title = if error.is_some() { format!("Sussurro {} didn't install", a.version) } else { format!("Sussurro {} is ready to install", a.version) };
                    ui.label(RichText::new(title).font(semi(14.5)).color(p.bg));
                    if running == Some("updating") {
                        let line = format!("Downloading the new version… {:.0}%", progress * 100.0);
                        ui.add(egui::Label::new(RichText::new(line).font(body(13.0)).color(soft)).truncate());
                    } else if let Some(e) = &error {
                        // The reason stays readable in full: it's what you'd search for or report.
                        ui.add(egui::Label::new(RichText::new(e).font(body(13.0)).color(soft)).wrap());
                    } else {
                        let line = if notes.is_empty() { format!("You have {}. It takes a few seconds and keeps your settings.", update::current()) } else { notes.clone() };
                        ui.add(egui::Label::new(RichText::new(line).font(body(13.0)).color(soft)).truncate());
                    }
                    if running.is_none() && error.is_none() && link(ui, "Skip this version", soft, 12.0).clicked() {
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
                        ui.label(RichText::new("Checking…").font(body(13.0)).color(soft));
                    }
                    None if error.is_some() => {
                        if solid(ui, "Try again", p.bg, p.ink) {
                            self.start_update();
                        }
                        if text_button(ui, &inv, "Release notes", soft) {
                            let url = if a.page_url.is_empty() { format!("https://github.com/{}/releases", update::REPO) } else { a.page_url.clone() };
                            let _ = std::process::Command::new("explorer").arg(url).spawn();
                        }
                    }
                    None => {
                        if solid(ui, "Update now", p.bg, p.ink) {
                            self.start_update();
                        }
                        if text_button(ui, &inv, "Later", soft) {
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

/// Small line icons for the sidebar, drawn at 16 px around `c`.
fn nav_icon(painter: &egui::Painter, page: Page, c: egui::Pos2, color: Color32) {
    let st = Stroke::new(1.6, color);
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| egui::Rect::from_min_max(c + vec2(x0, y0), c + vec2(x1, y1));
    match page {
        Page::Home => {
            painter.line(vec![c + vec2(-7.0, -0.5), c + vec2(0.0, -7.0), c + vec2(7.0, -0.5)], st);
            painter.rect_stroke(r(-5.0, -2.5, 5.0, 7.0), CornerRadius::same(2), st, egui::StrokeKind::Middle);
        }
        Page::History => {
            painter.circle_stroke(c, 7.0, st);
            painter.line(vec![c + vec2(0.0, -4.0), c, c + vec2(3.0, 2.0)], st);
        }
        Page::Dictionary => {
            painter.rect_stroke(r(-6.0, -7.0, 6.0, 7.0), CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment([c + vec2(-2.5, -7.0), c + vec2(-2.5, 7.0)], st);
            painter.line_segment([c + vec2(0.5, -3.0), c + vec2(3.5, -3.0)], st);
        }
        Page::Snippets => {
            painter.rect_stroke(r(-7.0, -6.0, 7.0, 6.0), CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.line_segment([c + vec2(-3.5, -1.5), c + vec2(3.5, -1.5)], st);
            painter.line_segment([c + vec2(-3.5, 2.0), c + vec2(1.0, 2.0)], st);
        }
        Page::Settings => {
            painter.line_segment([c + vec2(-7.0, -3.5), c + vec2(7.0, -3.5)], st);
            painter.line_segment([c + vec2(-7.0, 3.5), c + vec2(7.0, 3.5)], st);
            painter.circle_filled(c + vec2(-2.5, -3.5), 2.6, color);
            painter.circle_filled(c + vec2(3.0, 3.5), 2.6, color);
        }
    }
}

/// The engine wrote something other than its known states: that's its error message
/// (it writes "ready on…", "downloading…", "loading…" or the reason it stopped).
fn engine_failed(status: &str) -> bool {
    !status.is_empty()
        && status != "Not running"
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

/// The signature: the same black capsule that shows above the taskbar while you talk.
fn pill(ui: &mut egui::Ui, p: &Palette, phase: &str, status: &str, bars: &[f32; 5], t: f32) {
    let label = match phase {
        "listening" => "Listening".to_string(),
        "working" => "Writing".to_string(),
        _ if status.starts_with("ready on GPU") => "Ready · GPU".into(),
        _ if status.starts_with("ready on CPU") => "Ready · CPU".into(),
        _ if status.starts_with("downloading") => "Downloading".into(),
        _ if status.starts_with("loading") => "Loading".into(),
        _ if status == "Not running" => "Off".into(),
        _ if engine_failed(status) => "Error".into(),
        _ => "Starting".into(),
    };
    let galley = ui.painter().layout_no_wrap(label, semi(13.0), p.pill_ink);
    let h = 30.0;
    let w = 16.0 + 5.0 * 4.0 + 10.0 + galley.size().x + 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    painter.rect_filled(rect, CornerRadius::same(15), p.pill);
    let mut x = rect.left() + 16.0;
    let cy = rect.center().y;
    for (i, b) in bars.iter().enumerate() {
        let level = match phase {
            "listening" => *b,
            "working" => 0.25 + 0.25 * ((t * 6.0 - i as f32 * 0.7).sin() * 0.5 + 0.5),
            _ => 0.12,
        };
        let bh = 4.0 + level.clamp(0.0, 1.0) * 14.0;
        let color = if phase == "listening" && i == 2 { p.live } else { p.pill_ink };
        painter.rect_filled(egui::Rect::from_center_size(pos2(x + 1.0, cy), vec2(2.5, bh)), CornerRadius::same(2), color);
        x += 4.0;
    }
    painter.galley(pos2(x + 10.0, cy - galley.size().y / 2.0), galley, p.pill_ink);
}

/// A row of choices; the chosen one is filled.
fn segmented<T: Copy + PartialEq>(ui: &mut egui::Ui, p: &Palette, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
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
    for ((v, l), w) in options.iter().zip(widths) {
        let r = egui::Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(w, h - 4.0));
        let id = ui.scope_id().with(("seg", l));
        let resp = ui.interact(r, id, Sense::click());
        let on = *value == *v;
        if on {
            painter.rect_filled(r, CornerRadius::same(6), p.ink);
        } else if resp.hovered() {
            painter.rect_filled(r, CornerRadius::same(6), p.hover);
        }
        let color = if on { p.bg } else { p.ink };
        painter.text(r.center(), egui::Align2::CENTER_CENTER, *l, font.clone(), color);
        if resp.has_focus() {
            // Inside the control's outline, so it isn't clipped; on the filled one, in its own ink.
            painter.rect_stroke(r.shrink(1.5), CornerRadius::same(5), Stroke::new(1.5, if on { p.bg } else { p.ink }), egui::StrokeKind::Middle);
        }
        if resp.clicked() && !on {
            *value = *v;
            changed = true;
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let _ = resp;
        x += w;
    }
    changed
}

fn switch(ui: &mut egui::Ui, p: &Palette, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter_at(rect.expand(1.0));
    let track = if *on { p.ink } else { p.line };
    painter.rect_filled(rect, CornerRadius::same(11), track);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    painter.circle_filled(pos2(x, rect.center().y), 8.0, if *on { p.bg } else { Color32::WHITE });
    focus_ring(ui, &resp, rect, 13, p.ink);
    resp.clicked()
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
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.hover);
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
    let fill = if !enabled { p.subtle } else if resp.hovered() { p.ink.gamma_multiply(0.85) } else { p.ink };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.bg);
    focus_ring(ui, &resp, rect, 10, p.ink);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

fn field(ui: &mut egui::Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add(
        TextEdit::singleline(text)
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
    ui.label(RichText::new(title).font(semi(26.0)).color(p.ink));
    ui.add_space(2.0);
    ui.label(RichText::new(line).font(body(14.0)).color(p.muted));
    ui.add_space(24.0);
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
        .corner_radius(CornerRadius::same(12))
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Settings that belong together: a small heading and one card holding the rows.
fn group(ui: &mut egui::Ui, p: &Palette, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(title).font(semi(13.0)).color(p.muted));
    ui.add_space(2.0);
    card(ui, p, Margin::symmetric(20, 0), add);
    ui.add_space(26.0);
}

/// A settings row inside a group: name and a short explanation on the left, the
/// control on the right. Rows after the first get a divider above them.
/// When the window is too narrow for both side by side, the control goes under
/// the text. (The control's width is measured each frame and used the next.)
fn setting_row(ui: &mut egui::Ui, p: &Palette, first: bool, name: &str, help: &str, control: impl FnOnce(&mut egui::Ui)) {
    if !first {
        hairline(ui, p);
    }
    ui.add_space(14.0);
    let id = egui::Id::NULL.with(("setting-row-width", name));
    let control_w: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let avail = ui.available_width();
    let text_w = (avail - control_w - 24.0).min(300.0);
    let stacked = control_w > 0.0 && text_w < 180.0;
    let text = |ui: &mut egui::Ui| {
        ui.label(RichText::new(name).font(semi(14.5)).color(p.ink));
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
            ui.label(RichText::new("Sussurro can't dictate right now").font(semi(15.0)).color(p.ink));
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(sentence(&self.status)).font(body(13.5)).color(p.muted)).wrap());
        });
        ui.add_space(14.0);
    }

    fn home(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let last = self.history.last().cloned();
        match last {
            None => {
                page_title(ui, &p, "Nothing dictated yet", &self.talk_hint());
                self.engine_error(ui);
                ui.label(RichText::new("What you say will show up here, with how many words you've spoken and how much typing it saved you.").font(body(14.0)).color(p.muted));
            }
            Some(e) => {
                ui.scope(|ui| {
                self.engine_error(ui);
                let copy = card(ui, &p, Margin { left: 24, right: 18, top: 20, bottom: 16 }, |ui| {
                    ui.label(RichText::new("Last thing you said").font(body(13.0)).color(p.muted));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(&e.text).font(body(23.0)).color(p.ink)).wrap());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let meta = format!("{} · {} · {}", if e.app.is_empty() { "Unknown app" } else { &e.app }, clock(e.t), if e.lang == "pt" { "Português" } else { "English" });
                        ui.label(RichText::new(meta).font(body(13.0)).color(p.muted));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| text_button(ui, &p, "Copy", p.ink)).inner
                    })
                    .inner
                });
                if copy {
                    ui.ctx().copy_text(e.text.clone());
                    self.flash("Copied");
                }
                ui.add_space(14.0);

                let s = self.stats;
                let gap = 14.0;
                let w = (ui.available_width() - gap * 2.0) / 3.0;
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
                for (i, (n, label)) in [(s.today, "words today"), (s.week, "words this week"), (s.total, "words in total")].into_iter().enumerate() {
                    let rect = egui::Rect::from_min_size(row.min + vec2(i as f32 * (w + gap), 0.0), vec2(w, row.height()));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)), |ui| {
                        card(ui, &p, Margin { left: 20, right: 16, top: 16, bottom: 16 }, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(thousands(n)).font(semi(30.0)).color(p.ink));
                            ui.label(RichText::new(label).font(body(13.0)).color(p.muted));
                        });
                    });
                }
                ui.add_space(14.0);
                if s.wpm > 0.0 {
                    let line = format!(
                        "You speak at about {:.0} words a minute. Compared with typing at {:.0}, that's {} saved.",
                        s.wpm,
                        history::TYPING_WPM,
                        minutes_text(s.minutes_saved)
                    );
                    ui.label(RichText::new(line).font(body(14.0)).color(p.muted));
                }
                ui.add_space(28.0);
                ui.label(RichText::new("Recent").font(semi(13.0)).color(p.muted));
                ui.add_space(2.0);
                let recent: Vec<Entry> = self.history.iter().rev().skip(1).take(5).cloned().collect();
                if recent.is_empty() {
                    ui.label(RichText::new("Your earlier dictations will appear here.").font(body(13.0)).color(p.muted));
                }
                if !recent.is_empty() {
                    card(ui, &p, Margin::symmetric(18, 0), |ui| {
                        for (i, e) in recent.iter().enumerate() {
                            self.history_row(ui, e, false, i == 0);
                        }
                    });
                }
                ui.add_space(12.0);
                });
            }
        }
    }

    /// One dictation. Click (or Enter on) the row to copy it; Copy and Delete
    /// show while the pointer is over the row or one of them has keyboard focus.
    fn history_row(&mut self, ui: &mut egui::Ui, e: &Entry, deletable: bool, first: bool) {
        let p = self.p;
        if !first {
            hairline(ui, &p);
        }
        let row_id = egui::Id::NULL.with(("history-row", e.t, deletable));
        let show = row_active(ui, row_id);
        let mut copy = false;
        let mut delete = false;
        let mut focus = false;
        let resp = ui
            .scope_builder(egui::UiBuilder::new().id_salt(row_id).sense(Sense::click()), |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(48.0);
                        ui.add_space(14.0);
                        ui.add(egui::Label::new(RichText::new(clock(e.t)).font(body(13.0)).color(p.faint)).selectable(false));
                    });
                    let w = (ui.available_width() - 118.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        ui.add_space(12.0);
                        ui.add(egui::Label::new(RichText::new(&e.text).font(body(14.5)).color(p.ink)).wrap().selectable(false));
                        if !e.app.is_empty() {
                            ui.add(egui::Label::new(RichText::new(&e.app).font(body(12.0)).color(p.muted)).selectable(false));
                        }
                        ui.add_space(12.0);
                    });
                    ui.vertical(|ui| {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let c = text_button_ex(ui, &p, "Copy", p.ink, 13.0, show);
                            focus |= c.has_focus();
                            copy |= c.clicked();
                            if deletable {
                                let d = text_button_ex(ui, &p, "Delete", p.muted, 13.0, show);
                                focus |= d.has_focus();
                                delete |= d.clicked();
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
            self.flash("Copied");
        }
        if delete {
            history::delete(e.t, &e.text);
            let ctx = ui.ctx().clone();
            self.poll(&ctx, true);
            self.flash("Deleted");
        }
    }

    fn history_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        let n = self.history.len();
        let line = if !self.settings.keep_history {
            "History is switched off in Settings, so new dictations aren't saved.".to_string()
        } else if n == 0 {
            "Everything you dictate is kept here, on this PC only.".to_string()
        } else {
            format!("{} dictations, kept on this PC only.", thousands(n))
        };
        page_title(ui, &p, "History", &line);
        if self.confirm_clear && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_clear = false;
        }
        ui.horizontal(|ui| {
            let search_w = (ui.available_width() - 200.0).clamp(160.0, 320.0);
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .id(egui::Id::NULL.with(SEARCH_ID))
                    .hint_text("Search what you said")
                    .desired_width(search_w)
                    .margin(Margin::symmetric(12, 9))
                    .font(body(14.0)),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if n > 0 {
                    if self.confirm_clear {
                        if text_button(ui, &p, "Cancel", p.muted) {
                            self.confirm_clear = false;
                        }
                        if text_button(ui, &p, "Yes, delete everything", p.live) {
                            history::clear();
                            self.confirm_clear = false;
                            let ctx = ui.ctx().clone();
                            self.poll(&ctx, true);
                            self.flash("History cleared");
                        }
                    } else if text_button(ui, &p, "Clear history", p.muted) {
                        self.confirm_clear = true;
                    }
                }
            });
        });
        ui.add_space(20.0);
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
            ui.label(RichText::new(format!("Nothing you said matches \"{}\".", self.search.trim())).color(p.muted));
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
                ui.label(RichText::new(format!("Showing the newest {} of {}.", thousands(shown), thousands(list.matches))).font(body(13.0)).color(p.muted));
                if text_button(ui, &p, "Show more", p.ink) {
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
            "Dictionary",
            "Names, slang and rare words, spelled the way you want them. Sussurro gives these to the speech model and fixes them after.",
        );
        let mut add = false;
        card(ui, &p, Margin::same(16), |ui| {
            ui.horizontal(|ui| {
                let button_w = ui.painter().layout_no_wrap("Add word".into(), semi(13.5), p.bg).size().x + 28.0;
                let w = ((ui.available_width() - button_w - ui.spacing().item_spacing.x * 2.0) / 2.0).max(100.0);
                let r1 = field(ui, &mut self.new_word, "Word or phrase, e.g. Kubernetes", w);
                let r2 = field(ui, &mut self.new_replacement, "Write instead (optional)", w);
                let enter = (r1.lost_focus() || r2.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if primary(ui, &p, "Add word", !self.new_word.trim().is_empty()) || (enter && !self.new_word.trim().is_empty()) {
                    add = true;
                }
            });
        });
        if add {
            let phrase = self.new_word.trim().to_string();
            self.words.words.retain(|w| !w.phrase.eq_ignore_ascii_case(&phrase));
            self.words.words.insert(0, Word { phrase, replacement: self.new_replacement.trim().to_string() });
            self.words.save();
            self.new_word.clear();
            self.new_replacement.clear();
            self.flash("Word added");
        }
        ui.add_space(16.0);
        if self.words.words.is_empty() {
            ui.label(RichText::new("No words yet. Add the names Whisper keeps getting wrong.").color(p.muted));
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
                        });
                        ui.add_space(8.0);
                    });
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            let r = text_button_ex(ui, &p, "Remove", p.muted, 13.0, show);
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
            self.words.words.remove(i);
            self.words.save();
            self.flash("Word removed");
        }
    }

    fn snippets(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, "Snippets", "Say a short phrase and Sussurro types the full text: an address, a sign-off, a link.");
        let mut add = false;
        card(ui, &p, Margin::same(16), |ui| {
            let ok = !self.new_trigger.trim().is_empty() && !self.new_snippet.trim().is_empty();
            // Wide: both fields and the button on one line. Narrow: the button
            // goes on its own line under the fields, so it's never cut off.
            let avail = ui.available_width();
            let wide = avail >= 620.0;
            let button_w = ui.painter().layout_no_wrap("Add snippet".into(), semi(13.5), p.bg).size().x + 28.0;
            let gap = ui.spacing().item_spacing.x;
            let trigger_w = if wide { 240.0 } else { ((avail - gap) * 0.4).max(110.0) };
            let snippet_w = if wide { avail - trigger_w - button_w - gap * 2.0 } else { avail - trigger_w - gap };
            ui.horizontal_top(|ui| {
                field(ui, &mut self.new_trigger, "When I say…  e.g. o meu email", trigger_w);
                ui.add(
                    TextEdit::multiline(&mut self.new_snippet)
                        .hint_text("…type this")
                        .desired_width(snippet_w)
                        .desired_rows(2)
                        .margin(Margin::symmetric(10, 7))
                        .font(body(14.0)),
                );
                if wide {
                    add = primary(ui, &p, "Add snippet", ok);
                }
            });
            if !wide {
                ui.add_space(4.0);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| add = primary(ui, &p, "Add snippet", ok));
            }
        });
        if add {
            let trigger = self.new_trigger.trim().to_string();
            self.words.snippets.retain(|s| !s.trigger.eq_ignore_ascii_case(&trigger));
            self.words.snippets.insert(0, Snippet { trigger, text: self.new_snippet.trim_end().to_string() });
            self.words.save();
            self.new_trigger.clear();
            self.new_snippet.clear();
            self.flash("Snippet added");
        }
        ui.add_space(16.0);
        if self.words.snippets.is_empty() {
            ui.label(RichText::new("No snippets yet.").color(p.muted));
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
                            let r = text_button_ex(ui, &p, "Remove", p.muted, 13.0, show);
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
            self.words.snippets.remove(i);
            self.words.save();
            self.flash("Snippet removed");
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        let p = self.p;
        page_title(ui, &p, "Settings", "Changes apply straight away.");
        // The level meter listens only while this page is open. It opens on its own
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
            "Microphone not found, using Windows default.".to_string()
        } else {
            info.error.clone().unwrap_or_else(|| "Talk to check the level.".into())
        };
        let level = self.mic_level;

        ui.scope(|ui| {
            let mut changed = false;
            let status = self.status.clone();
            let now = if status.starts_with("ready on GPU") {
                "running on your graphics card".to_string()
            } else if status.starts_with("ready on CPU") {
                "running on your processor".to_string()
            } else if status.is_empty() {
                "starting".to_string()
            } else if engine_failed(&status) {
                "stopped by an error (see Home)".to_string()
            } else {
                status.to_lowercase()
            };

            group(ui, &p, "Dictation", |ui| {
                let mut key = self.settings.talk_key;
                setting_row(ui, &p, true, "Talk key", "Hold it, talk, let go. Caps Lock stops working as Caps Lock.", |ui| {
                    changed |= segmented(ui, &p, &mut key, &[(TalkKey::CtrlWin, "Left Ctrl + Win"), (TalkKey::RightCtrl, "Right Ctrl"), (TalkKey::CapsLock, "Caps Lock")]);
                });
                self.settings.talk_key = key;

                let mut mic = self.settings.mic.clone();
                let mics = self.mics.clone();
                setting_row(ui, &p, false, "Microphone", &mic_help, |ui| {
                    let shown = mic.clone().unwrap_or_else(|| "Windows default".into());
                    egui::ComboBox::from_id_salt("mic").width(260.0).selected_text(shown).show_ui(ui, |ui| {
                        if ui.selectable_label(mic.is_none(), "Windows default").clicked() {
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

                let mut lang = self.settings.language;
                setting_row(ui, &p, false, "Language", "Auto picks English or Portuguese each time. Portuguese is always written the European way.", |ui| {
                    changed |= segmented(ui, &p, &mut lang, &[(Language::Auto, "Auto"), (Language::English, "English"), (Language::Portuguese, "Português")]);
                });
                self.settings.language = lang;

                let mut ins = self.settings.insert;
                setting_row(ui, &p, false, "Insert text by", "Pasting is instant and puts your clipboard back. Typing works in apps that block pasting.", |ui| {
                    changed |= segmented(ui, &p, &mut ins, &[(InsertMode::Paste, "Pasting"), (InsertMode::Type, "Typing")]);
                });
                self.settings.insert = ins;
            });

            group(ui, &p, "Speech engine", |ui| {
                let mut eng = self.settings.engine;
                setting_row(ui, &p, true, "Run on", &format!("Now {now}. The processor works on any PC but is slower."), |ui| {
                    changed |= segmented(ui, &p, &mut eng, &[(EnginePref::Auto, "Graphics card"), (EnginePref::CpuOnly, "Processor only")]);
                });
                self.settings.engine = eng;
            });

            group(ui, &p, "Privacy and startup", |ui| {
                let mut hist = self.settings.keep_history;
                setting_row(ui, &p, true, "Keep history", "Save what you dictate so you can find it again. Stays on this PC.", |ui| {
                    changed |= switch(ui, &p, &mut hist);
                });
                self.settings.keep_history = hist;

                let mut auto = self.autostart;
                let mut auto_changed = false;
                setting_row(ui, &p, false, "Start with Windows", "Runs quietly in the tray after you sign in.", |ui| {
                    auto_changed = switch(ui, &p, &mut auto);
                });
                if auto_changed {
                    match config::set_autostart(auto) {
                        Ok(()) => {
                            self.autostart = auto;
                            self.flash(if auto { "Starts with Windows" } else { "Won't start with Windows" });
                        }
                        Err(e) => self.flash_error(&e),
                    }
                }

                let mut open = false;
                setting_row(ui, &p, false, "Your files", "Settings, history, dictionary and the speech model.", |ui| {
                    open = text_button(ui, &p, "Open folder", p.ink);
                });
                if open {
                    let _ = std::process::Command::new("explorer").arg(config::data_dir()).spawn();
                }
            });

            group(ui, &p, "About", |ui| {
                let running = self.job_running();
                let mut check = false;
                let line = format!("Version {}. Checks for new versions while it runs; nothing is installed until you say so.", update::current());
                setting_row(ui, &p, true, "Updates", &line, |ui| {
                    if let Some(job) = running {
                        let what = if job == "updating" { "Updating…" } else { "Checking…" };
                        ui.label(RichText::new(what).font(body(13.0)).color(p.muted));
                    } else {
                        check = text_button(ui, &p, "Check now", p.ink);
                    }
                });
                if check {
                    self.check_for_updates();
                }
                let mut site = false;
                setting_row(ui, &p, false, "Source code", "Free and open source under the MIT license.", |ui| {
                    site = text_button(ui, &p, "Open on GitHub", p.ink);
                });
                if site {
                    let _ = std::process::Command::new("explorer").arg(format!("https://github.com/{}", update::REPO)).spawn();
                }
            });

            if changed {
                self.save_settings();
            }
        });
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
        let Some(&page) = shot.queue.first() else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        self.page = page;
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
            let path = shot.dir.join(format!("{}-{}.png", page.label().to_lowercase(), theme));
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
}

impl eframe::App for Hub {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drive_shots(&ctx);
        let (focused, minimized) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), i.viewport().minimized.unwrap_or(false)));
        // Back in the window: the startup switch may have been changed in Task Manager.
        if focused && !self.focused {
            self.autostart = config::autostart_enabled();
        }
        self.focused = focused;
        self.background = self.shot.is_none() && (minimized || !focused);
        self.poll(&ctx, false);
        self.poll_update();
        self.settle_job(&ctx);
        self.shortcuts(&ctx);
        if self.page != Page::Settings && self.meter.is_some() {
            self.meter = None;
            self.meter_for = None;
        }
        let t = self.started.elapsed().as_secs_f32();
        // Mic level for the Settings meter: jumps up at once, falls back gently.
        let raw = self.meter.as_ref().map(BackgroundMeter::level).unwrap_or(0.0);
        self.mic_level = if raw > self.mic_level { raw } else { self.mic_level * 0.88 + raw * 0.12 };
        // Bars: the mic level on Settings, a gentle wobble while you talk anywhere else.
        let target = if self.phase == "listening" {
            0.55 + 0.35 * (t * 7.3).sin().abs()
        } else if self.page == Page::Settings {
            self.mic_level
        } else {
            0.0
        };
        const SHAPE: [f32; 5] = [0.55, 0.85, 1.0, 0.8, 0.6];
        for i in 0..5 {
            let wob = 0.75 + 0.25 * (t * (6.0 + i as f32 * 1.6)).sin();
            let goal = target * SHAPE[i] * wob;
            self.bars[i] += (goal - self.bars[i]) * 0.3;
        }
        let p = self.p;
        let pill_phase = if self.page == Page::Settings && self.phase == "idle" && target > 0.3 { "listening".to_string() } else { self.phase.clone() };

        egui::Panel::left("nav").exact_size(210.0).resizable(false).frame(Frame::new().fill(p.rail).inner_margin(Margin { left: 20, right: 16, top: 24, bottom: 20 })).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let ppp = ui.ctx().pixels_per_point();
                if self.logo.as_ref().map(|l| l.1) != Some(ppp) {
                    self.logo = load_logo(ui.ctx(), (28.0 * ppp).round() as usize).map(|t| (t, ppp));
                }
                if let Some((logo, _)) = &self.logo {
                    ui.add(egui::Image::new(logo).fit_to_exact_size(vec2(28.0, 28.0)));
                }
                ui.label(RichText::new("Sussurro").font(semi(19.0)).color(p.ink));
            });
            ui.add_space(18.0);
            pill(ui, &p, &pill_phase, &self.status, &self.bars, t);
            ui.add_space(30.0);
            for page in Page::ALL {
                let on = self.page == page;
                let galley = ui.painter().layout_no_wrap(page.label().to_string(), if on { semi(14.5) } else { body(14.5) }, if on { p.ink } else { p.muted });
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if on {
                    ui.painter().rect_filled(rect, CornerRadius::same(8), p.bg);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(8), p.hover);
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(rect.shrink(1.0), CornerRadius::same(8), Stroke::new(1.5, p.ink), egui::StrokeKind::Middle);
                }
                nav_icon(ui.painter(), page, pos2(rect.left() + 21.0, rect.center().y), if on { p.ink } else { p.muted });
                ui.painter().galley(pos2(rect.left() + 40.0, rect.center().y - galley.size().y / 2.0), galley, p.ink);
                if resp.clicked() {
                    self.page = page;
                    self.confirm_clear = false;
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                let hint = if self.engine_running { self.talk_hint() } else { "The engine isn't running. Open Sussurro from the Start menu.".into() };
                ui.label(RichText::new(format!("Version {}", update::current())).font(body(12.0)).color(p.faint));
                ui.add(egui::Label::new(RichText::new(hint).font(body(12.5)).color(p.muted)).wrap());
            });
        });

        // The page area: everything right of the rail, content capped at a readable width.
        let full = ui.ctx().content_rect();
        let area = egui::Rect::from_min_max(pos2(full.left() + 210.0, full.top()), full.max);
        ui.painter().rect_filled(area, CornerRadius::ZERO, p.bg);
        // One scroll area for the whole page, so its bar sits on the window's right edge;
        // the content inside stays a readable column (max 760 px). Each page keeps its own position.
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.set_clip_rect(area);
            egui::ScrollArea::vertical().id_salt(self.page.label()).auto_shrink([false, false]).show(ui, |ui| {
                let width = (area.width() - 88.0).clamp(200.0, 760.0);
                Frame::new().inner_margin(Margin { left: 44, right: 44, top: 36, bottom: 32 }).show(ui, |ui| {
                    ui.set_width(width);
                    if let Some(a) = self.update.clone() {
                        self.update_banner(ui, &a);
                    }
                    match self.page {
                        Page::Home => self.home(ui),
                        Page::History => self.history_page(ui),
                        Page::Dictionary => self.dictionary(ui),
                        Page::Snippets => self.snippets(ui),
                        Page::Settings => self.settings_page(ui),
                    }
                });
            });
        });

        // A short confirmation at the bottom right ("Saved", "Copied"). Errors stay
        // until dismissed with their x.
        if let Some(n) = self.notice.clone() {
            let age = n.at.elapsed().as_secs_f32();
            if !n.error && age > 1.8 {
                self.notice = None;
            } else {
                let alpha = if n.error { 1.0 } else { (1.0 - ((age - 1.4).max(0.0) / 0.4)).clamp(0.0, 1.0) };
                let inv = p.inverted();
                let mut close = false;
                egui::Area::new(egui::Id::NULL.with("notice"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0))
                    .interactable(n.error)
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
                                        close = text_button_ex(ui, &inv, "\u{00D7}", p.pill_ink, 15.0, true).on_hover_text("Dismiss").clicked();
                                    } else {
                                        ui.add(label.extend());
                                    }
                                });
                            });
                    });
                if close {
                    self.notice = None;
                }
            }
        }

        // Keep animating while something moves; otherwise check the engine a few times a
        // second. Minimized or in the background: at most once a second.
        let moving = self.phase != "idle" || self.page == Page::Settings || self.notice.as_ref().is_some_and(|n| !n.error) || self.job_running().is_some();
        let every = if self.background {
            Duration::from_secs(1)
        } else if moving {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(300)
        };
        ui.ctx().request_repaint_after(every);
    }
}

impl Hub {
    /// Ctrl+1..5 switch pages, Ctrl+F jumps to the History search.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let keys = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5];
        let (go, find) = ctx.input_mut(|i| {
            let go = keys.iter().position(|k| i.consume_key(egui::Modifiers::COMMAND, *k));
            (go, i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        });
        if let Some(n) = go {
            self.page = Page::ALL[n];
            self.confirm_clear = false;
        }
        if find {
            self.page = Page::History;
            ctx.memory_mut(|m| m.request_focus(egui::Id::NULL.with(SEARCH_ID)));
        }
    }
}

/// The app icon (assets/icon-256.png), built into the exe.
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

fn decode_icon() -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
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
    match decode_icon() {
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
    let (rgba, w, h) = decode_icon()?;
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
    let img = egui::ColorImage::from_rgba_premultiplied([px, px], &out);
    Some(ctx.load_texture("logo", img, egui::TextureOptions::LINEAR))
}

/// Saves a picture of every page into `dir` without showing a window.
pub fn shots(dir: &std::path::Path) -> i32 {
    let _ = std::fs::create_dir_all(dir);
    let dir = dir.to_path_buf();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sussurro shots")
            .with_inner_size([980.0, 660.0])
            .with_visible(false)
            .with_active(false)
            .with_taskbar(false),
        ..Default::default()
    };
    let r = eframe::run_native(
        "Sussurro shots",
        options,
        Box::new(move |cc| {
            let mut h = Hub::new(cc);
            h.shot = Some(Shot { dir, queue: Page::ALL.to_vec(), frames: 0, requested: false, image: Default::default() });
            Ok(Box::new(h))
        }),
    );
    if r.is_ok() { 0 } else { 1 }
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
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(config::WINDOW_TITLE)
            .with_inner_size([980.0, 660.0])
            .with_min_inner_size([760.0, 500.0])
            .with_icon(Arc::new(window_icon())),
        ..Default::default()
    };
    match eframe::run_native(config::WINDOW_TITLE, options, Box::new(|cc| Ok(Box::new(Hub::new(cc))))) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[allow(dead_code)]
fn _unused(_: Vec2) {}
