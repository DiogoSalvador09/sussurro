//! Installing for a fresh user, uninstalling, and stopping running copies.
//!
//! Sussurro ships as a single exe. The first time you run it from wherever you
//! downloaded it, it copies itself to `%LOCALAPPDATA%\Programs\Sussurro\sussurro.exe`
//! (no admin needed), adds a Start menu shortcut, and restarts from there.
//! Development builds (under `target\release` or `target\debug`) and copies with
//! a `portable.txt` next to them are left where they are.

use crate::config;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE};

/// File name of the installed exe.
const EXE_NAME: &str = "sussurro.exe";
/// Records which version is installed, so an older download never overwrites a newer install.
const VERSION_FILE: &str = "version.txt";
/// Put this file next to the exe to run it from where it is, without installing.
const PORTABLE_MARKER: &str = "portable.txt";

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "Sussurro";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// ------------------------------------------------------------------ paths --

/// `%LOCALAPPDATA%\Programs\Sussurro`. None if Windows doesn't say where that is.
pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("Sussurro"))
}

pub fn installed_exe() -> Option<PathBuf> {
    install_dir().map(|d| d.join(EXE_NAME))
}

/// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Sussurro.lnk`
pub fn shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        PathBuf::from(d).join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Sussurro.lnk")
    })
}

/// A build made with cargo (it lives under `target\release` or `target\debug`).
pub fn is_dev_build(exe: &Path) -> bool {
    let p = exe.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    p.contains("\\target\\release\\") || p.contains("\\target\\debug\\")
}

/// Compares two paths the way Windows does (case-insensitive, either slash).
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        p.to_string_lossy().to_lowercase().replace('/', "\\").trim_start_matches("\\\\?\\").to_string()
    };
    norm(a) == norm(b)
}

// ------------------------------------------------------- install on start --

/// Called on a plain start and on `--tray`. Returns Some(exit code) when this
/// process handed over to the installed copy and should exit now; None to carry on.
pub fn ensure_installed(args: &[String]) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let target = installed_exe()?;

    if same_path(&exe, &target) {
        // Running the installed copy: keep the Start menu, autostart and version note right.
        after_start_installed(&exe);
        return None;
    }
    if is_dev_build(&exe) || exe.parent().map(|d| d.join(PORTABLE_MARKER).exists()).unwrap_or(false) {
        return None;
    }

    match install_copy(&exe, &target) {
        Ok(()) => {}
        // Couldn't install (disk full, blocked folder, ...): just run from here.
        Err(_) => return None,
    }
    // The shortcut before handing over, so it's in the Start menu right away.
    let _ = create_shortcut(&target);
    refresh_shell_icons(&target);
    match std::process::Command::new(&target).args(args).current_dir(target.parent()?).spawn() {
        Ok(_) => Some(0),
        Err(_) => None,
    }
}

/// Copies this exe to the install folder unless the same or a newer version is already there.
fn install_copy(exe: &Path, target: &Path) -> Result<(), String> {
    let dir = target.parent().ok_or("no install folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ours = crate::update::current();

    if target.exists() {
        let theirs = std::fs::read_to_string(dir.join(VERSION_FILE)).unwrap_or_default();
        let theirs = theirs.trim();
        if !theirs.is_empty() && crate::update::is_newer(theirs, ours) {
            // A newer version is installed: never downgrade it.
            return Ok(());
        }
        if theirs == ours && files_equal(exe, target) {
            return Ok(());
        }
        // Replace it. If that copy is running, stop it first, then move the
        // file aside (a running exe can be renamed but not overwritten).
        stop_copies_of(target, Duration::from_secs(10));
        let aside = dir.join(crate::update::OLD_EXE);
        let _ = std::fs::remove_file(&aside);
        let aside = if aside.exists() { dir.join(format!("sussurro.old.{}.exe", std::process::id())) } else { aside };
        std::fs::rename(target, &aside).map_err(|e| e.to_string())?;
        if let Err(e) = std::fs::copy(exe, target) {
            let _ = std::fs::rename(&aside, target);
            return Err(e.to_string());
        }
    } else {
        std::fs::copy(exe, target).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::write(dir.join(VERSION_FILE), ours);
    Ok(())
}

fn files_equal(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() == y.len() => {}
        _ => return false,
    }
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Upkeep when the installed copy starts (also right after an update).
fn after_start_installed(exe: &Path) {
    if let Some(dir) = exe.parent() {
        let note = dir.join(VERSION_FILE);
        if std::fs::read_to_string(&note).map(|v| v.trim() != crate::update::current()).unwrap_or(true) {
            let _ = std::fs::write(&note, crate::update::current());
        }
    }
    fix_run_value(exe);
    if shortcut_path().map(|p| !p.exists()).unwrap_or(false) {
        // PowerShell takes about a second to start: do it off the main thread.
        let exe = exe.to_path_buf();
        std::thread::spawn(move || {
            let _ = create_shortcut(&exe);
        });
    }
}

/// Makes the Start menu shortcut point at `exe`. Uses PowerShell's WScript.Shell
/// with no console window (windows-sys has no COM interface wrappers for IShellLinkW).
pub fn create_shortcut(exe: &Path) -> Result<(), String> {
    let r = create_shortcut_at(&shortcut_path().ok_or("no Start menu folder")?, exe);
    refresh_shell_icons(exe);
    r
}

/// Tells Explorer the exe and the Start menu shortcut changed. Its icon cache
/// is keyed on the path, which an update or reinstall keeps, so without this
/// the taskbar and Start keep showing the previous version's icon.
pub fn refresh_shell_icons(exe: &Path) {
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHCNF_PATHW, SHChangeNotify};
    let mut paths = vec![exe.to_path_buf()];
    paths.extend(shortcut_path());
    for p in paths {
        let w: Vec<u16> = p.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
        unsafe { SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, w.as_ptr() as *const _, std::ptr::null()) };
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
}

fn create_shortcut_at(lnk: &Path, exe: &Path) -> Result<(), String> {
    if let Some(d) = lnk.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // The paths reach PowerShell as environment variables, never inside the
    // script: PowerShell treats ' and the typographic quotes ’ ‘ ‚ ‛ alike as
    // string quotes, and a folder name may hold any of them.
    let dir = exe.parent().unwrap_or(exe);
    let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:SUSSURRO_LNK); \
         $s.TargetPath = $env:SUSSURRO_EXE; $s.WorkingDirectory = $env:SUSSURRO_DIR; \
         $s.IconLocation = $env:SUSSURRO_EXE + ',0'; \
         $s.Description = 'Private, local push-to-talk dictation'; $s.Save()";
    let status = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("SUSSURRO_LNK", lnk)
        .env("SUSSURRO_EXE", exe)
        .env("SUSSURRO_DIR", dir)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() && lnk.exists() { Ok(()) } else { Err("PowerShell couldn't create the shortcut".into()) }
}

// ------------------------------------------------------- start with Windows --

fn read_run_value() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    unsafe {
        let (key, val) = (wide(RUN_KEY), wide(RUN_VALUE));
        let mut size: u32 = 0;
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) != 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut size = (buf.len() * 2) as u32;
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut size) != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// If "Start with Windows" is on, make it start the installed exe (with `--tray`).
fn fix_run_value(exe: &Path) {
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegOpenKeyExW, RegSetValueExW};
    let Some(current) = read_run_value() else { return };
    let want = format!("\"{}\" --tray", exe.display());
    if current.eq_ignore_ascii_case(&want) {
        return;
    }
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key) != 0 {
            return;
        }
        let data = wide(&want);
        RegSetValueExW(key, wide(RUN_VALUE).as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32);
        RegCloseKey(key);
    }
}

// --------------------------------------------------- stopping running copies --

/// Full path of a process's exe, or None if it can't be read.
fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 { None } else { Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))) }
    }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// Waits until process `pid` has exited, at most `timeout`. True if it's gone.
pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true; // already gone
        }
        let r = WaitForSingleObject(h, timeout.as_millis().min(u32::MAX as u128) as u32);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

/// Top-level windows with this class and/or title, excluding this process.
fn find_windows(class: Option<&str>, title: Option<&str>) -> Vec<(HWND, u32)> {
    let class_w = class.map(wide);
    let title_w = title.map(wide);
    let me = std::process::id();
    let mut out = Vec::new();
    let mut after: HWND = std::ptr::null_mut();
    unsafe {
        loop {
            let h = FindWindowExW(
                std::ptr::null_mut(),
                after,
                class_w.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                title_w.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()),
            );
            if h.is_null() || out.len() > 64 {
                break;
            }
            let pid = window_pid(h);
            if pid != me {
                out.push((h, pid));
            }
            after = h;
        }
    }
    out
}

/// Asks windows to close (WM_CLOSE) and waits for their processes to exit.
fn close_and_wait(wins: Vec<(HWND, u32)>, timeout: Duration) -> usize {
    let mut pids: Vec<u32> = Vec::new();
    for (h, pid) in &wins {
        unsafe { PostMessageW(*h, WM_CLOSE, 0, 0) };
        if !pids.contains(pid) {
            pids.push(*pid);
        }
    }
    let deadline = Instant::now() + timeout;
    for pid in &pids {
        wait_for_pid(*pid, deadline.saturating_duration_since(Instant::now()));
    }
    pids.len()
}

/// The open Sussurro window(s). Matched by title AND by the process being a
/// sussurro exe, so an Explorer folder named "Sussurro" is never closed.
fn sussurro_windows() -> Vec<(HWND, u32)> {
    find_windows(None, Some(config::WINDOW_TITLE))
        .into_iter()
        .filter(|(_, pid)| {
            process_path(*pid)
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()))
                .map(|s| s.starts_with("sussurro"))
                .unwrap_or(false)
        })
        .collect()
}

/// The open Sussurro window, if any (never an Explorer folder named "Sussurro").
pub fn main_window() -> Option<HWND> {
    sussurro_windows().into_iter().map(|(h, _)| h).next()
}

/// Asks the tray engine to quit and waits (up to `timeout`) for it to exit.
/// WM_CLOSE goes to DefWindowProc, which calls DestroyWindow; the engine's
/// WM_DESTROY removes the tray icon and ends its message loop. Returns true if
/// an engine was running.
pub fn stop_engine(timeout: Duration) -> bool {
    close_and_wait(find_windows(Some(config::ENGINE_CLASS), None), timeout) > 0
}

/// Stops the engine and closes the window. Returns (engine was running, window was open).
pub fn stop_all(timeout: Duration) -> (bool, bool) {
    let window = close_and_wait(sussurro_windows(), timeout) > 0;
    let engine = stop_engine(timeout);
    (engine, window)
}

/// Stops the engine and window only if they run from `exe` (used before
/// replacing an installed copy, so a development build keeps running).
fn stop_copies_of(exe: &Path, timeout: Duration) {
    let from_exe = |(_, pid): &(HWND, u32)| process_path(*pid).map(|p| same_path(&p, exe)).unwrap_or(false);
    let mut wins: Vec<(HWND, u32)> = sussurro_windows().into_iter().filter(from_exe).collect();
    wins.extend(find_windows(Some(config::ENGINE_CLASS), None).into_iter().filter(from_exe));
    close_and_wait(wins, timeout);
}

// -------------------------------------------------------------- uninstall --

/// `sussurro --uninstall [--purge]`. Prints what it does.
pub fn uninstall(purge: bool) -> i32 {
    println!("Uninstalling Sussurro");

    let (engine, window) = stop_all(Duration::from_secs(10));
    println!("  {}", if engine { "stopped the tray engine" } else { "tray engine was not running" });
    if window {
        println!("  closed the window");
    }

    match shortcut_path() {
        Some(p) if p.exists() => match std::fs::remove_file(&p) {
            Ok(()) => println!("  removed the Start menu shortcut"),
            Err(e) => println!("  couldn't remove {}: {e}", p.display()),
        },
        _ => println!("  no Start menu shortcut"),
    }

    if read_run_value().is_some() {
        match config::set_autostart(false) {
            Ok(()) => println!("  turned off Start with Windows"),
            Err(e) => println!("  couldn't turn off Start with Windows: {e}"),
        }
    }

    // A running exe can't delete its own folder: let cmd do it once we've exited.
    let mut doomed: Vec<PathBuf> = Vec::new();
    match install_dir() {
        Some(d) if d.exists() => {
            println!("  removing {}", d.display());
            doomed.push(d);
        }
        _ => println!("  no install folder"),
    }
    let data = config::data_dir();
    if purge {
        let named_ok = data.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("sussurro")).unwrap_or(false);
        if !named_ok {
            println!("  not removing {} (unexpected folder name)", data.display());
        } else if data.exists() {
            println!("  removing your data and the speech model: {}", data.display());
            doomed.push(data);
        }
    } else if data.exists() {
        println!("  kept your settings, history and the speech model in {}", data.display());
        println!("  (run with --purge to remove those too)");
    }

    if !doomed.is_empty() {
        let mut cmd = String::from("/c ping 127.0.0.1 -n 3 > nul");
        for d in &doomed {
            cmd.push_str(&format!(" & rmdir /s /q \"{}\"", d.display()));
        }
        // Started from a folder that is about to vanish would block deleting it.
        let cwd = std::env::temp_dir();
        if let Err(e) = std::process::Command::new("cmd.exe").raw_arg(&cmd).current_dir(cwd).creation_flags(CREATE_NO_WINDOW).spawn() {
            println!("  couldn't schedule the removal: {e}");
            return 1;
        }
    }
    println!("Done. Sussurro has been removed.");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_build_detection() {
        assert!(is_dev_build(Path::new(r"C:\code\sussurro\app\target\release\sussurro.exe")));
        assert!(is_dev_build(Path::new(r"C:\code\x\TARGET\Debug\sussurro.exe")));
        assert!(is_dev_build(Path::new("C:/code/x/target/release/sussurro.exe")));
        assert!(!is_dev_build(Path::new(r"C:\Users\a\Downloads\sussurro-windows-x64.exe")));
        assert!(!is_dev_build(Path::new(r"C:\Users\a\AppData\Local\Programs\Sussurro\sussurro.exe")));
    }

    #[test]
    fn path_comparison_ignores_case_and_slashes() {
        assert!(same_path(Path::new(r"C:\Nope\Programs\Sussurro\sussurro.exe"), Path::new("c:/nope/programs/sussurro/SUSSURRO.EXE")));
        assert!(!same_path(Path::new(r"C:\Nope\a.exe"), Path::new(r"C:\Nope\b.exe")));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sussurro-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn install_copy_rules() {
        let d = scratch("install");
        let src = d.join("download.exe");
        let target = d.join("Programs").join("Sussurro").join("sussurro.exe");
        let note = target.with_file_name(VERSION_FILE);
        std::fs::write(&src, b"MZ new").unwrap();

        // Fresh install.
        install_copy(&src, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"MZ new");
        assert_eq!(std::fs::read_to_string(&note).unwrap(), crate::update::current());

        // Same version, different bytes: replaced, old file moved aside.
        std::fs::write(&target, b"MZ other").unwrap();
        install_copy(&src, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"MZ new");
        assert!(target.with_file_name(crate::update::OLD_EXE).exists());

        // A newer version installed: never downgraded.
        std::fs::write(&target, b"MZ future").unwrap();
        std::fs::write(&note, "99.0.0").unwrap();
        install_copy(&src, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"MZ future");

        // An older version installed: upgraded.
        std::fs::write(&note, "0.0.1").unwrap();
        install_copy(&src, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"MZ new");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn shortcut_via_powershell() {
        let d = scratch("lnk");
        // Every quote PowerShell knows, straight and typographic.
        let exe = d.join("it's Ana’s ‘one’ ‚x‛ here").join("sussurro.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"MZ").unwrap();
        let lnk = d.join("Sussurro.lnk");
        create_shortcut_at(&lnk, &exe).unwrap();
        // A .lnk file starts with its header size, 0x4C.
        assert_eq!(std::fs::read(&lnk).unwrap()[0], 0x4C);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn install_paths() {
        if let Some(p) = installed_exe() {
            assert!(p.ends_with(r"Programs\Sussurro\sussurro.exe"));
        }
        if let Some(p) = shortcut_path() {
            assert!(p.ends_with(r"Start Menu\Programs\Sussurro.lnk"));
        }
    }
}
