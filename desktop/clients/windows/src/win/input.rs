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

use super::{caret, front, monitor, probe};
use crate::keys::{self, EXTRA_INFO, Record};
use crate::typing::{self, Piece};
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
    // Never send a key down into Flick, even between chunks. Releases pass.
    if records.iter().any(|r| matches!(r, Record::Key { flags, .. } if flags & keys::KEYEVENTF_KEYUP == 0))
        && !front::external_focus()
    {
        return 0;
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

/// Type `text` with the keyboard into whatever has the keyboard focus
/// (`type #N` after the field is focused): checked in chunks when the
/// target's field can be read (`type_line`). Refused while the user holds a
/// modifier.
pub(crate) fn type_burst(text: &str, target: TargetBinding) -> Result<(), String> {
    // SAFETY: GetAsyncKeyState only reads key state.
    keys::modifier_guard(&|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0, &[])?;
    type_line(text, target, &mut Held::default())
}

/// Select what the focused one-line field holds, so the text typed next
/// replaces it, as a whole-screen `type #N` does.
pub(crate) fn select_all(target: TargetBinding) -> Result<(), String> {
    // SAFETY: GetAsyncKeyState only reads key state.
    keys::modifier_guard(&|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0, &[])?;
    if !front::in_front(target) {
        return Err("off_target_window: the target app is not in front".into());
    }
    let (screen, layout) = screen_and_layout();
    let down = |key: &str| PlannedEvent::KeyDown { key: key.into() };
    let up = |key: &str| PlannedEvent::KeyUp { key: key.into() };
    keys::drive(
        &[down("control"), down("a"), up("a"), up("control")],
        screen,
        &layout_fn(layout),
        &mut Held::default(),
        &mut send,
        &mut sleep_ms,
    )
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// A typed line that arrives whole (`crate::typing`): chunks read back from
/// the target's focused field, a garbled chunk taken back and typed again;
/// one burst when the field cannot be read. Before each chunk after the
/// first, a user key or button press or scroll, lost hooks, a held modifier
/// or another window in front stops the line (the session then takes over
/// or reports it).
fn type_line(text: &str, target: TargetBinding, held: &mut Held) -> Result<(), String> {
    let (screen, layout) = screen_and_layout();
    let layout = layout_fn(layout);
    let reader = caret::CaretReader::new(target);
    let user = monitor::user_input_count();
    let mut posted = false;
    let mut piece = |p: Piece| {
        if monitor::user_input_count() != user {
            return Err("takeover: you used the keyboard or mouse, so Flick stopped typing".to_string());
        }
        // SAFETY: GetAsyncKeyState only reads key state.
        keys::modifier_guard(&|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0, &keys::held_vks(held))?;
        if !front::in_front(target) {
            return Err(if posted { "target_changed" } else { "off_target_window" }.to_string());
        }
        let events: Vec<PlannedEvent> = match p {
            Piece::Text(text) => vec![PlannedEvent::Unicode { text }],
            Piece::Backspace(n) => (0..n)
                .flat_map(|_| {
                    let key = "backspace".to_string();
                    [PlannedEvent::KeyDown { key: key.clone() }, PlannedEvent::KeyUp { key }]
                })
                .collect(),
        };
        posted = true;
        keys::drive(&events, screen, &layout, held, &mut send, &mut sleep_ms)
    };
    typing::type_checked(
        text,
        &mut |n| reader.as_ref().and_then(|r| r.read(n)),
        &mut piece,
        &mut sleep_ms,
    )
    .map(|_| ())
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
        if !acts(events) {
            self.send_events(events)?;
            return Ok("hid-events");
        }
        // SAFETY: GetAsyncKeyState only reads key state.
        keys::modifier_guard(
            &|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0,
            &keys::held_vks(&self.held),
        )?;
        if events.iter().any(|e| matches!(e, PlannedEvent::KeyDown { .. } | PlannedEvent::Unicode { .. }))
            && !front::keyboard_ready()
        {
            return Err("target_changed".into());
        }
        // Activation can itself post Alt. Once attempted, a refusal must
        // not be presented to the planner as proof that no input was sent.
        let activating = target.is_some_and(|t| !front::in_front(t));
        if let Some(t) = target && activating {
            front::bring(t).map_err(|_| "target_changed")?;
        }
        let mut cursor = POINT::default();
        // SAFETY: plain query. Never assume an unknown cursor is at the origin.
        unsafe { GetCursorPos(&mut cursor) }.map_err(|_| "input: cannot locate pointer")?;
        let start = (cursor.x as f64, cursor.y as f64);
        let check = || {
            let Some(t) = target else { return Ok(()) };
            let on_target = |x: f64, y: f64| {
                // SAFETY: WindowFromPoint asks the OS which window wins the hit test.
                let hit = unsafe { WindowFromPoint(POINT { x: x.floor() as i32, y: y.floor() as i32 }) };
                owned_by(hit, t)
            };
            keys::require_on_target(events, start, &on_target, front::in_front(t))
        };
        check().map_err(|e| if activating { "target_changed".to_string() } else { e })?;
        // As a hand does it: the pointer glides, a drag moves in steps, the
        // wheel turns a notch at a time; a typed line goes in checked chunks.
        let dragging = self.held.names().iter().any(|n| n.starts_with("mouse_"));
        let events = keys::humanize(events, (cursor.x as f64, cursor.y as f64), dragging);
        // Recheck the original endpoints after each glide or drag pause.
        // Intermediate glide points need not be inside the destination window.
        if let Some(t) = target {
            let mut sent = activating;
            for batch in events.split_inclusive(|e| matches!(e, PlannedEvent::Sleep { .. })) {
                if acts(batch) && check().is_err() {
                    return Err(if sent { "target_changed" } else { "off_target_window" }.into());
                }
                let mut rest = 0;
                for (i, e) in batch.iter().enumerate() {
                    if let PlannedEvent::Unicode { text } = e {
                        self.send_events(&batch[rest..i])?;
                        type_line(text, t, &mut self.held).map_err(|e| {
                            if (sent || i > 0) && e.starts_with("off_target_window") {
                                "target_changed".into()
                            } else { e }
                        })?;
                        rest = i + 1;
                    }
                }
                self.send_events(&batch[rest..])?;
                sent |= acts(batch);
            }
        } else {
            self.send_events(&events)?;
        }
        Ok("hid-events")
    }

    fn send_events(&mut self, events: &[PlannedEvent]) -> Result<(), String> {
        if events.is_empty() {
            return Ok(());
        }
        let (screen, layout) = screen_and_layout();
        keys::drive(
            events,
            screen,
            &layout_fn(layout),
            &mut self.held,
            &mut send,
            &mut sleep_ms,
        )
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
