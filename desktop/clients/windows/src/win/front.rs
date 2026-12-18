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
