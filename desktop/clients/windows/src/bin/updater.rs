//! flick-updater: swaps in a downloaded Flick once the running one exits.
//!
//! `flick-updater --pid N --root DIR`, started by the app from a copy in
//! %TEMP% (`win::update::hand_off`). It waits for process N to exit, moves
//! DIR aside (`DIR.old`) and the unpacked new version (`DIR.new`) in, and
//! starts `DIR\bin\flick-windows-app.exe`. When that app is still running
//! after START_CHECK, the old folder is removed; when it exits sooner, the
//! new folder goes to `DIR.failed`, the old one comes back and starts again.
//! While another program holds DIR it tries for RENAME_TRIES, then starts the
//! old version again and leaves word of it in update.json.
//! No window, no prompt. Notes go to %LOCALAPPDATA%\Flick\update.log.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("flick-updater runs on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(updater::run());
}

#[cfg(windows)]
mod updater {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    use flick_windows::update::{self, APP_EXE, Folders, Handover};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

    /// How long Flick may take to exit after it asked for the update.
    const EXIT_WAIT_MS: u32 = 60_000;
    /// A new Flick still running after this has started.
    const START_CHECK: Duration = Duration::from_secs(10);
    /// A quarter of a second apart: half a minute.
    const RENAME_TRIES: u32 = 120;

    fn log(line: &str) {
        let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Flick")) else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("update.log"))
        {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let _ = writeln!(f, "{:.3}s {line}", t.as_secs_f64());
        }
    }

    fn args() -> Option<(u32, PathBuf)> {
        let a: Vec<String> = std::env::args().skip(1).collect();
        let value = |flag: &str| a.iter().position(|x| x == flag).and_then(|i| a.get(i + 1));
        Some((value("--pid")?.parse().ok()?, PathBuf::from(value("--root")?)))
    }

    fn wait_for_exit(pid: u32) {
        // SAFETY: a handle opened for waiting only, closed here.
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, EXIT_WAIT_MS);
                CloseHandle(h);
            }
        }
    }

    /// A rename, tried again while something (an antivirus scan, a closing
    /// handle) still holds a file in the folder.
    fn rename(a: &Path, b: &Path) -> std::io::Result<()> {
        let mut tries = 0;
        loop {
            match std::fs::rename(a, b) {
                Ok(()) => return Ok(()),
                Err(e) if tries >= RENAME_TRIES => return Err(e),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }

    /// Tell the version that starts again why it is still the old one.
    fn say_blocked() {
        let Some(file) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Flick").join("update.json")) else {
            return;
        };
        let kept = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Handover>(&b).ok());
        let Some(kept) = kept else { return };
        if let Ok(bytes) = serde_json::to_vec(&Handover { blocked: true, ..kept }) {
            let _ = std::fs::write(file, bytes);
        }
    }

    fn start(root: &Path) -> std::io::Result<Child> {
        Command::new(root.join(APP_EXE)).current_dir(root).spawn()
    }

    fn remove(p: &Path) {
        for _ in 0..20 {
            if !p.exists() || std::fs::remove_dir_all(p).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        log(&format!("could not remove {}", p.display()));
    }

    /// Started: still running after START_CHECK.
    fn started(child: &mut Child) -> bool {
        let until = Instant::now() + START_CHECK;
        while Instant::now() < until {
            if let Ok(Some(_)) = child.try_wait() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        true
    }

    pub fn run() -> i32 {
        // Older versions start this in their own folder, often inside the
        // root, and Windows does not rename a folder somebody stands in.
        if let Err(e) = std::env::set_current_dir(std::env::temp_dir()) {
            log(&format!("could not leave the app's folder: {e}"));
        }
        let Some((pid, root)) = args() else {
            log("bad arguments");
            return 2;
        };
        let f: Folders = update::folders(&root);
        if !f.staged.join(APP_EXE).is_file() {
            log("no new version to install");
            return 1;
        }
        log(&format!("waiting for Flick (pid {pid}) to exit"));
        wait_for_exit(pid);
        remove(&f.backup);
        remove(&f.failed);
        if let Err(e) = update::swap(&f, &mut |a, b| rename(a, b)) {
            log(&e);
            say_blocked();
            let _ = start(&f.root);
            return 1;
        }
        log("new version in place; starting it");
        let ok = match start(&f.root) {
            Ok(mut child) => started(&mut child),
            Err(e) => {
                log(&format!("could not start the new version: {e}"));
                false
            }
        };
        match ok {
            true => {
                remove(&f.backup);
                log("the new version started; the old one is removed");
                0
            }
            false => {
                log("the new version did not start; putting the old one back");
                if let Err(e) = update::roll_back(&f, &mut |a, b| rename(a, b)) {
                    log(&e);
                    return 1;
                }
                let _ = start(&f.root);
                remove(&f.failed);
                1
            }
        }
    }
}
