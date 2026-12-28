//! Writing style per kind of app (the Style page): Formal keeps the
//! text as it is, Casual has less punctuation, Very casual also has no
//! capitals. Plain rules, English and Portuguese, applied last.
//!
//! The site in a browser is told from the tab's title, which is only looked at,
//! never stored or logged.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Formal,
    Casual,
    VeryCasual,
}

impl Style {
    pub fn key(self) -> &'static str {
        match self {
            Style::Formal => "formal",
            Style::Casual => "casual",
            Style::VeryCasual => "very_casual",
        }
    }

    pub fn from_key(k: &str) -> Option<Style> {
        [Style::Formal, Style::Casual, Style::VeryCasual].into_iter().find(|s| s.key() == k)
    }
}

/// What kind of app you're writing in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Chat,
    Work,
    Email,
    Other,
}

// ------------------------------------------------------------- which app ----

const BROWSERS: &[&str] = &["chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc", "zen", "librewolf", "chromium"];
/// How browsers sign their titles: "... - Brave".
const BROWSER_NAMES: &[&str] = &["brave", "google chrome", "chrome", "chromium", "microsoft edge", "mozilla firefox", "firefox", "opera", "vivaldi", "arc", "zen browser", "librewolf"];

/// An app's or a site's own name.
fn named(name: &str) -> Option<Kind> {
    Some(match name {
        "discord" | "discordptb" | "discordcanary" | "whatsapp" | "whatsapp.root" | "whatsapp web" | "whatsapp business" | "telegram" | "telegram web"
        | "signal" | "messenger" | "instagram" => Kind::Chat,
        "slack" | "teams" | "ms-teams" | "microsoft teams" => Kind::Work,
        "outlook" | "olk" | "hxoutlook" | "thunderbird" | "gmail" | "proton mail" | "microsoft outlook" => Kind::Email,
        _ => return None,
    })
}

/// The kind of app in front: `app` is its exe name, `title` its window title
/// (only used for browsers and Store apps, which share one exe).
pub fn kind_of(app: &str, title: &str) -> Kind {
    let app = app.to_lowercase();
    if let Some(k) = named(&app) {
        return k;
    }
    let browser = BROWSERS.contains(&app.as_str());
    if browser || app == "applicationframehost" {
        return site(title, app == "msedge").unwrap_or(Kind::Other);
    }
    Kind::Other
}

/// The site's name is a whole part of the title, at the end ("Inbox (3) -
/// me@x.pt - Gmail") or, for some, at the start ("Discord | #general").
/// "Gmail tips - Some blog" is neither.
fn site(title: &str, edge: bool) -> Option<Kind> {
    // Edge hides a zero-width space in its own name.
    let t: String = title.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}')).collect::<String>().to_lowercase();
    let t = t.replace(" — ", " - ").replace(" – ", " - ").replace(" • ", " | ");
    let mut parts: Vec<&str> = t.split(" - ").map(str::trim).collect();
    if parts.len() > 1 && parts.last().is_some_and(|p| BROWSER_NAMES.contains(p)) {
        parts.pop();
    }
    // An unread count in front: "(3) WhatsApp".
    let bare = |p: &str| -> String {
        let p = p.trim();
        match p.strip_prefix('(').and_then(|r| r.split_once(')')) {
            Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit() || c == '+') => rest.trim().to_string(),
            _ => p.to_string(),
        }
    };
    let last = parts.last()?;
    let ends = last.rsplit('|').next().and_then(|p| named(&bare(p)));
    // Edge adds the profile's name: "Gmail - Personal - Microsoft Edge".
    let before_profile = || if edge && parts.len() > 1 { named(&bare(parts[parts.len() - 2])) } else { None };
    let starts = || {
        let (first, _) = parts.first()?.split_once('|')?;
        named(&bare(first))
    };
    ends.or_else(before_profile).or_else(starts)
}

// ------------------------------------------------------------- the rules ----

/// Said before a comma or between two, these are never items of a list.
const NOT_ITEMS: &[&str] = &[
    "hey", "hi", "hello", "yes", "yeah", "yep", "no", "nope", "ok", "okay", "oh", "well", "so", "please", "thanks", "like", "right", "now",
    "then", "also", "actually", "maybe", "sorry", "but", "and", "later", "sure", "nah", "nevermind", "though", "anyway", "uh", "um", "today", "tomorrow", "man", "bro", "dude",
    "olá", "oi", "sim", "não", "pronto", "então", "olha", "pá", "bem", "obrigado", "obrigada", "tipo", "sabes", "agora", "depois", "mas", "e",
    "hoje", "amanhã", "desculpa", "talvez", "também", "claro", "aliás", "mano", "ah",
];

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// Short enough to be one item of a list, and not a word like "yeah".
fn is_item(s: &str) -> bool {
    let w = words(s);
    (1..=3).contains(&w.len()) && !NOT_ITEMS.contains(&w[0].as_str())
}

/// "and bread" -> "bread".
fn without_and(s: &str) -> &str {
    let s = s.trim_start();
    ["and ", "or ", "e ", "ou "].iter().find_map(|c| s.strip_prefix(c)).unwrap_or(s)
}

/// "bread and eggs": how a list of three ends when it has one comma.
fn ends_list(s: &str) -> bool {
    let w = words(s);
    let Some(i) = w.iter().position(|w| matches!(w.as_str(), "and" | "or" | "e" | "ou")) else { return false };
    (1..=2).contains(&i) && (1..=2).contains(&(w.len() - i - 1)) && !NOT_ITEMS.contains(&w[0].as_str())
}

/// Which characters belong to your dictionary words and snippets.
fn protect(chars: &[char], keep: &[&str]) -> Vec<bool> {
    let mut mask = vec![false; chars.len()];
    for k in keep {
        let k: Vec<char> = k.trim().chars().collect();
        if k.is_empty() || k.len() > chars.len() {
            continue;
        }
        for i in 0..=chars.len() - k.len() {
            let end = i + k.len();
            let whole = (i == 0 || !chars[i - 1].is_alphanumeric()) && (end == chars.len() || !chars[end].is_alphanumeric());
            if whole && chars[i..end] == k[..] {
                mask[i..end].fill(true);
            }
        }
    }
    mask
}

/// The commas to leave out, as positions in `chars`.
fn loose_commas(chars: &[char], safe: &[bool]) -> Vec<usize> {
    let gap = |i: usize| chars.get(i + 1).is_none_or(|c| *c == ' ');
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..=chars.len() {
        let ends = i == chars.len() || chars[i] == '\n' || (matches!(chars[i], '.' | '?' | '!') && chars.get(i + 1).is_none_or(|c| c.is_whitespace()));
        if !ends {
            continue;
        }
        let commas: Vec<usize> = (start..i).filter(|&j| chars[j] == ',' && gap(j) && !safe[j]).collect();
        let part = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
        let mut listed = vec![false; commas.len()];
        for n in 0..commas.len() {
            let after = part(commas[n] + 1, commas.get(n + 1).copied().unwrap_or(i));
            if n + 1 < commas.len() {
                // Two short ones in a row: "milk, eggs, bread". A single one is
                // an aside: "Yeah, sure, go ahead".
                let next = part(commas[n + 1] + 1, commas.get(n + 2).copied().unwrap_or(i));
                if is_item(&after) && is_item(without_and(&next)) {
                    listed[n] = true;
                    listed[n + 1] = true;
                }
            } else {
                let from = if n == 0 { start } else { commas[n - 1] + 1 };
                let before = words(&part(from, commas[n]));
                let greeting = before.len() == 1 && NOT_ITEMS.contains(&before[0].as_str());
                if ends_list(&after) && !greeting && !before.is_empty() {
                    listed[n] = true;
                }
            }
        }
        out.extend(commas.iter().zip(&listed).filter(|(_, l)| !**l).map(|(c, _)| *c));
        start = i + 1;
    }
    out
}

/// Links, emails and file names: "sussurro.app", "me@x.pt", "C:\Temp".
fn is_address(token: &[char]) -> bool {
    token.iter().any(|c| matches!(c, '@' | '/' | '\\'))
        || token.windows(3).any(|w| w[1] == '.' && w[0].is_alphanumeric() && w[2].is_alphanumeric())
}

/// "p.m", "e.g": its full stop belongs to it.
fn initials(word: &[char]) -> bool {
    word.contains(&'.') && word.split(|c| *c == '.').all(|p| p.len() <= 1)
}

/// Lowercase, but for acronyms, "iPhone", addresses and `safe` characters.
fn lowercase(chars: &[char], safe: &[bool]) -> String {
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let end = (i..chars.len()).find(|&j| chars[j].is_whitespace()).unwrap_or(chars.len());
        if is_address(&chars[i..end]) {
            out.extend(&chars[i..end]);
            i = end;
            continue;
        }
        while i < end {
            let in_word = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’');
            let stop = (i..end).find(|&j| !in_word(chars[j])).unwrap_or(end);
            if stop == i {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            // "PDF", "PDFs", "iPhone": a capital after the first letter.
            let own = chars[i + 1..stop].iter().any(|c| c.is_uppercase());
            for j in i..stop {
                if own || safe[j] { out.push(chars[j]) } else { out.extend(chars[j].to_lowercase()) }
            }
            i = stop;
        }
    }
    out
}

/// Writes `text` in `style`. `keep`: dictionary words and snippets, left as
/// they are. Also says whether the closing full stop was left out.
pub fn apply(text: &str, style: Style, keep: &[&str]) -> (String, bool) {
    if style == Style::Formal {
        return (text.to_string(), false);
    }
    let mut chars: Vec<char> = text.chars().collect();
    let mut safe = protect(&chars, keep);
    for i in loose_commas(&chars, &safe).into_iter().rev() {
        chars.remove(i);
        safe.remove(i);
    }
    // The full stop at the very end. Not "...", not "5 p.m.".
    let mut cut = false;
    if let Some(end) = chars.iter().rposition(|c| !c.is_whitespace()) {
        let word = chars[..end].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
        if chars[end] == '.' && !safe[end] && end > word && chars[end - 1] != '.' && !initials(&chars[word..end]) {
            chars.remove(end);
            safe.remove(end);
            cut = true;
        }
    }
    let out = if style == Style::VeryCasual { lowercase(&chars, &safe) } else { chars.into_iter().collect() };
    (out, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn casual(s: &str) -> String {
        apply(s, Style::Casual, &[]).0
    }
    fn very(s: &str, keep: &[&str]) -> String {
        apply(s, Style::VeryCasual, keep).0
    }

    #[test]
    fn three_styles() {
        let s = "Hey, are you free tomorrow? Let's do 12, if that works.";
        assert_eq!(apply(s, Style::Formal, &[]), (s.to_string(), false));
        assert_eq!(apply(s, Style::Casual, &[]), ("Hey are you free tomorrow? Let's do 12 if that works".into(), true));
        assert_eq!(apply(s, Style::VeryCasual, &[]), ("hey are you free tomorrow? let's do 12 if that works".into(), true));
        let p = "Olá, estás livre amanhã? Podemos ir às 12, se der.";
        assert_eq!(casual(p), "Olá estás livre amanhã? Podemos ir às 12 se der");
        assert_eq!(very("Épico, vou já.", &[]), "épico vou já");
    }

    #[test]
    fn marks_that_stay() {
        for s in ["Really?", "Wow!", "wait…", "so...", "It costs 1,5 euros", "at 5 p.m.", "", " ", "."] {
            assert_eq!(casual(s), s);
        }
        assert_eq!(casual("One thing. Another thing."), "One thing. Another thing");
        assert_eq!(casual(" and then we left. "), " and then we left ");
    }

    #[test]
    fn lists_keep_their_commas() {
        for s in ["Buy milk, eggs, bread", "Buy milk, eggs, and bread", "Buy milk, eggs and bread", "Compra leite, ovos e pão", "Red, green, blue"] {
            assert_eq!(casual(s), s);
        }
        assert_eq!(casual("Hey, can you buy milk, eggs, bread?"), "Hey can you buy milk, eggs, bread?");
        assert_eq!(casual("So, yeah, I think it works."), "So yeah I think it works");
        assert_eq!(casual("Hey, me and him are going."), "Hey me and him are going");
        assert_eq!(casual("No, no, no."), "No no no");
        assert_eq!(casual("Okay, fine, send it over to me."), "Okay fine send it over to me");
        assert_eq!(casual("Well, it is fine, though."), "Well it is fine though");
    }

    #[test]
    fn no_caps_but_for_names_of_things() {
        assert_eq!(very("I think I'm late. Marta sent the PDFs.", &[]), "i think i'm late. marta sent the PDFs");
        assert_eq!(very("My iPhone opens Example.com/Page and Me@Mail.pt.", &[]), "my iPhone opens Example.com/Page and Me@Mail.pt");
        assert_eq!(very("Open Sussurro in Lisboa.", &["Sussurro"]), "open Sussurro in lisboa");
        let snippet = "Best regards, Ana Silva.";
        assert_eq!(very("Thanks. Best regards, Ana Silva.", &[snippet]), "thanks. Best regards, Ana Silva.");
    }

    #[test]
    fn apps_and_sites() {
        for (app, title, want) in [
            ("Discord", "anything", Kind::Chat),
            ("WhatsApp.Root", "WhatsApp", Kind::Chat),
            ("ApplicationFrameHost", "WhatsApp", Kind::Chat),
            ("Ms-teams", "", Kind::Work),
            ("OUTLOOK", "", Kind::Email),
            ("WindowsTerminal", "Gmail", Kind::Other),
            ("Notepad", "discord - Notepad", Kind::Other),
            ("Brave", "(3) WhatsApp - Brave", Kind::Chat),
            ("Brave", "WhatsApp Web - Brave", Kind::Chat),
            ("Brave", "(1) Discord | #general | My server - Brave", Kind::Chat),
            ("Chrome", "Instagram • Messages - Google Chrome", Kind::Chat),
            ("Chrome", "Messenger | Facebook - Google Chrome", Kind::Chat),
            ("Brave", "Inbox (3) - me@gmail.com - Gmail - Brave", Kind::Email),
            ("Msedge", "Inbox - me@gmail.com - Gmail - Personal - Microsoft\u{200b} Edge", Kind::Email),
            ("Firefox", "Inbox | me@proton.me | Proton Mail — Mozilla Firefox", Kind::Email),
            ("Chrome", "general (Channel) - Team - Slack - Google Chrome", Kind::Work),
            ("Chrome", "Chat | Ana | Microsoft Teams - Google Chrome", Kind::Work),
            ("Brave", "Gmail tips and tricks - Some blog - Brave", Kind::Other),
            ("Brave", "Gmail - Wikipedia - Brave", Kind::Other),
            ("Brave", "New Tab - Brave", Kind::Other),
            ("Brave", "", Kind::Other),
        ] {
            assert_eq!(kind_of(app, title), want, "{app}: {title}");
        }
    }

    #[test]
    fn keys_round_trip() {
        for s in [Style::Formal, Style::Casual, Style::VeryCasual] {
            assert_eq!(Style::from_key(s.key()), Some(s));
        }
        assert_eq!(Style::from_key("loud"), None);
    }

    /// Dry run over real dictations: SUSSURRO_STYLE_FILE=<app TAB text per line>.
    #[test]
    #[ignore]
    fn style_dry_run() {
        let Ok(p) = std::env::var("SUSSURRO_STYLE_FILE") else { return };
        let words = crate::words::Words::load();
        let keep: Vec<String> = words.words.iter().map(|w| if w.replacement.is_empty() { w.phrase.clone() } else { w.replacement.clone() }).collect();
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        for l in std::fs::read_to_string(p).unwrap().lines() {
            let Some((app, text)) = l.split_once('\t') else { continue };
            println!("[{app}] {text}\n  C {}\n  V {}", apply(text, Style::Casual, &keep).0, very(text, &keep));
        }
    }
}
