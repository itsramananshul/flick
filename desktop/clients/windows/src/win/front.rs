//! Bring the bound app's window forward before Flick acts there, as a person
//! clicks an app's window before typing into it.

use std::time::{Duration, Instant};

use flick_client_core::privacy::{FrontApp, TargetBinding};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, SendInput, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};

use super::probe;
use crate::keys::{EXTRA_INFO, KEYEVENTF_KEYUP};
use crate::winlist;

// The UI records the exact window before opening the typing field. A worker
// may need to retry the transfer before the first key if Windows deferred it.
#[derive(Clone, Copy)]
struct ReturnTo {
    window: isize,
    pid: u32,
    started: u64,
}

static RETURN_TO: std::sync::Mutex<Option<ReturnTo>> = std::sync::Mutex::new(None);

pub fn remember(window: isize) {
    let pid = probe::pid_of(probe::hwnd(window));
    let target = probe::start_time(pid).map(|started| ReturnTo { window, pid, started });
    *RETURN_TO.lock().unwrap_or_else(|e| e.into_inner()) = target;
}

fn can_restore(target: ReturnTo, pid: u32, started: Option<u64>, ours: bool) -> bool {
    ours && target.window != 0 && pid == target.pid && Some(target.started) == started
}

fn ours() -> bool {
    // SAFETY: query only.
    probe::pid_of(unsafe { GetForegroundWindow() }) == std::process::id()
}

pub fn restore() {
    let Some(target) = *RETURN_TO.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let hwnd = probe::hwnd(target.window);
    let pid = probe::pid_of(hwnd);
    if can_restore(target, pid, probe::start_time(pid), ours()) {
        // SAFETY: verified handle and process identity. Never fake Alt, raise
        // a replacement window or force focus if Windows denied the request.
        unsafe { let _ = SetForegroundWindow(hwnd); }
    }
}

pub(super) fn keyboard_ready() -> bool {
    if ours() {
        restore();
    }
    external_focus()
}

pub(super) fn external_focus() -> bool {
    // SAFETY: query only.
    let pid = probe::pid_of(unsafe { GetForegroundWindow() });
    pid != 0 && pid != std::process::id()
}

#[test]
fn restore_only_the_original_live_window_while_flick_has_focus() {
    let target = ReturnTo { window: 1, pid: 2, started: 3 };
    assert!(can_restore(target, 2, Some(3), true));
    assert!(!can_restore(target, 2, Some(3), false));
    assert!(!can_restore(target, 0, None, true));
    assert!(!can_restore(target, 4, Some(3), true));
    assert!(!can_restore(target, 2, Some(4), true));
}

/// How long the window gets to come forward.
const WAIT: Duration = Duration::from_millis(400);

/// The window in front belongs to the bound app instance.
pub fn in_front(target: TargetBinding) -> bool {
    // SAFETY: a plain read.
    let h = unsafe { GetForegroundWindow() };
    !h.0.is_null() && owns(h.0 as isize, target)
}

fn owns(h: isize, target: TargetBinding) -> bool {
    let (pid, _) = probe::owner_of(probe::hwnd(h));
    pid == target.pid && probe::start_time(pid) == Some(target.start_time)
}

/// The windows of Windows itself: no app a request is about.
const SHELL: [&str; 6] = [
    "explorer",
    "searchhost",
    "startmenuexperiencehost",
    "shellexperiencehost",
    "textinputhost",
    "lockapp",
];

/// The app in front, read again only when another window comes forward.
#[derive(Default)]
pub struct FrontWatch {
    window: isize,
    app: Option<FrontApp>,
}

impl FrontWatch {
    /// The app a request is about now. Flick's own windows do not count: a
    /// request typed into the strip is about the app behind it. None: the
    /// desktop, or a program that cannot be asked.
    pub fn now(&mut self) -> Option<FrontApp> {
        // SAFETY: a plain read.
        let h = unsafe { GetForegroundWindow() };
        if h.0.is_null() || h.0 as isize == self.window {
            return self.app.clone();
        }
        let (pid, _) = probe::owner_of(h);
        if pid == std::process::id() {
            return self.app.clone();
        }
        let path = probe::image_path(pid).unwrap_or_default();
        if winlist::is_frame_host_image(&path) {
            // A Store app's frame before the app is in it: ask again.
            return self.app.clone();
        }
        self.window = h.0 as isize;
        let exe = crate::launch::exe_stem(&path);
        self.app = probe::start_time(pid)
            .filter(|_| !exe.is_empty() && !SHELL.contains(&exe.as_str()))
            .map(|start_time| FrontApp {
                binding: TargetBinding { pid, start_time },
                name: probe::program_name(&path).unwrap_or(exe),
                browser: Some(super::launch::browser_of(pid).is_some()),
            });
        self.app.clone()
    }
}

fn alt(flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MENU,
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(flags),
                time: 0,
                dwExtraInfo: EXTRA_INFO,
            },
        },
    }
}

/// Bring one window to the front, restored if it was minimized. Windows
/// lets a process take the foreground only after it sent the last input, so
/// when the plain call is refused an Alt tap (tagged as Flick's own input)
/// goes first.
pub fn activate(h: isize) {
    let hwnd = probe::hwnd(h);
    // SAFETY: plain window calls on a top-level window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            SendInput(&[alt(0), alt(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(hwnd);
        }
        let _ = BringWindowToTop(hwnd);
    }
}

/// Bring the bound app's topmost window to the front (restored if it was
/// minimized). Ok when it is in front.
pub fn bring(target: TargetBinding) -> Result<(), String> {
    if in_front(target) {
        return Ok(());
    }
    let windows = probe::windows();
    let h = winlist::front_candidate(&windows, target).ok_or("off_target_window: the target app has no window")?;
    activate(h);
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if in_front(target) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("off_target_window: the target app did not come to the front".into())
}
