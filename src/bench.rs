//! `sussurro bench <wav> [--lang auto|en|pt]`: transcribes a file on the GPU and
//! on the CPU and prints the text and how long each took.
//!
//! `--stream` instead plays the file into Write while I talk at real speed
//! (100 ms slices, as if spoken) and compares the wait after you let go, and
//! the text, with writing it all at the end. `--tick` puts the start sound,
//! at full level, in front of the audio (as if the microphone heard it).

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
    let mut stream = false;
    let mut tiny = false;
    let mut tick = false;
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
            "--tiny" => tiny = true,
            "--stream" => stream = true,
            "--tick" => tick = true,
            a => wav = Some(std::path::PathBuf::from(a)),
        }
        i += 1;
    }
    let Some(wav) = wav else {
        eprintln!("usage: sussurro bench <file.wav> [--lang auto|en|pt] [--gpu-only]");
        return 2;
    };
    whisper_rs::install_logging_hooks();

    let (mut pcm, mut secs) = match audio::read_wav_16k(&wav) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    if tick {
        let (tick, rate) = crate::sounds::samples(crate::sounds::Sound::Start);
        let t = audio::resample(&tick, rate, 16_000);
        pcm.splice(0..0, t);
        secs = pcm.len() as f32 / 16_000.0;
    }
    println!("audio   {} ({secs:.1} s)", wav.display());

    if tiny {
        return run_tiny(&pcm, lang);
    }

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

    if stream {
        return run_stream(pcm, secs, lang, if cpu_only { Backend::Cpu } else { Backend::Gpu });
    }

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

/// `--tiny`: the same clip through TinyASR, downloading it if needed.
fn run_tiny(pcm: &[f32], lang: Language) -> i32 {
    let r = crate::model::download_tiny(|_, _| {}).and_then(|_| Engine::load_tiny()).and_then(|e| {
        println!("load    {}", ms(e.load_time));
        e.transcribe(pcm, lang)?;
        e.transcribe(pcm, lang)
    });
    match r {
        Ok(t) => {
            println!("warm    {}", ms(t.elapsed));
            println!("lang    {}  (pt share {})", t.language, t.pt_share.map(|s| format!("{s:.3}")).unwrap_or("-".into()));
            println!("text    {}", t.text);
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

enum Job {
    /// Whole clip at once (the old way): text and time taken.
    Whole(Vec<f32>, std::sync::mpsc::Sender<Result<(String, Duration), String>>),
    Piece(usize, Vec<f32>),
    Finish(Vec<f32>, Vec<usize>, std::sync::mpsc::Sender<Result<crate::stream::Done, String>>),
}

/// Words compared loosely: lower case, no punctuation.
fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// Word error rate of `b` against `a` (edits / words in `a`).
fn wer(a: &str, b: &str) -> f32 {
    let (a, b) = (words(a), words(b));
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (prev + usize::from(a[i - 1] != b[j - 1])).min(row[j] + 1).min(row[j - 1] + 1);
            prev = cur;
        }
    }
    row[b.len()] as f32 / a.len().max(1) as f32
}

#[cfg(test)]
mod tests {
    #[test]
    fn word_error_rate() {
        assert_eq!(super::wer("Hello, world.", "hello world"), 0.0);
        assert_eq!(super::wer("a b c d", "a x c"), 0.5);
    }
}

fn run_stream(pcm: Vec<f32>, secs: f32, lang: Language, backend: Backend) -> i32 {
    use std::sync::mpsc::channel;
    use std::time::Instant;
    let (tx, rx) = channel::<Job>();
    let (ready_tx, ready_rx) = channel::<Result<String, String>>();
    // The engine on a thread of its own, like the app's worker.
    let engine_thread = std::thread::spawn(move || {
        let engine = match Engine::load(&config::model_path(), backend) {
            Ok(e) => e,
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        engine.warm_up();
        let _ = ready_tx.send(Ok(engine.gpu_name.clone().unwrap_or_else(|| backend.label().to_string())));
        let mut streams = crate::stream::Streams::default();
        let mut write = |p: &[f32], l: Language, h: Option<&str>, before: &str| engine.transcribe_after(p, l, "", h, before);
        while let Ok(job) = rx.recv() {
            match job {
                Job::Whole(p, reply) => {
                    let t0 = Instant::now();
                    let r = write(&p, lang, None, "").map(|t| (t.text, t0.elapsed()));
                    let _ = reply.send(r);
                }
                Job::Piece(i, p) => streams.piece(1, i, &p, lang, || None, &mut write),
                Job::Finish(full, cuts, reply) => {
                    let _ = reply.send(streams.finish(1, &full, &cuts, lang, None, &mut write));
                }
            }
        }
    });
    match ready_rx.recv() {
        Ok(Ok(name)) => println!("engine  {} on {name}", backend.label()),
        other => {
            println!("engine  unavailable: {}", other.ok().and_then(Result::err).unwrap_or_default());
            let _ = engine_thread.join();
            return 1;
        }
    }

    // The old way: everything is written after you let go. First run warms up.
    let mut old = None;
    for _ in 0..2 {
        let (r_tx, r_rx) = channel();
        let _ = tx.send(Job::Whole(pcm.clone(), r_tx));
        old = r_rx.recv().ok().and_then(Result::ok);
    }
    let Some((old_text, old_time)) = old else {
        println!("whole clip failed");
        return 1;
    };

    // Write while I talk: the clip arrives in 100 ms slices at real speed.
    let mut chunker = crate::stream::Chunker::new(16_000);
    let start = Instant::now();
    let mut sent = 0;
    for (i, slice) in pcm.chunks(1_600).enumerate() {
        let due = start + Duration::from_millis(100 * (i as u64 + 1));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if let Some(piece) = chunker.feed(slice) {
            println!("  piece {sent} cut at {:.1} s ({:.1} s long)", *chunker.cuts_16k().last().unwrap() as f32 / 16_000.0, piece.len() as f32 / 16_000.0);
            let _ = tx.send(Job::Piece(sent, piece));
            sent += 1;
        }
    }
    let released = Instant::now();
    let (r_tx, r_rx) = channel();
    let _ = tx.send(Job::Finish(pcm.clone(), chunker.cuts_16k(), r_tx));
    let new = r_rx.recv().ok();
    let new_time = released.elapsed();
    drop(tx);
    let _ = engine_thread.join();
    let Some(Ok(done)) = new else {
        println!("stream failed: {:?}", new.map(|r| r.err()));
        return 1;
    };
    println!();
    println!("audio        {secs:.1} s, {} pieces + tail", sent);
    println!("old  wait    {}", ms(old_time));
    println!("new  wait    {}", ms(new_time));
    println!("language     {} (pt share {})", done.language, done.pt_share.map(|s| format!("{s:.3}")).unwrap_or("-".into()));
    println!("word diff    {:.1}% ({})", wer(&old_text, &done.text) * 100.0, if old_text == done.text { "identical" } else { "differs" });
    println!("old  text    {old_text}");
    println!("new  text    {}", done.text);
    0
}
