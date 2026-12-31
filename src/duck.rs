//! Mute other apps while you dictate (Settings › Sound and pill, on by default).
//!
//! When a dictation starts, every app that is audibly playing on the default
//! output device right then is muted (never turned down); when it ends, exactly
//! those apps are unmuted. Apps that were already muted, Sussurro itself (so the
//! start and stop taps still play) and apps that start playing later are left
//! alone. All audio work runs on one thread of its own, so the talk key never
//! waits for it.
//!
//! Crash safety: what we muted is written to muted.json before muting and
//! deleted after unmuting; the next engine start unmutes whatever it lists.

use crate::config;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::core::{Interface, PCWSTR, PWSTR};

/// A session counts as playing above this peak (0..1; about -66 dBFS).
const AUDIBLE: f32 = 0.0005;
/// The peak meter is read twice this far apart, so a gap between two notes
/// doesn't make a playing app look silent.
const SECOND_LOOK: Duration = Duration::from_millis(20);

// ------------------------------------------------------------ public API ----

/// Set by `start`, cleared by `end`: a mute that arrives after its dictation
/// already ended is skipped.
static ACTIVE: AtomicBool = AtomicBool::new(false);

enum Msg {
    Mute,
    /// Unmute, after waiting this long.
    Restore(Duration),
    Recover,
    Quit(SyncSender<()>),
}

fn sender() -> Option<Sender<Msg>> {
    static TX: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Msg>();
        let _ = std::thread::Builder::new().name("sussurro-duck".into()).spawn(move || {
            let _com = Com::init();
            let mut held: Option<Muted> = None;
            while let Ok(m) = rx.recv() {
                // A misbehaving audio driver must never take the engine down.
                let quit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match m {
                    Msg::Mute => {
                        if ACTIVE.load(Ordering::SeqCst) {
                            mute_playing(&mut held);
                        }
                        None
                    }
                    Msg::Restore(wait) => {
                        std::thread::sleep(wait);
                        restore(&mut held);
                        None
                    }
                    Msg::Recover => {
                        recover();
                        None
                    }
                    Msg::Quit(done) => {
                        restore(&mut held);
                        Some(done)
                    }
                }));
                match quit {
                    Ok(Some(done)) => {
                        let _ = done.send(());
                        break;
                    }
                    Ok(None) => {}
                    Err(_) => held = None,
                }
            }
        });
        Mutex::new(tx)
    });
    tx.lock().ok().map(|t| t.clone())
}

/// A dictation started: mute the apps playing now. Returns at once.
pub fn start() {
    ACTIVE.store(true, Ordering::SeqCst);
    if let Some(tx) = sender() {
        let _ = tx.send(Msg::Mute);
    }
}

/// The dictation ended (any way): unmute what `start` muted. Returns at once.
/// Safe to call when nothing was muted.
pub fn end() {
    end_after(Duration::ZERO);
}

/// Like `end`, once the microphone has listened this much longer.
pub fn end_after(wait: Duration) {
    let was = ACTIVE.swap(false, Ordering::SeqCst);
    if was {
        if let Some(tx) = sender() {
            let _ = tx.send(Msg::Restore(wait));
        }
    }
}

/// Engine start: unmute what a crashed engine left muted.
pub fn recover_on_startup() {
    if muted_file().exists() {
        if let Some(tx) = sender() {
            let _ = tx.send(Msg::Recover);
        }
    }
}

/// Engine quitting: unmute now and wait (briefly) until it's done.
pub fn quit() {
    ACTIVE.store(false, Ordering::SeqCst);
    let Some(tx) = sender() else { return };
    let (done_tx, done_rx) = sync_channel(1);
    if tx.send(Msg::Quit(done_tx)).is_ok() {
        let _ = done_rx.recv_timeout(Duration::from_millis(1500));
    }
}

// ------------------------------------------------------- recovery file ----

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub pid: u32,
    /// The session instance identifier (unique per session, includes the pid).
    pub instance: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// The output device the sessions were muted on.
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub sessions: Vec<Entry>,
}

fn muted_file() -> std::path::PathBuf {
    config::data_dir().join("muted.json")
}

fn write_record(r: &Record) -> bool {
    write_record_at(&muted_file(), r)
}

fn read_record() -> Option<Record> {
    read_record_at(&muted_file())
}

fn clear_record() {
    let _ = std::fs::remove_file(muted_file());
}

/// Writes the list (atomically); an empty list removes the file.
fn write_record_at(path: &std::path::Path, r: &Record) -> bool {
    if r.sessions.is_empty() {
        let _ = std::fs::remove_file(path);
        return true;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(s) = serde_json::to_string(r) else { return false };
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

fn read_record_at(path: &std::path::Path) -> Option<Record> {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok())
}

// ------------------------------------------------------ own processes ----

/// Sussurro's own processes (the engine and the window) are never muted.
pub fn is_ours(pid: u32, exe: Option<&str>, my_pid: u32, my_exe: Option<&str>) -> bool {
    if pid == my_pid {
        return true;
    }
    match (exe, my_exe) {
        (Some(a), Some(b)) => same_path(a, b),
        _ => false,
    }
}

fn same_path(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// Full path of a process's exe, when Windows lets us read it.
fn exe_of(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::*;
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn my_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().to_string())
}

// ------------------------------------------------------------- sessions ----

struct Com(bool);

impl Com {
    fn init() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Reads a string COM handed us and frees it.
unsafe fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

/// One audio session on a device.
struct Session {
    pid: u32,
    instance: String,
    system: bool,
    active: bool,
    muted: bool,
    vol: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
}

impl Session {
    fn peak(&self) -> f32 {
        self.meter.as_ref().and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0)
    }
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

/// The default output device and its id.
fn default_device(en: &IMMDeviceEnumerator) -> Option<(IMMDevice, String)> {
    unsafe {
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let id = dev.GetId().map(|p| take_pwstr(p)).unwrap_or_default();
        Some((dev, id))
    }
}

fn device_by_id(en: &IMMDeviceEnumerator, id: &str) -> Option<IMMDevice> {
    if id.is_empty() {
        return None;
    }
    let w: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    unsafe { en.GetDevice(PCWSTR(w.as_ptr())).ok() }
}

fn sessions(dev: &IMMDevice) -> Vec<Session> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
        let Ok(list) = mgr.GetSessionEnumerator() else { return out };
        let n = list.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(c) = list.GetSession(i) else { continue };
            let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
            let Ok(vol) = c.cast::<ISimpleAudioVolume>() else { continue };
            let pid = c2.GetProcessId().unwrap_or(0);
            let instance = c2.GetSessionInstanceIdentifier().map(|p| take_pwstr(p)).unwrap_or_default();
            // S_OK (0) means it is the system sounds session.
            let system = c2.IsSystemSoundsSession().0 == 0;
            let active = c.GetState().map(|s| s == AudioSessionStateActive).unwrap_or(false);
            let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let meter = c.cast::<IAudioMeterInformation>().ok();
            out.push(Session { pid, instance, system, active, muted, vol, meter });
        }
    }
    out
}

/// What one dictation muted: the session objects (kept alive so a device
/// change can't lose them) plus pid and instance id as a fallback.
struct Muted {
    device: String,
    held: Vec<(ISimpleAudioVolume, Entry)>,
}

/// Candidates for muting: other apps' sessions that aren't muted yet.
fn candidates(all: Vec<Session>) -> Vec<Session> {
    let me = std::process::id();
    let my = my_exe();
    let mut exes: std::collections::HashMap<u32, Option<String>> = std::collections::HashMap::new();
    all.into_iter()
        .filter(|s| !s.system && !s.muted && !s.instance.is_empty())
        .filter(|s| {
            let exe = exes.entry(s.pid).or_insert_with(|| exe_of(s.pid)).clone();
            !is_ours(s.pid, exe.as_deref(), me, my.as_deref())
        })
        .collect()
}

fn mute_playing(held: &mut Option<Muted>) {
    let Some(en) = enumerator() else { return };
    let Some((dev, id)) = default_device(&en) else { return };
    let cands = candidates(sessions(&dev));
    let first: Vec<f32> = cands.iter().map(Session::peak).collect();
    std::thread::sleep(SECOND_LOOK);
    if !ACTIVE.load(Ordering::SeqCst) {
        return; // already over
    }
    let playing: Vec<Session> = cands
        .into_iter()
        .zip(first)
        .filter(|(s, p)| s.active && p.max(s.peak()) > AUDIBLE)
        .map(|(s, _)| s)
        .collect();
    mute_these(held, id, playing);
}

/// Mutes `list` (on device `id`), adding them to what this dictation holds.
fn mute_these(held: &mut Option<Muted>, id: String, list: Vec<Session>) {
    if list.is_empty() {
        return;
    }
    let m = held.get_or_insert_with(|| Muted { device: id.clone(), held: Vec::new() });
    if m.device != id {
        return; // the device changed between two mutes of one dictation: keep it simple
    }
    let list: Vec<Session> = list.into_iter().filter(|s| !m.held.iter().any(|(_, e)| e.instance == s.instance)).collect();
    // Written down first, so a crash between here and the unmute is undone next start.
    let mut planned = record_of(m);
    planned.sessions.extend(list.iter().map(|s| Entry { pid: s.pid, instance: s.instance.clone() }));
    write_record(&planned);
    for s in list {
        if unsafe { s.vol.SetMute(true, std::ptr::null()) }.is_ok() {
            m.held.push((s.vol, Entry { pid: s.pid, instance: s.instance }));
        }
    }
    write_record(&record_of(m));
}

fn record_of(m: &Muted) -> Record {
    Record { device: m.device.clone(), sessions: m.held.iter().map(|(_, e)| e.clone()).collect() }
}

/// Unmutes exactly what we muted.
fn restore(held: &mut Option<Muted>) {
    let Some(m) = held.take() else { return };
    let mut missed: Vec<Entry> = Vec::new();
    for (vol, e) in m.held {
        let ok = unsafe {
            match vol.GetMute() {
                Ok(b) if !b.as_bool() => true, // already back on (you unmuted it)
                Ok(_) => vol.SetMute(false, std::ptr::null()).is_ok(),
                Err(_) => false,
            }
        };
        if !ok {
            missed.push(e);
        }
    }
    if !missed.is_empty() {
        unmute_listed(&Record { device: m.device, sessions: missed });
    }
    clear_record();
}

/// Finds the listed sessions again (by pid + instance id) and unmutes those
/// still muted. Returns how many were unmuted.
fn unmute_listed(r: &Record) -> usize {
    let Some(en) = enumerator() else { return 0 };
    let dev = device_by_id(&en, &r.device).or_else(|| default_device(&en).map(|d| d.0));
    let Some(dev) = dev else { return 0 };
    let mut n = 0;
    for s in sessions(&dev) {
        if s.muted && r.sessions.iter().any(|e| e.pid == s.pid && e.instance == s.instance) {
            if unsafe { s.vol.SetMute(false, std::ptr::null()) }.is_ok() {
                n += 1;
            }
        }
    }
    n
}

fn recover() {
    if let Some(r) = read_record() {
        unmute_listed(&r);
    }
    clear_record();
}

// ----------------------------------------------------------------- CLI ----

/// `--audio-sessions`: lists the output sessions on the default device.
/// Reads only; changes nothing.
pub fn print_sessions() -> i32 {
    let _com = Com::init();
    let Some(en) = enumerator() else {
        println!("could not open the audio device list");
        return 1;
    };
    let Some((dev, id)) = default_device(&en) else {
        println!("no default output device");
        return 1;
    };
    println!("default output device: {id}");
    let all = sessions(&dev);
    let me = std::process::id();
    let my = my_exe();
    for s in &all {
        let p1 = s.peak();
        std::thread::sleep(SECOND_LOOK);
        let peak = p1.max(s.peak());
        let exe = exe_of(s.pid);
        let name = exe.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|f| f.to_string_lossy().to_string());
        let name = if s.system { "(system sounds)".to_string() } else { name.unwrap_or_else(|| "?".into()) };
        let ours = is_ours(s.pid, exe.as_deref(), me, my.as_deref());
        let would = !s.system && !s.muted && !ours && s.active && peak > AUDIBLE;
        println!(
            "pid {:>6}  {:<28} peak {:.4}  {}{}{}{}",
            s.pid,
            name,
            peak,
            if s.active { "active" } else { "inactive" },
            if s.muted { "  muted" } else { "" },
            if ours { "  (Sussurro)" } else { "" },
            if would { "  <- would be muted" } else { "" },
        );
    }
    println!("{} session(s)", all.len());
    0
}

/// `--test-tone`: plays ~4 s of silence through the speakers' mixer (a real
/// audio session, but nothing is heard). Used by `--duck-test`.
pub fn test_tone() -> i32 {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
    let rate = 48_000u32;
    let n = rate * 4 * 2; // 4 s, mono, 16-bit
    let mut w = Vec::with_capacity(44 + n as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + n).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&n.to_le_bytes());
    w.resize(44 + n as usize, 0);
    let ok = unsafe { PlaySoundW(w.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_NODEFAULT) != 0 };
    if ok { 0 } else { 1 }
}

/// `--duck-test`: end-to-end mute and unmute on a silent session of our own
/// (a child `--test-tone` process); no other app is touched.
pub fn self_test() -> i32 {
    let _com = Com::init();
    let Ok(exe) = std::env::current_exe() else { return 1 };
    let Ok(mut child) = std::process::Command::new(exe).arg("--test-tone").spawn() else {
        println!("FAIL: could not start the test tone");
        return 1;
    };
    let pid = child.id();
    let result = (|| -> Result<(), String> {
        let en = enumerator().ok_or("no device list")?;
        let (dev, id) = default_device(&en).ok_or("no default output device")?;
        // Wait for its session to show up.
        let mut found = None;
        for _ in 0..40 {
            found = sessions(&dev).into_iter().find(|s| s.pid == pid);
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let s = found.ok_or("the test tone's session never appeared")?;
        println!("test session: pid {pid}, muted {}, active {}", s.muted, s.active);
        if s.muted {
            return Err("already muted".into());
        }
        let mut held = None;
        mute_these(&mut held, id, vec![s]);
        let rec = read_record().ok_or("muted.json was not written")?;
        println!("muted.json lists {} session(s)", rec.sessions.len());
        let now = sessions(&dev).into_iter().find(|s| s.pid == pid).ok_or("session gone")?;
        println!("after mute:    muted {}", now.muted);
        if !now.muted {
            return Err("mute did not take".into());
        }
        restore(&mut held);
        let now = sessions(&dev).into_iter().find(|s| s.pid == pid).ok_or("session gone")?;
        println!("after restore: muted {}", now.muted);
        if now.muted {
            return Err("restore did not take".into());
        }
        if muted_file().exists() {
            return Err("muted.json left behind".into());
        }
        // Crash path: mute, "crash" (drop what we hold), recover from the file.
        let s = sessions(&dev).into_iter().find(|s| s.pid == pid).ok_or("session gone")?;
        let mut held = None;
        mute_these(&mut held, s_device(&en), vec![s]);
        drop(held);
        recover();
        let now = sessions(&dev).into_iter().find(|s| s.pid == pid).ok_or("session gone")?;
        println!("after crash recovery: muted {}", now.muted);
        if now.muted || muted_file().exists() {
            return Err("crash recovery did not unmute".into());
        }
        Ok(())
    })();
    let _ = child.kill();
    let _ = child.wait();
    match result {
        Ok(()) => {
            println!("PASS");
            0
        }
        Err(e) => {
            println!("FAIL: {e}");
            1
        }
    }
}

fn s_device(en: &IMMDeviceEnumerator) -> String {
    default_device(en).map(|d| d.1).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_processes_are_never_muted() {
        let me = r"C:\Users\x\AppData\Local\Programs\Sussurro\sussurro.exe";
        assert!(is_ours(42, None, 42, Some(me)));
        // The window process: same exe, other pid (any case, long-path prefix).
        assert!(is_ours(7, Some(r"c:\users\x\appdata\local\programs\sussurro\SUSSURRO.EXE"), 42, Some(me)));
        assert!(is_ours(7, Some(r"\\?\C:\Users\x\AppData\Local\Programs\Sussurro\sussurro.exe"), 42, Some(me)));
        // Another app, or a copy of Sussurro somewhere else, is not ours.
        assert!(!is_ours(7, Some(r"C:\Program Files\Spotify\Spotify.exe"), 42, Some(me)));
        assert!(!is_ours(7, Some(r"C:\Downloads\sussurro.exe"), 42, Some(me)));
        // Unknown exe: only the pid decides.
        assert!(!is_ours(7, None, 42, Some(me)));
        assert!(!is_ours(7, Some(me), 42, None));
    }

    #[test]
    fn recovery_file_round_trip() {
        let dir = std::env::temp_dir().join(format!("sussurro-duck-test-{}", std::process::id()));
        let path = dir.join("muted.json");
        let r = Record {
            device: "{0.0.0.00000000}.{abc}".into(),
            sessions: vec![
                Entry { pid: 1234, instance: r"{0.0.0.00000000}.{abc}|\Device\HarddiskVolume3\Spotify.exe%b{00000000-0000-0000-0000-000000000000}|1%b1234".into() },
                Entry { pid: 99, instance: "x".into() },
            ],
        };
        assert!(write_record_at(&path, &r));
        assert!(path.exists());
        assert_eq!(read_record_at(&path), Some(r.clone()));
        // Nothing muted: no file left behind.
        assert!(write_record_at(&path, &Record { device: r.device.clone(), sessions: vec![] }));
        assert!(!path.exists());
        // A broken file reads as nothing (recovery then just deletes it).
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(read_record_at(&path), None);
        // Partial files still load.
        let partial: Record = serde_json::from_str(r#"{"sessions":[{"pid":5,"instance":"i"}]}"#).unwrap();
        assert_eq!(partial.sessions.len(), 1);
        assert!(partial.device.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
