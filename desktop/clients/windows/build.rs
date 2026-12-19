//! The version in the binaries: FLICK_VERSION when the release script sets
//! it, else the repository's VERSION file, else the crate's version.

use std::path::Path;

// Embed the same multi-size icon the installer uses. Plain Cargo shells
// don't normally put the Windows SDK resource compiler on PATH.
fn embed_icon() {
    use std::{env, fs, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=packaging/flick.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("flick.rc");
    let res = out.join("flick.res");
    fs::write(&rc, "1 ICON \"packaging/flick.ico\"\n").unwrap();
    let compile = |tool: &Path| Command::new(tool).args(["/nologo", "/fo"]).arg(&res).arg(&rc).status();
    let status = compile(Path::new("rc.exe"))
        .or_else(|err| {
            let root = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default()).join("Windows Kits/10/bin");
            let compiler = fs::read_dir(root)?
                .flatten()
                .map(|dir| dir.path().join("x64/rc.exe"))
                .filter(|path| path.is_file())
                .max()
                .ok_or(err)?;
            compile(&compiler)
        })
        .expect("Windows SDK rc.exe is needed to embed Flick's icon");
    assert!(status.success(), "could not compile Flick's icon");
    for bin in ["flick-windows", "flick-windows-app", "flick-updater"] {
        println!("cargo:rustc-link-arg-bin={bin}={}", res.display());
    }
}

fn main() {
    if cfg!(windows) && std::env::var("TARGET").unwrap().ends_with("windows-msvc") {
        embed_icon();
    }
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
