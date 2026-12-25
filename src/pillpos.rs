//! Where the pill sits. It can be dragged anywhere; near the middle of the
//! screen, its usual spot or an edge it snaps into line like a magnet. The
//! screen behind blurs a little while it's being dragged.
//!
//! The place is kept as a share of the screen, so it's the same spot on every
//! screen and at every resolution.

use crate::config;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How close (at 100% scale) before it snaps.
const REACH: f32 = 18.0;
/// The gap it keeps to a side when snapped there.
const EDGE: f32 = 12.0;

/// The pill's middle, as a share of the screen's work area (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

/// The point the pill's middle was pulled to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    pub x: f32,
    pub y: f32,
    /// Back at its usual spot, bottom centre.
    pub home: bool,
}

fn pull(v: f32, lines: &[f32], reach: f32) -> f32 {
    let near = lines.iter().copied().min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()));
    near.filter(|l| (l - v).abs() <= reach).unwrap_or(v)
}

/// Pulls a dragged pill into line. `radius` is half the round logo, `home_y`
/// the height it normally sits at.
pub fn snap(x: f32, y: f32, area: &RECT, home_y: f32, radius: f32, scale: f32) -> Snapped {
    let (l, t, r, b) = (area.left as f32, area.top as f32, area.right as f32, area.bottom as f32);
    let (mx, my) = ((l + r) / 2.0, (t + b) / 2.0);
    let (reach, gap) = (REACH * scale, radius + EDGE * scale);
    let sx = pull(x, &[mx, l + gap, r - gap], reach).clamp(l + radius, r - radius);
    let sy = pull(y, &[my, home_y, t + (b - home_y)], reach).clamp(t + radius, b - radius);
    Snapped { x: sx, y: sy, home: sx == mx && sy == home_y }
}

pub fn to_spot(x: f32, y: f32, area: &RECT) -> Spot {
    Spot {
        x: (x - area.left as f32) / (area.right - area.left).max(1) as f32,
        y: (y - area.top as f32) / (area.bottom - area.top).max(1) as f32,
    }
}

/// The pill's middle for `spot`, moved in so that all of it (`half_w` by
/// `half_h` around the middle) stays on the screen, also when it opens wide.
pub fn from_spot(spot: Spot, area: &RECT, half_w: f32, half_h: f32) -> (f32, f32) {
    let inside = |v: f32, lo: f32, hi: f32| if lo > hi { (lo + hi) / 2.0 } else { v.clamp(lo, hi) };
    let x = area.left as f32 + spot.x * (area.right - area.left) as f32;
    let y = area.top as f32 + spot.y * (area.bottom - area.top) as f32;
    (
        inside(x, area.left as f32 + half_w, area.right as f32 - half_w),
        inside(y, area.top as f32 + half_h, area.bottom as f32 - half_h),
    )
}

fn parse(s: &str) -> Option<Spot> {
    let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    let [x, y] = v[..] else { return None };
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some(Spot { x, y })
}

fn path() -> std::path::PathBuf {
    config::data_dir().join("pill.txt")
}

/// Where you left it; None = its usual spot.
pub fn load() -> Option<Spot> {
    parse(&std::fs::read_to_string(path()).ok()?)
}

pub fn save(spot: Option<Spot>) {
    let _ = match spot {
        Some(s) => std::fs::write(path(), format!("{} {}\n", s.x, s.y)),
        None => std::fs::remove_file(path()),
    };
}

// ------------------------------------------------------------------ blur ----

/// The screen behind goes softly out of focus while the pill is dragged. Windows
/// does the blurring, live, and it fades in and out on a timer of its own that
/// ends with it: nothing is left running afterwards.
pub struct Blur {
    hwnd: HWND,
    area: (i32, i32, i32, i32),
}

/// Fade steps, about 15 ms apart.
const FADE_STEP: isize = 20;
/// Windows' own blur is heavy: at this strength (of 255) you still see what's there.
const FULL: isize = 160;
const TIMER_FADE: usize = 1;

/// Asks Windows to blur what's behind the window. False when it can't: then a
/// light dimming does.
fn blur_behind(hwnd: HWND) -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        /// Tint, as ABGR.
        tint: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Data {
        attribute: u32,
        value: *mut Accent,
        size: usize,
    }
    type SetAttribute = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    let user32: Vec<u16> = "user32.dll".encode_utf16().chain(Some(0)).collect();
    unsafe {
        let Some(f) = GetProcAddress(GetModuleHandleW(user32.as_ptr()), c"SetWindowCompositionAttribute".as_ptr().cast()) else { return false };
        let f: SetAttribute = std::mem::transmute(f);
        // 3 = blur what's behind, 19 = the accent attribute.
        let mut accent = Accent { state: 3, flags: 0, tint: 0, animation: 0 };
        let mut data = Data { attribute: 19, value: &mut accent, size: std::mem::size_of::<Accent>() };
        f(hwnd, &mut data) != 0
    }
}

/// GWLP_USERDATA holds how visible it is now (0..FULL), negative while fading out.
unsafe extern "system" fn blur_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        if msg == WM_TIMER && wp == TIMER_FADE {
            let now = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            let next = if now < 0 { (now + FADE_STEP).min(0) } else { (now + FADE_STEP).min(FULL) };
            SetLayeredWindowAttributes(hwnd, 0, next.unsigned_abs() as u8, LWA_ALPHA);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, next);
            if next == 0 {
                DestroyWindow(hwnd);
            } else if next == FULL {
                KillTimer(hwnd, TIMER_FADE);
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

impl Blur {
    pub fn new() -> Blur {
        unsafe {
            let class: Vec<u16> = "sussurro_blur".encode_utf16().chain(Some(0)).collect();
            let instance = GetModuleHandleW(std::ptr::null());
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let mut wc: WNDCLASSEXW = std::mem::zeroed();
                wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
                wc.lpfnWndProc = Some(blur_proc);
                wc.hInstance = instance;
                wc.lpszClassName = class.as_ptr();
                wc.hbrBackground = GetStockObject(BLACK_BRUSH);
                RegisterClassExW(&wc);
            });
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 1, 1,
                std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null(),
            );
            SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
            blur_behind(hwnd);
            SetTimer(hwnd, TIMER_FADE, 15, None);
            Blur { hwnd, area: (0, 0, 0, 0) }
        }
    }

    /// Covers this screen, `pill` staying in front.
    pub fn cover(&mut self, screen: &RECT, pill: HWND) {
        let area = (screen.left, screen.top, screen.right - screen.left, screen.bottom - screen.top);
        if self.area != area {
            self.area = area;
            unsafe { SetWindowPos(self.hwnd, pill, area.0, area.1, area.2, area.3, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
        }
    }
}

impl Drop for Blur {
    /// Fades out, then the window goes by itself.
    fn drop(&mut self) {
        unsafe {
            let now = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA).max(1);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, -now);
            SetTimer(self.hwnd, TIMER_FADE, 15, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };

    #[test]
    fn snaps_to_the_middle_and_home() {
        let at = |x, y| snap(x, y, &SCREEN, 1040.0, 15.0, 1.0);
        let c = at(2890.0, 530.0);
        assert_eq!((c.x, c.y, c.home), (2880.0, 540.0, false));
        assert!(at(2870.0, 1030.0).home);
        // Only one line in reach.
        let v = at(2875.0, 300.0);
        assert_eq!((v.x, v.y), (2880.0, 300.0));
        // Out of reach: exactly where you put it.
        let free = at(2500.0, 300.0);
        assert_eq!((free.x, free.y), (2500.0, 300.0));
        // A side, and never off the screen.
        assert_eq!(at(1950.0, 300.0).x, 1920.0 + 27.0);
        assert_eq!(at(5000.0, 5000.0).x, 3840.0 - 15.0);
    }

    #[test]
    fn same_spot_on_every_screen_and_always_inside() {
        let s = to_spot(2400.0, 270.0, &SCREEN);
        assert_eq!(s, Spot { x: 0.25, y: 0.25 });
        let small = RECT { left: 0, top: 0, right: 1280, bottom: 720 };
        assert_eq!(from_spot(s, &small, 15.0, 15.0), (320.0, 180.0));
        // At the side it moves in as it opens.
        let side = Spot { x: 0.99, y: 0.5 };
        assert_eq!(from_spot(side, &small, 120.0, 20.0).0, 1160.0);
    }

    #[test]
    fn saved_place_is_checked() {
        assert_eq!(parse("0.5 0.25\n"), Some(Spot { x: 0.5, y: 0.25 }));
        for bad in ["", "0.5", "2 0.5", "x y", "NaN 0.5", "0.1 0.2 0.3"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
