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

/// `--pill-frames`: the pill going through Listening, Hands-free, Transcribing and a
/// "Learned" notice, at 25 frames a second, drawn off screen into numbered PNGs.
pub fn pill_frames(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let states = [
        (PillState::Listening, 2.4f32),
        (PillState::HandsFree, 2.0),
        (PillState::Transcribing, 1.0),
        (PillState::Notice("Learned: Higgsfield".into()), 1.8),
    ];
    const SHAPE: [f32; BARS] = [0.55, 0.85, 1.0, 0.8, 0.6];
    let mut bars = [0.0f32; BARS];
    let mut n = 0;
    for (state, secs) in states.iter() {
        let frames = (secs * 25.0) as usize;
        for f in 0..frames {
            let t = f as f32 / 25.0;
            let live = matches!(state, PillState::Listening | PillState::HandsFree);
            let lvl = if live { (0.5 + 0.45 * (t * 5.3).sin() * (t * 1.7 + n as f32 * 0.01).cos()).clamp(0.0, 1.0) } else { 0.0 };
            for i in 0..BARS {
                let wob = 0.72 + 0.28 * (t * (7.0 + i as f32 * 1.7) + i as f32 * 1.3).sin();
                let target = lvl * SHAPE[i] * wob;
                let k = if target > bars[i] { 0.45 } else { 0.18 };
                bars[i] += (target - bars[i]) * k;
            }
            let c = draw_pill(&PillFrame { state, scale: 2.0, t, bars: &bars });
            save_png(&c, &dir.join(format!("frame_{n:04}.png")))?;
            n += 1;
        }
    }
    Ok(())
}
