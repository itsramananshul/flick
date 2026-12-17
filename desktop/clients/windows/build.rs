//! The version in the binaries: FLICK_VERSION when the release script sets
//! it, else the repository's VERSION file, else the crate's version.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=FLICK_VERSION");
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../VERSION");
    println!("cargo:rerun-if-changed={}", file.display());
    let version = std::env::var("FLICK_VERSION")
        .ok()
        .map(|v| v.trim().trim_start_matches('v').to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::fs::read_to_string(&file)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    println!("cargo:rustc-env=FLICK_VERSION={version}");
}
