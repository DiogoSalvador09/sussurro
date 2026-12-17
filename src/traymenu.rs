//! The tray menu: a small rounded card that opens on right-click of the tray
//! icon. Drawn in software (render::Canvas, text by GDI) into a layered window,
//! like the pill, so the corners and the shadow have real per-pixel alpha.
//!
//! It is an ordinary window on the engine's thread (no modal loop), so the
//! hotkey thread and the main message loop keep running while it is open.
//! Choices are posted to the engine window as `WM_MENU_ACTION`.

use crate::config::{self, InsertMode, Language};
use crate::i18n::{self, t};
use crate::tf;
use crate::render::{self, Canvas, Rgba, TextMask};
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Posted to the engine window: wParam = `code(item)`.
pub const WM_MENU_ACTION: u32 = WM_APP + 4;

// ----------------------------------------------------------------- state ----

/// What the status pill in the header says.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Ready,
    Listening,
    Writing,
    Loading,
    Downloading(f32),
    Error,
}

impl Status {
    fn label(&self) -> String {
        match self {
            Status::Ready => t("Ready").into(),
            Status::Listening => t("Listening").into(),
            Status::Writing => t("Writing").into(),
            Status::Loading => t("Loading").into(),
            Status::Downloading(p) => tf!("Downloading {pct}%", pct = format!("{:.0}", p.clamp(0.0, 1.0) * 100.0)),
            Status::Error => t("Error").into(),
        }
    }
}

/// Everything in the menu you can point at or reach with the arrow keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Copy,
    Lang(Language),
    Insert(InsertMode),
    Open,
    /// From the pill's right-click menu.
    HidePill,
    PillOff,
    /// From the pill's right-click menu: paste the last dictation again.
    PasteLast,
    /// From the pill's right-click menu: open History.
    History,
    Retry,
    Quit,
}

pub fn code(item: Item) -> usize {
    match item {
        Item::Copy => 1,
        Item::Lang(Language::Auto) => 2,
        Item::Lang(Language::English) => 3,
        Item::Lang(Language::Portuguese) => 4,
        Item::Insert(InsertMode::Paste) => 5,
        Item::Insert(InsertMode::Type) => 6,
        Item::Open => 7,
        Item::Retry => 8,
        Item::Quit => 9,
        Item::HidePill => 10,
        Item::PasteLast => 12,
        Item::History => 13,
        Item::PillOff => 11,
    }
}

pub fn item_from_code(c: usize) -> Option<Item> {
    Some(match c {
        1 => Item::Copy,
        2 => Item::Lang(Language::Auto),
        3 => Item::Lang(Language::English),
        4 => Item::Lang(Language::Portuguese),
        5 => Item::Insert(InsertMode::Paste),
        6 => Item::Insert(InsertMode::Type),
        7 => Item::Open,
        8 => Item::Retry,
        9 => Item::Quit,
        10 => Item::HidePill,
        11 => Item::PillOff,
        12 => Item::PasteLast,
        13 => Item::History,
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct MenuState {
    pub status: Status,
    /// The last dictation, if there is one.
    pub last_text: Option<String>,
    pub language: Language,
    pub insert: InsertMode,
    /// "Retry download" / "Retry loading the model" when that applies.
    pub retry: Option<String>,
    /// Under the mouse or picked with the arrow keys.
    pub hot: Option<Item>,
    /// `hot` came from the keyboard (draws a focus ring on the chosen segment).
    pub keyboard: bool,
    /// Just copied: the text box says so for a moment.
    pub copied: bool,
    /// Opened from the pill: adds Hide for 1 hour and Turn off the pill.
    pub pill: bool,
}

impl MenuState {
    pub fn new(status: Status, last_text: Option<String>, language: Language, insert: InsertMode, retry: Option<String>) -> Self {
        let last_text = last_text.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        MenuState { status, last_text, language, insert, retry, hot: None, keyboard: false, copied: false, pill: false }
    }

    /// In the order the arrow keys walk them.
    pub fn items(&self) -> Vec<Item> {
        if self.pill {
            let mut v = Vec::with_capacity(4);
            if self.last_text.is_some() {
                v.push(Item::PasteLast);
            }
            v.push(Item::History);
            v.push(Item::HidePill);
            v.push(Item::Quit);
            return v;
        }
        let mut v = Vec::with_capacity(9);
        if self.last_text.is_some() {
            v.push(Item::Copy);
        }
        v.extend(LANGS.iter().map(|l| Item::Lang(*l)));
        v.extend(INSERTS.iter().map(|m| Item::Insert(*m)));
        v.push(Item::Open);
        if self.retry.is_some() {
            v.push(Item::Retry);
        }
        v.push(Item::Quit);
        v
    }

    /// The next (dir > 0) or previous item from `hot`, wrapping around.
    pub fn step(&self, dir: i32) -> Option<Item> {
        let items = self.items();
        if items.is_empty() {
            return None;
        }
        let n = items.len() as i32;
        let next = match self.hot.and_then(|h| items.iter().position(|x| *x == h)) {
            Some(i) => (i as i32 + dir).rem_euclid(n),
            None if dir > 0 => 0,
            None => n - 1,
        };
        Some(items[next as usize])
    }
}

const LANGS: [Language; 3] = [Language::Auto, Language::English, Language::Portuguese];
const INSERTS: [InsertMode; 2] = [InsertMode::Paste, InsertMode::Type];

/// The dictation language's name in the menu's language.
fn lang_label(l: Language) -> &'static str {
    match l {
        Language::Auto => t("Auto"),
        Language::English => t("English"),
        Language::Portuguese => "Português",
    }
}

fn insert_label(m: InsertMode) -> &'static str {
    match m {
        InsertMode::Paste => t("Pasting"),
        InsertMode::Type => t("Typing"),
    }
}

// ----------------------------------------------------------------- theme ----

#[derive(Clone, Copy)]
pub struct Theme {
    card: Rgba,
    bg: Rgba,
    line: Rgba,
    border: Rgba,
    ink: Rgba,
    muted: Rgba,
    hover: Rgba,
    pill: Rgba,
    pill_ink: Rgba,
    live: Rgba,
    /// The chosen segment, and its outline if it has one.
    seg_on: Rgba,
    seg_on_line: Option<Rgba>,
    /// Strength of the drop shadow.
    shadow: f32,
}

const fn hex(v: u32) -> Rgba {
    Rgba(((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0, 1.0)
}

pub const DARK: Theme = Theme {
    card: hex(0x1A1A1A),
    bg: hex(0x121212),
    line: hex(0x272727),
    border: hex(0x333333),
    ink: hex(0xF2F2F2),
    muted: hex(0xA3A3A3),
    hover: hex(0x222222),
    pill: hex(0xF2F2F2),
    pill_ink: hex(0x111111),
    live: hex(0xE5484D),
    seg_on: hex(0x222222),
    seg_on_line: None,
    shadow: 0.42,
};

pub const LIGHT: Theme = Theme {
    card: hex(0xFFFFFF),
    bg: hex(0xF5F5F4),
    line: hex(0xE4E4E2),
    border: hex(0xDADAD8),
    ink: hex(0x111111),
    muted: hex(0x5F5F5C),
    hover: hex(0xE6E6E5),
    pill: hex(0x111111),
    pill_ink: hex(0xF5F5F5),
    live: hex(0xE5484D),
    seg_on: hex(0xFFFFFF),
    seg_on_line: Some(hex(0xE4E4E2)),
    shadow: 0.20,
};

/// Light or dark like the window: SUSSURRO_THEME, then the Appearance
/// setting, then the Windows app theme (Settings > Personalisation > Colours).
pub fn light_theme_for(theme: config::Theme) -> bool {
    match std::env::var("SUSSURRO_THEME").as_deref() {
        Ok("dark") => return false,
        Ok("light") => return true,
        _ => {}
    }
    match theme {
        config::Theme::Light => true,
        config::Theme::Dark => false,
        config::Theme::System => light_theme(),
    }
}

/// The Windows app theme (Settings > Personalisation > Colours).
pub fn light_theme() -> bool {
    match std::env::var("SUSSURRO_THEME").as_deref() {
        Ok("dark") => return false,
        Ok("light") => return true,
        _ => {}
    }
    use windows_sys::Win32::System::Registry::*;
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = 4;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size);
    }
    data != 0
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ------------------------------------------------------------------ text ----

/// Segoe UI Variable Display (Windows 11, as in the design) when installed,
/// Segoe UI otherwise. GDI lists each weight of the variable font as its own
/// family: weight 600 on the base family gives Bold, so semibold is asked for
/// by name (the 31-character "…Display Semib" in font lists is the same face).
fn face(semibold: bool) -> &'static (Vec<u16>, i32) {
    static REGULAR: OnceLock<(Vec<u16>, i32)> = OnceLock::new();
    static SEMIBOLD: OnceLock<(Vec<u16>, i32)> = OnceLock::new();
    let (cell, name) = if semibold {
        (&SEMIBOLD, "Segoe UI Variable Display Semibold")
    } else {
        (&REGULAR, "Segoe UI Variable Display")
    };
    cell.get_or_init(|| {
        if Font::with_face(&wide(name), 12, 400).actual_face().eq_ignore_ascii_case(name) {
            return (wide(name), 400);
        }
        (wide("Segoe UI"), if semibold { 600 } else { 400 })
    })
}

/// A GDI font selected into its own memory DC: measures and rasterises text.
struct Font {
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
}

impl Font {
    fn new(px: i32, weight: i32) -> Font {
        let (name, w) = face(weight >= 600);
        Font::with_face(name, px, *w)
    }

    fn with_face(face: &[u16], px: i32, weight: i32) -> Font {
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let font = CreateFontW(
                -px.max(1), 0, 0, 0, weight, 0, 0, 0,
                DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
            );
            let old = SelectObject(dc, font as HGDIOBJ);
            Font { dc, font, old }
        }
    }

    fn actual_face(&self) -> String {
        let mut buf = [0u16; 64];
        let n = unsafe { GetTextFaceW(self.dc, buf.len() as i32, buf.as_mut_ptr()) };
        String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())])
    }

    fn width(&self, s: &str) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut sz = SIZE { cx: 0, cy: 0 };
        unsafe { GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut sz) };
        sz.cx as f32
    }

    /// Coverage of one line of text, with a 1 px margin on the left and right.
    fn mask(&self, s: &str) -> TextMask {
        unsafe {
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(self.dc, &mut tm);
            let w = self.width(s) as usize + 3;
            let h = tm.tmHeight.max(1) as usize;
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(h as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB as u32;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(self.dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                return TextMask { w: 1, h: 1, cov: vec![0.0] };
            }
            let old_bmp = SelectObject(self.dc, bmp as HGDIOBJ);
            std::ptr::write_bytes(bits as *mut u8, 0, w * h * 4);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, 0x00FF_FFFF);
            let w16: Vec<u16> = s.encode_utf16().collect();
            TextOutW(self.dc, 1, 0, w16.as_ptr(), w16.len() as i32);
            GdiFlush();
            let data = std::slice::from_raw_parts(bits as *const u8, w * h * 4);
            let cov = data.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
            SelectObject(self.dc, old_bmp);
            DeleteObject(bmp as HGDIOBJ);
            TextMask { w, h, cov }
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.font as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}

/// Up to two lines that fit `max`; the second ends in "…" if the text goes on.
pub fn wrap2(text: &str, max: f32, width: impl Fn(&str) -> f32) -> Vec<String> {
    let ellipsize = |s: &str| -> String {
        if width(s) <= max {
            return s.to_string();
        }
        let mut chars: Vec<char> = s.chars().collect();
        while !chars.is_empty() {
            chars.pop();
            let cut: String = chars.iter().collect::<String>().trim_end().to_string();
            let t = cut + "…";
            if width(&t) <= max {
                return t;
            }
        }
        "…".into()
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return vec![];
    }
    let mut first = String::new();
    let mut used = 0;
    for w in &words {
        let cand = if first.is_empty() { w.to_string() } else { format!("{first} {w}") };
        if width(&cand) <= max {
            first = cand;
            used += 1;
        } else {
            break;
        }
    }
    if used == 0 {
        // One word longer than the line.
        return vec![ellipsize(&words.join(" "))];
    }
    let rest = words[used..].join(" ");
    if rest.is_empty() { vec![first] } else { vec![first, ellipsize(&rest)] }
}

// --------------------------------------------------------------- drawing ----

/// Space around the card for the shadow, in 100% pixels.
const MARGIN: f32 = 28.0;
/// The design's `width: 300px` is the content box: + 2 x 10 padding + 2 x 1 border.
const CARD_W: f32 = 322.0;
/// Line height as a multiple of the font size (Segoe UI's "normal").
const LH: f32 = 1.33;

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub w: usize,
    pub h: usize,
    /// The card inside the canvas: x, y, w, h.
    pub card: [f32; 4],
    pub hits: Vec<(Item, [f32; 4])>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Item> {
        self.hits.iter().find(|(_, r)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]).map(|(i, _)| *i)
    }

    pub fn in_card(&self, x: f32, y: f32) -> bool {
        let r = self.card;
        x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
    }
}

#[inline]
fn put(c: &mut Canvas, x: usize, y: usize, col: Rgba, cov: f32) {
    let a = (col.3 * cov).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let d = &mut c.px[y * c.w + x];
    let k = 1.0 - a;
    d[0] = col.0 * a + d[0] * k;
    d[1] = col.1 * a + d[1] * k;
    d[2] = col.2 * a + d[2] * k;
    d[3] = a + d[3] * k;
}

/// Fills where the signed distance `f` is below zero, anti-aliased.
fn fill(c: &mut Canvas, b: [f32; 4], col: Rgba, f: impl Fn(f32, f32) -> f32) {
    let xa = (b[0] - 1.0).floor().max(0.0) as usize;
    let ya = (b[1] - 1.0).floor().max(0.0) as usize;
    let xb = ((b[2] + 1.0).ceil().max(0.0) as usize).min(c.w);
    let yb = ((b[3] + 1.0).ceil().max(0.0) as usize).min(c.h);
    for y in ya..yb {
        for x in xa..xb {
            let cov = (0.5 - f(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
            if cov > 0.0 {
                put(c, x, y, col, cov);
            }
        }
    }
}

fn sd_round_rect(px: f32, py: f32, r: [f32; 4], rad: f32) -> f32 {
    let (hw, hh) = (r[2] / 2.0, r[3] / 2.0);
    let rad = rad.min(hw).min(hh);
    let qx = (px - r[0] - hw).abs() - (hw - rad);
    let qy = (py - r[1] - hh).abs() - (hh - rad);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad
}

/// A stroke of width `sw` centred on the segment a-b, round caps.
fn segment(c: &mut Canvas, a: (f32, f32), b: (f32, f32), sw: f32, col: Rgba) {
    let bx = [a.0.min(b.0) - sw, a.1.min(b.1) - sw, a.0.max(b.0) + sw, a.1.max(b.1) + sw];
    fill(c, bx, col, |px, py| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
        ((px - a.0 - dx * t).powi(2) + (py - a.1 - dy * t).powi(2)).sqrt() - sw / 2.0
    });
}

/// A rounded-rect outline of width `sw` centred on the edge.
fn outline(c: &mut Canvas, r: [f32; 4], rad: f32, sw: f32, col: Rgba) {
    let b = [r[0] - sw, r[1] - sw, r[0] + r[2] + sw, r[1] + r[3] + sw];
    fill(c, b, col, |px, py| sd_round_rect(px, py, r, rad).abs() - sw / 2.0);
}

/// Soft shadow of a rounded rect (an approximately Gaussian falloff).
fn shadow(c: &mut Canvas, r: [f32; 4], rad: f32, sigma: f32, alpha: f32) {
    for y in 0..c.h {
        for x in 0..c.w {
            let d = sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, r, rad);
            let a = alpha / (1.0 + (1.702 * d / sigma).exp());
            if a > 0.002 {
                put(c, x, y, Rgba(0.0, 0.0, 0.0, 1.0), a);
            }
        }
    }
}

fn rect(c: &mut Canvas, r: [f32; 4], rad: f32, col: Rgba) {
    c.round_rect(r[0], r[1], r[2], r[3], rad, col);
}

/// The app icon (assets/icon-256.png), shrunk to `size` px, premultiplied.
fn logo(size: usize) -> Canvas {
    static ICON: OnceLock<Option<(Vec<u8>, usize, usize)>> = OnceLock::new();
    let src = ICON.get_or_init(|| {
        let mut dec = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../assets/icon-256.png")[..]));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        buf.truncate(info.buffer_size());
        let rgba: Vec<u8> = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
            _ => return None,
        };
        Some((rgba, info.width as usize, info.height as usize))
    });
    let mut out = Canvas::new(size, size);
    let Some((px, sw, sh)) = src else { return out };
    // Area average: each output pixel is the mean of the source block it covers.
    for oy in 0..size {
        let (y0, y1) = (oy * sh / size, ((oy + 1) * sh / size).max(oy * sh / size + 1));
        for ox in 0..size {
            let (x0, x1) = (ox * sw / size, ((ox + 1) * sw / size).max(ox * sw / size + 1));
            let mut acc = [0.0f32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = &px[(y * sw + x) * 4..(y * sw + x) * 4 + 4];
                    let a = p[3] as f32 / 255.0;
                    acc[0] += p[0] as f32 / 255.0 * a;
                    acc[1] += p[1] as f32 / 255.0 * a;
                    acc[2] += p[2] as f32 / 255.0 * a;
                    acc[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as f32;
            out.px[oy * size + ox] = [acc[0] / n, acc[1] / n, acc[2] / n, acc[3] / n];
        }
    }
    out
}

/// Draws the menu for `st` at `scale` (1.0 = 96 DPI). Pure apart from GDI text.
pub fn render(st: &MenuState, th: &Theme, scale: f32) -> (Canvas, Layout) {
    let s = scale.max(0.5);
    let p = |v: f32| (v * s).round();
    let fpx = |v: f32| (v * s).round() as i32;
    let lh = |size: f32| (size * LH * s).round();

    let f13 = Font::new(fpx(13.0), 400);
    let f13b = Font::new(fpx(13.0), 600);
    let f14b = Font::new(fpx(14.0), 600);
    let f12 = Font::new(fpx(12.0), 400);
    let f12b = Font::new(fpx(12.0), 600);
    let f11 = Font::new(fpx(11.0), 400);

    let m = p(MARGIN);
    let cw = p(CARD_W);
    let bw = p(1.0).max(1.0);
    let pad = p(10.0);
    let gap = p(10.0);
    let ix = m + bw + pad;
    let iw = cw - 2.0 * (bw + pad);

    let (lh13, lh12, lh11) = (lh(13.0), lh(12.0), lh(11.0));
    let pill_h = p(14.0) + lh13;
    let header_h = p(4.0) + pill_h;
    let text_w = iw - p(24.0) - p(10.0) - p(16.0);
    let lines = match &st.last_text {
        Some(t) => wrap2(t, text_w, |x| f13.width(x)),
        None => vec![],
    };
    let box_h = p(20.0) + lines.len().max(1) as f32 * lh13;
    let seg_h = p(32.0);
    let group_h = lh11 + p(6.0) + seg_h;
    let rule = p(1.0).max(1.0);
    let row_h = p(16.0) + lh13;
    if st.pill {
        return render_compact(st, th, scale);
    }
    let mut rows: Vec<(Item, String)> = vec![(Item::Open, t("Open Sussurro").into())];
    if let Some(r) = &st.retry {
        // The engine names it in English ("Retry download").
        rows.push((Item::Retry, i18n::t_dyn(r)));
    }
    rows.push((Item::Quit, t("Quit").into()));
    let rows_h = rows.len() as f32 * row_h + (rows.len() as f32 - 1.0) * gap;
    let ch = 2.0 * (bw + pad) + header_h + gap + box_h + gap + group_h + gap + group_h + gap + rule + gap + rows_h;

    let w = (cw + 2.0 * m) as usize;
    let h = (ch + 2.0 * m) as usize;
    let mut c = Canvas::new(w, h);
    let card = [m, m, cw, ch];
    let radius = p(12.0);
    let mut hits = Vec::new();

    // Shadow: a wide soft one and a tight one that defines the edge.
    shadow(&mut c, [m, m + p(8.0), cw, ch], radius, p(9.0), th.shadow);
    shadow(&mut c, [m, m + p(1.0), cw, ch], radius, p(1.5).max(1.0), th.shadow * 0.5);
    // Card: the border colour, with the card inset by the border width on top.
    rect(&mut c, card, radius, th.border);
    rect(&mut c, [m + bw, m + bw, cw - 2.0 * bw, ch - 2.0 * bw], radius - bw, th.card);

    let draw_text = |c: &mut Canvas, f: &Font, t: &str, x: f32, y: f32, line_h: f32, col: Rgba| -> f32 {
        let mk = f.mask(t);
        let ty = y + ((line_h - mk.h as f32) / 2.0).round();
        c.text(&mk, x - 1.0, ty, col);
        mk.w as f32 - 3.0
    };

    // --- header: logo, name, status pill
    let mut y = m + bw + pad + p(4.0);
    let hx = ix + p(4.0);
    let mid = y + pill_h / 2.0;
    let ls = p(20.0);
    let lg = logo(ls as usize);
    c.blit(&lg, hx as usize, (mid - ls / 2.0).round() as usize, 1.0);
    draw_text(&mut c, &f14b, "Sussurro", hx + ls + p(8.0), (mid - lh(14.0) / 2.0).round(), lh(14.0), th.ink);

    let label = st.status.label();
    let lw = f13b.width(&label);
    let bars_w = p(2.0) * 4.0 + p(2.0) * 3.0;
    let pw = p(12.0) + bars_w + p(8.0) + lw + p(14.0);
    let px0 = ix + iw - p(4.0) - pw;
    rect(&mut c, [px0, y, pw, pill_h], pill_h / 2.0, th.pill);
    let heights: [f32; 4] = match st.status {
        Status::Error => [2.0, 2.0, 2.0, 2.0],
        Status::Loading | Status::Downloading(_) => [4.0, 6.0, 8.0, 5.0],
        _ => [5.0, 9.0, 12.0, 7.0],
    };
    let mut bx = px0 + p(12.0);
    for (i, bh) in heights.iter().enumerate() {
        let bh = p(*bh).max(2.0);
        let col = if st.status == Status::Listening && i == 2 { th.live } else { th.pill_ink };
        rect(&mut c, [bx, (mid - bh / 2.0).round(), p(2.0), bh], p(1.0), col);
        bx += p(4.0);
    }
    draw_text(&mut c, &f13b, &label, px0 + p(12.0) + bars_w + p(8.0), y + p(7.0), lh13, th.pill_ink);
    y += pill_h + gap;

    // --- last dictation
    let box_r = [ix, y, iw, box_h];
    let hot_copy = st.hot == Some(Item::Copy);
    let box_col = if hot_copy { mix(th.bg, th.hover, 0.6) } else { th.bg };
    rect(&mut c, box_r, p(10.0), box_col);
    let tx = ix + p(12.0);
    let ty = y + p(10.0);
    if st.copied {
        draw_text(&mut c, &f13, t("Copied"), tx, ty, lh13, th.ink);
    } else if lines.is_empty() {
        draw_text(&mut c, &f13, t("Nothing dictated yet"), tx, ty, lh13, th.muted);
    } else {
        for (i, l) in lines.iter().enumerate() {
            draw_text(&mut c, &f13, l, tx, ty + i as f32 * lh13, lh13, th.ink);
        }
    }
    if st.last_text.is_some() {
        // 16 px icon in a 24-unit box, top-aligned with the first line.
        let k = p(16.0) / 24.0;
        let ox = ix + iw - p(12.0) - p(16.0);
        let oy = ty + ((lh13 - p(16.0)) / 2.0).round();
        let at = |x: f32, y: f32| (ox + x * k, oy + y * k);
        let sw = (1.7 * k).max(1.0);
        let col = if st.copied || hot_copy { th.ink } else { th.muted };
        if st.copied {
            let swc = (2.0 * k).max(1.2);
            segment(&mut c, at(5.0, 12.5), at(10.0, 17.5), swc, col);
            segment(&mut c, at(10.0, 17.5), at(19.0, 7.0), swc, col);
        } else {
            // Back sheet, hidden under the front one, then the front one.
            outline(&mut c, [ox + 4.0 * k, oy + 4.0 * k, 12.0 * k, 12.0 * k], 2.0 * k, sw, col);
            rect(&mut c, [ox + 8.0 * k - sw / 2.0, oy + 8.0 * k - sw / 2.0, 12.0 * k + sw, 12.0 * k + sw], 2.0 * k + sw / 2.0, box_col);
            outline(&mut c, [ox + 8.0 * k, oy + 8.0 * k, 12.0 * k, 12.0 * k], 2.0 * k, sw, col);
        }
        hits.push((Item::Copy, box_r));
    }
    y += box_h + gap;

    // --- segmented controls
    let mut group = |c: &mut Canvas, y: &mut f32, title: &str, opts: Vec<(Item, &str, bool)>| {
        draw_text(c, &f11, title, ix + p(2.0), *y, lh11, th.muted);
        *y += lh11 + p(6.0);
        rect(c, [ix, *y, iw, seg_h], p(8.0), th.bg);
        let inset = p(3.0);
        let sgap = p(2.0);
        let n = opts.len() as f32;
        let each = (iw - 2.0 * inset - sgap * (n - 1.0)) / n;
        for (i, (item, text, on)) in opts.into_iter().enumerate() {
            let x0 = (ix + inset + i as f32 * (each + sgap)).round();
            let x1 = (ix + inset + i as f32 * (each + sgap) + each).round();
            let r = [x0, *y + inset, x1 - x0, seg_h - 2.0 * inset];
            let hot = st.hot == Some(item);
            if on {
                rect(c, r, p(6.0), th.seg_on);
                if let Some(l) = th.seg_on_line {
                    outline(c, [r[0] + 0.5, r[1] + 0.5, r[2] - 1.0, r[3] - 1.0], p(6.0) - 0.5, 1.0, l);
                }
            } else if hot {
                rect(c, r, p(6.0), mix(th.bg, th.hover, if th.seg_on_line.is_some() { 0.7 } else { 0.35 }));
            }
            if hot && st.keyboard {
                outline(c, [r[0] + 0.5, r[1] + 0.5, r[2] - 1.0, r[3] - 1.0], p(6.0) - 0.5, 1.0, th.muted);
            }
            let f = if on { &f12b } else { &f12 };
            let tw = f.width(text);
            let col = if on || hot { th.ink } else { th.muted };
            draw_text(c, f, text, (r[0] + (r[2] - tw) / 2.0).round(), r[1] + ((r[3] - lh12) / 2.0).round(), lh12, col);
            hits.push((item, r));
        }
        *y += seg_h;
    };
    let langs = LANGS.iter().map(|l| (Item::Lang(*l), lang_label(*l), st.language == *l)).collect();
    group(&mut c, &mut y, t("Dictation language"), langs);
    y += gap;
    let ins = INSERTS.iter().map(|v| (Item::Insert(*v), insert_label(*v), st.insert == *v)).collect();
    group(&mut c, &mut y, t("Insert text by"), ins);
    y += gap;

    // --- divider and actions
    rect(&mut c, [ix, y, iw, rule], 0.0, th.line);
    y += rule + gap;
    for (item, text) in rows {
        let r = [ix, y, iw, row_h];
        if st.hot == Some(item) {
            rect(&mut c, r, p(6.0), th.hover);
        }
        draw_text(&mut c, &f13, &text, ix + p(10.0), y + p(8.0), lh13, th.ink);
        hits.push((item, r));
        y += row_h + gap;
    }

    (c, Layout { w, h, card, hits })
}

/// The pill's right-click menu, like Wispr Flow's: a short plain list.
/// Paste last transcript (greyed when there is none), Transcript history,
/// then Hide for 1 hour below a line.
fn render_compact(st: &MenuState, th: &Theme, scale: f32) -> (Canvas, Layout) {
    let s = scale.max(0.5);
    let p = |v: f32| (v * s).round();
    let f13 = Font::new((13.0 * s).round() as i32, 400);
    let lh13 = (13.0 * LH * s).round();
    let m = p(MARGIN);
    let bw = p(1.0).max(1.0);
    let pad = p(5.0);
    let row_h = p(12.0) + lh13;
    let rule_gap = p(5.0);
    let rule = p(1.0).max(1.0);
    let rows: [(Item, &str, bool); 4] = [
        (Item::PasteLast, t("Paste last transcript"), st.last_text.is_some()),
        (Item::History, t("Transcript history"), true),
        (Item::HidePill, t("Hide for 1 hour"), true),
        (Item::Quit, t("Quit"), true),
    ];
    let text_w = rows.iter().map(|r| f13.width(r.1)).fold(0.0f32, f32::max);
    let cw = (text_w + p(24.0) + 2.0 * (bw + pad)).max(p(190.0)).round();
    let ch = 2.0 * (bw + pad) + 4.0 * row_h + 2.0 * rule_gap + rule;
    let w = (cw + 2.0 * m) as usize;
    let h = (ch + 2.0 * m) as usize;
    let mut c = Canvas::new(w, h);
    let card = [m, m, cw, ch];
    let radius = p(10.0);
    shadow(&mut c, [m, m + p(6.0), cw, ch], radius, p(8.0), th.shadow);
    shadow(&mut c, [m, m + p(1.0), cw, ch], radius, p(1.5).max(1.0), th.shadow * 0.5);
    rect(&mut c, card, radius, th.border);
    rect(&mut c, [m + bw, m + bw, cw - 2.0 * bw, ch - 2.0 * bw], radius - bw, th.card);
    let ix = m + bw + pad;
    let iw = cw - 2.0 * (bw + pad);
    let mut hits = Vec::new();
    let mut y = m + bw + pad;
    for (i, (item, text, on)) in rows.iter().enumerate() {
        if i == 2 {
            y += rule_gap;
            rect(&mut c, [ix + p(6.0), y, iw - p(12.0), rule], 0.0, th.line);
            y += rule + rule_gap;
        }
        let r = [ix, y, iw, row_h];
        if *on && st.hot == Some(*item) {
            rect(&mut c, r, p(6.0), th.hover);
            if st.keyboard {
                outline(&mut c, [r[0] + 0.5, r[1] + 0.5, r[2] - 1.0, r[3] - 1.0], p(6.0) - 0.5, 1.0, th.muted);
            }
        }
        let mk = f13.mask(text);
        let ty = y + ((row_h - mk.h as f32) / 2.0).round();
        c.text(&mk, ix + p(12.0) - 1.0, ty, if *on { th.ink } else { th.muted });
        if *on {
            hits.push((*item, r));
        }
        y += row_h;
    }
    (c, Layout { w, h, card, hits })
}

/// Where the window goes: the card's corner at the cursor, opening up and to
/// the right, flipped to stay inside the work area. Returns the window's
/// top-left (the canvas includes `margin` of shadow around the card).
pub fn place(anchor: POINT, work: RECT, card_w: i32, card_h: i32, margin: i32, gap: i32) -> POINT {
    let mut x = if anchor.x + card_w <= work.right { anchor.x } else { anchor.x - card_w };
    x = x.min(work.right - card_w).max(work.left);
    let bottom = anchor.y.min(work.bottom - gap);
    let mut y = if bottom - card_h >= work.top { bottom - card_h } else { anchor.y.max(work.top + gap) };
    y = y.min(work.bottom - card_h).max(work.top);
    POINT { x: x - margin, y: y - margin }
}

/// The last dictation from the end of the history file (cheap at any size).
pub fn last_dictation() -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(config::history_path()).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(64 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    String::from_utf8_lossy(&buf)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<crate::history::Entry>(l).ok())
        .map(|e| e.text)
        .find(|t| !t.trim().is_empty())
}

// ---------------------------------------------------------------- window ----

const TIMER_POLL: usize = 1;
/// WM_MOUSELEAVE (not exported by windows-sys under the features this crate enables).
const MOUSE_LEAVE: u32 = 0x02A3;
const TIMER_COPIED: usize = 2;
/// The opening fade and slide.
const TIMER_INTRO: usize = 3;
const INTRO_SECS: f32 = 0.16;
const COPIED_MS: u32 = 900;
/// A right-click on the tray icon this soon after the menu closed is the
/// click that closed it: don't open it again (the icon toggles the menu).
const REOPEN_GUARD: Duration = Duration::from_millis(350);
/// How long after opening a focus loss is taken back instead of closing.
const OPEN_GRACE: Duration = Duration::from_millis(600);

struct Menu {
    hwnd: HWND,
    main: HWND,
    state: MenuState,
    theme: Theme,
    scale: f32,
    layout: Layout,
    anchor: POINT,
    work: RECT,
    /// Window top-left on screen.
    pos: POINT,
    down: Option<Item>,
    buttons_down: bool,
    tracking: bool,
    /// What's on screen, kept for the opening animation.
    canvas: Option<Canvas>,
    opened: Instant,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn is_open() -> bool {
    MENU.with(|m| m.try_borrow().map(|g| g.is_some()).unwrap_or(true))
}

fn register_class() -> bool {
    static DONE: OnceLock<bool> = OnceLock::new();
    *DONE.get_or_init(|| unsafe {
        let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = wide("sussurro_traymenu");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(menu_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc) != 0
    })
}

/// Opens the menu at the cursor. Right-click while it is open closes it.
/// Returns false if the window could not be made (use the classic menu then).
pub fn open(main: HWND, state: MenuState) -> bool {
    if is_open() {
        close();
        return true;
    }
    if CLOSED_AT.with(|c| c.get()).is_some_and(|t| t.elapsed() < REOPEN_GUARD) {
        return true;
    }
    if !register_class() {
        return false;
    }
    unsafe {
        let mut anchor = POINT { x: 0, y: 0 };
        GetCursorPos(&mut anchor);
        let mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = windows_sys::Win32::UI::HiDpi::GetDpiForMonitor(mon, windows_sys::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = dx.max(96) as f32 / 96.0;
        // Language and colours as the window has them (the engine doesn't keep these).
        let prefs = config::Settings::load();
        i18n::set(i18n::resolve(prefs.ui_lang));
        let theme = if light_theme_for(prefs.theme) { LIGHT } else { DARK };
        let (canvas, layout) = render(&state, &theme, scale);
        let pos = place_for(anchor, mi.rcWork, &layout, scale);
        let class = wide("sussurro_traymenu");
        let title = wide("Sussurro menu");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(), title.as_ptr(), WS_POPUP,
            pos.x, pos.y, layout.w as i32, layout.h as i32,
            std::ptr::null_mut(), std::ptr::null_mut(),
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()), std::ptr::null(),
        );
        if hwnd.is_null() {
            return false;
        }
        // Starts invisible and a few pixels low; the intro timer fades and lifts it in.
        let lift = (6.0 * scale).round() as i32;
        if !present_a(hwnd, &canvas, POINT { x: pos.x, y: pos.y + lift }, 0) {
            DestroyWindow(hwnd);
            return false;
        }
        let buttons_down = mouse_buttons_down();
        MENU.with(|m| {
            *m.borrow_mut() = Some(Menu {
                hwnd, main, state, theme, scale, layout, anchor, work: mi.rcWork, pos,
                down: None, buttons_down, tracking: false, canvas: Some(canvas), opened: Instant::now(),
            })
        });
        ShowWindow(hwnd, SW_SHOW);
        // The shell lets the tray icon's owner take the foreground; keyboard and
        // "closes when you click elsewhere" both come from being active.
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        // Backup for clicks elsewhere in case activation was refused.
        SetTimer(hwnd, TIMER_POLL, 30, None);
        SetTimer(hwnd, TIMER_INTRO, 8, None);
    }
    true
}

/// One frame of the opening: fades in and settles up into place (ease-out).
fn intro_tick() {
    let job = MENU.with(|m| {
        let mut g = m.try_borrow_mut().ok()?;
        let menu = g.as_mut()?;
        let t = (menu.opened.elapsed().as_secs_f32() / INTRO_SECS).min(1.0);
        let e = 1.0 - (1.0 - t).powi(3);
        let lift = ((1.0 - e) * 6.0 * menu.scale).round() as i32;
        let done = t >= 1.0;
        let canvas = if done { menu.canvas.take()? } else { menu.canvas.clone()? };
        Some((menu.hwnd, canvas, POINT { x: menu.pos.x, y: menu.pos.y + lift }, (e * 255.0).round() as u8, done))
    });
    if let Some((hwnd, canvas, pos, alpha, done)) = job {
        present_a(hwnd, &canvas, pos, alpha);
        if done {
            unsafe { KillTimer(hwnd, TIMER_INTRO) };
        }
    }
}

fn place_for(anchor: POINT, work: RECT, l: &Layout, scale: f32) -> POINT {
    let margin = (MARGIN * scale).round() as i32;
    place(anchor, work, l.card[2] as i32, l.card[3] as i32, margin, (6.0 * scale).round() as i32)
}

pub fn close() {
    let h = MENU.with(|m| m.try_borrow_mut().ok().and_then(|mut g| g.take()).map(|x| x.hwnd));
    if let Some(h) = h {
        CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        unsafe { DestroyWindow(h) };
    }
}

/// Keeps an open menu in step with the engine (status, settings changed in the window).
pub fn refresh(status: Status, retry: Option<String>, language: Language, insert: InsertMode) {
    let changed = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return false };
        let Some(menu) = g.as_mut() else { return false };
        let s = &mut menu.state;
        // Compared by label: download progress redraws once per percent, not per event.
        if s.status.label() == status.label() && s.retry == retry && s.language == language && s.insert == insert {
            return false;
        }
        s.status = status;
        s.retry = retry;
        s.language = language;
        s.insert = insert;
        true
    });
    if changed {
        redraw();
    }
}

fn redraw() {
    let job = MENU.with(|m| {
        let mut g = m.try_borrow_mut().ok()?;
        let menu = g.as_mut()?;
        let (canvas, layout) = render(&menu.state, &menu.theme, menu.scale);
        menu.pos = place_for(menu.anchor, menu.work, &layout, menu.scale);
        menu.layout = layout;
        // A redraw mid-opening ends the animation (the new picture shows at once).
        menu.canvas = None;
        unsafe { KillTimer(menu.hwnd, TIMER_INTRO) };
        Some((menu.hwnd, canvas, menu.pos))
    });
    if let Some((hwnd, canvas, pos)) = job {
        present(hwnd, &canvas, pos);
    }
}

fn present(hwnd: HWND, c: &Canvas, pos: POINT) -> bool {
    present_a(hwnd, c, pos, 255)
}

fn present_a(hwnd: HWND, c: &Canvas, pos: POINT, alpha: u8) -> bool {
    unsafe {
        let (w, h) = (c.w as i32, c.h as i32);
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut ok = false;
        if !bmp.is_null() && !bits.is_null() {
            let src = c.to_bgra_premul();
            std::ptr::copy_nonoverlapping(src.as_ptr(), bits as *mut u8, src.len());
            let old = SelectObject(mem, bmp as HGDIOBJ);
            let size = SIZE { cx: w, cy: h };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            ok = UpdateLayeredWindow(hwnd, screen, &pos, &size, mem, &pt_src, 0, &blend, ULW_ALPHA) != 0;
            SelectObject(mem, old);
            DeleteObject(bmp as HGDIOBJ);
        }
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        ok
    }
}

fn mouse_buttons_down() -> bool {
    unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|&vk| (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0) }
}

/// Sets the hot item; redraws if it changed.
fn set_hot(hot: Option<Item>, keyboard: bool) {
    let changed = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return false };
        let Some(menu) = g.as_mut() else { return false };
        if menu.state.hot == hot && menu.state.keyboard == keyboard {
            return false;
        }
        menu.state.hot = hot;
        menu.state.keyboard = keyboard;
        true
    });
    if changed {
        redraw();
    }
}

enum Then {
    Nothing,
    Redraw,
    RedrawPost(HWND, usize),
    CloseAndPost(HWND, usize),
}

fn activate(item: Item) {
    let then = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return Then::Nothing };
        let Some(menu) = g.as_mut() else { return Then::Nothing };
        match item {
            Item::Copy => {
                let Some(text) = menu.state.last_text.clone() else { return Then::Nothing };
                // Owned by the engine window, which outlives the menu.
                if crate::paste::set_text(menu.main, &text).is_none() {
                    return Then::Nothing;
                }
                menu.state.copied = true;
                unsafe { SetTimer(menu.hwnd, TIMER_COPIED, COPIED_MS, None) };
                Then::Redraw
            }
            Item::Lang(l) => {
                if menu.state.language == l {
                    return Then::Nothing;
                }
                menu.state.language = l;
                Then::RedrawPost(menu.main, code(item))
            }
            Item::Insert(v) => {
                if menu.state.insert == v {
                    return Then::Nothing;
                }
                menu.state.insert = v;
                Then::RedrawPost(menu.main, code(item))
            }
            Item::Open | Item::HidePill | Item::PillOff | Item::PasteLast | Item::History | Item::Retry | Item::Quit => Then::CloseAndPost(menu.main, code(item)),
        }
    });
    match then {
        Then::Nothing => {}
        Then::Redraw => redraw(),
        Then::RedrawPost(main, c) => {
            redraw();
            unsafe { PostMessageW(main, WM_MENU_ACTION, c, 0) };
        }
        Then::CloseAndPost(main, c) => {
            close();
            unsafe { PostMessageW(main, WM_MENU_ACTION, c, 0) };
        }
    }
}

fn lparam_xy(lp: LPARAM) -> (f32, f32) {
    ((lp & 0xFFFF) as u16 as i16 as f32, ((lp >> 16) & 0xFFFF) as u16 as i16 as f32)
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let read = |f: &dyn Fn(&Menu) -> Option<Item>| MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().and_then(f)));
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = lparam_xy(lp);
            let start_tracking = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else { return false };
                let Some(menu) = g.as_mut() else { return false };
                !std::mem::replace(&mut menu.tracking, true)
            });
            if start_tracking {
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe { TrackMouseEvent(&mut tme) };
            }
            let hot = read(&|menu| menu.layout.hit(x, y));
            set_hot(hot, false);
            0
        }
        MOUSE_LEAVE => {
            let keyboard = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else { return true };
                let Some(menu) = g.as_mut() else { return true };
                menu.tracking = false;
                menu.state.keyboard
            });
            if !keyboard {
                set_hot(None, false);
            }
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let (x, y) = lparam_xy(lp);
            let inside = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|menu| menu.layout.in_card(x, y))));
            if inside == Some(false) {
                // On the shadow: that's outside the menu.
                close();
                return 0;
            }
            let hit = read(&|menu| menu.layout.hit(x, y));
            MENU.with(|m| {
                if let Ok(mut g) = m.try_borrow_mut() {
                    if let Some(menu) = g.as_mut() {
                        menu.down = hit;
                    }
                }
            });
            0
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let (x, y) = lparam_xy(lp);
            let item = MENU.with(|m| {
                let mut g = m.try_borrow_mut().ok()?;
                let menu = g.as_mut()?;
                let down = menu.down.take();
                let hit = menu.layout.hit(x, y);
                if down.is_some() && down == hit { hit } else { None }
            });
            if let Some(item) = item {
                activate(item);
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp as u16;
            match vk {
                VK_ESCAPE => close(),
                VK_UP | VK_LEFT | VK_DOWN | VK_RIGHT | VK_TAB => {
                    let back = vk == VK_UP || vk == VK_LEFT || (vk == VK_TAB && unsafe { GetKeyState(VK_SHIFT as i32) } < 0);
                    let next = read(&|menu| menu.state.step(if back { -1 } else { 1 }));
                    if next.is_some() {
                        set_hot(next, true);
                    }
                }
                VK_RETURN | VK_SPACE => {
                    if let Some(item) = read(&|menu| menu.state.hot) {
                        activate(item);
                    }
                }
                VK_MENU | VK_F10 => close(),
                _ => {}
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) as u32 == WA_INACTIVE {
                // Opened from the hidden-icons popup, that popup closes right
                // after and takes the focus for a moment: take it back instead
                // of closing. Clicks elsewhere still close it (TIMER_POLL).
                let fresh = MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|mm| mm.opened.elapsed() < OPEN_GRACE))).unwrap_or(false);
                if fresh {
                    unsafe {
                        SetForegroundWindow(hwnd);
                        SetFocus(hwnd);
                    }
                } else {
                    close();
                }
            }
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_POLL => {
                    let now = mouse_buttons_down();
                    let was = MENU.with(|m| {
                        let mut g = m.try_borrow_mut().ok()?;
                        let menu = g.as_mut()?;
                        let was = menu.buttons_down;
                        menu.buttons_down = now;
                        let c = menu.layout.card;
                        Some((was, [menu.pos.x as f32 + c[0], menu.pos.y as f32 + c[1], c[2], c[3]]))
                    });
                    if let Some((false, card)) = was {
                        if now {
                            let mut pt = POINT { x: 0, y: 0 };
                            unsafe { GetCursorPos(&mut pt) };
                            let (x, y) = (pt.x as f32, pt.y as f32);
                            if !(x >= card[0] && x < card[0] + card[2] && y >= card[1] && y < card[1] + card[3]) {
                                close();
                            }
                        }
                    }
                }
                TIMER_COPIED => close(),
                TIMER_INTRO => intro_tick(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            close();
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

// ----------------------------------------------------------- screenshots ----

/// `--tray-menu-shot <png> [--light] [--scale 1.25] [--variant name]`: draws
/// the menu into a PNG without opening any window.
/// Variants: default, hover, focus, long, empty, copied, listening.
pub fn shot(path: &std::path::Path, args: &[String]) -> i32 {
    let light = args.iter().any(|a| a == "--light");
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let scale = value("--scale").and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0).clamp(0.5, 4.0);
    let variant = value("--variant").unwrap_or_else(|| "default".into());
    // SUSSURRO_UI_LANG=pt draws it in Portuguese.
    i18n::set(i18n::resolve(config::UiLang::English));
    let mut st = MenuState::new(
        Status::Ready,
        Some("Send me the slides before lunch, please.".into()),
        Language::Auto,
        InsertMode::Paste,
        None,
    );
    match variant.as_str() {
        "hover" => st.hot = Some(Item::Open),
        "pill" => {
            st.pill = true;
            st.hot = Some(Item::History);
        }
        "pill-empty" => {
            st.pill = true;
            st.last_text = None;
        }
        "focus" => {
            st.hot = Some(Item::Lang(Language::Auto));
            st.keyboard = true;
        }
        "long" => {
            st.status = Status::Error;
            st.retry = Some("Retry download".into());
            st.language = Language::Portuguese;
            st.insert = InsertMode::Type;
            st.last_text = Some(
                "Olá Rui, consegues enviar-me os diapositivos antes do almoço? Preciso de rever a parte das vendas e acrescentar os números de novembro antes da reunião."
                    .into(),
            );
            st.hot = Some(Item::Lang(Language::English));
        }
        "empty" => {
            st.status = Status::Downloading(0.42);
            st.last_text = None;
        }
        "copied" => {
            st.copied = true;
            st.hot = Some(Item::Copy);
        }
        "listening" => st.status = Status::Listening,
        _ => {}
    }
    let (menu, _) = render(&st, if light { &LIGHT } else { &DARK }, scale);
    let pad = (24.0 * scale) as usize;
    let mut sheet = Canvas::new(menu.w + pad * 2, menu.h + pad * 2);
    sheet.clear(Rgba(0.914, 0.914, 0.906, 1.0));
    sheet.blit(&menu, pad, pad, 1.0);
    match render::save_png(&sheet, path) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> MenuState {
        MenuState::new(Status::Ready, Some("hello there".into()), Language::Auto, InsertMode::Paste, None)
    }

    #[test]
    fn codes_round_trip() {
        for item in st().items().into_iter().chain([Item::Retry]) {
            assert_eq!(item_from_code(code(item)), Some(item));
        }
        assert_eq!(item_from_code(0), None);
    }

    #[test]
    fn arrows_walk_and_wrap() {
        let mut s = st();
        assert_eq!(s.step(1), Some(Item::Copy));
        assert_eq!(s.step(-1), Some(Item::Quit));
        s.hot = Some(Item::Quit);
        assert_eq!(s.step(1), Some(Item::Copy));
        s.hot = Some(Item::Insert(InsertMode::Type));
        assert_eq!(s.step(1), Some(Item::Open));
        // No text: nothing to copy. Retry only when it applies.
        let mut s = MenuState::new(Status::Error, None, Language::Auto, InsertMode::Paste, Some("Retry download".into()));
        assert_eq!(s.step(1), Some(Item::Lang(Language::Auto)));
        s.hot = Some(Item::Open);
        assert_eq!(s.step(1), Some(Item::Retry));
    }

    #[test]
    fn wraps_to_two_lines_with_ellipsis() {
        let w = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(wrap2("short", 100.0, w), vec!["short"]);
        assert_eq!(wrap2("aaaa bbbb cccc", 100.0, w), vec!["aaaa bbbb", "cccc"]);
        let l = wrap2("aaaa bbbb cccc dddd eeee ffff", 100.0, w);
        assert_eq!(l.len(), 2);
        assert!(l[1].ends_with('…') && w(&l[1]) <= 100.0, "{l:?}");
        let l = wrap2("averyveryverylongword more", 100.0, w);
        assert_eq!(l.len(), 1);
        assert!(l[0].ends_with('…'));
        assert!(wrap2("   ", 100.0, w).is_empty());
    }

    #[test]
    fn placement_stays_on_screen() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        // Tray at the bottom right: opens up and to the left.
        let p = place(POINT { x: 1800, y: 1060 }, work, 300, 400, 28, 6);
        assert_eq!((p.x + 28, p.y + 28), (1500, 1040 - 6 - 400));
        // Taskbar at the top: opens downwards.
        let work = RECT { left: 0, top: 40, right: 1920, bottom: 1080 };
        let p = place(POINT { x: 100, y: 20 }, work, 300, 400, 28, 6);
        assert_eq!((p.x + 28, p.y + 28), (100, 46));
    }

    #[test]
    fn renders_both_themes_and_hits_items() {
        for (theme, scale) in [(&DARK, 1.0), (&LIGHT, 1.5)] {
            let (c, l) = render(&st(), theme, scale);
            assert_eq!(c.w, l.w);
            assert_eq!(l.card[2], (CARD_W * scale).round());
            // Corners are transparent, the card is opaque.
            assert!(c.px[0][3] < 0.01);
            let mid = (l.card[1] as usize + 5) * c.w + c.w / 2;
            assert!(c.px[mid][3] > 0.99);
            for item in st().items() {
                let r = l.hits.iter().find(|(i, _)| *i == item).expect("every item can be clicked").1;
                assert_eq!(l.hit(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0), Some(item));
            }
        }
    }
}
