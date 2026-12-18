//! Flick's Start menu entry and desktop shortcut: the rules, on any OS.
//! `win::shortcut` reads and writes the real `.lnk` files.
//!
//! Only the per-user install makes them: the app running from
//! `%LOCALAPPDATA%\Flick\app\bin`, the folder updates swap in place, so the
//! shortcuts keep working after every update. A copy run from anywhere else
//! (a download, a build folder, an MSI install) leaves them alone.
//!
//! The Start menu entry is put back whenever it is missing or broken. The
//! desktop shortcut is made once; when the user deletes it, Flick remembers
//! that and never makes it again. A `Flick.lnk` that points at another file
//! that exists is the user's, and is never overwritten.

use std::path::{Path, PathBuf};

/// The shortcuts' name: `Flick.lnk`, so Start search finds "Flick".
pub const NAME: &str = "Flick.lnk";
/// The file in `%LOCALAPPDATA%\Flick` that remembers the desktop shortcut.
pub const MEMORY: &str = "desktop-shortcut.txt";

/// The install folder, `%LOCALAPPDATA%\Flick\app`.
pub fn install_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("Flick").join("app")
}

/// The exe and icon the shortcuts point at, when `exe` is the installed app.
pub fn installed(exe: &Path, local_app_data: &Path) -> Option<(PathBuf, PathBuf)> {
    let bin = install_dir(local_app_data).join("bin");
    let want = bin.join("flick-windows-app.exe");
    same(exe, &want).then(|| (want, bin.join("flick.ico")))
}

/// Windows paths compare without case and either slash.
pub fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// A shortcut file as found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// It points at a file that is gone.
    Broken,
    /// It points at another file that exists: the user's, left alone.
    Other,
    Right,
}

/// What Flick remembers of the desktop shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    /// Flick never made one.
    Never,
    /// Flick made one.
    Made,
    /// The user deleted the one Flick made: never make it again.
    Removed,
}

impl Desktop {
    pub fn parse(text: &str) -> Self {
        match text.trim() {
            "made" => Desktop::Made,
            "removed" => Desktop::Removed,
            _ => Desktop::Never,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Desktop::Never => "never",
            Desktop::Made => "made",
            Desktop::Removed => "removed",
        }
    }
}

/// What to do at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub write_start: bool,
    pub write_desktop: bool,
    /// What to remember of the desktop shortcut afterwards.
    pub desktop: Desktop,
}

pub fn plan(start: Found, desktop: Found, memory: Desktop) -> Plan {
    let (write_desktop, remember) = match (memory, desktop) {
        // The user's choice holds, whatever is on the desktop now.
        (Desktop::Removed, _) => (false, Desktop::Removed),
        (Desktop::Made, Found::Missing) => (false, Desktop::Removed),
        (Desktop::Never, Found::Missing) | (_, Found::Broken) => (true, Desktop::Made),
        (_, Found::Right) => (false, Desktop::Made),
        (m, Found::Other) => (false, m),
    };
    Plan {
        write_start: matches!(start, Found::Missing | Found::Broken),
        write_desktop,
        desktop: remember,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(not(windows), ignore = "Path reads a backslash as a separator only on Windows")]
    fn only_the_installed_app_makes_shortcuts() {
        let lad = Path::new(r"C:\Users\a\AppData\Local");
        let (exe, icon) = installed(
            Path::new(r"c:/users/A/appdata/local/flick/APP/bin/flick-windows-app.exe"),
            lad,
        )
        .expect("the install");
        assert_eq!(
            exe,
            Path::new(r"C:\Users\a\AppData\Local\Flick\app\bin\flick-windows-app.exe")
        );
        assert_eq!(icon, Path::new(r"C:\Users\a\AppData\Local\Flick\app\bin\flick.ico"));
        for other in [
            r"C:\Users\a\Downloads\Flick-windows-0.2.1\bin\flick-windows-app.exe",
            r"C:\Users\a\AppData\Local\Flick\bin\flick-windows-app.exe",
            r"C:\Users\a\AppData\Local\Flick\app.new\bin\flick-windows-app.exe",
            r"D:\src\flick\target\release\flick-windows-app.exe",
        ] {
            assert_eq!(installed(Path::new(other), lad), None, "{other}");
        }
    }

    #[test]
    fn the_first_run_makes_both() {
        let p = plan(Found::Missing, Found::Missing, Desktop::Never);
        assert_eq!(
            p,
            Plan {
                write_start: true,
                write_desktop: true,
                desktop: Desktop::Made
            }
        );
    }

    #[test]
    fn a_missing_or_broken_start_entry_comes_back() {
        assert!(plan(Found::Missing, Found::Right, Desktop::Made).write_start);
        assert!(plan(Found::Broken, Found::Right, Desktop::Made).write_start);
        assert!(!plan(Found::Right, Found::Right, Desktop::Made).write_start);
        assert!(
            !plan(Found::Other, Found::Right, Desktop::Made).write_start,
            "someone else's Flick.lnk"
        );
    }

    #[test]
    fn a_desktop_shortcut_the_user_deleted_stays_deleted() {
        let p = plan(Found::Right, Found::Missing, Desktop::Made);
        assert_eq!((p.write_desktop, p.desktop), (false, Desktop::Removed));
        for found in [Found::Missing, Found::Broken, Found::Other, Found::Right] {
            let p = plan(Found::Right, found, Desktop::Removed);
            assert_eq!((p.write_desktop, p.desktop), (false, Desktop::Removed), "{found:?}");
        }
    }

    #[test]
    fn a_broken_desktop_shortcut_is_fixed_and_another_files_is_left_alone() {
        let p = plan(Found::Right, Found::Broken, Desktop::Made);
        assert_eq!((p.write_desktop, p.desktop), (true, Desktop::Made));
        let p = plan(Found::Right, Found::Right, Desktop::Never);
        assert_eq!((p.write_desktop, p.desktop), (false, Desktop::Made));
        for memory in [Desktop::Never, Desktop::Made] {
            let p = plan(Found::Right, Found::Other, memory);
            assert_eq!((p.write_desktop, p.desktop), (false, memory));
        }
    }

    #[test]
    fn the_memory_reads_back() {
        for d in [Desktop::Never, Desktop::Made, Desktop::Removed] {
            assert_eq!(Desktop::parse(d.as_str()), d);
        }
        assert_eq!(Desktop::parse(""), Desktop::Never);
    }
}
