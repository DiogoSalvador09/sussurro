//! `--self-test <file.json>`: drives the real pieces with scripted input
//! (keys, a synthetic microphone signal) and records whether each step works.
//! It never sends keystrokes to other apps and never opens the microphone.

use crate::audio::{self, Sink};
use crate::hotkey::{self, Action, Chord};
use crate::render::{self, BARS, PillFrame, PillState};
use crate::{paste, stt, text};
use std::sync::atomic::AtomicU32;
use windows_sys::Win32::Foundation::HINSTANCE;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DestroyWindow, GetForegroundWindow};

struct Step {
    step: &'static str,
    passed: bool,
    detail: String,
}

fn esc(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\\' => "\\\\".chars().collect(),
            '\n' => "\\n".chars().collect(),
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .collect()
}

/// Hold the chord, "speak" (a synthetic 48 kHz stereo signal), release.
fn step_move() -> Step {
    let mut chord = Chord::default();
    let mut log = Vec::new();
    let a = chord.key(hotkey::VK_LCONTROL, true).action.0;
    let b = chord.key(hotkey::VK_LWIN, true).action.0;
    let started = a == Action::None && b == Action::Start && chord.is_active();
    log.push(format!("Left Ctrl+Win -> {b:?}"));

    let sink = Sink::new();
    let level = sink.level_handle();
    let rate = 48_000u32;
    let mut peak_level = 0.0f32;
    let secs = 1.2f32;
    let frames = (rate as f32 * secs) as usize;
    let mut chunk = Vec::with_capacity(960);
    for n in 0..frames {
        let t = n as f32 / rate as f32;
        let env = (t * 3.0).sin().abs();
        let v = 0.25 * env * ((t * 220.0 * std::f32::consts::TAU).sin() + 0.4 * (t * 660.0 * std::f32::consts::TAU).sin());
        chunk.push(v);
        chunk.push(v);
        if chunk.len() == 960 {
            sink.push_interleaved(&chunk, 2);
            peak_level = peak_level.max(audio::level_of(&level));
            chunk.clear();
        }
    }
    let v = chord.key(hotkey::VK_LWIN, false);
    let stopped = v.action.0 == Action::Stop && !chord.is_active();
    let masked = v.mask_win_up.is_some();
    log.push(format!("release -> {:?}, Start menu masked: {masked}", v.action.0));
    let raw = sink.take();
    let pcm = audio::resample(&raw, rate, audio::WHISPER_RATE);
    let expect = (secs * audio::WHISPER_RATE as f32) as usize;
    let size_ok = pcm.len().abs_diff(expect) <= 2;
    let speech = stt::has_speech(&pcm);
    chord.key(hotkey::VK_LCONTROL, false);

    // A Windows shortcut (Ctrl+Win+D) must cancel instead of transcribing.
    let mut c2 = Chord::default();
    c2.key(hotkey::VK_LCONTROL, true);
    c2.key(hotkey::VK_LWIN, true);
    let cancel_ok = c2.key(0x44, true).action.0 == Action::Cancel;

    let mic = audio::default_input_summary().unwrap_or_else(|| "no default microphone".into());
    Step {
        step: "move",
        passed: started && stopped && masked && size_ok && speech && peak_level > 0.3 && cancel_ok,
        detail: format!(
            "{}; captured {:.2} s at 48 kHz stereo -> {} samples at 16 kHz (expected {expect}); peak level {:.2}; Ctrl+Win+D cancels: {cancel_ok}; default mic: {mic}",
            log.join("; "),
            raw.len() as f32 / rate as f32,
            pcm.len(),
            peak_level
        ),
    }
}

/// The text that would be inserted: tidy-up, pt-PT spelling, clipboard round trip.
fn step_act(instance: HINSTANCE) -> Step {
    let raw = " [BLANK_AUDIO] Estou fazendo o registro do usuário de fato. ";
    let pt = text::to_pt_pt(&text::tidy(raw));
    let pt_ok = pt == "Estou a fazer o registo do utilizador de facto.";

    let owner = crate::app::main_hwnd_for_tests(instance);
    let before = paste::save(owner);
    let probe = "Sussurro self-test: olá, ação, ténis";
    let mut clip_detail = String::from("clipboard busy, skipped");
    let mut clip_ok = true;
    if let Some(saved) = before {
        let before_text = saved.text();
        let seq = paste::set_text(owner, probe);
        let read = paste::save(owner).and_then(|s| s.text());
        let set_ok = seq.is_some() && read.as_deref() == Some(probe);
        let restored = paste::restore(owner, &saved, seq);
        let after_text = paste::save(owner).and_then(|s| s.text());
        let restore_ok = restored && after_text == before_text;
        clip_ok = set_ok && restore_ok;
        clip_detail = format!(
            "clipboard: put text {} and restored the previous {} format(s) {}",
            if set_ok { "ok" } else { "FAILED" },
            saved.len(),
            if restore_ok { "ok" } else { "FAILED" }
        );
    }
    unsafe { DestroyWindow(owner) };

    let model = if crate::config::Settings::load().model.ready() { "model on disk" } else { "model not downloaded yet (fetched on first run)" };
    Step {
        step: "act",
        passed: pt_ok && clip_ok,
        detail: format!("pt-PT text: \"{pt}\" ({}); {clip_detail}; {model}", if pt_ok { "ok" } else { "WRONG" }),
    }
}

/// The pill (bars + "Listening") and the tray icon are drawn, without taking focus.
fn step_hud(instance: HINSTANCE) -> Step {
    let bars = [0.5f32; BARS];
    let pill = render::draw_pill(&PillFrame { state: &PillState::Listening, scale: 1.0, t: 0.3, bars: &bars });
    let label = render::text_mask("Listening", 13, 400);
    let label_px = label.cov.iter().filter(|&&c| c > 0.5).count();
    let filled = pill.opaque_pixels();
    let pill_ok = filled as f32 > pill.w as f32 * pill.h as f32 * 0.6 && label_px > 20;

    let icon = crate::app::make_icon(false);
    let icon_ok = !icon.is_null();
    if icon_ok {
        unsafe { DestroyIcon(icon) };
    }

    let fg_before = unsafe { GetForegroundWindow() };
    let mut win = crate::app::Pill::create(instance, false);
    let level = AtomicU32::new(0.6f32.to_bits());
    win.show(PillState::Listening);
    for _ in 0..10 {
        win.frame(Some(&level));
        crate::app::pump();
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    let fg_after = unsafe { GetForegroundWindow() };
    let no_focus = fg_after != win.hwnd && (fg_before == fg_after || fg_before.is_null());
    unsafe { DestroyWindow(win.hwnd) };

    Step {
        step: "hud",
        passed: pill_ok && icon_ok && no_focus,
        detail: format!(
            "pill {}x{} px with {BARS} level bars and the label \"Listening\" ({label_px} text px); tray icon {}; pill window kept focus away: {no_focus}",
            pill.w,
            pill.h,
            if icon_ok { "created" } else { "FAILED" }
        ),
    }
}

pub fn run(out: &std::path::Path) -> i32 {
    crate::app::set_dpi_awareness();
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) } as HINSTANCE;
    let steps = [step_move(), step_act(instance), step_hud(instance)];
    let body = steps
        .iter()
        .map(|s| format!("    {{\"step\": \"{}\", \"passed\": {}, \"detail\": \"{}\"}}", s.step, s.passed, esc(&s.detail)))
        .collect::<Vec<_>>()
        .join(",\n");
    let json = format!("{{\n  \"version\": 1,\n  \"steps\": [\n{body}\n  ]\n}}\n");
    if let Some(dir) = out.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    match std::fs::write(out, json) {
        Ok(_) => {
            if steps.iter().all(|s| s.passed) { 0 } else { 1 }
        }
        Err(_) => 2,
    }
}
