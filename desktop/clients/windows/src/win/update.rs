//! The Windows half of `crate::update`: ask GitHub, download, check the
//! SHA-256, unpack, and hand over to `flick-updater`. HTTPS through the
//! system's own `curl.exe` and the zip through its `tar.exe` (both in
//! System32 since Windows 10 1803); the hash through CNG (BCrypt). No
//! prompt, no installer, no service: everything stays in the user's folder.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ALG_HANDLE, BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALGORITHM, BCryptCloseAlgorithmProvider, BCryptCreateHash,
    BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCryptOpenAlgorithmProvider,
};

use crate::update::{self, APP_EXE, Folders, Found, UPDATER_EXE, Version};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// The version built into this binary (the VERSION file, `build.rs`).
pub fn running_version() -> Version {
    Version::parse(env!("FLICK_VERSION")).unwrap_or(Version(0, 0, 0))
}

fn system32(tool: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32").join(tool)
}

/// Per-user folders Flick may update itself in.
pub fn per_user_dirs() -> Vec<PathBuf> {
    ["LOCALAPPDATA", "USERPROFILE"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .collect()
}

/// This copy's install root, when it may update itself.
pub fn install_root() -> Option<PathBuf> {
    update::install_root(&std::env::current_exe().ok()?, &per_user_dirs())
}

fn curl(args: &[&str], url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new(system32("curl.exe"))
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            if update::TEST_FEED.is_some() { "=http,https" } else { "=https" },
            "--proto-redir",
            "=https",
        ])
        .args(["--user-agent", concat!("Flick-updater/", env!("FLICK_VERSION"))])
        .args(args)
        .arg(url)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let why = why.trim().lines().last().unwrap_or("no answer");
        return Err(format!("could not reach GitHub ({why})"));
    }
    Ok(out.stdout)
}

/// GitHub's last answer. With its ETag the next check asks only whether it
/// has changed (304: it has not).
pub struct Seen {
    etag: String,
    body: String,
}

/// Ask GitHub for the newest release with a complete Windows build. No
/// release at all (404) is up to date; anything that cannot be read is an
/// error, never "up to date".
pub fn check(running: Version, seen: &mut Option<Seen>) -> Result<Found, String> {
    check_with_notes(running, seen, &mut String::new())
}

/// The release as it may be installed: its checksums list its zip.
fn complete(found: Found) -> Result<Found, String> {
    let Found::Available { sums, .. } = &found else { return Ok(found) };
    let text = curl(&["--max-time", "20"], &sums.url)?;
    Ok(update::offered(found, &String::from_utf8_lossy(&text)))
}

pub fn check_with_notes(running: Version, seen: &mut Option<Seen>, notes: &mut String) -> Result<Found, String> {
    const JSON: &str = "Accept: application/vnd.github+json";
    let known = seen.as_ref().map(|s| format!("If-None-Match: {}", s.etag));
    let mut args = vec!["--include", "--max-time", "20", "--header", JSON];
    if let Some(k) = &known {
        args.extend(["--header", k.as_str()]);
    }
    let out = match curl(&args, update::LATEST_URL) {
        Ok(out) => out,
        Err(e) if e.contains("error: 404") => return Ok(Found::UpToDate),
        Err(e) => return Err(e),
    };
    let answer = update::last_answer(&String::from_utf8_lossy(&out)).ok_or("GitHub sent an answer Flick cannot read")?;
    let (etag, body) = match (answer.status, seen.take()) {
        (304, Some(s)) => (Some(s.etag), s.body),
        _ => (answer.etag, answer.body),
    };
    let latest = update::decide(running, &body)?;
    *notes = release_body(&body);
    *seen = etag.map(|etag| Seen { etag, body });
    let latest = complete(latest)?;
    if !matches!(latest, Found::NotForWindows(_)) {
        return Ok(latest);
    }
    let mut builds = Vec::new();
    for page in 1.. {
        let out = curl(&["--max-time", "20", "--header", JSON], &update::list_url(page))?;
        let (count, found) = update::page(running, &String::from_utf8_lossy(&out))?;
        builds.extend(found);
        if count < update::PER_PAGE {
            break;
        }
    }
    update::newest_first(&mut builds);
    for (found, body) in builds {
        let found = complete(found)?;
        if matches!(found, Found::Available { .. }) {
            *notes = body;
            return Ok(found);
        }
    }
    Ok(latest)
}

fn release_body(json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(json).ok()
        .and_then(|v| v.get("body")?.as_str().map(str::to_owned)).unwrap_or_default()
}

/// SHA-256 of a file, lower-case hex.
pub fn sha256(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| format!("could not read the download: {e}"))?;
    let mut alg: BCRYPT_ALG_HANDLE = std::ptr::null_mut();
    let mut hash: BCRYPT_HASH_HANDLE = std::ptr::null_mut();
    let mut digest = [0u8; 32];
    // SAFETY: CNG calls with handles this function opens and closes, and
    // buffers that outlive each call.
    let status = unsafe {
        let mut st = BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, std::ptr::null(), 0);
        if st >= 0 {
            st = BCryptCreateHash(alg, &mut hash, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0);
        }
        let mut buf = vec![0u8; 1 << 20];
        while st >= 0 {
            let n = match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => {
                    st = -1;
                    break;
                }
            };
            st = BCryptHashData(hash, buf.as_ptr(), n as u32, 0);
        }
        if st >= 0 {
            st = BCryptFinishHash(hash, digest.as_mut_ptr(), 32, 0);
        }
        if !hash.is_null() {
            BCryptDestroyHash(hash);
        }
        if !alg.is_null() {
            BCryptCloseAlgorithmProvider(alg, 0);
        }
        st
    };
    if status < 0 {
        return Err("could not check the download".into());
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn remove(p: &Path) {
    if p.is_dir() {
        let _ = std::fs::remove_dir_all(p);
    } else if p.exists() {
        let _ = std::fs::remove_file(p);
    }
}

/// Download the new version, check it, and unpack it beside the root
/// (`Folders::staged`). The download is checked before it is unpacked.
/// `gently`: nobody waits for it, so it leaves most of the network to what
/// the user and Flick are doing.
pub fn stage(found: &Found, f: &Folders, gently: bool) -> Result<Version, String> {
    stage_with_step(found, f, gently, &mut "")
}

pub const DOWNLOAD_FAILED: &str = "The update didn't download. Try again.";

pub fn stage_with_step(found: &Found, f: &Folders, gently: bool, failure: &mut &'static str) -> Result<Version, String> {
    *failure = DOWNLOAD_FAILED;
    let Found::Available { version, zip, sums } = found else {
        return Err("Flick is up to date".into());
    };
    remove(&f.staged);
    remove(&f.zip);
    let sums_text = curl(&["--max-time", "30"], &sums.url)?;
    let sums_text = String::from_utf8_lossy(&sums_text).into_owned();
    let zip_path = f.zip.to_string_lossy().into_owned();
    let mut args = vec!["--output", zip_path.as_str()];
    args.extend(if gently { ["--max-time", "3600", "--limit-rate", "1M"].as_slice() } else { &["--max-time", "900"] });
    curl(&args, &zip.url)?;
    *failure = "Flick couldn't verify the download. Try again.";
    let actual = sha256(&f.zip)?;
    if let Err(e) = update::verify(&sums_text, &zip.name, &actual) {
        remove(&f.zip);
        return Err(e);
    }
    *failure = "Flick couldn't unpack the update. Try again.";
    std::fs::create_dir_all(&f.staged).map_err(|e| format!("could not make {}: {e}", f.staged.display()))?;
    let out = Command::new(system32("tar.exe"))
        .arg("-xf")
        .arg(&f.zip)
        .arg("-C")
        .arg(&f.staged)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not unpack the download: {e}"))?;
    remove(&f.zip);
    if !out.status.success() || !is_staged(f) {
        remove(&f.staged);
        return Err(format!("the download of version {version} is not a whole Flick"));
    }
    Ok(*version)
}

/// The updater's command. It runs in the folder of its own copy: Windows does
/// not rename a folder that is, or holds, a process's current one, and Flick
/// itself may have been started inside the root.
fn updater(copy: &Path, pid: u32, root: &Path) -> Command {
    let mut cmd = Command::new(copy);
    cmd.arg("--pid").arg(pid.to_string()).arg("--root").arg(root);
    if let Some(dir) = copy.parent() {
        cmd.current_dir(dir);
    }
    cmd
}

/// Start the new version's updater from a copy in %TEMP% (the root is
/// about to move). It waits for this process to exit, then swaps.
pub fn hand_off(f: &Folders) -> Result<(), String> {
    let pid = std::process::id();
    let copy = std::env::temp_dir().join(format!("flick-updater-{pid}.exe"));
    std::fs::copy(f.staged.join(UPDATER_EXE), &copy).map_err(|e| format!("could not start the update: {e}"))?;
    let spawn = |flags: u32| {
        updater(&copy, pid, &f.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    // Out of any job this app runs in, so the updater outlives it.
    spawn(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| spawn(DETACHED_PROCESS))
        .map(|_| ())
        .map_err(|e| format!("could not start the update: {e}"))
}

/// Windows counts what this network carries (a phone's hotspot, a plan with a
/// limit), or does not say that it is free.
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let cost = NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.GetConnectionCost())
        .and_then(|c| c.NetworkCostType());
    cost != Ok(NetworkCostType::Unrestricted)
}

/// A version is unpacked beside the root, ready to be swapped in.
pub fn is_staged(f: &Folders) -> bool {
    f.staged.join(APP_EXE).is_file() && f.staged.join(UPDATER_EXE).is_file()
}

/// What earlier updates left: a download that was never installed, and
/// updater copies in %TEMP%.
pub fn clean_up() {
    if let Some(f) = install_root().map(|r| update::folders(&r)) {
        remove(&f.staged);
        remove(&f.zip);
    }
    let mine = format!("flick-updater-{}.exe", std::process::id());
    if let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("flick-updater-") && name.ends_with(".exe") && name != mine {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_updater_never_stands_in_the_folder_it_renames() {
        let root = Path::new(r"C:\Users\a\AppData\Local\Flick\app");
        let copy = Path::new(r"C:\Users\a\AppData\Local\Temp\flick-updater-7.exe");
        let cmd = updater(copy, 7, root);
        // Not set would mean Flick's own folder: app\bin from a shortcut.
        let dir = cmd.get_current_dir().expect("a folder of its own");
        assert!(!dir.starts_with(root), "{}", dir.display());
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args, ["--pid", "7", "--root", root.to_str().unwrap()]);
    }

    /// `cargo test -p flick-windows --lib -- --ignored github`.
    #[test]
    #[ignore = "asks GitHub"]
    fn github_says_nothing_changed_the_second_time() {
        for running in [Version(0, 0, 1), Version(999, 0, 0)] {
            let mut seen = None;
            let first = check(running, &mut seen).unwrap();
            let s = seen.as_mut().expect("an ETag");
            // Only a 304 keeps the body that is already here.
            s.body.push(' ');
            let body = s.body.clone();
            assert_eq!(check(running, &mut seen).unwrap(), first);
            assert_eq!(seen.unwrap().body, body);
        }
    }
}
