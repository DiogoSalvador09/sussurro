//! vulkan-1.dll is delay-loaded (see build.rs): it comes with the graphics
//! driver and some PCs don't have it. [`available`] says whether it is there,
//! so nothing asks for a GPU on a PC without it.
//!
//! whisper.cpp still looks for Vulkan devices whenever it starts any backend,
//! the CPU one included. Without the DLL, Windows' delay-load helper would
//! stop the program at that point; the failure hook below answers instead
//! with stand-in functions that report "no Vulkan", so whisper.cpp carries on
//! with the CPU.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};

const VULKAN_DLL: &str = "vulkan-1.dll";

/// True when vulkan-1.dll can be loaded on this PC. Checked once.
pub fn available() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let name: Vec<u16> = VULKAN_DLL.encode_utf16().chain(Some(0)).collect();
        // Kept loaded: whisper.cpp uses it from here on.
        !unsafe { LoadLibraryW(name.as_ptr()) }.is_null()
    })
}

// ------------------------------------------------------- delay-load hook --

/// `DelayLoadProc` from delayimp.h.
#[repr(C)]
#[allow(dead_code)]
pub struct DelayLoadProc {
    import_by_name: i32,
    /// `LPCSTR szProcName` when `import_by_name`, otherwise the ordinal.
    name_or_ordinal: usize,
}

/// `DelayLoadInfo` from delayimp.h (the helper fills it; only some fields are read here).
#[repr(C)]
#[allow(dead_code)]
pub struct DelayLoadInfo {
    cb: u32,
    pidd: *const c_void,
    ppfn: *mut *const c_void,
    dll: *const c_char,
    proc_: DelayLoadProc,
    hmod_cur: *mut c_void,
    pfn_cur: *const c_void,
    last_error: u32,
}

const DLI_FAIL_LOAD_LIB: u32 = 3;
const DLI_FAIL_GET_PROC: u32 = 4;

/// VK_ERROR_INITIALIZATION_FAILED
const VK_INIT_FAILED: i32 = -3;

type Hook = unsafe extern "system" fn(u32, *const DelayLoadInfo) -> *const c_void;

/// Read by the delay-load helper (delayimp.lib) when vulkan-1.dll or one of
/// its functions can't be found.
#[unsafe(no_mangle)]
#[used]
#[allow(non_upper_case_globals)]
pub static __pfnDliFailureHook2: Hook = delay_failure;

unsafe extern "system" fn delay_failure(notify: u32, info: *const DelayLoadInfo) -> *const c_void {
    if info.is_null() {
        return std::ptr::null();
    }
    let info = unsafe { &*info };
    if info.dll.is_null() || !unsafe { CStr::from_ptr(info.dll) }.to_bytes().eq_ignore_ascii_case(VULKAN_DLL.as_bytes()) {
        return std::ptr::null();
    }
    match notify {
        // Hand back a module that is surely loaded (this exe). It has none of
        // Vulkan's functions, so each lookup lands in DLI_FAIL_GET_PROC below.
        DLI_FAIL_LOAD_LIB => (unsafe { GetModuleHandleW(std::ptr::null()) }) as *const c_void,
        DLI_FAIL_GET_PROC => {
            let name = if info.proc_.import_by_name != 0 && info.proc_.name_or_ordinal != 0 {
                unsafe { CStr::from_ptr(info.proc_.name_or_ordinal as *const c_char) }.to_bytes()
            } else {
                b""
            };
            stand_in(name)
        }
        _ => std::ptr::null(),
    }
}

/// A function that behaves like a Vulkan loader with no driver behind it.
fn stand_in(name: &[u8]) -> *const c_void {
    if name.ends_with(b"ProcAddr") {
        // vkGetInstanceProcAddr / vkGetDeviceProcAddr
        no_vk_get_proc_addr as *const c_void
    } else {
        // Every other entry point returns VkResult (or nothing): fail them all.
        no_vk_call as *const c_void
    }
}

unsafe extern "system" fn no_vk_get_proc_addr(_instance: *const c_void, name: *const c_char) -> *const c_void {
    if name.is_null() {
        return std::ptr::null();
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    // The first call whisper.cpp makes; failing it makes it give up on Vulkan.
    // Anything else is reported missing, which the Vulkan headers expect.
    if name == b"vkEnumerateInstanceVersion" || name == b"vkCreateInstance" {
        no_vk_call as *const c_void
    } else {
        std::ptr::null()
    }
}

unsafe extern "system" fn no_vk_call() -> i32 {
    VK_INIT_FAILED
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(dll: &CStr, proc_name: Option<&CStr>) -> DelayLoadInfo {
        DelayLoadInfo {
            cb: std::mem::size_of::<DelayLoadInfo>() as u32,
            pidd: std::ptr::null(),
            ppfn: std::ptr::null_mut(),
            dll: dll.as_ptr(),
            proc_: DelayLoadProc {
                import_by_name: proc_name.is_some() as i32,
                name_or_ordinal: proc_name.map(|p| p.as_ptr() as usize).unwrap_or(7),
            },
            hmod_cur: std::ptr::null_mut(),
            pfn_cur: std::ptr::null(),
            last_error: 126,
        }
    }

    #[test]
    fn layout_matches_delayimp_h() {
        // x64: DWORD + 3 pointers + DelayLoadProc (16) + 2 pointers + DWORD, padded.
        assert_eq!(std::mem::size_of::<DelayLoadProc>(), 16);
        assert_eq!(std::mem::size_of::<DelayLoadInfo>(), 72);
    }

    #[test]
    fn failure_hook_reports_no_vulkan() {
        unsafe {
            // Other DLLs are left to the default behaviour.
            assert!(delay_failure(DLI_FAIL_LOAD_LIB, &info(c"other.dll", None)).is_null());
            // A missing vulkan-1.dll is replaced by a loaded module.
            assert!(!delay_failure(DLI_FAIL_LOAD_LIB, &info(c"VULKAN-1.dll", None)).is_null());

            let gipa = delay_failure(DLI_FAIL_GET_PROC, &info(c"vulkan-1.dll", Some(c"vkGetInstanceProcAddr")));
            assert!(!gipa.is_null());
            let gipa: unsafe extern "system" fn(*const c_void, *const c_char) -> *const c_void = std::mem::transmute(gipa);
            let version = gipa(std::ptr::null(), c"vkEnumerateInstanceVersion".as_ptr());
            assert!(!version.is_null());
            let version: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(version);
            let mut v = 0u32;
            assert_eq!(version(&mut v), VK_INIT_FAILED);
            assert!(gipa(std::ptr::null(), c"vkCreateDevice".as_ptr()).is_null());

            let other = delay_failure(DLI_FAIL_GET_PROC, &info(c"vulkan-1.dll", Some(c"vkCreateInstance")));
            let other: unsafe extern "system" fn() -> i32 = std::mem::transmute(other);
            assert_eq!(other(), VK_INIT_FAILED);
        }
    }

    /// A PC without Vulkan: put a vulkan-1.dll that refuses to load next to the
    /// test exe (the loader looks there first), then run
    /// `cargo test --release -- --ignored cpu_without_vulkan`.
    /// Loads the real model on the CPU, as the engine would.
    #[test]
    #[ignore]
    fn cpu_without_vulkan() {
        assert!(!available(), "vulkan-1.dll loaded; this test needs it missing");
        assert!(crate::stt::gpu_names().is_empty());
        assert!(crate::stt::Engine::load(&crate::config::model_path(), crate::stt::Backend::Gpu).is_err());
        let e = crate::stt::Engine::load(&crate::config::model_path(), crate::stt::Backend::Cpu).unwrap();
        assert_eq!(e.backend, crate::stt::Backend::Cpu);
        let t = e.transcribe(&vec![0.0; 16_000], crate::config::Language::English).unwrap();
        assert!(t.text.len() < 100);
    }
}
