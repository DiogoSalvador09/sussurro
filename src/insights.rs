//! Insights: numbers about how you use Sussurro, worked out from the local
//! history (nothing leaves the PC). Pure: the window hands in the entries, the
//! time and a "which local day is this" function, and draws what comes back
//! (see `insights_page`).

use crate::history::{Entry, TYPING_WPM};
use std::collections::{BTreeMap, HashMap, HashSet};

/// "30 days" on the page: today and the 29 days before it.
pub const RECENT_DAYS: i64 = 30;
/// The calendar shows this many weeks per page.
pub const GRID_WEEKS: i64 = 26;

// ------------------------------------------------------------- calendar ----

/// Days since 1970-01-01 for a calendar date (Howard Hinnant's days_from_civil).
pub fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date (year, month 1-12, day 1-31) of a day number.
pub fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// 0 = Sunday .. 6 = Saturday.
pub fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

#[cfg(test)]
fn days_in_month(y: i64, m: i64) -> i64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    day_number(ny, nm, 1) - day_number(y, m, 1)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// "Wed 9 Dec", with the year when it isn't this year's ("Wed 10 Dec 2025").
pub fn day_title(day: i64, today: i64) -> String {
    let (y, m, d) = civil(day);
    let short = format!("{} {} {}", WEEKDAYS[weekday(day) as usize], d, MONTHS[(m - 1) as usize]);
    if y == civil(today).0 { short } else { format!("{short} {y}") }
}

/// This month so far (1st .. today) and the same days of last month (1st .. the
/// same day of the month, or its last day when last month was shorter). Inclusive.
pub fn month_windows(today: i64) -> ((i64, i64), (i64, i64)) {
    let (y, m, d) = civil(today);
    let this_start = day_number(y, m, 1);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let last_start = day_number(py, pm, 1);
    let next = day_number(y, m, 1);
    let last_end = (last_start + d - 1).min(next - 1);
    ((this_start, today), (last_start, last_end))
}

/// 1,234,567.
pub fn thousands(n: u64) -> String {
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

/// "4 h 34 min", "12 min", "2 h", or "under a minute".
pub fn duration_text(minutes: f64) -> String {
    let m = minutes.max(0.0).round() as u64;
    if minutes < 1.0 || m == 0 {
        return "under a minute".into();
    }
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// How many times faster than typing: "4×", "2.5×".
pub fn times_typing(wpm: u32) -> String {
    let r = (wpm as f64 / TYPING_WPM * 10.0).round() / 10.0;
    if r.fract() == 0.0 || r >= 10.0 { format!("{:.0}×", r.round()) } else { format!("{r:.1}×") }
}

// --------------------------------------------------------------- badges ----

#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub text: String,
}

/// This month against the same days of last month. None when last month had
/// nothing to compare with. Up to 2x reads as a percentage, 2x-20x as "N×",
/// beyond as "20×+"; a drop is always a percentage.
pub fn badge(this: u64, last: u64) -> Option<Badge> {
    if last == 0 {
        return None;
    }
    if this == last {
        return Some(Badge { text: "Same as last month".into() });
    }
    let r = this as f64 / last as f64;
    let text = if r < 1.0 {
        format!("↓ {:.0}% this month", ((1.0 - r) * 100.0).round().max(1.0))
    } else if r < 2.0 {
        format!("↑ {:.0}% this month", ((r - 1.0) * 100.0).round().clamp(1.0, 99.0))
    } else if r <= 20.0 {
        format!("↑ {:.0}× this month", r.floor())
    } else {
        "↑ 20×+ this month".to_string()
    };
    Some(Badge { text })
}

// ----------------------------------------------------------- categories ----

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Category {
    Personal,
    Work,
    Email,
    Ai,
    Code,
    Documents,
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Personal => "Personal messages",
            Category::Work => "Work messages",
            Category::Email => "Emails",
            Category::Ai => "AI prompts",
            Category::Code => "Code & terminal",
            Category::Documents => "Documents",
            Category::Other => "Other",
        }
    }
}

/// App names (as the engine records them: the program's file name) in each
/// category, lower case, letters and digits only. A name matches exactly, or as
/// a prefix when it's 4+ letters ("discordptb", "whatsapproot").
const APPS: &[(Category, &[&str])] = &[
    (Category::Personal, &["whatsapp", "telegram", "discord", "messenger", "signal", "instagram", "viber", "skype", "wechat", "element", "beeper"]),
    (Category::Work, &["slack", "teams", "msteams", "zoom", "webex", "mattermost", "rocketchat", "chime"]),
    (Category::Email, &["outlook", "olk", "hxoutlook", "thunderbird", "mailbird", "mailspring", "mail", "spark", "betterbird", "emclient"]),
    (Category::Ai, &["chatgpt", "claude", "copilot", "m365copilot", "gemini", "perplexity", "poe", "lmstudio", "jan", "msty"]),
    (
        Category::Code,
        &[
            "code", "cursor", "windsurf", "zed", "devenv", "idea64", "pycharm64", "webstorm64", "rider64", "clion64", "goland64", "sublimetext",
            "windowsterminal", "cmd", "powershell", "pwsh", "openconsole", "conhost", "wezterm", "alacritty", "warp", "tabby", "mintty", "wt",
        ],
    ),
    (
        Category::Documents,
        &[
            "winword", "word", "notion", "obsidian", "notepad", "onenote", "soffice", "swriter", "typora", "logseq", "evernote", "joplin", "scrivener",
            "excel", "powerpnt", "acrobat",
        ],
    ),
];

fn normalise(app: &str) -> String {
    app.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Which kind of writing an app is for. Browsers are "Other": the page you were
/// on isn't recorded.
pub fn classify(app: &str) -> Category {
    let n = normalise(app);
    if n.is_empty() {
        return Category::Other;
    }
    for (cat, names) in APPS {
        if names.iter().any(|k| n == *k || (k.len() >= 4 && n.starts_with(k))) {
            return *cat;
        }
    }
    Category::Other
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Light,
    Moderate,
    Power,
}

impl Level {
    pub fn of(words: u64) -> Level {
        match words {
            10_000.. => Level::Power,
            1_000.. => Level::Moderate,
            _ => Level::Light,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Level::Power => "Power",
            Level::Moderate => "Moderate",
            Level::Light => "Light",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CategoryStat {
    pub cat: Category,
    pub words: u64,
    /// Share of the range's words, 0..1.
    pub share: f32,
    pub dictations: u64,
    pub avg_words: u64,
    /// Typing at TYPING_WPM minus the time spent speaking.
    pub minutes_saved: f64,
    /// This month against the same days of last month (whatever the range).
    pub badge: Option<Badge>,
    pub level: Level,
}

// ------------------------------------------------------------------ days ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayStat {
    pub words: u64,
    /// Apps by words, most first.
    pub apps: Vec<(String, u64)>,
}

impl DayStat {
    pub fn top_app(&self) -> Option<&str> {
        self.apps.first().map(|(a, _)| a.as_str())
    }
}

/// The calendar's five shades: 0, 1-249, 250-499, 500-749, 750+ words.
pub fn band(words: u64) -> u8 {
    match words {
        0 => 0,
        1..=249 => 1,
        250..=499 => 2,
        500..=749 => 3,
        _ => 4,
    }
}

/// The Sunday starting the week `day` is in.
pub fn week_start(day: i64) -> i64 {
    day - weekday(day)
}

/// The first day (a Sunday) of calendar page `page`, `weeks` columns wide: 0
/// ends with this week, 1 is the `weeks` before, and so on.
pub fn grid_start(today: i64, page: u32, weeks: i64) -> i64 {
    week_start(today) - 7 * (weeks * (page as i64 + 1) - 1)
}

/// How far back the calendar can page: until the page holding your first day.
pub fn max_page(today: i64, first_day: Option<i64>, weeks: i64) -> u32 {
    match first_day {
        Some(f) if f < today => (((week_start(today) - week_start(f)) / 7) / weeks.max(1)) as u32,
        _ => 0,
    }
}

/// Month names over a calendar of `weeks` columns starting on Sunday `start`:
/// (column, name) at the column holding each month's 1st. The first column is
/// named too when the next name is at least three columns away.
pub fn month_labels(start: i64, weeks: i64) -> Vec<(i64, &'static str)> {
    let name = |day: i64| MONTHS[(civil(day).1 - 1) as usize];
    let mut v: Vec<(i64, &'static str)> = (0..weeks).filter(|c| civil(start + 7 * c + 6).2 <= 7).map(|c| (c, name(start + 7 * c + 6))).collect();
    if v.first().is_none_or(|&(c, _)| c >= 3) {
        v.insert(0, (0, name(start)));
    }
    v
}

/// Current streak (consecutive active days ending today or yesterday; 0 when
/// it has lapsed) and the longest ever. `days` is sorted and has no duplicates.
pub fn streaks(days: &[i64], today: i64) -> (u32, u32) {
    let (mut run, mut longest) = (0u32, 0u32);
    let mut prev: Option<i64> = None;
    for &d in days {
        run = if prev == Some(d - 1) { run + 1 } else { 1 };
        longest = longest.max(run);
        prev = Some(d);
    }
    let current = if prev.is_some_and(|p| p >= today - 1) { run } else { 0 };
    (current, longest)
}

// ---------------------------------------------------------------- totals ----

/// Words Sussurro changed for you in one dictation (dictionary entries and
/// snippets, and words it learned from your corrections).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fixes {
    pub dictionary: u64,
    pub corrected: u64,
}

impl Fixes {
    pub fn total(&self) -> u64 {
        self.dictionary + self.corrected
    }
}

/// The numbers for one range (the last 30 days, or all time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figures {
    pub words: u64,
    pub dictations: u64,
    /// Speaking speed over the timed dictations. None without any.
    pub wpm: Option<u32>,
    /// What typing the same words at TYPING_WPM would have taken.
    pub typing_minutes: f64,
    /// Typing minutes minus speaking minutes, never below zero.
    pub minutes_saved: f64,
    pub fixes: u64,
    /// Used categories only, most words first.
    pub categories: Vec<CategoryStat>,
    pub apps: u64,
}

/// Typing `words` at TYPING_WPM minus `speak_ms` of talking, floored at zero.
pub fn time_saved(words: u64, speak_ms: u64) -> f64 {
    (words as f64 / TYPING_WPM - speak_ms as f64 / 60_000.0).max(0.0)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Insights {
    /// The last RECENT_DAYS days (today included).
    pub recent: Figures,
    pub all: Figures,
    /// Speaking speed per day over the last RECENT_DAYS days: (day, wpm), only
    /// days with a timed dictation, oldest first.
    pub speed: Vec<(i64, f32)>,
    /// Current streak in days (ends today or yesterday).
    pub streak: u32,
    pub longest_streak: u32,
    /// Local day number -> what you dictated that day.
    pub days: BTreeMap<i64, DayStat>,
    pub today: i64,
    pub first_day: Option<i64>,
}

/// Everything on the Insights page. `day_of` turns a Unix-ms time into a local
/// day number (`day_number` of the local date); `fixes_of` reads how many words
/// Sussurro fixed in an entry.
pub fn compute(entries: &[Entry], now_ms: i64, day_of: impl Fn(i64) -> i64, fixes_of: impl Fn(&Entry) -> Fixes) -> Insights {
    let today = day_of(now_ms);
    let ((this_a, this_b), (last_a, last_b)) = month_windows(today);
    let recent_from = today - (RECENT_DAYS - 1);
    let mut ins = Insights { today, ..Insights::default() };

    // This month vs the same days last month, per category (shown in both ranges).
    let mut months: HashMap<Category, (u64, u64)> = HashMap::new();
    let mut day_apps: HashMap<i64, HashMap<&str, u64>> = HashMap::new();
    let mut speed: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    let mut recent: Vec<&Entry> = Vec::new();

    for e in entries {
        let w = e.words() as u64;
        let day = day_of(e.t);
        let m = months.entry(classify(&e.app)).or_default();
        if (this_a..=this_b).contains(&day) {
            m.0 += w;
        }
        if (last_a..=last_b).contains(&day) {
            m.1 += w;
        }
        ins.days.entry(day).or_default().words += w;
        if !e.app.is_empty() {
            *day_apps.entry(day).or_default().entry(&e.app).or_default() += w;
        }
        if day >= recent_from {
            recent.push(e);
            if e.audio_ms > 0 && day <= today {
                let s = speed.entry(day).or_default();
                s.0 += w;
                s.1 += e.audio_ms;
            }
        }
    }

    let badges: HashMap<Category, Option<Badge>> = months.into_iter().map(|(c, (this, last))| (c, badge(this, last))).collect();
    ins.all = figures(entries.iter(), &fixes_of, &badges);
    ins.recent = figures(recent.into_iter(), &fixes_of, &badges);
    ins.speed = speed.into_iter().map(|(d, (w, ms))| (d, (w as f64 / (ms as f64 / 60_000.0)) as f32)).collect();

    for (day, m) in day_apps {
        let mut v: Vec<(String, u64)> = m.into_iter().map(|(a, w)| (a.to_string(), w)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if let Some(ds) = ins.days.get_mut(&day) {
            ds.apps = v;
        }
    }
    let active: Vec<i64> = ins.days.keys().copied().collect();
    (ins.streak, ins.longest_streak) = streaks(&active, today);
    ins.first_day = active.first().copied();
    ins
}

fn figures<'a>(entries: impl Iterator<Item = &'a Entry>, fixes_of: &impl Fn(&Entry) -> Fixes, badges: &HashMap<Category, Option<Badge>>) -> Figures {
    #[derive(Default)]
    struct Acc {
        words: u64,
        dictations: u64,
        audio_ms: u64,
    }
    let mut f = Figures::default();
    let mut cats: HashMap<Category, Acc> = HashMap::new();
    let mut apps: HashSet<&str> = HashSet::new();
    let (mut audio_ms, mut timed_words, mut timed_ms) = (0u64, 0u64, 0u64);
    for e in entries {
        let w = e.words() as u64;
        f.words += w;
        f.dictations += 1;
        f.fixes += fixes_of(e).total();
        audio_ms += e.audio_ms;
        if e.audio_ms > 0 {
            timed_words += w;
            timed_ms += e.audio_ms;
        }
        if !e.app.is_empty() {
            apps.insert(&e.app);
        }
        let a = cats.entry(classify(&e.app)).or_default();
        a.words += w;
        a.dictations += 1;
        a.audio_ms += e.audio_ms;
    }
    f.wpm = (timed_ms > 0).then(|| (timed_words as f64 / (timed_ms as f64 / 60_000.0)).round() as u32);
    f.typing_minutes = f.words as f64 / TYPING_WPM;
    f.minutes_saved = time_saved(f.words, audio_ms);
    f.apps = apps.len() as u64;
    let total = f.words.max(1) as f32;
    f.categories = cats
        .into_iter()
        .filter(|(_, a)| a.words > 0)
        .map(|(cat, a)| CategoryStat {
            cat,
            words: a.words,
            share: a.words as f32 / total,
            dictations: a.dictations,
            avg_words: (a.words as f64 / a.dictations as f64).round() as u64,
            minutes_saved: time_saved(a.words, a.audio_ms),
            badge: badges.get(&cat).cloned().flatten(),
            level: Level::of(a.words),
        })
        .collect();
    f.categories.sort_by(|a, b| b.words.cmp(&a.words).then_with(|| a.cat.cmp(&b.cat)));
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: i64 = 86_400_000;

    fn e(t: i64, words: usize, app: &str, audio_ms: u64) -> Entry {
        Entry { t, text: vec!["w"; words].join(" "), lang: "en".into(), app: app.into(), audio_ms, lang_p: None, fixes: 0 }
    }

    /// UTC days, for tests.
    fn utc_day(ms: i64) -> i64 {
        ms.div_euclid(DAY_MS)
    }

    fn at(y: i64, m: i64, d: i64) -> i64 {
        day_number(y, m, d) * DAY_MS + 12 * 3_600_000
    }

    fn no_fixes(_: &Entry) -> Fixes {
        Fixes::default()
    }

    #[test]
    fn calendar_round_trips() {
        for d in [-1000, 0, 59, 10_956, 19_000, 20_000, 20_515] {
            let (y, m, dd) = civil(d);
            assert_eq!(day_number(y, m, dd), d);
        }
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(weekday(0), 4); // a Thursday
        assert_eq!(weekday(day_number(2026, 12, 16)), 3); // a Wednesday
        let today = day_number(2026, 12, 16);
        assert_eq!(day_title(day_number(2026, 12, 9), today), "Wed 9 Dec");
        assert_eq!(day_title(day_number(2025, 12, 10), today), "Wed 10 Dec 2025");
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
    }

    #[test]
    fn month_windows_edges() {
        // 31 March compares with all of February (28 days).
        let ((a, b), (c, d)) = month_windows(day_number(2026, 3, 31));
        assert_eq!((a, b), (day_number(2026, 3, 1), day_number(2026, 3, 31)));
        assert_eq!((c, d), (day_number(2026, 2, 1), day_number(2026, 2, 28)));
        // January compares with December of the year before.
        let (_, (c, d)) = month_windows(day_number(2027, 1, 5));
        assert_eq!((c, d), (day_number(2026, 12, 1), day_number(2026, 12, 5)));
        // Leap year.
        let (_, (_, d)) = month_windows(day_number(2024, 3, 30));
        assert_eq!(d, day_number(2024, 2, 29));
    }

    #[test]
    fn badges() {
        assert_eq!(badge(10, 0), None);
        assert_eq!(badge(0, 0), None);
        assert_eq!(badge(5, 5).unwrap().text, "Same as last month");
        assert_eq!(badge(145, 100).unwrap().text, "↑ 45% this month");
        assert_eq!(badge(101, 100).unwrap().text, "↑ 1% this month");
        assert_eq!(badge(1999, 1000).unwrap().text, "↑ 99% this month");
        assert_eq!(badge(200, 100).unwrap().text, "↑ 2× this month");
        assert_eq!(badge(390, 100).unwrap().text, "↑ 3× this month");
        assert_eq!(badge(2000, 100).unwrap().text, "↑ 20× this month");
        assert_eq!(badge(2001, 100).unwrap().text, "↑ 20×+ this month");
        assert_eq!(badge(60, 100).unwrap().text, "↓ 40% this month");
        assert_eq!(badge(0, 100).unwrap().text, "↓ 100% this month");
        assert_eq!(badge(999, 1000).unwrap().text, "↓ 1% this month");
    }

    #[test]
    fn classifier() {
        assert_eq!(classify("WhatsApp"), Category::Personal);
        assert_eq!(classify("WhatsApp.Root"), Category::Personal);
        assert_eq!(classify("Discord"), Category::Personal);
        assert_eq!(classify("DiscordPTB"), Category::Personal);
        assert_eq!(classify("Telegram"), Category::Personal);
        assert_eq!(classify("Slack"), Category::Work);
        assert_eq!(classify("Ms-teams"), Category::Work);
        assert_eq!(classify("Zoom"), Category::Work);
        assert_eq!(classify("OUTLOOK"), Category::Email);
        assert_eq!(classify("Olk"), Category::Email);
        assert_eq!(classify("HxOutlook"), Category::Email);
        assert_eq!(classify("Thunderbird"), Category::Email);
        assert_eq!(classify("ChatGPT"), Category::Ai);
        assert_eq!(classify("Claude"), Category::Ai);
        assert_eq!(classify("M365Copilot"), Category::Ai);
        assert_eq!(classify("Code"), Category::Code);
        assert_eq!(classify("Cursor"), Category::Code);
        assert_eq!(classify("WindowsTerminal"), Category::Code);
        assert_eq!(classify("Cmd"), Category::Code);
        assert_eq!(classify("Powershell"), Category::Code);
        assert_eq!(classify("WINWORD"), Category::Documents);
        assert_eq!(classify("Notion"), Category::Documents);
        assert_eq!(classify("Obsidian"), Category::Documents);
        assert_eq!(classify("Notepad"), Category::Documents);
        assert_eq!(classify("ONENOTE"), Category::Documents);
        assert_eq!(classify("Brave"), Category::Other);
        assert_eq!(classify("Chrome"), Category::Other);
        assert_eq!(classify("Msedge"), Category::Other);
        assert_eq!(classify(""), Category::Other);
        // Short names only match exactly.
        assert_eq!(classify("Cmdr"), Category::Other);
        assert_eq!(classify("Olkx"), Category::Other);
    }

    #[test]
    fn durations_and_ratios() {
        assert_eq!(duration_text(0.0), "under a minute");
        assert_eq!(duration_text(0.6), "under a minute");
        assert_eq!(duration_text(1.0), "1 min");
        assert_eq!(duration_text(59.4), "59 min");
        assert_eq!(duration_text(59.6), "1 h");
        assert_eq!(duration_text(274.0), "4 h 34 min");
        assert_eq!(duration_text(367.0), "6 h 7 min");
        assert_eq!(times_typing(158), "4×");
        assert_eq!(times_typing(100), "2.5×");
        assert_eq!(times_typing(40), "1×");
        assert_eq!(times_typing(30), "0.8×");
        assert_eq!(times_typing(410), "10×");
    }

    #[test]
    fn time_saved_floors_at_zero() {
        // 400 words = 10 min typing; 4 min talking saves 6.
        assert!((time_saved(400, 240_000) - 6.0).abs() < 1e-9);
        // Talking longer than typing would take saves nothing, not a negative.
        assert_eq!(time_saved(10, 600_000), 0.0);
        assert_eq!(time_saved(0, 0), 0.0);
        let ins = compute(&[e(at(2026, 12, 16), 10, "x", 600_000)], at(2026, 12, 16), utc_day, no_fixes);
        assert_eq!(ins.all.minutes_saved, 0.0);
        assert!((ins.all.typing_minutes - 0.25).abs() < 1e-9);
    }

    #[test]
    fn streaks_across_gaps() {
        assert_eq!(streaks(&[], 10), (0, 0));
        assert_eq!(streaks(&[5], 5), (1, 1));
        assert_eq!(streaks(&[1, 2, 3, 7, 8], 8), (2, 3));
        assert_eq!(streaks(&[1, 2, 3, 7, 8], 9), (2, 3)); // yesterday still counts
        assert_eq!(streaks(&[1, 2, 3, 7, 8], 10), (0, 3)); // lapsed
        assert_eq!(streaks(&[1, 3, 5], 5), (1, 1));
        assert_eq!(streaks(&[1, 2, 4, 5, 6, 7], 7), (4, 4));
    }

    #[test]
    fn calendar_pages_and_months() {
        let today = day_number(2026, 12, 16); // Wednesday
        assert_eq!(week_start(today), day_number(2026, 12, 13));
        let start = grid_start(today, 0, GRID_WEEKS);
        assert_eq!(start, day_number(2026, 6, 21));
        assert_eq!(grid_start(today, 1, GRID_WEEKS), start - 7 * GRID_WEEKS);
        assert_eq!(max_page(today, None, GRID_WEEKS), 0);
        assert_eq!(max_page(today, Some(today), GRID_WEEKS), 0);
        assert_eq!(max_page(today, Some(start), GRID_WEEKS), 0);
        assert_eq!(max_page(today, Some(start - 1), GRID_WEEKS), 1);
        // Each name sits on the column holding the 1st: 1 Aug 2026 is a
        // Saturday (column 5), 1 Nov a Sunday (column 19). Column 0 (21-27 Jun)
        // goes unnamed: July starts in the very next column.
        assert_eq!(month_labels(start, GRID_WEEKS), vec![(1, "Jul"), (5, "Aug"), (10, "Sep"), (14, "Oct"), (19, "Nov"), (23, "Dec")]);
        // A first column far enough from the next month gets its own name.
        assert_eq!(month_labels(day_number(2026, 6, 7), 8), vec![(0, "Jun"), (3, "Jul"), (7, "Aug")]);
        assert_eq!([band(0), band(1), band(249), band(250), band(499), band(500), band(749), band(750), band(9000)], [0, 1, 1, 2, 2, 3, 3, 4, 4]);
    }

    #[test]
    fn empty_history() {
        let ins = compute(&[], at(2026, 12, 16), utc_day, no_fixes);
        assert_eq!(ins.all, Figures::default());
        assert_eq!(ins.recent, Figures::default());
        assert!(ins.speed.is_empty());
        assert_eq!((ins.streak, ins.longest_streak), (0, 0));
        assert_eq!(ins.first_day, None);
    }

    #[test]
    fn recent_vs_all_time() {
        let now = at(2026, 12, 16);
        let all = vec![
            // Last month, inside the comparable window (1-16 Nov) and outside it.
            e(at(2026, 11, 3), 100, "WindowsTerminal", 60_000),
            // 17 Nov is day 30 back: the first day of "30 days".
            e(at(2026, 11, 16), 40, "Slack", 0),
            e(at(2026, 11, 17), 500, "WindowsTerminal", 60_000),
            // This month.
            e(at(2026, 12, 14), 150, "WindowsTerminal", 60_000),
            e(at(2026, 12, 15), 30, "Discord", 15_000),
            e(at(2026, 12, 16), 20, "Brave", 0),
        ];
        let ins = compute(&all, now, utc_day, |e| Fixes { dictionary: (e.app == "Discord") as u64 * 2, corrected: 1 });
        let a = &ins.all;
        assert_eq!((a.words, a.dictations, a.apps, a.fixes), (840, 6, 4, 8));
        // Timed only: 780 words / 3.25 min.
        assert_eq!(a.wpm, Some(240));
        assert!((a.typing_minutes - 21.0).abs() < 1e-9);
        assert!((a.minutes_saved - (21.0 - 3.25)).abs() < 1e-9);
        let r = &ins.recent;
        assert_eq!((r.words, r.dictations, r.apps, r.fixes), (700, 4, 3, 6));
        assert_eq!(r.wpm, Some(302)); // 680 / 2.25
        // Categories: used ones only, most first; the month badge is shared.
        assert_eq!(a.categories.iter().map(|c| c.cat).collect::<Vec<_>>(), [Category::Code, Category::Work, Category::Personal, Category::Other]);
        assert_eq!(r.categories.iter().map(|c| c.cat).collect::<Vec<_>>(), [Category::Code, Category::Personal, Category::Other]);
        let code = &a.categories[0];
        assert_eq!((code.words, code.dictations, code.avg_words), (750, 3, 250));
        assert!((code.share - 750.0 / 840.0).abs() < 1e-6);
        assert!((code.minutes_saved - (750.0 / 40.0 - 3.0)).abs() < 1e-9);
        // 150 this month vs 100 in 1-16 Nov (17 Nov is outside the window).
        assert_eq!(code.badge.as_ref().unwrap().text, "↑ 50% this month");
        assert_eq!(r.categories[0].badge, code.badge);
        assert!((r.categories[0].share - 650.0 / 700.0).abs() < 1e-6);
        assert_eq!(a.categories[2].badge, None); // nothing last month
        // Days: streak 14-15-16; top app per day.
        assert_eq!((ins.streak, ins.longest_streak), (3, 3));
        let d = &ins.days[&day_number(2026, 12, 15)];
        assert_eq!((d.words, d.top_app()), (30, Some("Discord")));
        assert_eq!(ins.first_day, Some(day_number(2026, 11, 3)));
    }

    #[test]
    fn speed_series_skips_untimed_and_old_days() {
        let now = at(2026, 12, 16);
        let all = vec![
            e(at(2026, 11, 10), 100, "x", 60_000), // older than 30 days
            e(at(2026, 12, 1), 60, "x", 30_000),
            e(at(2026, 12, 1), 60, "x", 30_000),
            e(at(2026, 12, 5), 50, "x", 0), // untimed: no point
            e(at(2026, 12, 9), 150, "x", 60_000),
        ];
        let ins = compute(&all, now, utc_day, no_fixes);
        assert_eq!(ins.speed, vec![(day_number(2026, 12, 1), 120.0), (day_number(2026, 12, 9), 150.0)]);
        assert_eq!(ins.recent.wpm, Some(135)); // 270 words / 2 min
    }

    #[test]
    fn levels_and_thousands() {
        assert_eq!(Level::of(999), Level::Light);
        assert_eq!(Level::of(1_000), Level::Moderate);
        assert_eq!(Level::of(9_999), Level::Moderate);
        assert_eq!(Level::of(10_000), Level::Power);
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
