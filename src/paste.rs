//! Putting text into the focused app: clipboard + Ctrl+V with the previous
//! clipboard put back afterwards, or typing it out as a fallback.

use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

const CF_UNICODETEXT: u32 = 13;

/// Formats that are GDI handles rather than memory blocks; Windows rebuilds the
/// useful ones (e.g. CF_BITMAP from CF_DIB) on its own.
fn skip_format(f: u32) -> bool {
    matches!(f, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E) || (0x200..=0x3FF).contains(&f)
}

pub struct Saved {
    items: Vec<(u32, Vec<u8>)>,
}

impl Saved {
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn text(&self) -> Option<String> {
        let (_, b) = self.items.iter().find(|(f, _)| *f == CF_UNICODETEXT)?;
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        Some(String::from_utf16_lossy(&w[..end]))
    }
}

struct Open;
impl Open {
    fn new(owner: HWND) -> Option<Open> {
        for _ in 0..12 {
            if unsafe { OpenClipboard(owner) } != 0 {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn put(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if h.is_null() {
            return false;
        }
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(h);
        if SetClipboardData(format, h as HANDLE).is_null() {
            GlobalFree(h);
            return false;
        }
        true
    }
}

/// Keeps the current clipboard item out of Win+V history, cloud sync and clipboard managers.
fn mark_private() {
    let zero = 0u32.to_le_bytes();
    for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        let id = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        if id != 0 {
            put(id, &zero);
        }
    }
}

/// Copies every memory-backed format currently on the clipboard.
pub fn save(owner: HWND) -> Option<Saved> {
    let _o = Open::new(owner)?;
    let mut items = Vec::new();
    let mut f = 0u32;
    loop {
        f = unsafe { EnumClipboardFormats(f) };
        if f == 0 {
            break;
        }
        if skip_format(f) {
            continue;
        }
        unsafe {
            let h = GetClipboardData(f);
            if h.is_null() {
                continue;
            }
            let size = GlobalSize(h);
            if size == 0 {
                continue;
            }
            let p = GlobalLock(h) as *const u8;
            if p.is_null() {
                continue;
            }
            items.push((f, std::slice::from_raw_parts(p, size).to_vec()));
            GlobalUnlock(h);
        }
    }
    Some(Saved { items })
}

/// Puts text on the clipboard, kept out of Win+V history and cloud sync.
/// Returns the clipboard sequence number afterwards.
pub fn set_text(owner: HWND, text: &str) -> Option<u32> {
    let o = Open::new(owner)?;
    unsafe { EmptyClipboard() };
    let w = wide(text);
    let bytes: Vec<u8> = w.iter().flat_map(|c| c.to_le_bytes()).collect();
    let ok = put(CF_UNICODETEXT, &bytes);
    mark_private();
    drop(o);
    if ok { Some(unsafe { GetClipboardSequenceNumber() }) } else { None }
}

/// Puts the saved clipboard back, unless something else was copied meanwhile.
pub fn restore(owner: HWND, saved: &Saved, expect_seq: Option<u32>) -> bool {
    if let Some(seq) = expect_seq {
        if unsafe { GetClipboardSequenceNumber() } != seq {
            return false;
        }
    }
    let Some(_o) = Open::new(owner) else { return false };
    unsafe { EmptyClipboard() };
    let mut all = true;
    for (f, b) in &saved.items {
        all &= put(*f, b);
    }
    // It was in the history already; don't add it a second time.
    if !saved.items.is_empty() {
        mark_private();
    }
    all
}

fn key(vk: u16, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT {
        wVk: vk,
        wScan: scan,
        dwFlags: (if up { KEYEVENTF_KEYUP } else { 0 })
            | (if vk == VK_LWIN || vk == VK_RWIN { KEYEVENTF_EXTENDEDKEY } else { 0 }),
        time: 0,
        dwExtraInfo: 0,
    };
    i
}

fn send(inputs: &[INPUT]) -> bool {
    let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    n as usize == inputs.len()
}

/// One Backspace (takes back the full stop of the dictation before).
pub fn send_backspace() -> bool {
    send(&[key(VK_BACK, false), key(VK_BACK, true)])
}

pub fn send_ctrl_v() -> bool {
    send(&[key(VK_CONTROL, false), key(b'V' as u16, false), key(b'V' as u16, true), key(VK_CONTROL, true)])
}

/// Pastes into a box that strips the spaces around pasted text (a browser's
/// address bar): those spaces are typed, the clipboard holds the rest.
/// The one after goes in first, with the cursor put back before it, since
/// the paste itself may land later than a key sent after it.
pub fn send_ctrl_v_with_spaces(lead: bool, trail: bool) -> bool {
    if lead && !type_text(" ") {
        return false;
    }
    if trail {
        let mut left = [key(VK_LEFT, false), key(VK_LEFT, true)];
        for i in &mut left {
            unsafe { i.Anonymous.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY };
        }
        if !type_text(" ") || !send(&left) {
            return false;
        }
    }
    send_ctrl_v()
}

/// Types the text as Unicode key events (the fallback).
pub fn type_text(text: &str) -> bool {
    let mut inputs = Vec::new();
    for u in text.encode_utf16() {
        for up in [false, true] {
            let mut i: INPUT = unsafe { std::mem::zeroed() };
            i.r#type = INPUT_KEYBOARD;
            i.Anonymous.ki = KEYBDINPUT {
                wVk: 0,
                wScan: u,
                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            };
            inputs.push(i);
        }
    }
    // Small batches so slow apps keep up.
    inputs.chunks(64).all(|c| {
        let ok = send(c);
        std::thread::sleep(Duration::from_millis(2));
        ok
    })
}

/// Sends a masked Win-up: an unassigned key first, so Windows doesn't treat
/// the release as "open Start".
pub fn masked_win_up(win_vk: u32) {
    send(&[
        key(crate::hotkey::VK_MASK, false),
        key(crate::hotkey::VK_MASK, true),
        key(win_vk as u16, true),
    ]);
}

/// The clipboard's change counter: it moves whenever anyone copies.
pub fn clipboard_seq() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// True when the window's thread answers a no-op message within 100 ms, i.e.
/// it is pumping messages and has had its chance to handle our Ctrl+V.
pub fn responds(hwnd: HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL};
    if hwnd.is_null() {
        return true;
    }
    let mut out = 0usize;
    unsafe { SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, &mut out) != 0 }
}

pub fn keys_physically_down(vks: &[i32]) -> bool {
    vks.iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0)
}
