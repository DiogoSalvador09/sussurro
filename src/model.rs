//! First-run download of the speech model into %LOCALAPPDATA%\sussurro\models.
//! The file is written to a `.part` file and only renamed once it is complete,
//! so a cut-off download is never mistaken for a model. A cut-off download is
//! resumed from where it stopped (HTTP Range), and a stalled one is retried.

use crate::config;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The whisper.cpp model repository at a fixed commit, so the file can't change
/// under us. Checked with a HEAD request: each file below answers 200 with the
/// listed size.
const REVISION: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

/// Exact sizes of the files at [`REVISION`].
const SIZES: &[(&str, u64)] = &[
    ("ggml-large-v3-turbo.bin", 1_624_555_275),
    ("ggml-large-v3-turbo-q8_0.bin", 874_188_075),
    ("ggml-large-v3-turbo-q5_0.bin", 574_041_195),
];

/// Tries per [`download`] call before giving up (the engine tries again later).
const ATTEMPTS: u32 = 5;
/// No data for this long counts as a stalled connection.
const STALL: Duration = Duration::from_secs(30);

fn pinned_url(file: &str) -> String {
    format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/{REVISION}/{file}")
}

fn expected_size(file: &str) -> Option<u64> {
    SIZES.iter().find(|(f, _)| *f == file).map(|(_, n)| *n)
}

/// Wait before try number `attempt` (0-based): 2, 4, 8, 16 s, capped at 30.
fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((2u64 << attempt.min(4)).min(30))
}

/// `Content-Range: bytes 100-199/1000` -> (100, 199, Some(1000)); "*" total -> None.
fn parse_content_range(v: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let total = if total.trim() == "*" { None } else { Some(total.trim().parse().ok()?) };
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?, total))
}

/// How to write the answer to a request for `bytes=<have>-`.
#[derive(Debug, PartialEq)]
struct Plan {
    /// Keep the first `start` bytes of the .part file and append after them.
    start: u64,
    /// Full size of the file, when the server said.
    total: Option<u64>,
}

/// Decides what to do with a 200/206 answer when `have` bytes are on disk.
fn plan(have: u64, status: u16, content_range: Option<&str>, content_length: Option<u64>) -> Result<Plan, String> {
    match status {
        206 => {
            let (first, last, total) = content_range
                .and_then(parse_content_range)
                .ok_or("the server sent part of the file without saying which part")?;
            if first != have || last < first {
                return Err(format!("the server resumed at byte {first}, not {have}"));
            }
            Ok(Plan { start: have, total })
        }
        // Range ignored: the whole file again, from the start.
        200 => Ok(Plan { start: 0, total: content_length }),
        s => Err(format!("unexpected HTTP {s}")),
    }
}

enum Failure {
    /// Worth trying again (network trouble).
    Retry(String),
    /// Trying again won't help (disk full, no permission, ...).
    Fatal(String),
}

fn agent() -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent("sussurro-model-fetch")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(STALL))
        .timeout_per_read(Some(STALL))
        .build()
        .into()
}

fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// One request: resumes `part` from its current length. Ok(total) when the
/// server has nothing more to send.
fn fetch_once(
    agent: &ureq::Agent,
    url: &str,
    part: &Path,
    want: Option<u64>,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<Option<u64>, Failure> {
    let mut have = file_len(part);
    if want.is_some_and(|w| have > w) {
        // Longer than the real file: start over.
        let _ = std::fs::remove_file(part);
        have = 0;
    }
    if have > 0 && want == Some(have) {
        return Ok(want);
    }
    let mut req = agent.get(url);
    if have > 0 {
        req = req.header("Range", &format!("bytes={have}-"));
    }
    let resp = match req.call() {
        Ok(r) => r,
        // Asked past the end: the .part file can't be resumed, so start over.
        Err(ureq::Error::StatusCode(416)) => {
            let _ = std::fs::remove_file(part);
            return Err(Failure::Retry("download had to start over".into()));
        }
        Err(ureq::Error::StatusCode(404)) => return Err(Failure::Fatal("model file not found (HTTP 404)".into())),
        Err(e) => return Err(Failure::Retry(format!("download failed: {e}"))),
    };
    let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
    let length = header("content-length").and_then(|v| v.parse::<u64>().ok());
    let p = plan(have, resp.status().as_u16(), header("content-range").as_deref(), length).map_err(Failure::Retry)?;
    let total = want.or(p.total);

    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(p.start == 0)
        .append(p.start > 0)
        .open(part)
        .map_err(|e| Failure::Fatal(format!("can't write model file: {e}")))?;
    let mut file = std::io::BufWriter::with_capacity(1 << 20, file);
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 18];
    let mut done = p.start;
    let mut last_report = done;
    progress(done, total);
    let result = loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(e) => break Err(Failure::Retry(format!("download interrupted: {e}"))),
        };
        if let Err(e) = file.write_all(&buf[..n]) {
            break Err(Failure::Fatal(format!("disk write failed: {e}")));
        }
        done += n as u64;
        if done - last_report >= 4 << 20 {
            last_report = done;
            progress(done, total);
        }
    };
    // Whatever arrived stays in the .part file for the next try.
    if let Err(e) = file.flush() {
        return Err(Failure::Fatal(format!("disk write failed: {e}")));
    }
    drop(file);
    result?;
    progress(done, total);
    Ok(total)
}

/// Downloads the model, resuming and retrying with backoff. Errors are worth
/// showing to the user; the caller decides when to try again.
pub fn download(mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf, String> {
    let dest = config::model_path();
    if config::model_ready() {
        return Ok(dest);
    }
    std::fs::create_dir_all(config::models_dir()).map_err(|e| format!("can't create models folder: {e}"))?;
    let part = dest.with_extension("bin.part");
    let file = config::model_file();
    let want = expected_size(file);
    let agent = agent();
    let mut url = pinned_url(file);

    let mut last_err = String::new();
    let mut finished = None;
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(backoff(attempt - 1));
        }
        match fetch_once(&agent, &url, &part, want, &mut progress) {
            Ok(total) => {
                let got = file_len(&part);
                match total {
                    // Stopped short without an error: resume on the next try.
                    Some(t) if got < t => last_err = format!("download incomplete ({got} of {t} bytes)"),
                    Some(t) if got > t => {
                        let _ = std::fs::remove_file(&part);
                        last_err = format!("download too long ({got} of {t} bytes)");
                    }
                    _ => {
                        finished = Some(got);
                        break;
                    }
                }
            }
            Err(Failure::Fatal(e)) if e.contains("HTTP 404") && url != config::model_url() => {
                // The pinned revision went away: fall back to the latest one.
                url = config::model_url();
                let _ = std::fs::remove_file(&part);
                last_err = e;
            }
            Err(Failure::Fatal(e)) => return Err(e),
            Err(Failure::Retry(e)) => last_err = e,
        }
    }
    let Some(done) = finished else { return Err(last_err) };

    // Final size check: exact when the file is known, otherwise "close enough".
    let ok = match want {
        Some(w) if url != config::model_url() => done == w,
        _ => done >= config::model_min_bytes(),
    };
    if !ok {
        let _ = std::fs::remove_file(&part);
        return Err(format!("downloaded file has the wrong size ({done} bytes)"));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("can't finish model file: {e}"))?;
    Ok(dest)
}

/// Downloads TinyASR's three small files, checks each against its SHA-256 and
/// unpacks it. Files already in place are kept.
pub fn download_tiny(mut progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let dir = crate::tiny::dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't create models folder: {e}"))?;
    let agent = agent();
    let all: u64 = crate::tiny::FILES.iter().map(|f| f.1).sum();
    let mut before = 0;
    for (name, size, sha, unpacked) in crate::tiny::FILES {
        let dest = dir.join(name);
        if file_len(&dest) != unpacked {
            let part = dir.join(format!("{name}.gz.part"));
            let url = format!("{}/{name}.gz", crate::tiny::URL);
            let mut last_err = String::new();
            let mut data = None;
            for attempt in 0..ATTEMPTS {
                if attempt > 0 {
                    std::thread::sleep(backoff(attempt - 1));
                }
                match fetch_once(&agent, &url, &part, Some(size), &mut |done, _| progress(before + done, Some(all))) {
                    Ok(_) if file_len(&part) < size => last_err = "download incomplete".into(),
                    Ok(_) => {
                        let gz = std::fs::read(&part).map_err(|e| format!("can't read model file: {e}"))?;
                        let _ = std::fs::remove_file(&part);
                        let got: String = Sha256::digest(&gz).iter().map(|b| format!("{b:02x}")).collect();
                        if got == sha {
                            data = Some(gz);
                            break;
                        }
                        last_err = "the downloaded model file is damaged".into();
                    }
                    Err(Failure::Fatal(e)) => return Err(e),
                    Err(Failure::Retry(e)) => last_err = e,
                }
            }
            let Some(gz) = data else { return Err(last_err) };
            let mut raw = Vec::with_capacity(unpacked as usize);
            flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut raw).map_err(|e| format!("can't unpack model file: {e}"))?;
            // Under its real name only once it's whole.
            let tmp = dir.join(format!("{name}.tmp"));
            std::fs::write(&tmp, &raw).map_err(|e| format!("can't write model file: {e}"))?;
            std::fs::rename(&tmp, &dest).map_err(|e| format!("can't finish model file: {e}"))?;
        }
        before += size;
    }
    if crate::tiny::ready() { Ok(()) } else { Err("the model files have the wrong size".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range() {
        assert_eq!(parse_content_range("bytes 100-199/1000"), Some((100, 199, Some(1000))));
        assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, 0, None)));
        assert_eq!(parse_content_range(" bytes 874188000-874188074/874188075 "), Some((874188000, 874188074, Some(874188075))));
        assert_eq!(parse_content_range("items 1-2/3"), None);
        assert_eq!(parse_content_range("bytes 5/10"), None);
    }

    #[test]
    fn resume_plan() {
        // Fresh download.
        assert_eq!(plan(0, 200, None, Some(1000)), Ok(Plan { start: 0, total: Some(1000) }));
        // Resumed where the .part file ends.
        assert_eq!(plan(400, 206, Some("bytes 400-999/1000"), Some(600)), Ok(Plan { start: 400, total: Some(1000) }));
        // Server ignored Range: overwrite from the start.
        assert_eq!(plan(400, 200, None, Some(1000)), Ok(Plan { start: 0, total: Some(1000) }));
        // Resumed at the wrong place, or no Content-Range: don't append.
        assert!(plan(400, 206, Some("bytes 0-999/1000"), None).is_err());
        assert!(plan(400, 206, None, None).is_err());
        assert!(plan(400, 302, None, None).is_err());
    }

    #[test]
    fn backoff_grows_and_caps() {
        let s: Vec<u64> = (0..6).map(|a| backoff(a).as_secs()).collect();
        assert_eq!(s, [2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn pinned_sizes_cover_every_model() {
        for f in ["ggml-large-v3-turbo.bin", "ggml-large-v3-turbo-q8_0.bin", "ggml-large-v3-turbo-q5_0.bin"] {
            assert!(expected_size(f).is_some(), "{f}");
        }
        assert_eq!(expected_size(config::model_file()).map(|n| n >= config::model_min_bytes()), Some(true));
        assert!(pinned_url("x.bin").contains(REVISION));
    }

    /// Network: the last 75 bytes of the pinned model through the same Range
    /// path. Run with `cargo test --release -- --ignored live_range`.
    #[test]
    #[ignore]
    fn live_range() {
        let file = "ggml-large-v3-turbo-q8_0.bin";
        let total = expected_size(file).unwrap();
        let part = std::env::temp_dir().join(format!("sussurro-range-{}.part", std::process::id()));
        // set_len makes the big placeholder without writing it.
        std::fs::File::create(&part).unwrap().set_len(total - 75).unwrap();
        let got = fetch_once(&agent(), &pinned_url(file), &part, Some(total), &mut |_, _| {});
        assert!(matches!(got, Ok(Some(t)) if t == total));
        assert_eq!(file_len(&part), total);
        let _ = std::fs::remove_file(&part);
    }
}
