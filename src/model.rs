//! First-run download of the speech model into %LOCALAPPDATA%\sussurro\models.
//! The file is written to a `.part` file and only renamed once it is complete,
//! so a cut-off download is never mistaken for a model.

use crate::config;
use std::io::{Read, Write};
use std::path::PathBuf;

pub fn download(mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf, String> {
    let dest = config::model_path();
    if config::model_ready() {
        return Ok(dest);
    }
    std::fs::create_dir_all(config::models_dir()).map_err(|e| format!("can't create models folder: {e}"))?;
    let part = dest.with_extension("bin.part");

    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .user_agent("sussurro-model-fetch")
        .build()
        .into();

    let resp = agent
        .get(&config::model_url())
        .call()
        .map_err(|e| format!("download failed: {e}"))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let mut reader = resp.into_body().into_reader();
    let mut file = std::io::BufWriter::with_capacity(
        1 << 20,
        std::fs::File::create(&part).map_err(|e| format!("can't write model file: {e}"))?,
    );
    let mut buf = vec![0u8; 1 << 18];
    let mut done: u64 = 0;
    let mut last_report = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| format!("disk write failed: {e}"))?;
        done += n as u64;
        if done - last_report >= 4 << 20 {
            last_report = done;
            progress(done, total);
        }
    }
    file.flush().map_err(|e| format!("disk write failed: {e}"))?;
    drop(file);
    progress(done, total);

    if let Some(t) = total {
        if done != t {
            let _ = std::fs::remove_file(&part);
            return Err(format!("download incomplete ({done} of {t} bytes)"));
        }
    }
    if done < config::model_min_bytes() {
        let _ = std::fs::remove_file(&part);
        return Err(format!("downloaded file is too small ({done} bytes)"));
    }
    std::fs::rename(&part, &dest).map_err(|e| format!("can't finish model file: {e}"))?;
    Ok(dest)
}
