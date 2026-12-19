//! Key names to Windows virtual-key codes, and planned events to SendInput
//! records. Pure: no Win32 calls, so it is tested on any OS.
//!
//! Ported from the Windows port in the aievolutionpl/Voice-control-agent fork
//! of Flick, file `src/flick/act/windows.py`, MIT licensed
//! (<https://github.com/aievolutionpl/Voice-control-agent/blob/main/LICENSE>):
//! the virtual-key table, extended keys,
//! the 65536-unit absolute pointer mapping, Unicode typing as UTF-16 units and
//! the wheel range check.
//!
//! SendInput posts system input: it moves the user's pointer and goes to the
//! foreground window, as a person's mouse and keyboard do. It is how Flick
//! acts on Windows (Drive, the only acting mode).

use flick_client_core::lines::Button;
use flick_client_core::plan::{Held, PlannedEvent};

pub const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_UNICODE: u32 = 0x0004;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const MOUSEEVENTF_MOVE: u32 = 0x0001;
pub const MOUSEEVENTF_WHEEL: u32 = 0x0800;
pub const MOUSEEVENTF_HWHEEL: u32 = 0x1000;
pub const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;
pub const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
pub const WHEEL_DELTA: i64 = 120;
/// The farthest one scroll may go, in wheel units (screenshot pixels).
pub const WHEEL_RANGE: i64 = 32767;

/// Left and right Shift, Ctrl, Alt and Windows keys: input must not start
/// while the user holds one, or plain input would become a different
/// shortcut. Side-specific codes, so a key the agent itself holds (left
/// Ctrl for `hold control`) is told apart from the other side.
pub const MODIFIER_VKS: [u16; 8] = [0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C];

const NAMED: &[(&str, u16)] = &[
    ("backspace", 0x08),
    ("tab", 0x09),
    ("return", 0x0D),
    ("enter", 0x0D),
    ("capslock", 0x14),
    ("escape", 0x1B),
    ("esc", 0x1B),
    ("space", 0x20),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("end", 0x23),
    ("home", 0x24),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("forwarddelete", 0x2E),
    ("help", 0x2F),
    ("cmd", 0x5B),
    ("win", 0x5B),
    ("rightcmd", 0x5C),
    ("shift", 0xA0),
    ("rightshift", 0xA1),
    ("control", 0xA2),
    ("ctrl", 0xA2),
    ("rightcontrol", 0xA3),
    ("option", 0xA4),
    ("alt", 0xA4),
    ("rightoption", 0xA5),
    ("mute", 0xAD),
    ("volumedown", 0xAE),
    ("volumeup", 0xAF),
    ("playpause", 0xB3),
];

const EXTENDED: &[&str] = &[
    "pageup",
    "pagedown",
    "end",
    "home",
    "left",
    "up",
    "right",
    "down",
    "forwarddelete",
    "cmd",
    "win",
    "rightcmd",
    "rightcontrol",
    "rightoption",
    "mute",
    "volumedown",
    "volumeup",
    "playpause",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vk {
    Code(u16),
    /// Punctuation: the code depends on the target window's keyboard layout
    /// (VkKeyScanExW). The real backend resolves it and must refuse a key
    /// that would need extra modifiers.
    NeedsLayout(char),
}

/// Other names the brain accepts for a key (`ALIASES` in act/keys.py). The
/// client parses the model's own line, so `press arrowdown` reaches here as
/// written and must press Down, as it does on the Mac.
const ALIASES: &[(&str, &str)] = &[
    ("command", "cmd"),
    ("meta", "cmd"),
    ("super", "cmd"),
    ("\u{2318}", "cmd"),
    ("rightwin", "rightcmd"),
    ("rightalt", "rightoption"),
    ("rightctrl", "rightcontrol"),
    ("opt", "option"),
    ("\u{2325}", "option"),
    ("ctl", "control"),
    ("\u{2303}", "control"),
    ("\u{21e7}", "shift"),
    ("ret", "return"),
    ("\u{21a9}", "return"),
    ("bksp", "backspace"),
    ("del", "forwarddelete"),
    // On Windows the key labelled Delete deletes forward, as the brain reads
    // it here (normalize_key); Backspace is "backspace".
    ("delete", "forwarddelete"),
    ("pgup", "pageup"),
    ("pgdn", "pagedown"),
    ("page_up", "pageup"),
    ("page_down", "pagedown"),
    ("arrowleft", "left"),
    ("arrowright", "right"),
    ("arrowup", "up"),
    ("arrowdown", "down"),
    ("spacebar", "space"),
    ("minus", "-"),
    ("equal", "="),
    ("equals", "="),
    ("comma", ","),
    ("period", "."),
    ("slash", "/"),
    ("backslash", "\\"),
    ("semicolon", ";"),
    ("quote", "'"),
    ("backtick", "`"),
    ("grave", "`"),
    ("plus", "+"),
];

/// The key's own name here: lower case, an alias replaced.
fn canonical(key: &str) -> String {
    let k = key.to_ascii_lowercase();
    ALIASES
        .iter()
        .find(|(a, _)| *a == k)
        .map_or(k, |(_, v)| (*v).to_string())
}

pub fn virtual_key(key: &str) -> Result<Vk, String> {
    let k = canonical(key);
    if let Some((_, vk)) = NAMED.iter().find(|(n, _)| *n == k) {
        return Ok(Vk::Code(*vk));
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u16>().ok())
        && (1..=12).contains(&n)
    {
        return Ok(Vk::Code(0x70 + n - 1));
    }
    let mut chars = k.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Ok(Vk::Code(c.to_ascii_uppercase() as u16)),
        (Some(c), None) => Ok(Vk::NeedsLayout(c)),
        _ => Err(format!("unsupported Windows key: {key}")),
    }
}

/// The virtual keys of [`EXTENDED`], for messages built from a code.
pub const EXTENDED_VKS: [u16; 17] = [
    0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2E, 0x5B, 0x5C, 0xA3, 0xA5, 0xAD, 0xAE, 0xAF, 0xB3,
];

pub fn is_extended(key: &str) -> bool {
    EXTENDED.contains(&canonical(key).as_str())
}

/// A global pixel to SendInput's 0..65535 absolute space over the virtual
/// desktop (`origin`, `size` from SM_X/YVIRTUALSCREEN, SM_CX/CYVIRTUALSCREEN),
/// aiming inside the target pixel.
pub fn absolute(point: f64, origin: i32, size: i32) -> Result<i32, String> {
    let pixel = point.floor() as i64 - origin as i64;
    if !(0 < size && size <= 65536 && 0 <= pixel && pixel < size as i64) {
        return Err("pointer outside the addressable Windows desktop".into());
    }
    Ok((((pixel as f64 + 0.5) * 65536.0 / size as f64) - 0.5).ceil() as i32)
}

pub fn utf16_units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// One piece of typed text: a virtual key, or a UTF-16 unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Key(u16),
    Unit(u16),
}

/// Typed text as Windows should receive it: line breaks as VK_RETURN (CRLF
/// is one) and tabs as VK_TAB, since most controls ignore a raw LF or TAB
/// unit; every other character as its UTF-16 units, surrogate pairs included.
pub fn typed(text: &str) -> Vec<Typed> {
    let mut out = Vec::new();
    let mut buf = [0u16; 2];
    for ch in text.replace("\r\n", "\n").chars() {
        match ch {
            '\n' | '\r' => out.push(Typed::Key(VK_RETURN)),
            '\t' => out.push(Typed::Key(VK_TAB)),
            _ => out.extend(ch.encode_utf16(&mut buf).iter().map(|&u| Typed::Unit(u))),
        }
    }
    out
}

/// The pointer glides to a point as on the Mac: a few hops with a short
/// pause after each, about 150 ms in all, then the click.
pub const GLIDE_HOPS: usize = 3;
pub const GLIDE_HOP_MS: u64 = 50;
/// Moves shorter than this (pixels) go straight there.
pub const GLIDE_MIN: f64 = 8.0;
/// With a button held (a drag, a swipe) the pointer moves in small steps,
/// so pages and carousels see the motion, after a short hold.
pub const DRAG_STEPS: usize = 8;
pub const DRAG_STEP_MS: u64 = 12;
pub const DRAG_HOLD_MS: u64 = 50;
/// The wheel turns one notch (WHEEL_DELTA units, 120 screenshot pixels) at
/// a time, this far apart, so a long scroll is smooth.
pub const WHEEL_STEP_MS: u64 = 15;

/// Planned events as a person's hand does them, for the real backend:
/// every move glides from where the pointer is (`from`), a drag moves in
/// small steps after a short hold, and a scroll turns the wheel a notch at a
/// time. `dragging`: a button was already held before these events. Typed
/// text is untouched: a whole line goes out in one burst.
pub fn humanize(events: &[PlannedEvent], from: (f64, f64), dragging: bool) -> Vec<PlannedEvent> {
    use PlannedEvent::*;
    let mut out = Vec::with_capacity(events.len() * 2);
    let (mut at, mut down) = (from, dragging);
    for (i, e) in events.iter().enumerate() {
        match *e {
            MouseMove { x, y } => {
                let (n, ms) = if down {
                    (DRAG_STEPS, DRAG_STEP_MS)
                } else {
                    (GLIDE_HOPS, GLIDE_HOP_MS)
                };
                let far = (x - at.0).hypot(y - at.1) >= GLIDE_MIN;
                if far {
                    for k in 1..n {
                        let t = k as f64 / n as f64;
                        out.push(MouseMove {
                            x: at.0 + (x - at.0) * t,
                            y: at.1 + (y - at.1) * t,
                        });
                        out.push(Sleep { ms });
                    }
                }
                out.push(e.clone());
                if far {
                    out.push(Sleep { ms });
                }
                at = (x, y);
            }
            MouseDown { .. } => {
                out.push(e.clone());
                down = true;
                if matches!(events.get(i + 1), Some(MouseMove { .. })) {
                    out.push(Sleep { ms: DRAG_HOLD_MS });
                }
            }
            MouseUp { .. } => {
                out.push(e.clone());
                down = false;
            }
            Scroll { dx, dy } => {
                let reach = dx.checked_abs().zip(dy.checked_abs()).map(|(a, b)| a.max(b));
                let steps = match reach {
                    Some(r) if r > WHEEL_DELTA && r <= WHEEL_RANGE => (r + WHEEL_DELTA - 1) / WHEEL_DELTA,
                    // One step, or out of range: `records` refuses it.
                    _ => 1,
                };
                let mut sent = (0, 0);
                for k in 1..=steps {
                    let to = (dx * k / steps, dy * k / steps);
                    if k > 1 {
                        out.push(Sleep { ms: WHEEL_STEP_MS });
                    }
                    out.push(Scroll {
                        dx: to.0 - sent.0,
                        dy: to.1 - sent.1,
                    });
                    sent = to;
                }
            }
            _ => out.push(e.clone()),
        }
    }
    out
}

/// One SendInput INPUT record, before it becomes the Win32 struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Mouse { dx: i32, dy: i32, data: i32, flags: u32 },
    Key { vk: u16, scan: u16, flags: u32 },
    Sleep { ms: u64 },
}

/// Give each key its scan code, as a real keyboard does. Browsers build
/// `KeyboardEvent.code` from it: with scan 0 a page sees ArrowLeft with an
/// empty `code`, and pages that read `code` (2048, many games, shortcuts)
/// ignore the key. `scan` answers the target layout's scan code for a
/// virtual key (MapVirtualKeyExW); Unicode units and set codes are kept.
pub fn with_scan_codes(records: &mut [Record], scan: impl Fn(u16) -> u16) {
    for r in records {
        if let Record::Key { vk, scan: s, flags } = r
            && *vk != 0
            && *s == 0
            && *flags & KEYEVENTF_UNICODE == 0
        {
            *s = scan(*vk) & 0xFF;
        }
    }
}

/// The virtual desktop: `[x, y, width, height]` in physical pixels.
pub type VirtualScreen = [i32; 4];

fn buttons(b: Button) -> (u32, u32) {
    match b {
        Button::Left => (0x0002, 0x0004),
        Button::Right => (0x0008, 0x0010),
        Button::Middle => (0x0020, 0x0040),
    }
}

/// `dwExtraInfo` of every INPUT record the agent sends: the low-level hooks
/// see it and the arbiter ignores the agent's own input.
pub const EXTRA_INFO: usize = flick_client_core::safety::EVENT_TAG as usize;

/// Drive mode never starts while the user holds Shift, Ctrl, Alt or Win:
/// plain agent input would combine with it into another shortcut.
/// `is_down` answers GetAsyncKeyState's high bit for a virtual key, which
/// also reports keys the agent injected; `agent_holds` are those
/// ([`held_vks`]) and are left out.
pub fn modifier_guard(is_down: &dyn Fn(u16) -> bool, agent_holds: &[u16]) -> Result<(), String> {
    if MODIFIER_VKS.iter().any(|vk| !agent_holds.contains(vk) && is_down(*vk)) {
        return Err("bad_command: release Shift, Ctrl, Alt and Win before Flick types".into());
    }
    Ok(())
}

/// The virtual keys of the keys the agent holds.
pub fn held_vks(held: &Held) -> Vec<u16> {
    held.keys()
        .iter()
        .filter_map(|k| match virtual_key(k) {
            Ok(Vk::Code(vk)) => Some(vk),
            _ => None,
        })
        .collect()
}

/// Private mode in drive: every point the pointer moves to, presses or
/// scrolls at must be on the bound app's own window (`on_target`, from
/// WindowFromPoint), and keys go out only while that app is in front
/// (`keys_on_target`). Checked for the whole batch before anything is sent.
/// Releasing (key up, button up) is always allowed. `cursor` is where the
/// pointer is now.
pub fn require_on_target(
    events: &[PlannedEvent],
    cursor: (f64, f64),
    on_target: &dyn Fn(f64, f64) -> bool,
    keys_on_target: bool,
) -> Result<(), String> {
    let mut at = cursor;
    for e in events {
        if !keys_on_target
            && !matches!(
                e,
                PlannedEvent::Sleep { .. } | PlannedEvent::KeyUp { .. } | PlannedEvent::MouseUp { .. }
            )
        {
            return Err("off_target_window".into());
        }
        match e {
            PlannedEvent::MouseMove { x, y } => {
                at = (*x, *y);
                if !on_target(*x, *y) {
                    return Err("off_target_window".into());
                }
            }
            PlannedEvent::MouseDown { .. } | PlannedEvent::Scroll { .. } if !on_target(at.0, at.1) => {
                return Err("off_target_window".into());
            }
            _ => {}
        }
    }
    Ok(())
}

/// Foreground input, pure. Plans every event's records first (an unknown
/// key refuses the whole batch before anything is sent), then sends them in
/// SendInput batches split at sleeps. `send` returns how many records
/// Windows accepted. `held` follows each event whose records all went out.
/// When Windows cuts a batch short (UIPI, a secure desktop), it lets go of
/// everything the agent holds, including a key left down in the middle of
/// an event (a Unicode character), and returns an error. Typed text goes out
/// in one burst, a whole line per SendInput call, as on the Mac.
pub fn drive(
    events: &[PlannedEvent],
    screen: VirtualScreen,
    layout: &dyn Fn(char) -> Option<i16>,
    held: &mut Held,
    send: &mut dyn FnMut(&[Record]) -> usize,
    sleep: &mut dyn FnMut(u64),
) -> Result<(), String> {
    let per_event: Vec<Vec<Record>> = events
        .iter()
        .map(|e| records_with(std::slice::from_ref(e), screen, layout))
        .collect::<Result<_, _>>()?;
    let mut i = 0;
    while i < events.len() {
        if let PlannedEvent::Sleep { ms } = events[i] {
            sleep(ms);
            i += 1;
            continue;
        }
        let end = (i..events.len())
            .find(|&k| matches!(events[k], PlannedEvent::Sleep { .. }))
            .unwrap_or(events.len());
        let batch: Vec<Record> = per_event[i..end].iter().flatten().cloned().collect();
        let sent = if batch.is_empty() {
            0
        } else {
            send(&batch).min(batch.len())
        };
        let mut left = sent;
        let mut dangling = Vec::new();
        for k in i..end {
            let n = per_event[k].len();
            if left >= n {
                held.apply(&events[k]);
                left -= n;
            } else {
                dangling = ups_for(&per_event[k][..left]);
                break;
            }
        }
        if sent < batch.len() {
            let mut release = dangling;
            release.extend(release_records(held, screen, layout));
            held.clear();
            if !release.is_empty() {
                send(&release);
            }
            return Err("input: SendInput was blocked part way (UIPI or a secure desktop); held keys released".into());
        }
        i = end;
    }
    Ok(())
}

/// Records that let go of everything in `held`.
pub fn release_records(held: &Held, screen: VirtualScreen, layout: &dyn Fn(char) -> Option<i16>) -> Vec<Record> {
    records_each(&held.release_events(), screen, layout)
}

/// Records a stop lets go with: a held button moves back to where it went
/// down first (`Held::let_go_events`).
pub fn let_go_records(held: &Held, screen: VirtualScreen, layout: &dyn Fn(char) -> Option<i16>) -> Vec<Record> {
    records_each(&held.let_go_events(), screen, layout)
}

fn records_each(events: &[PlannedEvent], screen: VirtualScreen, layout: &dyn Fn(char) -> Option<i16>) -> Vec<Record> {
    events
        .iter()
        .filter_map(|e| records_with(std::slice::from_ref(e), screen, layout).ok())
        .flatten()
        .collect()
}

/// Key-up and button-up records for what a cut-short prefix left down.
fn ups_for(prefix: &[Record]) -> Vec<Record> {
    let mut down: Vec<Record> = Vec::new();
    for r in prefix {
        match *r {
            Record::Key { vk, scan, flags } if flags & KEYEVENTF_KEYUP == 0 => {
                down.push(Record::Key { vk, scan, flags })
            }
            Record::Key { vk, scan, .. } => {
                down.retain(|d| !matches!(*d, Record::Key { vk: v, scan: s, .. } if v == vk && s == scan))
            }
            Record::Mouse { flags, .. } => {
                for (dn, up) in [(0x0002, 0x0004), (0x0008, 0x0010), (0x0020, 0x0040)] {
                    if flags & dn != 0 {
                        down.push(Record::Mouse {
                            dx: 0,
                            dy: 0,
                            data: 0,
                            flags: up,
                        });
                    }
                    if flags & up != 0 {
                        down.retain(|d| !matches!(*d, Record::Mouse { flags: f, .. } if f == up));
                    }
                }
            }
            Record::Sleep { .. } => {}
        }
    }
    down.into_iter()
        .rev()
        .map(|r| match r {
            Record::Key { vk, scan, flags } => Record::Key {
                vk,
                scan,
                flags: flags | KEYEVENTF_KEYUP,
            },
            other => other,
        })
        .collect()
}

/// A VkKeyScanExW result for `c` (low byte the virtual key, high byte the
/// shift state; -1 when the layout has no key for it) to a virtual key.
/// Keys that need Shift, Ctrl or Alt on this layout are refused: the plan
/// presses exactly the keys it names.
pub fn layout_vk(c: char, scan: i16) -> Result<u16, String> {
    if scan == -1 {
        return Err(format!("key {c:?} is not on the target's keyboard layout"));
    }
    let [vk, shift] = (scan as u16).to_le_bytes();
    if shift & 0x07 != 0 {
        return Err(format!(
            "key {c:?} needs a modifier on the target's keyboard layout; use type \"{c}\""
        ));
    }
    Ok(vk as u16)
}

/// Planned events to SendInput records. Keys that need the target's layout
/// are refused here; the real backend resolves them first.
pub fn records(events: &[PlannedEvent], screen: VirtualScreen) -> Result<Vec<Record>, String> {
    records_with(events, screen, &|_| None)
}

/// [`records`] with a keyboard layout: `layout` answers VkKeyScanExW for a
/// punctuation key on the target's layout (None: no layout, refuse).
pub fn records_with(
    events: &[PlannedEvent],
    screen: VirtualScreen,
    layout: &dyn Fn(char) -> Option<i16>,
) -> Result<Vec<Record>, String> {
    let mut out = Vec::new();
    for e in events {
        match e {
            PlannedEvent::MouseMove { x, y } => out.push(Record::Mouse {
                dx: absolute(*x, screen[0], screen[2])?,
                dy: absolute(*y, screen[1], screen[3])?,
                data: 0,
                flags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            }),
            PlannedEvent::MouseDown { button } => out.push(Record::Mouse {
                dx: 0,
                dy: 0,
                data: 0,
                flags: buttons(*button).0,
            }),
            PlannedEvent::MouseUp { button } => out.push(Record::Mouse {
                dx: 0,
                dy: 0,
                data: 0,
                flags: buttons(*button).1,
            }),
            PlannedEvent::Scroll { dx, dy } => {
                // DX DY are screenshot pixels, DY > 0 down and DX > 0 right,
                // as the brain plans them; one wheel unit per pixel, so a
                // notch (WHEEL_DELTA) is 120 pixels, the brain's own notch.
                // Windows' wheel is positive up and right.
                // Checked: a huge or i64::MIN distance must be refused, not overflow.
                let reach = dx.checked_abs().zip(dy.checked_abs()).map(|(a, b)| a.max(b));
                if !matches!(reach, Some(r) if r <= WHEEL_RANGE) {
                    return Err("scroll distance exceeds the Windows wheel range".into());
                }
                for (flags, units) in [(MOUSEEVENTF_WHEEL, -*dy), (MOUSEEVENTF_HWHEEL, *dx)] {
                    if units != 0 {
                        out.push(Record::Mouse {
                            dx: 0,
                            dy: 0,
                            data: units as i32,
                            flags,
                        });
                    }
                }
            }
            PlannedEvent::KeyDown { key } | PlannedEvent::KeyUp { key } => {
                let vk = match virtual_key(key)? {
                    Vk::Code(vk) => vk,
                    Vk::NeedsLayout(c) => match layout(c) {
                        Some(scan) => layout_vk(c, scan)?,
                        None => return Err(format!("key {c:?} needs the target's keyboard layout")),
                    },
                };
                let mut flags = if is_extended(key) { KEYEVENTF_EXTENDEDKEY } else { 0 };
                if matches!(e, PlannedEvent::KeyUp { .. }) {
                    flags |= KEYEVENTF_KEYUP;
                }
                out.push(Record::Key { vk, scan: 0, flags });
            }
            PlannedEvent::Unicode { text } => {
                // UTF-16 units straight to the window: the clipboard and the
                // user's layout stay untouched; surrogate pairs included.
                // Line breaks and tabs go as Return and Tab keys (keys::typed).
                for piece in typed(text) {
                    let (vk, scan, flags) = match piece {
                        Typed::Key(vk) => (vk, 0, 0),
                        Typed::Unit(unit) => (0, unit, KEYEVENTF_UNICODE),
                    };
                    out.push(Record::Key { vk, scan, flags });
                    out.push(Record::Key {
                        vk,
                        scan,
                        flags: flags | KEYEVENTF_KEYUP,
                    });
                }
            }
            PlannedEvent::Sleep { ms } => out.push(Record::Sleep { ms: *ms }),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_letters_function_and_layout_keys() {
        assert_eq!(virtual_key("return").unwrap(), Vk::Code(0x0D));
        assert_eq!(virtual_key("cmd").unwrap(), Vk::Code(0x5B));
        assert_eq!(virtual_key("a").unwrap(), Vk::Code(0x41));
        assert_eq!(virtual_key("7").unwrap(), Vk::Code(0x37));
        assert_eq!(virtual_key("F12").unwrap(), Vk::Code(0x7B));
        assert_eq!(virtual_key(";").unwrap(), Vk::NeedsLayout(';'));
        assert!(virtual_key("f13").is_err());
        assert!(virtual_key("hyper").is_err());
        assert!(is_extended("left") && !is_extended("a"));
        for k in EXTENDED {
            let Vk::Code(vk) = virtual_key(k).unwrap() else {
                panic!("{k}")
            };
            assert!(EXTENDED_VKS.contains(&vk), "{k} {vk:#x}");
        }
    }

    #[test]
    fn every_key_carries_its_scan_code_and_typed_text_keeps_its_units() {
        // Set 1 scan codes of the US layout, as MapVirtualKeyExW gives them.
        let us = |vk: u16| match vk {
            0x25 => 0x4B,
            0x28 => 0x50,
            0x0D => 0x1C,
            0x41 => 0x1E,
            0xA2 => 0x1D,
            _ => 0,
        };
        let screen = [0, 0, 1920, 1080];
        let mut r = records(
            &[
                PlannedEvent::KeyDown {
                    key: "arrowleft".into(),
                },
                PlannedEvent::KeyUp { key: "down".into() },
                PlannedEvent::KeyDown { key: "control".into() },
                PlannedEvent::KeyDown { key: "a".into() },
                PlannedEvent::Unicode { text: "é\n".into() },
            ],
            screen,
        )
        .unwrap();
        with_scan_codes(&mut r, us);
        let scans: Vec<(u16, u16)> = r
            .iter()
            .filter_map(|r| match r {
                Record::Key { vk, scan, .. } => Some((*vk, *scan)),
                _ => None,
            })
            .collect();
        assert_eq!(
            scans,
            vec![
                (0x25, 0x4B),
                (0x28, 0x50),
                (0xA2, 0x1D),
                (0x41, 0x1E),
                (0, 0xE9), // é: a UTF-16 unit, not a key
                (0, 0xE9),
                (0x0D, 0x1C), // the line break goes as Return
                (0x0D, 0x1C),
            ]
        );
        // The extended flag stays: the left arrow, not keypad 4.
        assert!(matches!(r[0], Record::Key { flags, .. } if flags & KEYEVENTF_EXTENDEDKEY != 0));
    }

    #[test]
    fn the_brains_other_key_names_press_the_same_keys() {
        for (alias, key) in [
            ("arrowdown", "down"),
            ("ArrowUp", "up"),
            ("arrowleft", "left"),
            ("arrowright", "right"),
            ("pgdn", "pagedown"),
            ("spacebar", "space"),
            ("command", "cmd"),
            ("ctl", "control"),
            ("opt", "option"),
            ("del", "forwarddelete"),
            ("bksp", "backspace"),
            ("delete", "forwarddelete"),
        ] {
            assert_eq!(virtual_key(alias).unwrap(), virtual_key(key).unwrap(), "{alias}");
            assert_eq!(is_extended(alias), is_extended(key), "{alias}");
        }
        assert!(is_extended("arrowdown"));
        // Delete is VK_DELETE (extended), never Backspace.
        assert_eq!(virtual_key("delete").unwrap(), Vk::Code(0x2E));
        assert!(is_extended("delete"));
        assert_eq!(virtual_key("backspace").unwrap(), Vk::Code(0x08));
        assert!(!is_extended("backspace"));
        assert_eq!(virtual_key("minus").unwrap(), Vk::NeedsLayout('-'));
        assert_eq!(virtual_key("plus").unwrap(), Vk::NeedsLayout('+'));
        // A key planned from `press arrowdown` goes out as the extended Down key.
        let screen = [0, 0, 1920, 1080];
        let r = records(
            &[PlannedEvent::KeyDown {
                key: "arrowdown".into(),
            }],
            screen,
        )
        .unwrap();
        assert_eq!(
            r,
            vec![Record::Key {
                vk: 0x28,
                scan: 0,
                flags: KEYEVENTF_EXTENDEDKEY
            }]
        );
    }

    #[test]
    fn absolute_mapping_hits_the_pixel_and_refuses_outside() {
        assert_eq!(absolute(0.0, 0, 1920).unwrap(), 17);
        assert_eq!(absolute(1919.9, 0, 1920).unwrap(), 65519);
        assert_eq!(absolute(-1920.0, -1920, 3840).unwrap(), 9);
        assert!(absolute(1920.0, 0, 1920).is_err());
        assert!(absolute(-1.0, 0, 1920).is_err());
        assert!(absolute(0.0, 0, 70000).is_err());
    }

    #[test]
    fn records_for_a_click_a_combo_text_and_scroll() {
        let screen = [0, 0, 1920, 1080];
        let ev = |e| vec![e];
        let r = records(&ev(PlannedEvent::MouseMove { x: 960.0, y: 540.0 }), screen).unwrap();
        assert_eq!(
            r,
            vec![Record::Mouse {
                dx: 32785,
                dy: 32798,
                data: 0,
                flags: 0xC001
            }]
        );
        let r = records(
            &[
                PlannedEvent::KeyDown { key: "control".into() },
                PlannedEvent::KeyUp { key: "right".into() },
            ],
            screen,
        )
        .unwrap();
        assert_eq!(
            r,
            vec![
                Record::Key {
                    vk: 0xA2,
                    scan: 0,
                    flags: 0
                },
                Record::Key {
                    vk: 0x27,
                    scan: 0,
                    flags: 3
                }
            ]
        );
        let r = records(&ev(PlannedEvent::Unicode { text: "é😀".into() }), screen).unwrap();
        assert_eq!(r.len(), 6, "one BMP unit plus a surrogate pair, down and up each");
        let r = records(&ev(PlannedEvent::Scroll { dx: 1, dy: -2 }), screen).unwrap();
        assert_eq!(
            r,
            vec![
                Record::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 2,
                    flags: MOUSEEVENTF_WHEEL
                },
                Record::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 1,
                    flags: MOUSEEVENTF_HWHEEL
                },
            ]
        );
        assert!(records(&ev(PlannedEvent::Scroll { dx: 0, dy: 40_000 }), screen).is_err());
        for (dx, dy) in [(i64::MAX, 0), (0, i64::MIN), (i64::MIN, i64::MIN), (WHEEL_RANGE + 1, 1)] {
            assert!(
                records(&ev(PlannedEvent::Scroll { dx, dy }), screen).is_err(),
                "{dx} {dy}"
            );
        }
        assert_eq!(
            records(&ev(PlannedEvent::Scroll { dx: 0, dy: WHEEL_RANGE }), screen)
                .unwrap()
                .len(),
            1
        );
        assert!(records(&ev(PlannedEvent::KeyDown { key: ";".into() }), screen).is_err());
    }

    #[test]
    fn layout_keys_resolve_without_extra_modifiers() {
        // US layout: ';' is VK_OEM_1 (0xBA) unshifted; ':' needs Shift (0x01BA).
        assert_eq!(layout_vk(';', 0x00BA).unwrap(), 0xBA);
        assert!(layout_vk(':', 0x01BA).is_err());
        assert!(layout_vk('@', 0x0632).is_err(), "AltGr (ctrl+alt) refused");
        assert!(layout_vk('§', -1).is_err());
        let screen = [0, 0, 1920, 1080];
        let us = |c: char| Some(if c == ';' { 0x00BA } else { 0x01BA });
        let r = records_with(&[PlannedEvent::KeyDown { key: ";".into() }], screen, &us).unwrap();
        assert_eq!(
            r,
            vec![Record::Key {
                vk: 0xBA,
                scan: 0,
                flags: 0
            }]
        );
        assert!(records_with(&[PlannedEvent::KeyDown { key: ":".into() }], screen, &us).is_err());
    }

    #[test]
    fn modifier_guard_refuses_while_the_user_holds_one() {
        assert!(modifier_guard(&|_| false, &[]).is_ok());
        assert!(modifier_guard(&|vk| vk == 0xA2, &[]).is_err(), "left ctrl held");
        assert!(modifier_guard(&|vk| vk == 0xA3, &[]).is_err(), "right ctrl held");
        assert!(modifier_guard(&|vk| vk == 0x5C, &[]).is_err(), "right win held");
        assert!(
            modifier_guard(&|vk| vk == 0x41, &[]).is_ok(),
            "a letter is not a modifier"
        );
        assert_eq!(EXTRA_INFO as i64, flick_client_core::safety::EVENT_TAG);
    }

    #[test]
    fn keys_the_agent_holds_are_left_out_of_the_guard() {
        // `hold control` went out: GetAsyncKeyState now reports left ctrl down.
        let mut held = Held::default();
        held.apply(&PlannedEvent::KeyDown { key: "control".into() });
        let agent = held_vks(&held);
        assert_eq!(agent, vec![0xA2]);
        let left_ctrl_down = |vk: u16| vk == 0xA2;
        assert!(
            modifier_guard(&left_ctrl_down, &agent).is_ok(),
            "the agent's own hold does not block it"
        );
        // The user holding the other ctrl, or shift, still blocks.
        assert!(modifier_guard(&|vk| vk == 0xA2 || vk == 0xA3, &agent).is_err());
        assert!(modifier_guard(&|vk| vk == 0xA2 || vk == 0xA0, &agent).is_err());
    }

    const SCREEN: VirtualScreen = [0, 0, 1920, 1080];

    fn no_layout(_: char) -> Option<i16> {
        None
    }

    #[test]
    fn drive_tracks_holds_and_sleeps_between_batches() {
        let mut held = Held::default();
        let mut sent: Vec<Vec<Record>> = Vec::new();
        let mut slept = Vec::new();
        let events = [
            PlannedEvent::KeyDown { key: "control".into() },
            PlannedEvent::Sleep { ms: 5 },
            PlannedEvent::MouseMove { x: 10.0, y: 10.0 },
            PlannedEvent::MouseDown { button: Button::Left },
        ];
        drive(
            &events,
            SCREEN,
            &no_layout,
            &mut held,
            &mut |b| {
                sent.push(b.to_vec());
                b.len()
            },
            &mut |ms| slept.push(ms),
        )
        .unwrap();
        assert_eq!(sent.len(), 2, "split at the sleep");
        assert_eq!(slept, vec![5]);
        assert_eq!(held.names(), ["control", "mouse_left"]);
        // Release: button up, then ctrl up.
        let release = release_records(&held, SCREEN, &no_layout);
        assert_eq!(
            release,
            vec![
                Record::Mouse {
                    dx: 0,
                    dy: 0,
                    data: 0,
                    flags: 0x0004
                },
                Record::Key {
                    vk: 0xA2,
                    scan: 0,
                    flags: KEYEVENTF_KEYUP
                },
            ]
        );
    }

    #[test]
    fn drive_types_a_whole_line_in_one_sendinput_call() {
        // As on the Mac: a whole string in one burst, not a character at a time.
        let mut held = Held::default();
        let mut sent: Vec<Vec<Record>> = Vec::new();
        drive(
            &[PlannedEvent::Unicode {
                text: "hi😀\r\n".into(),
            }],
            SCREEN,
            &no_layout,
            &mut held,
            &mut |b| {
                sent.push(b.to_vec());
                b.len()
            },
            &mut |_| panic!("no pause inside a typed line"),
        )
        .unwrap();
        assert_eq!(sent.len(), 1, "one SendInput call");
        assert_eq!(sent[0].len(), 2 + 2 + 4 + 2, "h, i, the surrogate pair, one Return");
        assert_eq!(
            sent[0][8..],
            [
                Record::Key {
                    vk: VK_RETURN,
                    scan: 0,
                    flags: 0
                },
                Record::Key {
                    vk: VK_RETURN,
                    scan: 0,
                    flags: KEYEVENTF_KEYUP
                },
            ]
        );
        let long = humanize(&[PlannedEvent::Unicode { text: "a".repeat(1000) }], (0.0, 0.0), false);
        assert_eq!(long.len(), 1, "typing is never split or paced");
        assert!(held.is_empty());
    }

    #[test]
    fn a_click_glides_there_in_three_hops_in_about_150_ms() {
        use PlannedEvent::*;
        let click = [
            MouseMove { x: 400.0, y: 100.0 },
            MouseDown { button: Button::Left },
            MouseUp { button: Button::Left },
        ];
        let h = humanize(&click, (100.0, 400.0), false);
        assert_eq!(
            h,
            vec![
                MouseMove { x: 200.0, y: 300.0 },
                Sleep { ms: GLIDE_HOP_MS },
                MouseMove { x: 300.0, y: 200.0 },
                Sleep { ms: GLIDE_HOP_MS },
                MouseMove { x: 400.0, y: 100.0 },
                Sleep { ms: GLIDE_HOP_MS },
                MouseDown { button: Button::Left },
                MouseUp { button: Button::Left },
            ]
        );
        let ms: u64 = h.iter().map(|e| if let Sleep { ms } = e { *ms } else { 0 }).sum();
        assert!((100..=200).contains(&ms), "{ms} ms");
        // Already there (or a pixel off): straight to the click.
        assert_eq!(humanize(&click, (402.0, 101.0), false), click);
    }

    #[test]
    fn a_drag_holds_then_moves_in_small_steps() {
        use PlannedEvent::*;
        let drag = [
            MouseMove { x: 100.0, y: 300.0 },
            MouseDown { button: Button::Left },
            MouseMove { x: 500.0, y: 300.0 },
            MouseUp { button: Button::Left },
        ];
        let h = humanize(&drag, (100.0, 300.0), false);
        assert_eq!(
            h[..2],
            [MouseMove { x: 100.0, y: 300.0 }, MouseDown { button: Button::Left }]
        );
        assert_eq!(h[2], Sleep { ms: DRAG_HOLD_MS }, "a short hold before the swipe");
        let moves: Vec<f64> = h[3..]
            .iter()
            .filter_map(|e| if let MouseMove { x, .. } = e { Some(*x) } else { None })
            .collect();
        assert_eq!(moves.len(), DRAG_STEPS);
        assert_eq!(moves[0], 150.0);
        assert_eq!(*moves.last().unwrap(), 500.0);
        assert!(moves.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(h.last(), Some(&MouseUp { button: Button::Left }));
        // A button held from an earlier line (`hold mouse`) drags too.
        let held_on = humanize(&[MouseMove { x: 180.0, y: 300.0 }], (100.0, 300.0), true);
        assert_eq!(
            held_on.iter().filter(|e| matches!(e, MouseMove { .. })).count(),
            DRAG_STEPS
        );
    }

    #[test]
    fn a_scroll_is_screenshot_pixels_down_a_notch_at_a_time() {
        use PlannedEvent::*;
        // `scroll X Y 0 360`: 360 pixels down, the brain's three notches.
        let h = humanize(
            &[MouseMove { x: 5.0, y: 5.0 }, Scroll { dx: 0, dy: 360 }],
            (5.0, 5.0),
            false,
        );
        assert_eq!(
            h,
            vec![
                MouseMove { x: 5.0, y: 5.0 },
                Scroll { dx: 0, dy: 120 },
                Sleep { ms: WHEEL_STEP_MS },
                Scroll { dx: 0, dy: 120 },
                Sleep { ms: WHEEL_STEP_MS },
                Scroll { dx: 0, dy: 120 },
            ]
        );
        // Uneven distances add up exactly; a short one is one step.
        let parts: i64 = humanize(&[Scroll { dx: 0, dy: -500 }], (0.0, 0.0), false)
            .iter()
            .filter_map(|e| if let Scroll { dy, .. } = e { Some(*dy) } else { None })
            .sum();
        assert_eq!(parts, -500);
        assert_eq!(
            humanize(&[Scroll { dx: 40, dy: 0 }], (0.0, 0.0), false),
            [Scroll { dx: 40, dy: 0 }]
        );
        // Down is a negative wheel, right a positive horizontal wheel.
        let r = records(&[Scroll { dx: 0, dy: 120 }], SCREEN).unwrap();
        assert_eq!(
            r,
            [Record::Mouse {
                dx: 0,
                dy: 0,
                data: -120,
                flags: MOUSEEVENTF_WHEEL
            }]
        );
        let r = records(&[Scroll { dx: 120, dy: 0 }], SCREEN).unwrap();
        assert_eq!(
            r,
            [Record::Mouse {
                dx: 0,
                dy: 0,
                data: 120,
                flags: MOUSEEVENTF_HWHEEL
            }]
        );
        // Out of range is left whole, so `records` refuses it.
        assert_eq!(humanize(&[Scroll { dx: 0, dy: i64::MIN }], (0.0, 0.0), false).len(), 1);
    }

    #[test]
    fn a_cut_short_batch_releases_everything_held_and_the_half_typed_key() {
        let mut held = Held::default();
        held.apply(&PlannedEvent::KeyDown { key: "shift".into() }); // from an earlier post
        let events = [
            PlannedEvent::KeyDown { key: "control".into() },
            PlannedEvent::Unicode { text: "ab".into() },
        ];
        let mut sent: Vec<Vec<Record>> = Vec::new();
        // Windows takes ctrl down and 'a' down, then blocks (3 of 5 records).
        let mut first = true;
        let r = drive(
            &events,
            SCREEN,
            &no_layout,
            &mut held,
            &mut |b| {
                sent.push(b.to_vec());
                if std::mem::take(&mut first) { 2 } else { b.len() }
            },
            &mut |_| {},
        );
        assert!(r.unwrap_err().contains("released"));
        assert!(held.is_empty());
        let release = &sent[1];
        assert_eq!(
            release,
            &vec![
                Record::Key {
                    vk: 0,
                    scan: 'a' as u16,
                    flags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                },
                Record::Key {
                    vk: 0xA2,
                    scan: 0,
                    flags: KEYEVENTF_KEYUP
                },
                Record::Key {
                    vk: 0xA0,
                    scan: 0,
                    flags: KEYEVENTF_KEYUP
                },
            ],
            "the half-typed 'a', then ctrl and shift in reverse order"
        );
        // A batch with an unknown key is refused before anything is sent.
        let mut calls = 0;
        assert!(
            drive(
                &[PlannedEvent::KeyDown { key: "hyper".into() }],
                SCREEN,
                &no_layout,
                &mut held,
                &mut |_| {
                    calls += 1;
                    0
                },
                &mut |_| {}
            )
            .is_err()
        );
        assert_eq!(calls, 0);
    }

    #[test]
    fn private_mode_drive_stays_on_the_target() {
        let on = |x: f64, _y: f64| x < 500.0; // the target's window covers x < 500
        let click = |x| {
            [
                PlannedEvent::MouseMove { x, y: 10.0 },
                PlannedEvent::MouseDown { button: Button::Left },
                PlannedEvent::MouseUp { button: Button::Left },
            ]
        };
        assert!(require_on_target(&click(100.0), (900.0, 0.0), &on, true).is_ok());
        assert!(require_on_target(&click(100.0), (900.0, 0.0), &on, false).is_err());
        assert_eq!(
            require_on_target(&click(800.0), (100.0, 0.0), &on, true),
            Err("off_target_window".into())
        );
        // A press where the pointer already is: checked at the cursor.
        assert!(
            require_on_target(
                &[PlannedEvent::MouseDown { button: Button::Left }],
                (900.0, 0.0),
                &on,
                true
            )
            .is_err()
        );
        assert!(require_on_target(&[PlannedEvent::Scroll { dx: 0, dy: 1 }], (100.0, 0.0), &on, true).is_ok());
        // A drag that leaves the window is refused as a whole.
        let drag = [
            PlannedEvent::MouseMove { x: 100.0, y: 10.0 },
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseMove { x: 700.0, y: 10.0 },
            PlannedEvent::MouseUp { button: Button::Left },
        ];
        assert!(require_on_target(&drag, (0.0, 0.0), &on, true).is_err());
        // Keys only while the target is in front; letting go always works.
        let typing = [PlannedEvent::Unicode { text: "hi".into() }];
        assert!(require_on_target(&typing, (0.0, 0.0), &on, false).is_err());
        assert!(
            require_on_target(
                &[
                    PlannedEvent::KeyUp { key: "control".into() },
                    PlannedEvent::MouseUp { button: Button::Left }
                ],
                (900.0, 0.0),
                &on,
                false
            )
            .is_ok()
        );
    }

    #[test]
    fn unicode_newlines_and_tabs_emit_virtual_keys() {
        let got = records(
            &[PlannedEvent::Unicode {
                text: "a\r\nb\tc".into(),
            }],
            [0, 0, 1920, 1080],
        )
        .unwrap();
        let key = |vk, flags| Record::Key { vk, scan: 0, flags };
        let unit = |c: u8, flags| Record::Key {
            vk: 0,
            scan: c as u16,
            flags: KEYEVENTF_UNICODE | flags,
        };
        assert_eq!(
            got,
            vec![
                unit(b'a', 0),
                unit(b'a', KEYEVENTF_KEYUP),
                key(VK_RETURN, 0),
                key(VK_RETURN, KEYEVENTF_KEYUP),
                unit(b'b', 0),
                unit(b'b', KEYEVENTF_KEYUP),
                key(VK_TAB, 0),
                key(VK_TAB, KEYEVENTF_KEYUP),
                unit(b'c', 0),
                unit(b'c', KEYEVENTF_KEYUP),
            ]
        );
    }
}
