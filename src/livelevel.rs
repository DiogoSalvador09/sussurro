//! The engine's live microphone level, shared with the window through a tiny
//! named memory block, so the Home card's bars follow your voice from the first
//! moment without the window opening the microphone a second time.

use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, OpenFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, PAGE_READWRITE};

const NAME: &str = "Local\\SussurroLiveLevel";

struct View(*mut u32);
unsafe impl Send for View {}
unsafe impl Sync for View {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn writer() -> Option<&'static View> {
    static W: OnceLock<Option<View>> = OnceLock::new();
    W.get_or_init(|| unsafe {
        let name = wide(NAME);
        let h: HANDLE = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, 0, 4, name.as_ptr());
        if h.is_null() {
            return None;
        }
        let v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 4);
        (!v.Value.is_null()).then(|| View(v.Value as *mut u32))
    })
    .as_ref()
}

/// Engine: the current level (0..1); 0 when not recording.
pub fn publish(level: f32) {
    if let Some(v) = writer() {
        unsafe { std::ptr::write_volatile(v.0, level.clamp(0.0, 1.0).to_bits()) };
    }
}

/// Window: the engine's current level, or None if the engine isn't sharing one.
pub fn read() -> Option<f32> {
    static R: OnceLock<std::sync::Mutex<Option<View>>> = OnceLock::new();
    let cell = R.get_or_init(|| std::sync::Mutex::new(None));
    let mut g = cell.lock().ok()?;
    if g.is_none() {
        unsafe {
            let name = wide(NAME);
            let h = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
            if h.is_null() {
                return None;
            }
            let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 4);
            if v.Value.is_null() {
                return None;
            }
            *g = Some(View(v.Value as *mut u32));
        }
    }
    g.as_ref().map(|v| f32::from_bits(unsafe { std::ptr::read_volatile(v.0) }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn window_reads_what_the_engine_publishes() {
        super::publish(0.42);
        assert_eq!(super::read(), Some(0.42));
        super::publish(0.0);
        assert_eq!(super::read(), Some(0.0));
    }
}
