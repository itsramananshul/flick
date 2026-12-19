//! Plain Win32 plumbing shared by Flick's windows: one window class, popup
//! creation, click-through, capture exclusion, monitors and DPI, the
//! clipboard and text-field keys.
//!
//! Input is handled in the app's message loop before dispatch, so the window
//! procedure only answers what Windows sends (activation, hit tests, DPI) and
//! re-posts what the loop must see.

use super::field::{Field, Key};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW,
                WTSRegisterSessionNotification, WTSSessionInfoEx,
            },
            Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{GetKeyState, GetLastInputInfo, LASTINPUTINFO, SetFocus, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

pub const CLASS: PCWSTR = w!("FlickWindow");
/// Posted by the window procedure: re-measure (DPI, displays, settings).
pub const WM_APP_LAYOUT: u32 = WM_APP + 1;
/// The tray icon's callback, as sent by the shell.
pub const WM_APP_TRAY: u32 = WM_APP + 2;
/// The tray callback re-posted for the loop.
pub const WM_APP_TRAY_POSTED: u32 = WM_APP + 3;
/// A window's close box: the loop decides.
pub const WM_APP_BIND: u32 = WM_APP + 8;
pub const WM_APP_CLOSE: u32 = WM_APP + 4;
/// A control of Settings > Link was pressed, or changed through UI
/// Automation: its window is in the lParam.
pub const WM_APP_LINK: u32 = WM_APP + 9;
/// The ids of those controls: buttons and fields.
pub const LINK_BUTTON: usize = 600;
pub const LINK_FIELD: usize = 601;
const LINK_TYPED: usize = LINK_FIELD | (EN_CHANGE as usize) << 16;
/// The PC was locked or unlocked, sleeps or is awake again (`Away`).
pub const WM_APP_AWAY: u32 = WM_APP + 5;

/// What `WM_APP_AWAY` says, in its wParam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Away {
    Locked,
    Unlocked,
    Asleep,
    Awake,
}

impl Away {
    pub fn of(wparam: WPARAM) -> Option<Away> {
        [Away::Locked, Away::Unlocked, Away::Asleep, Away::Awake].into_iter().find(|a| *a as usize == wparam.0)
    }
}

/// Windows tells this window when the PC is locked and unlocked.
pub fn watch_lock(hwnd: HWND) -> bool {
    // SAFETY: a live window of this thread.
    unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok()
}

/// The PC is locked now (for a Flick that starts while it is).
pub fn locked() -> bool {
    /// WTS_SESSIONSTATE_LOCK.
    const LOCK: i32 = 0;
    let (mut data, mut len) = (PWSTR::null(), 0);
    // SAFETY: Windows hands out a block of `len` bytes, read only when it
    // holds the whole struct and freed here.
    unsafe {
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut data, &mut len).is_err() {
            return false;
        }
        let info = data.0.cast::<WTSINFOEXW>();
        let locked = len as usize >= size_of::<WTSINFOEXW>()
            && (*info).Level == 1
            && (*info).Data.WTSInfoExLevel1.SessionFlags == LOCK;
        WTSFreeMemory(data.0.cast());
        locked
    }
}

/// How long ago the keyboard or the pointer was used, in this session.
pub fn input_idle() -> std::time::Duration {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: fills a plain struct; both clocks are 32-bit milliseconds.
    unsafe {
        if !GetLastInputInfo(&mut l).as_bool() {
            return std::time::Duration::ZERO;
        }
        std::time::Duration::from_millis(GetTickCount().wrapping_sub(l.dwTime) as u64)
    }
}

thread_local! {
    /// `set_text` runs: a field's change is Flick's own.
    static SETTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Set a control's text. A field does not report it as a change.
pub fn set_text(hwnd: HWND, s: &str) {
    SETTING.set(true);
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetWindowTextW(hwnd, &windows::core::HSTRING::from(s));
    }
    SETTING.set(false);
}

/// A control's text.
pub fn text_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 2 * super::field::MAX_CHARS];
    // SAFETY: a live window of this thread; the buffer's length goes along.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: plain calls for a live window, from its own thread.
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                if ex & WS_EX_NOACTIVATE.0 != 0 {
                    return LRESULT(MA_NOACTIVATE as isize);
                }
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                let _ = PostMessageW(Some(hwnd), WM_APP_LAYOUT, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            WM_WTSSESSION_CHANGE | WM_POWERBROADCAST => {
                let away = match (msg, wparam.0 as u32) {
                    (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some(Away::Locked),
                    (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some(Away::Unlocked),
                    (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some(Away::Asleep),
                    (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => Some(Away::Awake),
                    _ => None,
                };
                if let Some(a) = away {
                    let _ = PostMessageW(Some(hwnd), WM_APP_AWAY, WPARAM(a as usize), LPARAM(0));
                }
            }
            WM_APP_TRAY => {
                let _ = PostMessageW(Some(hwnd), WM_APP_TRAY_POSTED, wparam, lparam);
                return LRESULT(0);
            }
            WM_COMMAND if (500..517).contains(&wparam.0) && lparam.0 != 0 => {
                let _ = PostMessageW(Some(hwnd), WM_APP_BIND, WPARAM(wparam.0 - 500), LPARAM(0));
                return LRESULT(0);
            }
            WM_COMMAND if matches!(wparam.0, LINK_BUTTON | LINK_TYPED) && lparam.0 != 0 => {
                if !SETTING.get() {
                    let _ = PostMessageW(Some(hwnd), WM_APP_LINK, WPARAM(0), lparam);
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = PostMessageW(Some(hwnd), WM_APP_CLOSE, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// Register the class once.
pub fn register() -> Result<(), String> {
    // SAFETY: a static class description.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let icon = |x, y| {
            // MAKEINTRESOURCEW(1) selects the icon group in build.rs.
            LoadImageW(
                Some(module.into()), PCWSTR(1 as *const u16), IMAGE_ICON,
                GetSystemMetrics(x), GetSystemMetrics(y), LR_SHARED,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default()
        };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hIcon: icon(SM_CXICON, SM_CYICON),
            hIconSm: icon(SM_CXSMICON, SM_CYSMICON),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err("Could not register the window class.".into());
        }
    }
    Ok(())
}

pub fn create(ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, title: PCWSTR, r: RECT) -> Result<HWND, String> {
    // SAFETY: the class is registered; the handle is owned by this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        CreateWindowExW(
            ex,
            CLASS,
            title,
            style,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| format!("Could not create a window: {e}"))
    }
}

/// An always-on-top, never-activated overlay window for composition content.
pub fn overlay(title: PCWSTR, through: bool) -> Result<HWND, String> {
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
    if through {
        ex |= WS_EX_TRANSPARENT;
    }
    let hwnd = create(ex, WS_POPUP, title, RECT { left: 0, top: 0, right: 1, bottom: 1 })?;
    // A layered window with no redirection bitmap: fully opaque layering, the
    // compositor draws everything.
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
    }
    Ok(hwnd)
}

/// Clicks pass through the window (to whatever is under it) or not.
pub fn set_through(hwnd: HWND, through: bool) {
    // SAFETY: style bits of a live window of this thread.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_TRANSPARENT.0 as isize;
        let next = if through { ex | bit } else { ex & !bit };
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

/// Leave Flick's own windows out of screen capture (the brain's frames and
/// screenshots) unless `capturable`.
pub fn exclude_from_capture(hwnd: HWND, capturable: bool) {
    if !capturable {
        // SAFETY: a live top-level window of this process.
        let _ = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
    }
}

pub fn place(hwnd: HWND, r: RECT, show: bool) {
    let flags = SWP_NOACTIVATE | if show { SWP_SHOWWINDOW } else { SET_WINDOW_POS_FLAGS(0) };
    // SAFETY: a live window of this thread.
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, flags) };
}

pub fn hide(hwnd: HWND) {
    // SAFETY: a live window of this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
}

pub fn scale_of(hwnd: HWND) -> f32 {
    // SAFETY: a live window.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1. } else { dpi as f32 / 96. }
}

/// A monitor's full rectangle, its work area and its scale (pixels per DIP).
#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub full: RECT,
    pub work: RECT,
    pub scale: f32,
}

fn monitor(m: windows::Win32::Graphics::Gdi::HMONITOR) -> Monitor {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dx, mut dy) = (96, 96);
    // SAFETY: out pointers valid for the calls.
    unsafe {
        let _ = GetMonitorInfoW(m, &mut info);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    Monitor { full: info.rcMonitor, work: info.rcWork, scale: dx.max(48) as f32 / 96. }
}

pub fn primary() -> Monitor {
    // SAFETY: plain query.
    monitor(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

pub fn monitor_at(x: i32, y: i32) -> Monitor {
    // SAFETY: plain query.
    monitor(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: valid out pointer.
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: valid out pointer, live window.
    let _ = unsafe { GetWindowRect(hwnd, &mut r) };
    r
}

/// Make `hwnd` the keyboard target after the user clicked it.
pub fn activate(hwnd: HWND) {
    // SAFETY: the user just clicked this window, so it may take focus.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

/// The executable name (no extension) of the app in front, if it is not
/// Flick: the app a Drive session acts on.
pub fn front_app() -> Option<String> {
    // SAFETY: plain queries; the process handle is closed below.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = std::path::Path::new(&path).file_stem()?.to_string_lossy().to_lowercase();
        // The shell and Flick's own helpers are not an app to act on.
        (!matches!(name.as_str(), "explorer" | "searchhost" | "startmenuexperiencehost" | "shellexperiencehost"))
            .then_some(name)
    }
}

const CF_UNICODETEXT: u32 = 13;

pub fn paste(hwnd: HWND) -> Option<String> {
    // SAFETY: the clipboard is opened and closed on every path; the global
    // memory is locked only while read.
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 && n < 1 << 20 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

pub fn copy(hwnd: HWND, s: &str) {
    let utf16: Vec<u16> = s.encode_utf16().chain([0]).collect();
    // SAFETY: the clipboard owns the memory once SetClipboardData succeeds.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, utf16.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(utf16.as_ptr(), p, utf16.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// What a key did to a focused text field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Ignored,
    Changed,
    Submit,
    Cancel,
    Next,
}

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: plain query.
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Whether a Ctrl key is down.
pub fn ctrl_down() -> bool {
    down(VK_CONTROL)
}

/// Apply WM_KEYDOWN / WM_CHAR to `field`.
pub fn edit(field: &mut Field, msg: &MSG) -> Edit {
    let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
    match msg.message {
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
            let key = match vk {
                VK_LEFT => Some(Key::Left),
                VK_RIGHT => Some(Key::Right),
                VK_HOME => Some(Key::Home),
                VK_END => Some(Key::End),
                VK_BACK => Some(Key::Backspace),
                VK_DELETE => Some(Key::Delete),
                VK_RETURN => return Edit::Submit,
                VK_ESCAPE => return Edit::Cancel,
                VK_TAB => return Edit::Next,
                _ if ctrl && vk.0 == b'A' as u16 => Some(Key::SelectAll),
                _ if ctrl && vk.0 == b'V' as u16 => {
                    return match paste(msg.hwnd) {
                        Some(s) if field.insert(&s) => Edit::Changed,
                        _ => Edit::Ignored,
                    };
                }
                _ if ctrl && vk.0 == b'C' as u16 => {
                    if let Some(s) = field.copy() {
                        copy(msg.hwnd, &s);
                    }
                    return Edit::Ignored;
                }
                _ if ctrl && vk.0 == b'X' as u16 => {
                    return match field.cut() {
                        Some(s) => {
                            copy(msg.hwnd, &s);
                            Edit::Changed
                        }
                        None => Edit::Ignored,
                    };
                }
                _ => None,
            };
            match key {
                Some(k) if field.key(k, shift, ctrl) => Edit::Changed,
                _ => Edit::Ignored,
            }
        }
        WM_CHAR => {
            let c = msg.wParam.0 as u32;
            // Control characters arrive as keys above.
            if c < 0x20 || c == 0x7F {
                return Edit::Ignored;
            }
            match char::from_u32(c) {
                Some(ch) if field.insert(ch.encode_utf8(&mut [0; 4])) => Edit::Changed,
                _ => Edit::Ignored,
            }
        }
        _ => Edit::Ignored,
    }
}

/// Client coordinates from a mouse message's LPARAM.
pub fn mouse_xy(lparam: LPARAM) -> (i32, i32) {
    let v = lparam.0 as u32;
    ((v & 0xFFFF) as i16 as i32, (v >> 16) as i16 as i32)
}

/// A plain, solid window under Flick's windows, so screenshots of the
/// `--demo` stills show Flick on a neutral background and nothing of the
/// user's screen. `rgb` is 0xRRGGBB.
pub fn backdrop(r: RECT, rgb: u32) -> Result<HWND, String> {
    extern "system" fn plain(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: default handling for a live window.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    use windows::Win32::{Foundation::COLORREF, Graphics::Gdi::{CreateSolidBrush, HBRUSH}};
    // SAFETY: a class registered once with a solid brush; the window is owned
    // by this thread.
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let bgr = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
        let brush: HBRUSH = CreateSolidBrush(COLORREF(bgr));
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(plain),
            hInstance: module.into(),
            hbrBackground: brush,
            lpszClassName: w!("FlickBackdrop"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("FlickBackdrop"),
            w!("Flick backdrop"),
            WS_POPUP,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(hwnd)
    }
}