//! `open "App"`: start an installed app by its Start-menu name and wait for
//! its window. The choices are in [`crate::launch`]; this reads the shell's
//! Apps folder (Start-menu shortcuts, App Paths programs and Store apps),
//! starts the entry through `shell:AppsFolder` (no arguments, no path from
//! the model) and watches the window list.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flick_client_core::backend::{Launcher, Opened};
use flick_client_core::privacy::TargetBinding;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use super::probe;
use crate::launch::{self, App};

/// How long a started app may take to show its window.
pub const WINDOW_WAIT: Duration = Duration::from_secs(20);

pub struct WinLauncher;

fn title(hwnd: isize) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buf is a valid out buffer; a stale handle yields 0 characters.
    let n = unsafe { GetWindowTextW(probe::hwnd(hwnd), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    // SAFETY: the returned string is the caller's and freed once here.
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Every entry of the shell's Apps folder (what Start lists under All).
pub fn apps() -> Result<Vec<App>, String> {
    let err = |e: windows::core::Error| format!("open_failed: cannot list the installed apps ({e})");
    // SAFETY: COM calls on interfaces this function owns; the session
    // thread initialised COM (win::init).
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).map_err(err)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).map_err(err)?;
        let mut out = Vec::new();
        loop {
            let mut one = [None];
            let mut fetched = 0u32;
            if items.Next(&mut one, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            if let (Some(name), Some(parsing)) = (
                display_name(&item, SIGDN_NORMALDISPLAY),
                display_name(&item, SIGDN_PARENTRELATIVEPARSING),
            ) {
                out.push(App { name, parsing });
            }
        }
        Ok(out)
    }
}

/// The Apps folder as last read. Reading it takes about half a second, too
/// long for an instant `open`, so a session reads it ahead ([`warm`]) and an
/// `open` reads it again only when the name is not in it (a new app).
static LISTED: Mutex<Option<Arc<Vec<App>>>> = Mutex::new(None);
/// Held while the Apps folder is read: an `open` that finds no list yet
/// waits for the read under way instead of starting a second one.
static READING: Mutex<()> = Mutex::new(());

/// Read the Apps folder on a thread of its own, for the next `open`.
pub fn warm() {
    std::thread::spawn(|| {
        if super::init().is_ok() {
            let _ = listed(true);
        }
    });
}

/// The Apps folder: as last read, or read now when `fresh` or never read.
fn listed(fresh: bool) -> Result<Arc<Vec<App>>, String> {
    let cached = || LISTED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !fresh && let Some(apps) = cached() {
        return Ok(apps);
    }
    let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
    if !fresh && let Some(apps) = cached() {
        return Ok(apps);
    }
    let apps = Arc::new(apps()?);
    *LISTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(apps.clone());
    Ok(apps)
}

/// Visible top-level windows as (hwnd, owning app instance).
fn windows_now() -> Vec<(isize, TargetBinding)> {
    probe::windows()
        .into_iter()
        .filter(|(_, w)| w.on_screen)
        .map(|(h, w)| (h, w.owner))
        .collect()
}

/// A window of the app called `name` (by title or program file), if one is open.
fn open_window(name: &str, exe: Option<&str>) -> Option<isize> {
    windows_now().into_iter().find_map(|(h, owner)| {
        let by_title = launch::titled(&title(h), name);
        let by_file = exe.is_some_and(|e| probe::image_path(owner.pid).is_some_and(|p| launch::exe_stem(&p) == e));
        (by_title || by_file).then_some(h)
    })
}

fn start(app: &App) -> Result<(), String> {
    let file = HSTRING::from(format!("shell:AppsFolder\\{}", app.parsing));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: HWND::default(),
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: info and the strings it points to outlive the call.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("open_failed: {} did not start ({e})", app.name))
}

impl Launcher for WinLauncher {
    fn open(&mut self, name: &str, target: Option<TargetBinding>) -> Result<Opened, String> {
        let name = launch::valid_name(name)?;
        if let Some(t) = target {
            // Private mode: the session shares this one running app; it
            // comes to the front, as a person switches to it.
            return match windows_now().into_iter().any(|(_, owner)| owner == t) {
                true => super::front::bring(t).map(|()| Opened {
                    name: name.to_string(),
                    already: true,
                }),
                false => Err("open_failed: the app this session shares has no window open any more".into()),
            };
        }
        let app = match launch::pick(&listed(false)?, name) {
            Some(app) => app.clone(),
            None => launch::pick(&listed(true)?, name)
                .cloned()
                .ok_or_else(|| format!("open_not_found: no installed app is called {name:?}"))?,
        };
        let exe = app
            .parsing
            .to_lowercase()
            .ends_with(".exe")
            .then(|| launch::exe_stem(&app.parsing));
        if let Some(h) = open_window(&app.name, exe.as_deref()) {
            super::front::activate(h);
            return Ok(Opened {
                name: app.name,
                already: true,
            });
        }
        let before: HashSet<isize> = windows_now().into_iter().map(|(h, _)| h).collect();
        start(&app)?;
        let deadline = Instant::now() + WINDOW_WAIT;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
            let appeared = windows_now().into_iter().any(|(h, _)| !before.contains(&h));
            if appeared || open_window(&app.name, exe.as_deref()).is_some() {
                // Let the first paint land before the next frame.
                std::thread::sleep(Duration::from_millis(500));
                return Ok(Opened {
                    name: app.name,
                    already: false,
                });
            }
        }
        Err(format!("open_failed: {} started but showed no window", app.name))
    }

    fn is_target(&mut self, name: &str, target: TargetBinding) -> bool {
        let Ok(name) = launch::valid_name(name) else {
            return false;
        };
        windows_now()
            .into_iter()
            .any(|(h, owner)| owner == target && launch::titled(&title(h), name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this PC's Apps folder (nothing starts). `cargo test -- --ignored`.
    #[test]
    #[ignore = "reads the real Start menu"]
    fn finds_notepad_and_calculator_in_the_start_menu() {
        super::super::init().unwrap();
        let apps = apps().unwrap();
        assert!(apps.len() > 5, "{}", apps.len());
        for name in ["Notepad", "notepad", "Calculator", "edge", "notpad"] {
            let app = launch::pick(&apps, name).unwrap_or_else(|| panic!("{name}"));
            eprintln!("{name} -> {} | {}", app.name, app.parsing);
        }
        assert!(launch::pick(&apps, "No such app here").is_none());
    }
}
