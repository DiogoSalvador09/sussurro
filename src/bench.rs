//! `sussurro bench <wav> [--lang auto|en|pt]`: transcribes a file on the GPU and
//! on the CPU and prints the text and how long each took.

use crate::audio;
use crate::config::{self, Language};
use crate::stt::{self, Backend, Engine};
use std::io::Write;
use std::time::Duration;

fn ms(d: Duration) -> String {
    let m = d.as_secs_f64() * 1000.0;
    if m >= 10_000.0 { format!("{:.1} s", m / 1000.0) } else { format!("{m:.0} ms") }
}

pub fn run(args: &[String]) -> i32 {
    let mut wav = None;
    let mut lang = Language::Auto;
    let mut gpu_only = false;
    let mut cpu_only = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lang" => {
                i += 1;
                lang = match args.get(i).map(String::as_str) {
                    Some("en") => Language::English,
                    Some("pt") => Language::Portuguese,
                    _ => Language::Auto,
                };
            }
            "--gpu-only" => gpu_only = true,
            // Compare setups: --model f16|q8_0|q5_0, --full-ctx = the old 30 s window.
            "--model" => {
                i += 1;
                if let Some(m) = args.get(i) {
                    unsafe { std::env::set_var("SUSSURRO_MODEL", m) };
                }
            }
            "--full-ctx" => unsafe { std::env::set_var("SUSSURRO_FULLCTX", "1") },
            "--cpu-only" => cpu_only = true,
            a => wav = Some(std::path::PathBuf::from(a)),
        }
        i += 1;
    }
    let Some(wav) = wav else {
        eprintln!("usage: sussurro bench <file.wav> [--lang auto|en|pt] [--gpu-only]");
        return 2;
    };
    whisper_rs::install_logging_hooks();

    let (pcm, secs) = match audio::read_wav_16k(&wav) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    println!("audio   {} ({secs:.1} s)", wav.display());

    if !config::model_ready() {
        println!("model   not found, downloading {} once...", config::model_file());
        let r = crate::model::download(|done, total| {
            match total {
                Some(t) => print!("\r        {:.0}% of {:.2} GB   ", done as f64 * 100.0 / t as f64, t as f64 / 1e9),
                None => print!("\r        {:.2} GB   ", done as f64 / 1e9),
            }
            let _ = std::io::stdout().flush();
        });
        println!();
        if let Err(e) = r {
            eprintln!("error: {e}");
            return 1;
        }
    }
    println!("model   {}", config::model_path().display());
    println!("threads {}", stt::threads());
    println!("window  {} frames (0 = full 30 s)", stt::audio_ctx_for(pcm.len() + 4_800));
    println!("system  {}", whisper_rs::print_system_info().trim());
    println!();

    let mut warm = [None, None];
    for (slot, backend) in [Backend::Gpu, Backend::Cpu].into_iter().enumerate() {
        if (gpu_only && backend == Backend::Cpu) || (cpu_only && backend == Backend::Gpu) {
            continue;
        }
        let engine = match Engine::load(&config::model_path(), backend) {
            Ok(e) => e,
            Err(e) => {
                println!("{:<14} unavailable: {e}", backend.label());
                println!();
                continue;
            }
        };
        let name = match &engine.gpu_name {
            Some(g) => format!("{} on {g}", backend.label()),
            None => backend.label().to_string(),
        };
        println!("{name}");
        println!("  load      {}", ms(engine.load_time));
        // First run includes one-off GPU pipeline setup; the second is what dictation feels like.
        let cold = engine.transcribe(&pcm, lang);
        let hot = engine.transcribe(&pcm, lang);
        match (cold, hot) {
            (Ok(c), Ok(h)) => {
                let rtf = secs as f64 / h.elapsed.as_secs_f64().max(1e-6);
                println!("  first     {}", ms(c.elapsed));
                println!("  warm      {}  ({rtf:.1}x real time)", ms(h.elapsed));
                println!("  language  {}  (pt share {})", h.language, h.pt_share.map(|s| format!("{s:.3}")).unwrap_or("-".into()));
                println!("  text      {}", h.text);
                warm[slot] = Some(h.elapsed);
            }
            (Err(e), _) | (_, Err(e)) => println!("  failed: {e}"),
        }
        println!();
    }
    if let [Some(g), Some(c)] = warm {
        println!("GPU vs CPU (warm): {:.1}x faster", c.as_secs_f64() / g.as_secs_f64().max(1e-6));
    }
    0
}
