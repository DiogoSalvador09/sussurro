//! Sussurro: private, fully local push-to-talk dictation for Windows.
//!
//!   sussurro                      start the tray engine (if needed) and open the window
//!   sussurro --tray               tray engine only (used when starting with Windows)
//!   sussurro --window             the window only
//!   sussurro bench <wav>          transcription + latency, GPU vs CPU
//!   sussurro --screenshot <png>   draw the pill and save a picture
//!   sussurro --self-test <json>   scripted check of the core loop
//!   sussurro --check-update       ask GitHub for a newer release and print the answer
//!   sussurro --uninstall [--purge] remove the installed app (and, with --purge, your data)

#![windows_subsystem = "windows"]

mod app;
mod audio;
mod bench;
mod carry;
mod config;
mod context;
mod duck;
mod fix;
mod learn;
mod history;
mod hotkey;
mod i18n;
mod insights;
mod insights_page;
mod install;
mod keycapture;
mod livelevel;
mod model;
mod paste;
mod pillpos;
mod render;
mod selftest;
mod sounds;
mod spell;
mod stream;
mod stt;
mod style;
mod style_page;
mod text;
mod traymenu;
mod ui;
mod uia;
mod update;
mod tiny;
mod vulkan;
mod words;

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};

/// GUI-subsystem exe: borrow the terminal it was started from so the CLI can print.
/// Returns true when a fresh console had to be opened (started by double-click).
fn console() -> bool {
    unsafe {
        // Output already redirected to a file or pipe: nothing to do.
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if !out.is_null() && out != INVALID_HANDLE_VALUE && GetFileType(out) != FILE_TYPE_UNKNOWN {
            return false;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            return false;
        }
        AllocConsole();
        true
    }
}

fn engine_running() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class: Vec<u16> = config::ENGINE_CLASS.encode_utf16().chain(Some(0)).collect();
    unsafe { !FindWindowW(class.as_ptr(), std::ptr::null()).is_null() }
}

fn main() {
    // After a self-update: wait for the previous version's window to close.
    update::wait_for_previous();
    // Remove the previous version an update left behind (every mode).
    update::cleanup_old();

    let args: Vec<String> = std::env::args().skip(1).collect();
    // A plain start or --tray from a downloaded exe installs it, then hands over.
    if matches!(args.first().map(String::as_str), None | Some("--tray")) {
        if let Some(code) = install::ensure_installed(&args) {
            std::process::exit(code);
        }
    }
    let code = match args.first().map(String::as_str) {
        Some("bench") => {
            let own = console();
            let c = bench::run(&args[1..]);
            if own {
                println!("\nPress Enter to close.");
                let _ = std::io::stdin().read_line(&mut String::new());
            }
            c
        }
        Some("--screenshot") => match args.get(1) {
            Some(p) => match app::screenshot(std::path::Path::new(p)) {
                Ok(()) => 0,
                Err(_) => 1,
            },
            None => 2,
        },
        // Hidden: the pill's states as numbered PNG frames, drawn off screen (README demo).
        Some("--pill-frames") => match args.get(1) {
            Some(dir) => match render::pill_frames(std::path::Path::new(dir)) {
                Ok(()) => 0,
                Err(_) => 1,
            },
            None => 2,
        },
        // Hidden: draws the tray menu into a PNG without showing anything.
        Some("--tray-menu-shot") => match args.get(1) {
            Some(p) => traymenu::shot(std::path::Path::new(p), &args[2..]),
            None => 2,
        },
        // Hidden: checks the text box read-back (learn from corrections) on a box of its own.
        Some("--uia-probe") => {
            console();
            uia::probe()
        }
        // Hidden: lists the apps' audio sessions on the default output device (reads only).
        Some("--audio-sessions") => {
            console();
            duck::print_sessions()
        }
        // Hidden: mutes and unmutes a silent session of its own (`--test-tone`).
        Some("--duck-test") => {
            console();
            duck::self_test()
        }
        Some("--test-tone") => duck::test_tone(),
        // Hidden: after 3 s, prints the text around the caret of the focused box.
        Some("--context-probe") => {
            console();
            context::probe()
        }
        // Hidden: checks the caret read on a hidden text box of its own.
        Some("--context-test") => {
            console();
            context::self_test()
        }
        Some("--self-test") => match args.get(1) {
            Some(p) => selftest::run(std::path::Path::new(p)),
            None => 2,
        },
        Some("--help") | Some("-h") | Some("help") => {
            console();
            println!("Sussurro: private, local push-to-talk dictation\n");
            println!("  sussurro                      run in the tray and open the window");
            println!("  sussurro --tray               run in the tray only");
            println!("  sussurro --window             open the window only");
            println!("  sussurro bench <file.wav>     transcribe a file on GPU and CPU, print latency");
            println!("        [--lang auto|en|pt]");
            println!("  sussurro --screenshot <png>   save a picture of the listening pill");
            println!("  sussurro --self-test <json>   run the scripted self-test");
            println!("  sussurro --check-update       ask GitHub whether a newer version exists");
            println!("  sussurro --uninstall          remove the app (keeps your data and the model)");
            println!("        [--purge]               also remove your data and the model");
            println!("\nVersion: {}", update::current());
            println!("Model: {}", config::model_path().display());
            0
        }
        Some("--check-update") => {
            console();
            println!("Sussurro {}: checking https://github.com/{} for updates", update::current(), update::REPO);
            let (result, detail) = update::check_detailed();
            match result {
                Ok(Some(a)) => {
                    println!("Update available: {} -> {}", update::current(), a.version);
                    println!("Page: {}", a.page_url);
                    if !a.notes.trim().is_empty() {
                        println!("\nRelease notes:\n{}", a.notes.trim());
                    }
                    0
                }
                Ok(None) => {
                    println!("Up to date: {detail}");
                    0
                }
                Err(e) => {
                    println!("Check failed: {e}");
                    1
                }
            }
        }
        Some("--uninstall") => {
            console();
            install::uninstall(args.iter().any(|a| a == "--purge"))
        }
        Some("--tray") => app::run(),
        Some("--window") => ui::run(),
        Some("--shots") => match args.get(1) {
            Some(d) => ui::shots(std::path::Path::new(d)),
            None => 2,
        },
        _ => {
            // Opened from the Start menu or by double-click: make sure the engine runs, show the window.
            if engine_running() {
                ui::run()
            } else {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--window").spawn();
                }
                app::run()
            }
        }
    };
    std::process::exit(code);
}
