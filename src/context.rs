//! Smart text at the cursor (Settings › Dictation, on by default): before a
//! dictation goes in, the text right around the caret is read (UI Automation,
//! a few tens of milliseconds at most) and the dictation is fitted to it:
//! - a space in front when it would otherwise stick to the word before;
//! - a lowercase start in the middle of a sentence (names and acronyms kept);
//! - no closing full stop when the sentence carries on after the caret.
//!
//! In a terminal only the space is added: a prompt before the caret isn't a
//! sentence, so capitals and full stops are left as spoken.
//!
//! `fit` is the pure part. `around_caret` is the reading; when it is slow,
//! unsupported, a password box or a terminal, nothing is read and the text
//! goes in unchanged. Nothing read is stored or logged.

use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

/// Characters read before and after the caret.
const BEFORE: i32 = 40;
const AFTER: i32 = 10;
/// The whole read must fit in this, or the text goes in unchanged.
pub const BUDGET: Duration = Duration::from_millis(40);
/// A hung app releases the reading thread after this.
const CALL_TIMEOUT_MS: u32 = 250;

// ------------------------------------------------------------------ fit ----

/// What a sentence can end with.
fn ends_sentence(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…')
}

/// Closing quotes and brackets: looked through when finding how the text before ends.
fn closer(c: char) -> bool {
    matches!(c, '"' | '\'' | ')' | ']' | '}' | '”' | '’' | '»')
}

/// After these, a dictation sticks on without a space.
fn opener(c: char) -> bool {
    matches!(c, '(' | '[' | '{' | '<' | '"' | '\'' | '“' | '‘' | '«' | '¿' | '¡' | '`' | '/' | '\\' | '@' | '#' | '-' | '_')
}

/// A dictation starting with these goes right after the text before.
fn sticks_left(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '…' | '%' | '"' | '\'' | '”' | '’' | '»')
}

/// Is the caret at the start of a sentence (or of the box)?
fn sentence_start(before: &str) -> bool {
    for c in before.chars().rev() {
        if c == '\n' || c == '\r' {
            return true;
        }
        if c.is_whitespace() || closer(c) {
            continue;
        }
        return ends_sentence(c);
    }
    true // empty, or only spaces: start of the box
}

/// The first word of `text`, without punctuation around it.
fn first_word(text: &str) -> &str {
    let w = text.split_whitespace().next().unwrap_or("");
    w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’').trim_end_matches(['\'', '’'])
}

/// Should the capital at the start of `text` stay, even mid-sentence?
pub(crate) fn keeps_capital(text: &str, keep: &[&str]) -> bool {
    let w = first_word(text);
    let norm = w.replace('’', "'");
    if matches!(norm.as_str(), "I" | "I'm" | "I'll" | "I've" | "I'd") {
        return true;
    }
    let letters: Vec<char> = w.chars().filter(|c| c.is_alphabetic()).collect();
    // An acronym: "NASA", "PDF".
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return true;
    }
    // A capital later in the word: "iPhone", "McDonald", "GitHub".
    if w.chars().skip(1).any(char::is_uppercase) {
        return true;
    }
    // A dictionary word or snippet you spelled with a capital: "Sussurro", "Wispr Flow".
    keep.iter().any(|k| {
        let k = k.trim();
        k.chars().next().is_some_and(char::is_uppercase)
            && text.starts_with(k)
            && text[k.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric())
    })
}

pub(crate) fn lowercase_first(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Fits a dictation to the text around the caret: `before` is the text right
/// before it (or before the selection it replaces), `after` the text right
/// after. `keep` holds dictionary words and snippet texts as you spelled them.
pub fn fit(before: &str, after: &str, text: &str, keep: &[&str]) -> String {
    let Some(first) = text.chars().next() else { return String::new() };
    let body = text.trim_start();
    let lead = &text[..text.len() - body.len()];

    // 2. Lowercase start mid-sentence.
    let starts_upper = body.chars().next().is_some_and(char::is_uppercase);
    let mut out = if starts_upper && !sentence_start(before) && !keeps_capital(body, keep) {
        format!("{lead}{}", lowercase_first(body))
    } else {
        text.to_string()
    };

    // 3. The sentence carries on after the caret: no full stop of our own.
    let rest = after.trim_start_matches([' ', '\t', '\u{a0}']);
    let next = rest.chars().next();
    if next.is_some_and(|c| c.is_lowercase() || c.is_numeric()) && out.ends_with('.') && !out.ends_with("..") {
        out.pop();
    }
    // ...and a space so it doesn't stick to the next word.
    if after.chars().next().is_some_and(char::is_alphanumeric) && !out.ends_with(char::is_whitespace) {
        out.push(' ');
    }

    // 1. A space in front when it would stick to the word before.
    if let Some(last) = before.chars().last() {
        if !last.is_whitespace() && !opener(last) && !sticks_left(first) && !first.is_whitespace() {
            out.insert(0, ' ');
        }
    }
    out
}

/// Terminals: only the space in front (rule 1 of `fit`).
pub fn fit_space(before: &str, text: &str) -> String {
    match (before.chars().last(), text.chars().next()) {
        (Some(last), Some(first)) if !last.is_whitespace() && !opener(last) && !sticks_left(first) && !first.is_whitespace() => {
            format!(" {text}")
        }
        _ => text.to_string(),
    }
}

// --------------------------------------------------------------- reading ----

/// The text around the caret of the focused box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Around {
    pub before: String,
    pub after: String,
    /// Read from a terminal: only the space rule applies.
    pub terminal: bool,
    /// A browser's address bar: it strips the spaces around anything pasted.
    pub strips_spaces: bool,
}

struct Req {
    reply: SyncSender<Option<Around>>,
    deadline: Instant,
}

fn sender() -> Option<Sender<Req>> {
    static TX: OnceLock<Mutex<Sender<Req>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Req>();
        let _ = std::thread::Builder::new().name("sussurro-context".into()).spawn(move || {
            // COM stays on for this thread's whole life (it lives as long as the engine).
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                return;
            }
            let Some(uia) = automation() else { return };
            while let Ok(r) = rx.recv() {
                if Instant::now() >= r.deadline {
                    continue; // asked too long ago: nobody is waiting any more
                }
                let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(&uia))).ok().flatten();
                let _ = r.reply.try_send(got);
            }
        });
        Mutex::new(tx)
    });
    tx.lock().ok().map(|t| t.clone())
}

fn automation() -> Option<IUIAutomation> {
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            .ok()?;
        if let Ok(u2) = uia.cast::<IUIAutomation2>() {
            let _ = u2.SetConnectionTimeout(CALL_TIMEOUT_MS);
            let _ = u2.SetTransactionTimeout(CALL_TIMEOUT_MS);
        }
        Some(uia)
    }
}

/// Starts the reading thread early, so the first dictation doesn't pay for it.
pub fn warm_up() {
    let _ = sender();
}

/// Reads the text around the caret within `budget`; None when it can't.
pub fn around_caret(budget: Duration) -> Option<Around> {
    let tx = sender()?;
    let (reply, rx) = sync_channel(1);
    tx.send(Req { reply, deadline: Instant::now() + budget }).ok()?;
    rx.recv_timeout(budget).ok().flatten()
}

/// One round trip for everything about the element itself.
fn cache(uia: &IUIAutomation) -> Option<IUIAutomationCacheRequest> {
    unsafe {
        let c = uia.CreateCacheRequest().ok()?;
        c.AddProperty(UIA_IsPasswordPropertyId).ok()?;
        c.AddProperty(UIA_ClassNamePropertyId).ok()?;
        c.AddPattern(UIA_TextPatternId).ok()?;
        c.AddPattern(UIA_TextPattern2Id).ok()?;
        Some(c)
    }
}

fn read(uia: &IUIAutomation) -> Option<Around> {
    let el = unsafe { uia.GetFocusedElementBuildCache(&cache(uia)?) }.ok()?;
    read_element(&el)
}

/// `el` must come with `cache()` filled in.
fn read_element(el: &IUIAutomationElement) -> Option<Around> {
    unsafe {
        if el.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(true) {
            return None;
        }
        // Terminals: a prompt before the caret isn't a sentence (see `fit_space`).
        let class = el.CachedClassName().map(|s| s.to_string()).unwrap_or_default();
        let terminal = matches!(class.as_str(), "TermControl" | "ConsoleWindowClass" | "PseudoConsoleWindow");
        // Chrome, Brave and the like: "OmniboxViewViews", "BraveOmniboxViewViews".
        let strips_spaces = class.contains("Omnibox");
        match text_around(el) {
            Some((before, after)) => Some(Around { before, after, terminal, strips_spaces }),
            // Not readable, but how to paste there is still worth knowing.
            None if strips_spaces => Some(Around { before: String::new(), after: String::new(), terminal, strips_spaces }),
            None => None,
        }
    }
}

/// The text before and after the caret of `el`.
fn text_around(el: &IUIAutomationElement) -> Option<(String, String)> {
    unsafe {
        // The selection (the dictation replaces it), or else the caret.
        let tp = el.GetCachedPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok();
        let sel = match tp.as_ref().and_then(selection) {
            Some(r) => r,
            None => {
                let tp2 = el.GetCachedPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id).ok()?;
                let mut active = windows::core::BOOL(0);
                tp2.GetCaretRange(&mut active).ok()?
            }
        };
        let b = sel.Clone().ok()?;
        b.MoveEndpointByRange(TextPatternRangeEndpoint_End, &sel, TextPatternRangeEndpoint_Start).ok()?;
        b.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -BEFORE).ok()?;
        let a = sel;
        a.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &a.Clone().ok()?, TextPatternRangeEndpoint_End).ok()?;
        a.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, AFTER).ok()?;
        let before = b.GetText(BEFORE * 2).ok()?.to_string();
        let after = a.GetText(AFTER * 2).ok()?.to_string();
        Some((before, after))
    }
}

fn selection(tp: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    unsafe {
        let s = tp.GetSelection().ok()?;
        if s.Length().ok()? < 1 {
            return None;
        }
        s.GetElement(0).ok()
    }
}

/// `--context-probe`: after 3 s (time to click into a box), prints what is
/// read around the caret of the focused control, and how long it took.
pub fn probe() -> i32 {
    println!("Click into a text box; reading in 3 seconds...");
    std::thread::sleep(Duration::from_secs(3));
    warm_up();
    // The first call also starts the thread: give it a generous budget.
    let t = Instant::now();
    let first = around_caret(Duration::from_millis(1500));
    println!("first read ({} ms): {first:?}", t.elapsed().as_millis());
    let t = Instant::now();
    let again = around_caret(BUDGET);
    println!("timed read ({} ms, budget {} ms): {again:?}", t.elapsed().as_millis(), BUDGET.as_millis());
    if let Some(a) = again.or(first) {
        for sample in ["Hello there.", "NASA called.", "I think so."] {
            let out = if a.terminal { fit_space(&a.before, sample) } else { fit(&a.before, &a.after, sample, &[]) };
            println!("  {sample:?} would go in as {out:?}");
        }
        0
    } else {
        println!("nothing read: the text would go in unchanged");
        1
    }
}

/// `--context-test`: reads around the caret of a text box of its own, never
/// shown and never focused, for a few caret positions and a selection.
pub fn self_test() -> i32 {
    use windows::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let text = "Meet me at the station. Then we can talk about it";
    // (selection start, end) -> expected (before, after)
    let cases: [((usize, usize), (&str, &str)); 4] = [
        ((0, 0), ("", "Meet me at")),
        ((24, 24), ("Meet me at the station. ", "Then we ca")),
        ((11, 11), ("Meet me at ", "the statio")),
        ((11, 22), ("Meet me at ", ". Then we ")),
    ];
    unsafe {
        let class = wide("EDIT");
        let edit = CreateWindowExW(
            0, class.as_ptr(), wide(text).as_ptr(), WS_POPUP | (ES_MULTILINE as u32),
            0, 0, 400, 200, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null(),
        );
        if edit.is_null() {
            println!("FAIL: could not create the test box");
            return 1;
        }
        let h = edit as usize;
        let mut ok = true;
        for ((a, b), (want_before, want_after)) in cases {
            SendMessageW(edit, 0x00B1 /* EM_SETSEL */, a, b as isize);
            // UI Automation must not be called from the thread that owns the box.
            let worker = std::thread::spawn(move || {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return None;
                }
                let uia = automation()?;
                let el = uia.ElementFromHandleBuildCache(HWND(h as *mut _), &cache(&uia)?).ok()?;
                let t = Instant::now();
                let got = read_element(&el);
                Some((got, t.elapsed()))
            });
            while !worker.is_finished() {
                crate::app::pump();
                std::thread::sleep(Duration::from_millis(1));
            }
            let res = worker.join().ok().flatten();
            let got = res.as_ref().and_then(|r| r.0.clone());
            let ms = res.map(|r| r.1.as_millis()).unwrap_or(0);
            let pass = got.as_ref().is_some_and(|g| g.before == want_before && g.after == want_after);
            ok &= pass;
            println!("{} sel {a}..{b} ({ms} ms): {got:?}", if pass { "ok  " } else { "FAIL" });
        }
        DestroyWindow(edit);
        println!("{}", if ok { "PASS" } else { "FAIL" });
        if ok { 0 } else { 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, fit_space};

    fn f(before: &str, after: &str, text: &str) -> String {
        fit(before, after, text, &[])
    }

    #[test]
    fn mid_sentence() {
        assert_eq!(f("I was thinking that", "", "We should go."), " we should go.");
        assert_eq!(f("I was thinking that ", "", "We should go."), "we should go.");
        assert_eq!(f("Dear team,", "", "Thanks for today."), " thanks for today.");
        // ':' then a space is mid-sentence.
        assert_eq!(f("Note: ", "", "Bring snacks."), "bring snacks.");
    }

    #[test]
    fn start_of_field() {
        assert_eq!(f("", "", "Hello there."), "Hello there.");
        assert_eq!(f("   ", "", "Hello there."), "Hello there.");
    }

    #[test]
    fn after_a_full_stop() {
        assert_eq!(f("It works. ", "", "Ship it."), "Ship it.");
        assert_eq!(f("It works.", "", "Ship it."), " Ship it.");
        assert_eq!(f("Really?! ", "", "Yes."), "Yes.");
        assert_eq!(f("Wait… ", "", "Okay."), "Okay.");
        // Closing quotes and brackets after the stop.
        assert_eq!(f("He said \"go.\" ", "", "Then he left."), "Then he left.");
        assert_eq!(f("(see above.) ", "", "Next point."), "Next point.");
    }

    #[test]
    fn after_a_newline() {
        assert_eq!(f("Hi Ana,\n", "", "Thanks for this."), "Thanks for this.");
        assert_eq!(f("Steps:\n", "", "Open the app."), "Open the app.");
        assert_eq!(f("first line\r\n", "", "Second line."), "Second line.");
        assert_eq!(f("list\n  ", "", "Item."), "Item.");
    }

    #[test]
    fn before_existing_text() {
        // The sentence carries on: no full stop, and a space before the next word.
        assert_eq!(f("Send it to ", "the team today", "Ana and Rui."), "ana and Rui ");
        assert_eq!(f("Send it to ", "the team", "Bob."), "bob ");
        assert_eq!(f("Send it to ", " the team", "Bob."), "bob");
        assert_eq!(f("Meet at ", "5pm", "Noon or."), "noon or ");
        // '?', '!' and '...' stay.
        assert_eq!(f("", "and more", "Why?"), "Why? ");
        assert_eq!(f("", " and more", "Wait..."), "Wait...");
        // A capital after the caret starts a new sentence: our stop stays.
        assert_eq!(f("Done. ", "Next we eat", "We cleaned up."), "We cleaned up. ");
        assert_eq!(f("Done. ", " Next we eat", "We cleaned up."), "We cleaned up.");
        // Text after that is punctuation or a newline: unchanged.
        assert_eq!(f("Done. ", ".", "We cleaned up."), "We cleaned up.");
        assert_eq!(f("Done. ", "\nmore", "We cleaned up."), "We cleaned up.");
    }

    #[test]
    fn acronyms_and_i() {
        assert_eq!(f("we asked ", "", "NASA about it."), "NASA about it.");
        assert_eq!(f("open the ", "", "PDF now."), "PDF now.");
        assert_eq!(f("and then ", "", "I left."), "I left.");
        assert_eq!(f("and then ", "", "I'm out."), "I'm out.");
        assert_eq!(f("and then ", "", "I’ll go."), "I’ll go.");
        assert_eq!(f("and then ", "", "I've seen it."), "I've seen it.");
        assert_eq!(f("and then ", "", "I'd say no."), "I'd say no.");
        // A word that only starts with I is lowercased.
        assert_eq!(f("and then ", "", "If so, fine."), "if so, fine.");
        // One capital letter is not an acronym.
        assert_eq!(f("and then ", "", "A cat came."), "a cat came.");
    }

    #[test]
    fn inner_capitals() {
        assert_eq!(f("I bought an ", "", "iPhone."), "iPhone.");
        assert_eq!(f("lunch at ", "", "McDonald's."), "McDonald's.");
        assert_eq!(f("push to ", "", "GitHub."), "GitHub.");
    }

    #[test]
    fn terminal_only_adds_the_space() {
        assert_eq!(fit_space("> Hello", "Hello."), " Hello.");
        assert_eq!(fit_space("> Hello ", "Hello."), "Hello.");
        assert_eq!(fit_space("PS C:\\> ", "Hello."), "Hello.");
        assert_eq!(fit_space("> Hello", ", then."), ", then.");
        assert_eq!(fit_space("> (", "Hello"), "Hello");
        assert_eq!(fit_space("", "Hello"), "Hello");
    }

    #[test]
    fn dictionary_names() {
        let keep = ["Sussurro", "Wispr Flow", "eu@exemplo.pt", "kubernetes"];
        assert_eq!(fit("I use ", "", "Sussurro daily.", &keep), "Sussurro daily.");
        assert_eq!(fit("I use ", "", "Wispr Flow daily.", &keep), "Wispr Flow daily.");
        // Only a whole-word match counts.
        assert_eq!(fit("I use ", "", "Sussurros daily.", &keep), "sussurros daily.");
        // A lowercase dictionary word doesn't keep a capital.
        assert_eq!(fit("I use ", "", "Kubernetes daily.", &keep), "kubernetes daily.");
        // Names Whisper capitalised that aren't in the dictionary: lowercased (accepted).
        assert_eq!(fit("I met ", "", "Joana today.", &keep), "joana today.");
    }

    #[test]
    fn portuguese() {
        assert_eq!(f("Vemo-nos ", "", "Amanhã de manhã."), "amanhã de manhã.");
        assert_eq!(f("Vemo-nos", "", "Amanhã."), " amanhã.");
        assert_eq!(f("Olá.\n", "", "Amanhã há reunião."), "Amanhã há reunião.");
        assert_eq!(f("Disse que ", "", "Éramos poucos."), "éramos poucos.");
        assert_eq!(f("Disse que ", "à tarde", "Sim."), "sim ");
        assert_eq!(f("Diz-me ", "", "Ótimo."), "ótimo.");
        // Inverted marks open a sentence chunk: no space after them.
        assert_eq!(f("¿", "", "Qué?"), "qué?");
    }

    #[test]
    fn punctuation_start() {
        assert_eq!(f("Hello", "", ", and welcome."), ", and welcome.");
        assert_eq!(f("Hello", "", "."), ".");
        assert_eq!(f("Hello", "", "?"), "?");
        assert_eq!(f("costs 5", "", "%"), "%");
    }

    #[test]
    fn openers_get_no_space() {
        assert_eq!(f("Hello (", "", "Mostly."), "mostly.");
        assert_eq!(f("say \"", "", "Hi.\""), "hi.\"");
        assert_eq!(f("ping @", "", "Ana."), "ana.");
    }

    #[test]
    fn empty_cases() {
        assert_eq!(f("", "", ""), "");
        assert_eq!(f("word", "word", ""), "");
        assert_eq!(f("", "", "Plain text."), "Plain text.");
        // Leading space already in the dictation: not doubled.
        assert_eq!(f("word", "", " Next."), " next.");
    }

    #[test]
    fn numbers_and_symbols_untouched() {
        assert_eq!(f("about ", "", "42 people."), "42 people.");
        assert_eq!(f("ok", "", "42."), " 42.");
    }
}
