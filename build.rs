//! Embeds the app icons and version info into sussurro.exe (Windows only).
//!
//! assets/sussurro.rc holds the resources; this script writes version.h with the
//! numbers from Cargo.toml so the .exe's Details tab always matches the crate.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/sussurro.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon-recording.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // vulkan-1.dll comes with the graphics driver, and some PCs (VMs, servers,
    // old drivers) don't have it. Load it on first use instead of at start, so
    // the exe still runs there; src/vulkan.rs keeps whisper.cpp on the CPU then.
    if env::var_os("CARGO_FEATURE_VULKAN").is_some() && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }

    let num = |key: &str| -> u16 {
        env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(0)
    };
    let (major, minor, patch) = (
        num("CARGO_PKG_VERSION_MAJOR"),
        num("CARGO_PKG_VERSION_MINOR"),
        num("CARGO_PKG_VERSION_PATCH"),
    );
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let header = format!(
        "#define SUSSURRO_VER_MAJOR {major}\n\
         #define SUSSURRO_VER_MINOR {minor}\n\
         #define SUSSURRO_VER_PATCH {patch}\n\
         #define SUSSURRO_VER_STR \"{version}\"\n"
    );
    fs::write(out_dir.join("version.h"), header).expect("write version.h");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let assets = manifest_dir.join("assets");
    embed_resource::compile(
        assets.join("sussurro.rc"),
        embed_resource::ParamsIncludeDirs([out_dir.as_os_str(), assets.as_os_str()]),
    )
    .manifest_optional()
    .expect("compile assets/sussurro.rc");
}
