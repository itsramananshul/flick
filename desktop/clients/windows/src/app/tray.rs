//! The tray icon and its menu.

use super::wnd::{self, WM_APP_TRAY};
use flick_client_core::protocol::Mode;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT},
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NOTIFYICON_VERSION_4,
                NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

pub const ASK: usize = 1;
pub const GUIDE: usize = 2;
pub const DRIVE: usize = 4;
pub const FULL_ACCESS: usize = 5;
pub const SETTINGS: usize = 6;
pub const QUIT: usize = 7;
pub const MIC: usize = 8;
pub const PAUSE: usize = 9;
pub const STOP: usize = 10;

pub struct Tray {
    hwnd: HWND,
}

fn icon(hwnd: HWND) -> HICON {
    // SAFETY: our tray window borrows the class's shared small icon.
    let small = unsafe { HICON(GetClassLongPtrW(hwnd, GCLP_HICONSM) as _) };
    if !small.is_invalid() {
        return small;
    }
    // The brand icon next to the executable (the MSI puts it in bin\).
    let path = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("flick.ico")));
    // SAFETY: plain resource loads; failure falls back to the stock icon.
    unsafe {
        if let Some(p) = path.filter(|p| p.is_file()) {
            let p = HSTRING::from(p.as_os_str());
            if let Ok(h) = LoadImageW(None, &p, IMAGE_ICON, 0, 0, LR_LOADFROMFILE | LR_DEFAULTSIZE) {
                return HICON(h.0);
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

impl Tray {
    pub fn new() -> Result<Self, String> {
        // A hidden message window owns the icon.
        let hwnd = wnd::create(
            WINDOW_EX_STYLE(0),
            WS_OVERLAPPED,
            w!("Flick tray"),
            windows::Win32::Foundation::RECT::default(),
        )?;
        let mut data = Self::data(hwnd);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = WM_APP_TRAY;
        data.hIcon = icon(hwnd);
        let tip: Vec<u16> = "Flick".encode_utf16().collect();
        data.szTip[..tip.len()].copy_from_slice(&tip);
        // SAFETY: a filled-in structure for our own window.
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return Err("Could not add the tray icon.".into());
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
        Ok(Self { hwnd })
    }

    fn data(hwnd: HWND) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// With NOTIFYICON_VERSION_4 the event is the low word of LPARAM.
    pub fn event(lparam: LPARAM) -> u32 {
        (lparam.0 as u32) & 0xFFFF
    }

    /// Show the menu at the pointer and return the chosen item (0: none).
    pub fn menu(&self, mode: Mode, full_access: bool, mic: bool, settings: &super::settings::Settings) -> usize {
        let keys = settings.keys();
        let label = |name: &str, i: usize| {
            HSTRING::from(if keys[i] == super::bindings::OFF {
                name.to_owned()
            } else {
                format!("{name}\t{}", keys[i].label())
            })
        };
        let item = |m: HMENU, id: usize, text: PCWSTR, checked: bool| {
            let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
            // SAFETY: a live menu of this thread.
            let _ = unsafe { AppendMenuW(m, flags, id, text) };
        };
        // SAFETY: the menu is destroyed below; TrackPopupMenu needs this
        // window in front so the menu closes on an outside click.
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return 0 };
            for (id, name, i) in [
                (ASK, "Ask Flick", 1),
                (MIC, "Microphone", 0),
                (PAUSE, "Pause or continue", 2),
                (STOP, "Stop everything", 3),
            ] {
                item(m, id, PCWSTR(label(name, i).as_ptr()), id == MIC && mic);
            }
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            item(m, GUIDE, w!("Guide: point the way"), mode == Mode::Guide);
            item(m, DRIVE, w!("Drive: use the mouse and keyboard"), mode == Mode::Drive);
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            item(m, FULL_ACCESS, w!("Full access (never ask first)"), full_access);
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            item(m, SETTINGS, w!("Settings\u{2026}"), false);
            item(m, QUIT, w!("Quit Flick"), false);
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                p.x,
                p.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(m);
            chosen.0 as usize
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let data = Self::data(self.hwnd);
        // SAFETY: removes our own icon.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(all(test, target_env = "msvc"))]
#[test]
fn taskbar_and_tray_use_the_embedded_icons() {
    wnd::register().unwrap();
    // Hidden window only. No tray entry or taskbar button.
    let hwnd = wnd::create(WINDOW_EX_STYLE(0), WS_OVERLAPPED, w!("Icon test"), Default::default()).unwrap();
    // SAFETY: handles belong to this thread's window and its class.
    unsafe {
        let large = GetClassLongPtrW(hwnd, GCLP_HICON);
        let small = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        assert_ne!(large, 0);
        assert_ne!(small, 0);
        assert_eq!(icon(hwnd).0 as usize, small);
        DestroyWindow(hwnd).unwrap();
    }
}
