//! Input, in the foreground only: SendInput records tagged with EVENT_TAG in
//! dwExtraInfo, as a person uses the mouse and keyboard. In Private mode the
//! bound app's window is brought forward first (`front::bring`) and the
//! pointer and keys are kept on it. Refused while the user holds a modifier
//! (keys the agent holds aside); what the agent holds is tracked and
//! released (`keys::drive`, `Input::release_all`).

use std::time::Duration;

use flick_client_core::backend::Input;
use flick_client_core::plan::{Held, PlannedEvent};
use flick_client_core::privacy::TargetBinding;
use flick_client_core::protocol::Mode;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS,
    KEYBDINPUT, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEINPUT, MapVirtualKeyExW, SendInput, VIRTUAL_KEY, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowThreadProcessId,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WindowFromPoint,
};

use super::{front, probe};
use crate::keys::{self, EXTRA_INFO, Record};
use crate::winlist;

/// Holds what the agent holds down, so the modifier guard
/// skips it and `release_all` lets go of it.
#[derive(Default)]
pub struct WinInput {
    held: Held,
}

/// The window is the bound instance's (same pid, same start time).
fn owned_by(h: HWND, target: TargetBinding) -> bool {
    !h.0.is_null() && probe::pid_of(h) == target.pid && probe::start_time(target.pid) == Some(target.start_time)
}

/// The target's control that takes keys: the thread's focus window; when
/// that is null (another app is in front, so Windows reports no focus),
/// the caret's window, then the thread's active window, then the topmost
/// window. Each candidate must belong to the target. Read only: typed text
/// is read back from it.
pub(crate) fn focus_window(target: TargetBinding) -> Result<HWND, String> {
    let windows = probe::windows();
    let top = winlist::paint_order(&windows, target)
        .last()
        .map(|(h, _)| probe::hwnd(*h))
        .ok_or("off_target_window")?;
    // A Store app's input thread is its CoreWindow's, not the frame host's.
    let top = probe::hwnd(probe::owner_of(top).1);
    // SAFETY: plain queries on a window of the target.
    unsafe {
        let thread = GetWindowThreadProcessId(top, None);
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let candidates = if GetGUIThreadInfo(thread, &mut gui).is_ok() {
            [gui.hwndFocus, gui.hwndCaret, gui.hwndActive].map(|h| h.0 as isize)
        } else {
            [0; 3]
        };
        let h = probe::hwnd(winlist::first_window(&candidates, top.0 as isize));
        if !owned_by(h, target) {
            return Err("off_target_window".into());
        }
        Ok(h)
    }
}

fn input(r: &Record) -> Option<INPUT> {
    Some(match *r {
        Record::Mouse { dx, dy, data, flags } => INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data as u32,
                    dwFlags: MOUSE_EVENT_FLAGS(flags),
                    time: 0,
                    dwExtraInfo: EXTRA_INFO,
                },
            },
        },
        Record::Key { vk, scan, flags } => INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: KEYBD_EVENT_FLAGS(flags),
                    time: 0,
                    dwExtraInfo: EXTRA_INFO,
                },
            },
        },
        Record::Sleep { .. } => return None,
    })
}

/// One SendInput call; returns how many records Windows accepted. Each key
/// goes with its scan code in the foreground window's layout, as from a
/// keyboard (`keys::with_scan_codes`).
fn send(records: &[Record]) -> usize {
    let (_, layout) = screen_and_layout();
    let mut records = records.to_vec();
    // SAFETY: MapVirtualKeyExW is a pure lookup in the layout.
    keys::with_scan_codes(&mut records, |vk| unsafe {
        MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, Some(layout)) as u16
    });
    let inputs: Vec<INPUT> = records.iter().filter_map(input).collect();
    if inputs.is_empty() {
        return records.len();
    }
    // SAFETY: a slice of fully initialized INPUT records.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) as usize }
}

/// The virtual screen and the foreground thread's keyboard layout.
fn screen_and_layout() -> (keys::VirtualScreen, HKL) {
    // SAFETY: system metrics and the foreground thread's layout are plain reads.
    unsafe {
        let screen = [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ];
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        (screen, GetKeyboardLayout(thread))
    }
}

fn layout_fn(layout: HKL) -> impl Fn(char) -> Option<i16> {
    move |c| {
        let mut units = [0u16; 2];
        // SAFETY: VkKeyScanExW is a pure lookup in the layout.
        (c.encode_utf16(&mut units).len() == 1).then(|| unsafe { VkKeyScanExW(units[0], layout) })
    }
}

/// Type `text` with the keyboard in one SendInput burst, into whatever has
/// the keyboard focus (`type #N` after the field is focused). Refused while
/// the user holds a modifier.
pub(crate) fn type_burst(text: &str) -> Result<(), String> {
    // SAFETY: GetAsyncKeyState only reads key state.
    keys::modifier_guard(&|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0, &[])?;
    let (screen, layout) = screen_and_layout();
    keys::drive(
        &[PlannedEvent::Unicode { text: text.into() }],
        screen,
        &layout_fn(layout),
        &mut Held::default(),
        &mut send,
        &mut |ms| std::thread::sleep(Duration::from_millis(ms)),
    )
}

/// The batch presses, moves, scrolls or types something (not only sleeps
/// and releases): the target must be in front for it.
fn acts(events: &[PlannedEvent]) -> bool {
    events.iter().any(|e| {
        !matches!(
            e,
            PlannedEvent::Sleep { .. } | PlannedEvent::KeyUp { .. } | PlannedEvent::MouseUp { .. }
        )
    })
}

impl WinInput {
    fn drive(&mut self, events: &[PlannedEvent], target: Option<TargetBinding>) -> Result<&'static str, String> {
        // SAFETY: GetAsyncKeyState only reads key state.
        keys::modifier_guard(
            &|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0,
            &keys::held_vks(&self.held),
        )?;
        let mut cursor = POINT::default();
        // SAFETY: a plain read; on failure the glide starts at 0, 0.
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        if let Some(target) = target {
            // Private mode: the bound app comes to the front first, as a
            // person clicks a window before typing there; then the pointer
            // and the keys stay on it. Checked before anything is sent.
            if acts(events) {
                front::bring(target)?;
            }
            // SAFETY: a plain read.
            let front = unsafe { GetForegroundWindow() };
            let on_target = |x: f64, y: f64| {
                // SAFETY: a plain query; the window is checked against the target.
                owned_by(
                    unsafe {
                        WindowFromPoint(POINT {
                            x: x.floor() as i32,
                            y: y.floor() as i32,
                        })
                    },
                    target,
                )
            };
            keys::require_on_target(
                events,
                (cursor.x as f64, cursor.y as f64),
                &on_target,
                owned_by(front, target),
            )?;
        }
        // As a hand does it: the pointer glides, a drag moves in steps, the
        // wheel turns a notch at a time; a typed line goes in one burst.
        let dragging = self.held.names().iter().any(|n| n.starts_with("mouse_"));
        let events = keys::humanize(events, (cursor.x as f64, cursor.y as f64), dragging);
        let (screen, layout) = screen_and_layout();
        keys::drive(
            &events,
            screen,
            &layout_fn(layout),
            &mut self.held,
            &mut send,
            &mut |ms| std::thread::sleep(Duration::from_millis(ms)),
        )?;
        Ok("hid-events")
    }
}

impl Input for WinInput {
    fn name(&self) -> &'static str {
        "win32"
    }

    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        match mode {
            Mode::Drive => self.drive(events, target),
            Mode::Background => Err("bad_command: Flick on Windows acts only in the foreground".into()),
            Mode::DryRun | Mode::Guide => Err("bad_command: nothing is posted in this mode".into()),
        }
    }

    fn held(&self) -> Vec<String> {
        self.held.names()
    }

    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.release_with(keys::release_records)
    }

    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.release_with(keys::let_go_records)
    }
}

type Records = fn(&Held, keys::VirtualScreen, &dyn Fn(char) -> Option<i16>) -> Vec<keys::Record>;

impl WinInput {
    fn release_with(&mut self, records_for: Records) -> Result<Vec<String>, String> {
        if self.held.is_empty() {
            return Ok(Vec::new());
        }
        let names = self.held.names();
        let (screen, layout) = screen_and_layout();
        let records = records_for(&self.held, screen, &layout_fn(layout));
        // Forget them either way: retrying a blocked release would only repeat.
        self.held.clear();
        if send(&records) < records.len() {
            return Err(format!("input: Windows blocked releasing {}", names.join(", ")));
        }
        Ok(names)
    }
}
