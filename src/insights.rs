//! Insights: numbers about how you use Sussurro, worked out from the local
//! history (nothing leaves the PC). Pure: the window hands in the entries, the
//! time and a "which local day is this" function, and draws what comes back
//! (see `insights_page`).

use crate::history::{Entry, TYPING_WPM};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const DAY_MS: i64 = 86_400_000;
/// Words per minute is measured over this many recent days.
pub const WPM_WINDOW_DAYS: i64 = 30;
/// The day grid shows this many weeks per page.
pub const GRID_WEEKS: i64 = 4;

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

fn days_in_month(y: i64, m: i64) -> i64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    day_number(ny, nm, 1) - day_number(y, m, 1)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// "Tuesday 3 Mar 2026".
pub fn day_title(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{} {} {} {}", WEEKDAYS[weekday(day) as usize], d, MONTHS[(m - 1) as usize], y)
}

/// "Mar 2026" for the month a day falls in.
pub fn month_title(day: i64) -> String {
    let (y, m, _) = civil(day);
    format!("{} {}", MONTHS[(m - 1) as usize], y)
}

/// This month so far (1st .. today) and the same days of last month (1st .. the
/// same day of the month, or its last day when last month was shorter). Inclusive.
pub fn month_windows(today: i64) -> ((i64, i64), (i64, i64)) {
    let (y, m, d) = civil(today);
    let this_start = day_number(y, m, 1);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let last_start = day_number(py, pm, 1);
    let last_end = last_start + d.min(days_in_month(py, pm)) - 1;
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

// --------------------------------------------------------------- badges ----

#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub text: String,
    /// Up (or level) vs down: the page may draw them differently.
    pub up: bool,
}

/// This month against the same days of last month. None when last month had
/// nothing to compare with. Up to 2x reads as a percentage, 2x-20x as "N×",
/// beyond as "20×+"; a drop is always a percentage.
pub fn badge(this: u64, last: u64) -> Option<Badge> {
    if last == 0 {
        return None;
    }
    if this == last {
        return Some(Badge { text: "Same as last month".into(), up: true });
    }
    let r = this as f64 / last as f64;
    let text = if r < 1.0 {
        let pct = ((1.0 - r) * 100.0).round().max(1.0);
        return Some(Badge { text: format!("↓ {pct:.0}% this month"), up: false });
    } else if r < 2.0 {
        format!("↑ {:.0}% this month", ((r - 1.0) * 100.0).round().clamp(1.0, 99.0))
    } else if r <= 20.0 {
        format!("↑ {:.0}× this month", r.floor())
    } else {
        "↑ 20×+ this month".to_string()
    };
    Some(Badge { text, up: true })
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
    pub const ALL: [Category; 7] = [Category::Personal, Category::Work, Category::Email, Category::Ai, Category::Code, Category::Documents, Category::Other];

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

    /// Where to try it, for a category you haven't dictated into yet.
    #[allow(dead_code)]
    pub fn try_in(self) -> &'static str {
        match self {
            Category::Personal => "WhatsApp, Telegram or Discord",
            Category::Work => "Slack or Teams",
            Category::Email => "Outlook or Thunderbird",
            Category::Ai => "ChatGPT, Claude or Copilot",
            Category::Code => "your editor or terminal",
            Category::Documents => "Word, Notion or Obsidian",
            Category::Other => "any app",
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
    /// Share of all words, 0..1.
    pub share: f32,
    pub dictations: u64,
    pub avg_words: u64,
    /// Typing at TYPING_WPM minus the time spent speaking.
    pub minutes_saved: f64,
    pub badge: Option<Badge>,
    pub level: Level,
}

// ------------------------------------------------------------ milestones ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    Paper,
    Envelope,
    Book,
    Stack,
}

pub struct Milestone {
    pub words: u64,
    pub one: &'static str,
    pub many: &'static str,
    pub glyph: Glyph,
}

const fn ms(words: u64, one: &'static str, many: &'static str, glyph: Glyph) -> Milestone {
    Milestone { words, one, many, glyph }
}

/// Rough lengths of familiar pieces of writing, shortest first.
pub const MILESTONES: [Milestone; 20] = [
    ms(20, "a text message", "text messages", Glyph::Paper),
    ms(50, "a tweet", "tweets", Glyph::Paper),
    ms(150, "an email", "emails", Glyph::Envelope),
    ms(250, "a diary page", "diary pages", Glyph::Paper),
    ms(400, "a cover letter", "cover letters", Glyph::Envelope),
    ms(600, "a newspaper column", "newspaper columns", Glyph::Paper),
    ms(800, "a blog post", "blog posts", Glyph::Paper),
    ms(1_000, "a school essay", "school essays", Glyph::Paper),
    ms(1_500, "a wedding speech", "wedding speeches", Glyph::Paper),
    ms(2_500, "a magazine feature", "magazine features", Glyph::Paper),
    ms(4_000, "a long-read article", "long-read articles", Glyph::Paper),
    ms(5_000, "a research paper", "research papers", Glyph::Paper),
    ms(7_500, "a short story", "short stories", Glyph::Book),
    ms(10_000, "a dissertation", "dissertations", Glyph::Book),
    ms(15_000, "a children's chapter book", "children's chapter books", Glyph::Book),
    ms(20_000, "a stage play", "stage plays", Glyph::Book),
    ms(30_000, "a novella", "novellas", Glyph::Book),
    ms(50_000, "a short novel", "short novels", Glyph::Book),
    ms(60_000, "a self-help book", "self-help books", Glyph::Book),
    ms(80_000, "a novel", "novels", Glyph::Book),
];

/// Words in a book once you're past a novel.
pub const BOOK_WORDS: u64 = 80_000;

/// The picture and the sentence for a lifetime word count.
pub fn milestone_line(total: u64) -> (Glyph, String) {
    if total >= 2 * BOOK_WORDS {
        return (Glyph::Stack, format!("You've written {} books.", thousands(total / BOOK_WORDS)));
    }
    let first = &MILESTONES[0];
    if total < first.words {
        let left = first.words - total;
        return (Glyph::Paper, format!("{left} more {} to {}.", if left == 1 { "word" } else { "words" }, first.one));
    }
    let m = MILESTONES.iter().rev().find(|m| total >= m.words).unwrap_or(first);
    let n = total / m.words;
    let line = if n == 1 { format!("That's about {}.", m.one) } else { format!("That's about {} {}.", n, m.many) };
    (m.glyph, line)
}

// ------------------------------------------------------------------ days ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayStat {
    pub words: u64,
    pub dictations: u64,
    /// Apps by words, most first.
    pub apps: Vec<(String, u64)>,
}

impl DayStat {
    pub fn top_app(&self) -> Option<&str> {
        self.apps.first().map(|(a, _)| a.as_str())
    }
}

/// The day grid's five shades: 0, 1-249, 250-499, 500-749, 750+ words.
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

/// The first day (a Sunday) of grid page `page`: 0 is the four weeks ending
/// with this week, 1 the four before, and so on.
pub fn grid_start(today: i64, page: u32) -> i64 {
    week_start(today) - 7 * (GRID_WEEKS * (page as i64 + 1) - 1)
}

/// How far back the grid can page: until the page holding your first day.
pub fn max_page(today: i64, first_day: Option<i64>) -> u32 {
    match first_day {
        Some(f) if f < today => (((week_start(today) - week_start(f)) / 7) / GRID_WEEKS) as u32,
        _ => 0,
    }
}

/// Current streak (consecutive active days ending at the last active day) and
/// the longest ever. `days` is sorted and has no duplicates.
pub fn streaks(days: &[i64]) -> (u32, u32) {
    let (mut run, mut longest) = (0u32, 0u32);
    let mut prev: Option<i64> = None;
    for &d in days {
        run = if prev == Some(d - 1) { run + 1 } else { 1 };
        longest = longest.max(run);
        prev = Some(d);
    }
    (run, longest)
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Insights {
    /// Speaking speed over the last 30 days (or the 30 days up to your last
    /// dictation when there's none lately). None before any timed dictation.
    pub wpm: Option<u32>,
    pub fixes: Fixes,
    pub total_words: u64,
    pub dictations: u64,
    /// This month against the same days last month, all apps.
    pub total_badge: Option<Badge>,
    pub glyph: Option<Glyph>,
    pub milestone: String,
    /// All seven categories: used ones by words (most first), then unused ones.
    pub categories: Vec<CategoryStat>,
    pub apps_used: u64,
    /// Current streak in days (ends at the last active day, not necessarily today).
    pub streak: u32,
    pub longest_streak: u32,
    /// Local day number -> what you dictated that day.
    pub days: BTreeMap<i64, DayStat>,
    pub today: i64,
    pub first_day: Option<i64>,
}

/// Everything on the Insights page. `day_of` turns a Unix-ms time into a local
/// day number (`day_number` of the local date); `fixes_of` reads how many words
/// Sussurro fixed in an entry (zero until the history records it).
pub fn compute(entries: &[Entry], now_ms: i64, day_of: impl Fn(i64) -> i64, fixes_of: impl Fn(&Entry) -> Fixes) -> Insights {
    let today = day_of(now_ms);
    let ((this_a, this_b), (last_a, last_b)) = month_windows(today);
    let mut ins = Insights { today, ..Insights::default() };

    struct Acc {
        words: u64,
        dictations: u64,
        audio_ms: u64,
        this_month: u64,
        last_month: u64,
    }
    let mut cats: HashMap<Category, Acc> = HashMap::new();
    let mut day_apps: HashMap<i64, HashMap<&str, u64>> = HashMap::new();
    let mut apps: HashSet<&str> = HashSet::new();
    let (mut this_total, mut last_total) = (0u64, 0u64);

    for e in entries {
        let w = e.words() as u64;
        let day = day_of(e.t);
        ins.total_words += w;
        ins.dictations += 1;
        let f = fixes_of(e);
        ins.fixes.dictionary += f.dictionary;
        ins.fixes.corrected += f.corrected;
        let in_this = (this_a..=this_b).contains(&day);
        let in_last = (last_a..=last_b).contains(&day);
        if in_this {
            this_total += w;
        }
        if in_last {
            last_total += w;
        }
        let a = cats.entry(classify(&e.app)).or_insert(Acc { words: 0, dictations: 0, audio_ms: 0, this_month: 0, last_month: 0 });
        a.words += w;
        a.dictations += 1;
        a.audio_ms += e.audio_ms;
        if in_this {
            a.this_month += w;
        }
        if in_last {
            a.last_month += w;
        }
        let ds = ins.days.entry(day).or_default();
        ds.words += w;
        ds.dictations += 1;
        if !e.app.is_empty() {
            apps.insert(&e.app);
            *day_apps.entry(day).or_default().entry(&e.app).or_default() += w;
        }
    }

    ins.wpm = wpm(entries, now_ms);
    ins.total_badge = badge(this_total, last_total);
    if ins.total_words > 0 {
        let (g, line) = milestone_line(ins.total_words);
        ins.glyph = Some(g);
        ins.milestone = line;
    }
    ins.apps_used = apps.len() as u64;

    for (day, m) in day_apps {
        let mut v: Vec<(String, u64)> = m.into_iter().map(|(a, w)| (a.to_string(), w)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if let Some(ds) = ins.days.get_mut(&day) {
            ds.apps = v;
        }
    }
    let active: Vec<i64> = ins.days.keys().copied().collect();
    (ins.streak, ins.longest_streak) = streaks(&active);
    ins.first_day = active.first().copied();

    let total = ins.total_words.max(1) as f32;
    let mut stats: Vec<CategoryStat> = Category::ALL
        .iter()
        .map(|&cat| {
            let a = cats.get(&cat);
            let words = a.map_or(0, |a| a.words);
            let dictations = a.map_or(0, |a| a.dictations);
            let speak_min = a.map_or(0, |a| a.audio_ms) as f64 / 60_000.0;
            CategoryStat {
                cat,
                words,
                share: words as f32 / total,
                dictations,
                avg_words: if dictations > 0 { (words as f64 / dictations as f64).round() as u64 } else { 0 },
                minutes_saved: (words as f64 / TYPING_WPM - speak_min).max(0.0),
                badge: a.and_then(|a| badge(a.this_month, a.last_month)),
                level: Level::of(words),
            }
        })
        .collect();
    // Most words first; unused ones keep their fixed order at the end.
    stats.sort_by(|a, b| b.words.cmp(&a.words).then_with(|| a.cat.cmp(&b.cat)));
    ins.categories = stats;
    ins
}

/// Words per minute over the 30 days up to now; if you dictated nothing timed
/// in that time, the 30 days up to your last timed dictation (so the number
/// stays put rather than vanishing).
pub fn wpm(entries: &[Entry], now_ms: i64) -> Option<u32> {
    let over = |end: i64| {
        let start = end - WPM_WINDOW_DAYS * DAY_MS;
        let (mut words, mut ms) = (0u64, 0u64);
        for e in entries.iter().filter(|e| e.t > start && e.t <= end && e.audio_ms > 0) {
            words += e.words() as u64;
            ms += e.audio_ms;
        }
        (ms > 0).then(|| (words as f64 / (ms as f64 / 60_000.0)).round() as u32)
    };
    over(now_ms).or_else(|| {
        let last = entries.iter().filter(|e| e.audio_ms > 0 && e.t <= now_ms).map(|e| e.t).max()?;
        over(last)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(day_title(day_number(2026, 3, 3)), "Tuesday 3 Mar 2026");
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
        let down = badge(60, 100).unwrap();
        assert_eq!(down.text, "↓ 40% this month");
        assert!(!down.up);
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
    fn milestones() {
        assert_eq!(milestone_line(5), (Glyph::Paper, "15 more words to a text message.".into()));
        assert_eq!(milestone_line(19).1, "1 more word to a text message.");
        assert_eq!(milestone_line(20).1, "That's about a text message.");
        assert_eq!(milestone_line(149).1, "That's about 2 tweets.");
        assert_eq!(milestone_line(150), (Glyph::Envelope, "That's about an email.".into()));
        assert_eq!(milestone_line(9_999), (Glyph::Book, "That's about a short story.".into()));
        assert_eq!(milestone_line(80_000).1, "That's about a novel.");
        assert_eq!(milestone_line(159_999).1, "That's about a novel.");
        assert_eq!(milestone_line(160_000), (Glyph::Stack, "You've written 2 books.".into()));
        assert_eq!(milestone_line(1_000_000).1, "You've written 12 books.");
        assert!(MILESTONES.windows(2).all(|w| w[0].words < w[1].words));
    }

    #[test]
    fn streaks_across_gaps() {
        assert_eq!(streaks(&[]), (0, 0));
        assert_eq!(streaks(&[5]), (1, 1));
        assert_eq!(streaks(&[1, 2, 3, 7, 8]), (2, 3));
        assert_eq!(streaks(&[1, 3, 5]), (1, 1));
        assert_eq!(streaks(&[1, 2, 4, 5, 6, 7]), (4, 4));
    }

    #[test]
    fn streak_ends_at_last_active_day_not_today() {
        let now = at(2026, 12, 16);
        let all = vec![e(at(2026, 12, 10), 5, "Discord", 1000), e(at(2026, 12, 11), 5, "Discord", 1000), e(at(2026, 12, 12), 5, "Discord", 1000)];
        let ins = compute(&all, now, utc_day, no_fixes);
        assert_eq!(ins.streak, 3);
        assert_eq!(ins.longest_streak, 3);
    }

    #[test]
    fn grid_paging() {
        let today = day_number(2026, 12, 16); // Wednesday
        assert_eq!(week_start(today), day_number(2026, 12, 13));
        assert_eq!(grid_start(today, 0), day_number(2026, 11, 22));
        assert_eq!(grid_start(today, 1), day_number(2026, 10, 25));
        assert_eq!(max_page(today, None), 0);
        assert_eq!(max_page(today, Some(today)), 0);
        assert_eq!(max_page(today, Some(day_number(2026, 11, 22))), 0);
        assert_eq!(max_page(today, Some(day_number(2026, 11, 21))), 1);
        assert_eq!(max_page(today, Some(day_number(2026, 10, 25))), 1);
        assert_eq!(max_page(today, Some(day_number(2026, 10, 24))), 2);
        assert_eq!([band(0), band(1), band(249), band(250), band(499), band(500), band(749), band(750), band(9000)], [0, 1, 1, 2, 2, 3, 3, 4, 4]);
    }

    #[test]
    fn empty_history() {
        let ins = compute(&[], at(2026, 12, 16), utc_day, no_fixes);
        assert_eq!(ins.total_words, 0);
        assert_eq!(ins.wpm, None);
        assert_eq!(ins.total_badge, None);
        assert_eq!(ins.glyph, None);
        assert_eq!((ins.streak, ins.longest_streak, ins.apps_used), (0, 0, 0));
        assert_eq!(ins.categories.len(), 7);
        assert!(ins.categories.iter().all(|c| c.words == 0 && c.share == 0.0 && c.badge.is_none()));
        assert_eq!(ins.categories[0].cat, Category::Personal);
        assert_eq!(ins.first_day, None);
        assert_eq!(ins.fixes.total(), 0);
    }

    #[test]
    fn full_picture() {
        let now = at(2026, 12, 16);
        let all = vec![
            // Last month, inside the comparable window (1-16 Nov) and outside it.
            e(at(2026, 11, 3), 100, "WindowsTerminal", 60_000),
            e(at(2026, 11, 25), 500, "WindowsTerminal", 60_000),
            // This month.
            e(at(2026, 12, 14), 150, "WindowsTerminal", 60_000),
            e(at(2026, 12, 15), 30, "Discord", 15_000),
            e(at(2026, 12, 16), 20, "Brave", 0),
        ];
        let ins = compute(&all, now, utc_day, |e| Fixes { dictionary: (e.app == "Discord") as u64 * 2, corrected: 1 });
        assert_eq!(ins.total_words, 800);
        assert_eq!(ins.dictations, 5);
        assert_eq!(ins.apps_used, 3);
        assert_eq!(ins.fixes, Fixes { dictionary: 2, corrected: 5 });
        // 200 words this month vs 100 in 1-16 Nov.
        assert_eq!(ins.total_badge.as_ref().unwrap().text, "↑ 2× this month");
        // WPM: only timed entries in the last 30 days (25 Nov .. 16 Dec): 680 words / 2.25 min.
        assert_eq!(ins.wpm, Some(302));
        assert_eq!(ins.milestone, "That's about a blog post.");
        let c = &ins.categories;
        assert_eq!(c[0].cat, Category::Code);
        assert_eq!(c[0].words, 750);
        assert!((c[0].share - 0.9375).abs() < 1e-6);
        assert_eq!(c[0].dictations, 3);
        assert_eq!(c[0].avg_words, 250);
        assert!((c[0].minutes_saved - (750.0 / 40.0 - 3.0)).abs() < 1e-9);
        assert_eq!(c[0].badge.as_ref().unwrap().text, "↑ 50% this month");
        assert_eq!(c[0].level, Level::Light);
        assert_eq!(c[1].cat, Category::Personal);
        assert_eq!(c[1].badge, None); // nothing last month
        assert_eq!(c[2].cat, Category::Other);
        assert_eq!(c[3].words, 0);
        // Days: streak 14-15-16, longest 3; top app per day.
        assert_eq!((ins.streak, ins.longest_streak), (3, 3));
        let d = &ins.days[&day_number(2026, 12, 15)];
        assert_eq!((d.words, d.top_app()), (30, Some("Discord")));
        assert_eq!(ins.first_day, Some(day_number(2026, 11, 3)));
    }

    #[test]
    fn wpm_keeps_the_last_value_when_idle() {
        let now = at(2026, 12, 16);
        // Nothing in the last 30 days: use the 30 days before the last dictation.
        let all = vec![e(at(2026, 6, 1), 120, "x", 60_000), e(at(2026, 6, 20), 60, "x", 60_000), e(at(2026, 1, 1), 999, "x", 1_000)];
        assert_eq!(wpm(&all, now), Some(90));
        // Untimed entries don't count.
        assert_eq!(wpm(&[e(now, 50, "x", 0)], now), None);
        assert_eq!(wpm(&[], now), None);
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
