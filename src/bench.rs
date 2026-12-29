//! `sussurro bench <wav> [--lang auto|en|pt]`: transcribes a file and prints
//! the text and how long it took.

use crate::config::Language;
use crate::stt::Engine;
use std::time::Duration;

fn ms(d: Duration) -> String {
    let m = d.as_secs_f64() * 1000.0;
    if m >= 10_000.0 { format!("{:.1} s", m / 1000.0) } else { format!("{m:.0} ms") }
}

pub fn run(args: &[String]) -> i32 {
    let mut wav = None;
    let mut lang = Language::Auto;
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
            a => wav = Some(std::path::PathBuf::from(a)),
        }
        i += 1;
    }
    let Some(wav) = wav else {
        eprintln!("usage: sussurro bench <file.wav> [--lang auto|en|pt]");
        return 2;
    };
    match bench(&wav, lang) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

fn bench(wav: &std::path::Path, lang: Language) -> Result<(), String> {
    let (pcm, secs) = crate::audio::read_wav_16k(wav)?;
    println!("audio   {} ({secs:.1} s)", wav.display());
    if !crate::tiny::ready() {
        println!("model   not found, downloading it once (38 MB)...");
        crate::model::download(|_, _| {})?;
    }
    let engine = Engine::load()?;
    println!("load    {}", ms(engine.load_time));
    let first = engine.transcribe(&pcm, lang, None)?;
    let t = engine.transcribe(&pcm, lang, None)?;
    println!("first   {}", ms(first.elapsed));
    println!("warm    {}  ({:.0}x real time)", ms(t.elapsed), secs as f64 / t.elapsed.as_secs_f64().max(1e-6));
    println!("lang    {}  (pt share {})", t.language, t.pt_share.map(|s| format!("{s:.3}")).unwrap_or("-".into()));
    // What the model wrote on its own, then what Sussurro makes of it.
    let (raw, ..) = crate::tiny::Tiny::load()?.write(&pcm, lang, None)?;
    println!("model   {raw}");
    println!("text    {}", t.text);
    let asked = crate::stt::sounds_asked(&pcm);
    println!("final   {}", crate::app::finish_text(&t.text, t.language, asked, &crate::words::Words::load()).0);
    Ok(())
}
