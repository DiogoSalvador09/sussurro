//! Tiny software renderer for the pill and the tray icon: anti-aliased shapes
//! drawn into a premultiplied RGBA buffer, text rasterised by GDI.

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

pub const INK: Rgba = Rgba(0.055, 0.055, 0.06, 1.0);
pub const LINE: Rgba = Rgba(1.0, 1.0, 1.0, 0.10);
pub const TEXT: Rgba = Rgba(0.95, 0.95, 0.95, 1.0);
pub const MUTED: Rgba = Rgba(0.56, 0.56, 0.58, 1.0);

#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// Premultiplied RGBA.
    pub px: Vec<[f32; 4]>,
}

fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { w, h, px: vec![[0.0; 4]; w * h] }
    }

    pub fn clear(&mut self, c: Rgba) {
        let p = [c.0 * c.3, c.1 * c.3, c.2 * c.3, c.3];
        self.px.iter_mut().for_each(|v| *v = p);
    }

    #[inline]
    fn blend(&mut self, x: usize, y: usize, c: Rgba, cov: f32) {
        let a = (c.3 * cov).clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let d = &mut self.px[y * self.w + x];
        let k = 1.0 - a;
        d[0] = c.0 * a + d[0] * k;
        d[1] = c.1 * a + d[1] * k;
        d[2] = c.2 * a + d[2] * k;
        d[3] = a + d[3] * k;
    }

    fn shade(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Rgba, f: impl Fn(f32, f32) -> f32) {
        let xa = (x0.floor().max(0.0)) as usize;
        let ya = (y0.floor().max(0.0)) as usize;
        let xb = (x1.ceil().max(0.0) as usize).min(self.w);
        let yb = (y1.ceil().max(0.0) as usize).min(self.h);
        for y in ya..yb {
            for x in xa..xb {
                let d = f(x as f32 + 0.5, y as f32 + 0.5);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend(x, y, c, cov);
                }
            }
        }
    }

    pub fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgba) {
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let r = r.min(hw).min(hh);
        self.shade(x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0, c, |px, py| {
            sd_round_rect(px, py, cx, cy, hw, hh, r)
        });
    }

    /// A rounded-rect outline of the given stroke width, drawn inside the edge.
    pub fn round_rect_stroke(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, sw: f32, c: Rgba) {
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let r = r.min(hw).min(hh);
        self.shade(x - 1.0, y - 1.0, x + w + 1.0, y + h + 1.0, c, |px, py| {
            let d = sd_round_rect(px, py, cx, cy, hw, hh, r);
            (d + sw / 2.0).abs() - sw / 2.0
        });
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgba) {
        self.shade(cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0, c, |px, py| {
            ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
        });
    }

    /// Lower half of a ring (the cradle of the mic glyph).
    pub fn lower_arc(&mut self, cx: f32, cy: f32, r: f32, sw: f32, c: Rgba) {
        self.shade(cx - r - sw, cy - 1.0, cx + r + sw, cy + r + sw, c, |px, py| {
            if py < cy {
                // keep the ends round-ish by measuring to the end points
                let dl = ((px - (cx - r)).powi(2) + (py - cy).powi(2)).sqrt();
                let dr = ((px - (cx + r)).powi(2) + (py - cy).powi(2)).sqrt();
                return dl.min(dr) - sw / 2.0;
            }
            (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r).abs() - sw / 2.0
        });
    }

    /// Draws GDI-rasterised text with its top-left at (x, y).
    pub fn text(&mut self, t: &TextMask, x: f32, y: f32, c: Rgba) {
        let (ox, oy) = (x.round() as isize, y.round() as isize);
        for ty in 0..t.h {
            for tx in 0..t.w {
                let cov = t.cov[ty * t.w + tx];
                if cov <= 0.0 {
                    continue;
                }
                let (px, py) = (ox + tx as isize, oy + ty as isize);
                if px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h {
                    self.blend(px as usize, py as usize, c, cov);
                }
            }
        }
    }

    /// BGRA premultiplied bytes, what UpdateLayeredWindow and icons want.
    pub fn to_bgra_premul(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            out.extend_from_slice(&[q(p[2]), q(p[1]), q(p[0]), q(p[3])]);
        }
        out
    }

    /// BGRA straight alpha (icon colour bitmaps).
    pub fn to_bgra_straight(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            let u = |v: f32| if a > 0.0 { q(v / a) } else { 0 };
            out.extend_from_slice(&[u(p[2]), u(p[1]), u(p[0]), q(a)]);
        }
        out
    }

    /// RGBA straight alpha (PNG).
    pub fn to_rgba_straight(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let a = p[3];
            let u = |v: f32| if a > 0.0 { q(v / a) } else { 0 };
            out.extend_from_slice(&[u(p[0]), u(p[1]), u(p[2]), q(a)]);
        }
        out
    }

    pub fn opaque_pixels(&self) -> usize {
        self.px.iter().filter(|p| p[3] > 0.5).count()
    }

    pub fn blit(&mut self, src: &Canvas, x: usize, y: usize, opacity: f32) {
        for sy in 0..src.h {
            for sx in 0..src.w {
                let (dx, dy) = (x + sx, y + sy);
                if dx >= self.w || dy >= self.h {
                    continue;
                }
                let s = src.px[sy * src.w + sx];
                let a = s[3] * opacity;
                if a <= 0.0 {
                    continue;
                }
                let d = &mut self.px[dy * self.w + dx];
                let k = 1.0 - a;
                for i in 0..3 {
                    d[i] = s[i] * opacity + d[i] * k;
                }
                d[3] = a + d[3] * k;
            }
        }
    }
}

fn q(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Coverage mask of a line of text.
pub struct TextMask {
    pub w: usize,
    pub h: usize,
    pub cov: Vec<f32>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Rasterises text with GDI (grayscale anti-aliasing) and returns its coverage.
pub fn text_mask(text: &str, px_size: i32, weight: i32) -> TextMask {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(std::ptr::null_mut(), screen);
        let face = wide("Bahnschrift");
        let font = CreateFontW(
            -px_size, 0, 0, 0, weight, 0, 0, 0,
            DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32, (DEFAULT_PITCH | FF_SWISS) as u32, face.as_ptr(),
        );
        let old_font = SelectObject(dc, font as HGDIOBJ);
        let w16: Vec<u16> = text.encode_utf16().collect();
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        DrawTextW(dc, w16.as_ptr(), w16.len() as i32, &mut rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let w = (rc.right - rc.left).max(1) as usize + 2;
        let h = (rc.bottom - rc.top).max(1) as usize;

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w as i32;
        bmi.bmiHeader.biHeight = -(h as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB as u32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
        std::ptr::write_bytes(bits as *mut u8, 0, w * h * 4);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00FF_FFFF);
        let mut rc2 = RECT { left: 1, top: 0, right: w as i32, bottom: h as i32 };
        DrawTextW(dc, w16.as_ptr(), w16.len() as i32, &mut rc2, DT_SINGLELINE | DT_NOPREFIX | DT_LEFT | DT_TOP);
        GdiFlush();
        let data = std::slice::from_raw_parts(bits as *const u8, w * h * 4);
        let cov = data.chunks_exact(4).map(|p| p[1] as f32 / 255.0).collect();
        SelectObject(dc, old_bmp);
        SelectObject(dc, old_font);
        DeleteObject(bmp as HGDIOBJ);
        DeleteObject(font as HGDIOBJ);
        DeleteDC(dc);
        TextMask { w, h, cov }
    }
}

/// What the pill is showing.
#[derive(Clone, Debug, PartialEq)]
pub enum PillState {
    Listening,
    /// Recording without holding the key (double-tapped); one tap stops it.
    HandsFree,
    Transcribing,
    Loading,
    Downloading(f32),
    Notice(String),
}

/// Everything the pill needs to draw one frame.
pub struct PillFrame<'a> {
    pub state: &'a PillState,
    pub scale: f32,
    /// Seconds since the state began (drives the animation).
    pub t: f32,
    /// Smoothed bar heights 0..1, one per bar.
    pub bars: &'a [f32; BARS],
}

pub const BARS: usize = 5;

pub fn pill_label(state: &PillState) -> String {
    match state {
        PillState::Listening => "Listening".into(),
        PillState::HandsFree => "Hands-free · tap to stop".into(),
        PillState::Transcribing => "Transcribing".into(),
        PillState::Loading => "Loading model".into(),
        PillState::Downloading(p) => format!("Downloading model {:.0}%", p * 100.0),
        PillState::Notice(s) => s.clone(),
    }
}

/// Draws the pill (dark capsule, a live glyph on the left, a label) and returns it.
pub fn draw_pill(f: &PillFrame) -> Canvas {
    let s = f.scale;
    let label = text_mask(&pill_label(f.state), (13.0 * s).round() as i32, 400);
    let pad = 14.0 * s;
    let glyph_w = 27.0 * s;
    let gap = 10.0 * s;
    let h = (34.0 * s).round();
    let margin = 2.0 * s; // room for anti-aliased edges
    let w = (pad + glyph_w + gap + label.w as f32 + pad).round();
    let mut c = Canvas::new((w + margin * 2.0) as usize, (h + margin * 2.0) as usize);
    let (x0, y0) = (margin, margin);
    c.round_rect(x0, y0, w, h, h / 2.0, INK);
    c.round_rect_stroke(x0, y0, w, h, h / 2.0, 1.0 * s.max(1.0), LINE);

    let gx = x0 + pad;
    let mid = y0 + h / 2.0;
    let bw = 3.0 * s;
    let step = 6.0 * s;
    match f.state {
        PillState::Listening | PillState::HandsFree => {
            for (i, v) in f.bars.iter().enumerate() {
                let bh = (4.0 + 14.0 * v.clamp(0.0, 1.0)) * s;
                c.round_rect(gx + i as f32 * step, mid - bh / 2.0, bw, bh, bw / 2.0, TEXT);
            }
        }
        PillState::Transcribing | PillState::Loading => {
            for i in 0..3 {
                let phase = f.t * 6.0 - i as f32 * 0.9;
                let k = (phase.sin() * 0.5 + 0.5).powf(1.5);
                let r = 2.6 * s;
                let alpha = 0.35 + 0.65 * k;
                c.circle(gx + 4.0 * s + i as f32 * 9.5 * s, mid - k * 2.5 * s, r, Rgba(TEXT.0, TEXT.1, TEXT.2, alpha));
            }
        }
        PillState::Downloading(p) => {
            // A small ring that fills up.
            let r = 7.0 * s;
            let cx = gx + glyph_w / 2.0;
            let p = p.clamp(0.0, 1.0);
            c.shade(cx - r - 2.0, mid - r - 2.0, cx + r + 2.0, mid + r + 2.0, MUTED, |px, py| {
                (((px - cx).powi(2) + (py - mid).powi(2)).sqrt() - r).abs() - 0.75 * s
            });
            c.shade(cx - r - 2.0, mid - r - 2.0, cx + r + 2.0, mid + r + 2.0, TEXT, |px, py| {
                let ang = (px - cx).atan2(-(py - mid));
                let frac = (ang / std::f32::consts::TAU).rem_euclid(1.0);
                if frac > p {
                    return 9.0;
                }
                (((px - cx).powi(2) + (py - mid).powi(2)).sqrt() - r).abs() - 1.2 * s
            });
        }
        PillState::Notice(_) => {
            c.circle(gx + glyph_w / 2.0, mid, 3.0 * s, MUTED);
        }
    }
    let tx = gx + glyph_w + gap;
    let ty = mid - label.h as f32 / 2.0 - 0.5 * s;
    let col = if matches!(f.state, PillState::Notice(_)) { MUTED } else { TEXT };
    c.text(&label, tx, ty, col);
    c
}

/// Tray icon: a white microphone; a filled dot while recording.
pub fn draw_icon(size: usize, recording: bool) -> Canvas {
    let k = size as f32 / 32.0;
    let mut c = Canvas::new(size, size);
    let white = Rgba(1.0, 1.0, 1.0, 1.0);
    c.round_rect(11.0 * k, 3.0 * k, 10.0 * k, 16.0 * k, 5.0 * k, white);
    c.lower_arc(16.0 * k, 13.0 * k, 9.0 * k, 2.2 * k, white);
    c.round_rect(14.9 * k, 22.0 * k, 2.2 * k, 5.0 * k, 1.0 * k, white);
    c.round_rect(10.0 * k, 26.0 * k, 12.0 * k, 2.4 * k, 1.2 * k, white);
    if recording {
        c.circle(25.5 * k, 6.5 * k, 5.5 * k, Rgba(0.0, 0.0, 0.0, 1.0));
        c.circle(25.5 * k, 6.5 * k, 4.2 * k, Rgba(0.95, 0.27, 0.23, 1.0));
    }
    c
}

pub fn save_png(c: &Canvas, path: &std::path::Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), c.w as u32, c.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&c.to_rgba_straight()).map_err(|e| e.to_string())?;
    Ok(())
}

/// `--pill-frames`: the pill opening, listening, writing and closing, then once
/// more for "Nothing heard", at 25 frames a second, drawn off screen into PNGs.
pub fn pill_frames(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let fps = 25.0;
    let scale = 2.0;
    let listening = text_mask("Listening", (13.0 * scale) as i32, 400);
    let writing = text_mask("Transcribing", (13.0 * scale) as i32, 400);
    let nothing = text_mask("Nothing heard", (13.0 * scale) as i32, 400);
    // (seconds, what happens)
    let beats: [(f32, u8); 9] = [(0.5, 0), (0.75, 1), (2.2, 2), (0.9, 3), (0.6, 4), (0.6, 0), (0.75, 1), (0.6, 5), (0.5, 6)];
    let (mut level, mut open, mut flat, mut n, mut t) = (0.0f32, 0.0f32, 0.0f32, 0usize, 0.0f32);
    let mut label = &listening;
    let mut tw = listening.w as f32 / scale;
    for &(len, what) in &beats {
        let steps = (len * fps) as usize;
        for k in 0..steps {
            let dt = 1.0 / fps;
            let u = k as f32 / steps as f32;
            let (mut shake, mut pop, mut voice) = (0.0, 1.0, 0.0);
            match what {
                1 => { open = (open + dt / 0.75).min(1.0); label = &listening; flat = 0.0; }
                2 => voice = (0.35 + 0.35 * (t * 5.3).sin().abs() * (0.6 + 0.4 * (t * 1.7).sin()) + 0.2 * (t * 11.9).sin().max(0.0)).clamp(0.0, 1.0),
                3 => { label = &writing; flat = (flat + dt / 0.25).min(1.0); }
                4 => { open = (open - dt / 0.5).max(0.0); pop = 1.0 + 0.06 * (std::f32::consts::PI * ((0.3 - open) / 0.3).clamp(0.0, 1.0)).sin(); }
                5 => { label = &nothing; flat = 1.0; shake = if u < 0.8 { 3.2 * (-6.0 * len * u).exp() * (len * u * std::f32::consts::TAU * 5.5).sin() } else { 0.0 }; }
                6 => open = (open - dt / 0.3).max(0.0),
                _ => {}
            }
            level += (voice - level) * (dt * 10.0).min(1.0);
            let label_alpha = ((open - 0.72) / 0.28).clamp(0.0, 1.0);
            tw += (label.w as f32 / scale - tw) * (dt * 12.0).min(1.0);
            let notice = if what == 5 || what == 6 { 1.0 } else { 0.0 };
            let c = draw_liquid(&LiquidFrame { scale, open, level, time: t, flat, shake: shake * 0.0, pop, label: Some(label), label_alpha, text_w: tw, notice });
            save_png(&c, &dir.join(format!("frame_{n:04}.png")))?;
            n += 1;
            t += dt;
        }
    }
    Ok(())
}

// ------------------------------------------------------------- liquid pill ----
// The pill is the round logo in a tight dark ring. When you talk, the ring
// opens into a dark pill and the logo glides to its left end; the logo's S
// closes, the disc splits into four dots that bounce with your voice, and the
// label comes in on the right. Same maths as the design preview.

const LIQ_D0: f32 = 14.4; // white disc at rest
const LIQ_RIM0: f32 = 4.8; // dark rim at rest (room to breathe around the disc)
const LIQ_W1: f32 = 44.0; // the dots' area when open
const LIQ_H1: f32 = 22.0;
const LIQ_RIM1: f32 = 3.0;
const LIQ_CH: f32 = 40.0; // canvas height, logical px

pub struct LiquidFrame<'a> {
    pub scale: f32,
    /// 0 = round logo, 1 = fully open pill (linear; the beats ease it).
    pub open: f32,
    /// Smoothed voice level 0..1.
    pub level: f32,
    /// Seconds, drives the bounce.
    pub time: f32,
    /// 0 while you talk, 1 while it writes (the dots calm to a slow wave).
    pub flat: f32,
    /// Sideways shake in logical px ("didn't hear anything").
    pub shake: f32,
    /// Scale of the whole pill (the small bounce when the text lands).
    pub pop: f32,
    /// The words on the right, rasterised at `scale`, and how visible they are.
    pub label: Option<&'a TextMask>,
    pub label_alpha: f32,
    /// Width of the words in logical px, eased by the caller so the pill slides to fit.
    pub text_w: f32,
    /// 1 = a notice ("Nothing heard"): the dots gather into one still grey dot.
    pub notice: f32,
}

/// The icon's wave as y(x) in logical px for a disc of LIQ_D0 (two cubic Béziers, as in make_icons.py).
fn icon_wave(x: f32) -> f32 {
    use std::sync::OnceLock;
    static PTS: OnceLock<Vec<(f32, f32)>> = OnceLock::new();
    let pts = PTS.get_or_init(|| {
        let u = 30.0 / 93.75;
        let amp = 12.0f32;
        let bz = |p: [(f32, f32); 4], t: f32| {
            let m = 1.0 - t;
            (
                m * m * m * p[0].0 + 3.0 * m * m * t * p[1].0 + 3.0 * m * t * t * p[2].0 + t * t * t * p[3].0,
                m * m * m * p[0].1 + 3.0 * m * m * t * p[1].1 + 3.0 * m * t * t * p[2].1 + t * t * t * p[3].1,
            )
        };
        let a = [(4.0, 50.0), (24.0, 50.0 - amp * 1.4), (38.0, 50.0 - amp * 1.4), (50.0, 50.0)];
        let b = [(50.0, 50.0), (62.0, 50.0 + amp * 1.4), (76.0, 50.0 + amp * 1.4), (96.0, 50.0)];
        let mut v: Vec<(f32, f32)> = (0..=80).map(|i| bz(a, i as f32 / 80.0)).collect();
        v.extend((1..=80).map(|i| bz(b, i as f32 / 80.0)));
        v.into_iter().map(|(x, y)| ((x - 50.0) * u, (y - 50.0) * u)).collect()
    });
    // The table is for a 19.2 px disc; scale to this one.
    let f = LIQ_D0 / 19.2;
    let x = x / f;
    if x <= pts[0].0 {
        return pts[0].1 * f;
    }
    let i = pts.partition_point(|p| p.0 < x);
    if i >= pts.len() {
        return pts[pts.len() - 1].1 * f;
    }
    let (a, b) = (pts[i - 1], pts[i]);
    let k = (x - a.0) / (b.0 - a.0).max(1e-6);
    (a.1 + (b.1 - a.1) * k) * f
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Stadium (capsule) signed distance, centred at 0.
fn sd_stadium(x: f32, y: f32, hw: f32, hh: f32) -> f32 {
    let r = hh;
    let qx = x.abs() - (hw - r);
    let qy = y.abs() - (hh - r);
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

fn ss(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Width of the open pill for a label of `text_w` logical px.
fn open_width(text_w: f32) -> f32 {
    LIQ_RIM1 + 2.0 + LIQ_W1 + 9.0 + text_w + 12.0 + LIQ_RIM1
}

/// Half the round logo at rest, in logical px.
pub const LOGO_RADIUS: f32 = LIQ_D0 / 2.0 + LIQ_RIM0;

/// Canvas size in device pixels for this label (fixed while it shows, so the window never jumps).
pub fn liquid_size(scale: f32, text_w: f32) -> (usize, usize) {
    let tw = text_w.max(150.0);
    let cw = (open_width(tw) + 12.0).max(140.0);
    ((cw * scale).round() as usize, (LIQ_CH * scale).round() as usize)
}

/// Draws the pill. Every edge is anti-aliased from exact distances, so it stays
/// sharp at any size and DPI.
pub fn draw_liquid(f: &LiquidFrame) -> Canvas {
    let s = f.scale;
    let e = f.open.clamp(0.0, 1.0);
    let (cw, ch) = liquid_size(s, f.text_w);
    let mut c = Canvas::new(cw, ch);
    let tw = f.text_w;
    let bw_open = open_width(tw);
    // Three beats: the pill opens and the logo glides left, the logo becomes
    // the dots, then the words come in.
    let a = ss(0.0, 0.55, e);
    let b = ss(0.3, 0.85, e);
    let bw = lerp(LIQ_D0 + 2.0 * LIQ_RIM0, bw_open, a);
    let bh = lerp(LIQ_D0 + 2.0 * LIQ_RIM0, LIQ_H1 + 2.0 * LIQ_RIM1, a);
    let cx = lerp(0.0, -bw_open / 2.0 + LIQ_RIM1 + 2.0 + LIQ_W1 / 2.0, a);
    let close = ss(0.0, 0.35, b);
    let m = ss(0.25, 1.0, b);
    let lv = f.level * (1.0 - f.flat) * b;
    // Five small rounded bars (x, half-width, half-height) that grow with your voice.
    // At rest they are one disc (the logo); for "Nothing heard" they gather into one grey dot.
    let gather = 1.0 - f.notice;
    let bars: Vec<(f32, f32, f32)> = (0..5)
        .map(|i| {
            let fi = i as f32;
            let shape = [0.55, 0.85, 1.0, 0.85, 0.55][i];
            let talk = lv * 7.5 * shape * (0.35 + 0.65 * (f.time * (5.5 + fi * 0.7) + fi * 1.4).sin().abs());
            let calm = f.flat * 1.8 * (0.5 + 0.5 * (f.time * 5.0 - fi * 1.2).sin()) * b;
            let hw = lerp(LIQ_D0 / 2.0, lerp(1.35, 3.2, f.notice), m);
            let hh = lerp(LIQ_D0 / 2.0, hw + (1.4 + talk + calm) * gather, m).max(hw);
            ((fi - 2.0) * 6.2 * m * gather, hw, hh)
        })
        .collect();
    let th = 7.0 / 60.0 * LIQ_D0 * (1.0 - close);
    let pop = f.pop.max(0.01);
    for py in 0..ch {
        let y0 = (py as f32 + 0.5 - ch as f32 / 2.0) / s / pop;
        for px in 0..cw {
            let x0 = (px as f32 + 0.5 - cw as f32 / 2.0) / s / pop - f.shake;
            let db = sd_stadium(x0, y0, bw / 2.0, bh / 2.0);
            let cb = (0.5 - db * s * pop).clamp(0.0, 1.0);
            if cb <= 0.0 {
                continue;
            }
            let (x, y) = (x0 - cx, y0);
            let mut white = 0.0;
            if x.abs() < LIQ_W1 / 2.0 + 4.0 && y.abs() < LIQ_H1 / 2.0 + 4.0 {
                let mut d = f32::MAX;
                for &(dx, hw, hh) in &bars {
                    // A capsule standing up: a circle stretched to height 2*hh.
                    let qx = (x - dx).abs();
                    let qy = (y.abs() - (hh - hw)).max(0.0);
                    d = d.min((qx * qx + qy * qy).sqrt() - hw);
                }
                if th > 0.01 {
                    // Distance across the stroke (along its normal), like the real
                    // icon's: measured straight up and down, the cut came out thin
                    // on the slopes and the white halves looked fat.
                    let slope = (icon_wave(x + 0.05) - icon_wave(x - 0.05)) / 0.1;
                    let cut = (y - icon_wave(x)).abs() / (1.0 + slope * slope).sqrt() - th / 2.0;
                    d = d.max(-cut);
                }
                white = (0.5 - d * s * pop).clamp(0.0, 1.0);
            }
            // Dark glass: see-through a little, with a faint light edge.
            const GLASS: f32 = 0.50;
            let edge = (1.0 - (db * s * pop + 1.0).abs()).clamp(0.0, 1.0) * 0.26;
            // premultiplied: glass, then the edge over it, then the white over both
            // Smoky grey glass (not black), so it reads as glass even on a black screen.
            const TINT: f32 = 0.22;
            let (rgb1, a1) = (TINT * GLASS * (1.0 - edge) + edge, GLASS * (1.0 - edge) + edge);
            let gw = 1.0 - 0.45 * f.notice * b; // the dot greys out for a notice
            let (rgb, al) = (rgb1 * (1.0 - white) + gw * white, a1 * (1.0 - white) + white);
            c.px[py * cw + px] = [rgb * cb, rgb * cb, rgb * cb, al * cb];
        }
    }
    if let (Some(m), true) = (f.label, f.label_alpha > 0.01) {
        let la = f.label_alpha;
        let x = cw as f32 / 2.0 + (-bw_open / 2.0 + LIQ_RIM1 + 2.0 + LIQ_W1 + 9.0 + f.shake - (1.0 - la).powi(2) * 8.0) * s;
        let y = ch as f32 / 2.0 - m.h as f32 / 2.0;
        c.text(m, x, y, Rgba(1.0, 1.0, 1.0, 0.94 * la));
    }
    c
}
