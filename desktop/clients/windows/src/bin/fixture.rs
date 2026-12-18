//! FixtureApp for Windows: the end-to-end test's target. A borderless window
//! (no title bar, so its accessibility tree holds only these controls) with
//! a Name field, a Password field holding a known secret, and a button.
//! It prints `ready pid=N` once shown, `pressed name=TEXT` on every press of
//! the button, and exits by itself after two minutes. The line `menu` on its
//! input opens a classic popup menu (`menu open`, then `chose ITEM`). A
//! checked "Remember me" checkbox shows an on/off state.
//!
//! `flick-fixture cover` (or `cover-flick`) is a second window instead: a
//! topmost one that never takes the keyboard, over the fixture's button, of
//! another window class (or of Flick's own window class).
//!
//! `flick-fixture titled`: the same window with a title bar (and its Close
//! button), for the query at a point. `flick-fixture prompt`: that without
//! the password field, as Windows' own prompts look.

#[cfg(not(windows))]
fn main() {
    eprintln!("flick-fixture is a Win32 app; it runs on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let run = match std::env::args().nth(1).as_deref() {
        Some("cover") => app::cover(false),
        Some("cover-flick") => app::cover(true),
        Some("titled") => app::run(true, true),
        Some("prompt") => app::run(true, false),
        _ => app::run(false, true),
    };
    if let Err(e) = run {
        eprintln!("fixture: {e}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod app {
    use std::io::Write;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CreatePopupMenu, CreateWindowExW,
        DefWindowProcW, DestroyMenu, DispatchMessageW, ES_AUTOHSCROLL, ES_PASSWORD, GetDlgItem, GetMessageW,
        GetWindowTextW, HMENU, IDC_ARROW, KillTimer, LoadCursorW, MF_STRING, MSG, PostMessageW, PostQuitMessage,
        RegisterClassW, SW_SHOW, SW_SHOWNOACTIVATE, SendMessageW, SetForegroundWindow, SetTimer, ShowWindow,
        TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_COMMAND, WM_DESTROY,
        WM_ENTERMENULOOP, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_OVERLAPPEDWINDOW, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
    };
    use windows::core::{PCWSTR, w};

    pub const NAME_ID: i32 = 1;
    pub const PASSWORD_ID: i32 = 2;
    pub const BUTTON_ID: i32 = 3;
    pub const CHECK_ID: i32 = 4;
    /// The fixture's secret: the test checks it never leaves the client.
    pub const SECRET: &str = "fixture-secret-7f3a";
    const LIFETIME_MS: u32 = 120_000;
    /// The popup menu's items, by command id.
    pub const MENU: [(usize, &str); 2] = [(10, "Fixture copy"), (11, "Fixture paste")];

    fn say(line: &str) {
        println!("{line}");
        let _ = std::io::stdout().flush();
    }

    /// A classic popup menu (`#32768`) under the button, until an item is chosen.
    fn popup(hwnd: HWND) {
        // SAFETY: our own window and a menu this function owns.
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            for (id, name) in MENU {
                let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
                let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(wide.as_ptr()));
            }
            let _ = SetForegroundWindow(hwnd);
            let id = TrackPopupMenu(menu, TPM_RETURNCMD, 220, 270, None, hwnd, None).0 as usize;
            if let Some((_, name)) = MENU.iter().find(|(i, _)| *i == id) {
                say(&format!("chose {name}"));
            }
            let _ = DestroyMenu(menu);
        }
    }

    fn text(hwnd: HWND, id: i32) -> String {
        // SAFETY: a child of our own window; the buffer outlives the call.
        unsafe {
            let Ok(child) = GetDlgItem(Some(hwnd), id) else {
                return String::new();
            };
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(child, &mut buf);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_COMMAND
                if (wparam.0 & 0xFFFF) as i32 == BUTTON_ID && ((wparam.0 >> 16) & 0xFFFF) as u32 == BN_CLICKED =>
            {
                println!("pressed name={}", text(hwnd, NAME_ID));
                let _ = std::io::stdout().flush();
                LRESULT(0)
            }
            WM_APP => {
                popup(hwnd);
                LRESULT(0)
            }
            WM_ENTERMENULOOP => {
                say("menu open");
                LRESULT(0)
            }
            WM_TIMER => {
                // SAFETY: our own window and timer.
                unsafe {
                    let _ = KillTimer(Some(hwnd), 1);
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: default handling for everything else.
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn child(
        parent: HWND,
        class: PCWSTR,
        title: PCWSTR,
        style: u32,
        id: i32,
        rect: [i32; 4],
    ) -> windows::core::Result<HWND> {
        // SAFETY: a child window of our own top-level window.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                title,
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                rect[0],
                rect[1],
                rect[2],
                rect[3],
                Some(parent),
                Some(HMENU(id as isize as *mut _)),
                None,
                None,
            )
        }
    }

    pub fn run(titled: bool, password: bool) -> windows::core::Result<()> {
        // SAFETY: a plain Win32 window on this thread with its message loop.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = w!("FlickFixture");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Flick Fixture"),
                if titled {
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE
                } else {
                    WS_POPUP | WS_BORDER | WS_VISIBLE
                },
                120,
                120,
                440,
                200,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            child(hwnd, w!("STATIC"), w!("Name"), 0, 100, [12, 16, 80, 20])?;
            child(
                hwnd,
                w!("EDIT"),
                w!(""),
                (WS_BORDER | WS_TABSTOP).0 | ES_AUTOHSCROLL as u32,
                NAME_ID,
                [100, 12, 300, 26],
            )?;
            if password {
                child(hwnd, w!("STATIC"), w!("Password"), 0, 101, [12, 56, 80, 20])?;
                let secret: Vec<u16> = SECRET.encode_utf16().chain(Some(0)).collect();
                child(
                    hwnd,
                    w!("EDIT"),
                    PCWSTR(secret.as_ptr()),
                    (WS_BORDER | WS_TABSTOP).0 | (ES_PASSWORD | ES_AUTOHSCROLL) as u32,
                    PASSWORD_ID,
                    [100, 52, 300, 26],
                )?;
            }
            child(
                hwnd,
                w!("BUTTON"),
                w!("Press me"),
                WS_TABSTOP.0 | BS_PUSHBUTTON as u32,
                BUTTON_ID,
                [100, 110, 140, 34],
            )?;
            let check = child(
                hwnd,
                w!("BUTTON"),
                w!("Remember me"),
                WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32,
                CHECK_ID,
                [260, 114, 160, 26],
            )?;
            SendMessageW(check, BM_SETCHECK, Some(WPARAM(1)), None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            SetTimer(Some(hwnd), 1, LIFETIME_MS, None);
            // `menu` on stdin opens the popup menu, on this window's thread.
            let target = hwnd.0 as isize;
            std::thread::spawn(move || {
                for line in std::io::stdin().lines().map_while(Result::ok) {
                    if line.trim() == "menu" {
                        let _ = PostMessageW(Some(HWND(target as *mut _)), WM_APP, WPARAM(0), LPARAM(0));
                    }
                }
            });
            say(&format!("ready pid={}", std::process::id()));
            let mut msg = MSG::default();
            // 0 is WM_QUIT and -1 an error: both end the loop (never spin on -1).
            while flick_windows::hooks::pumped(GetMessageW(&mut msg, None, 0, 0).0)
                == flick_windows::hooks::Pumped::Message
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(())
    }

    /// A topmost window over the fixture's button that never takes the
    /// keyboard: of Flick's own window class when `flick`.
    pub fn cover(flick: bool) -> windows::core::Result<()> {
        // SAFETY: a plain Win32 window on this thread with its message loop.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = if flick {
                w!("FlickWindow")
            } else {
                w!("FlickFixtureCover")
            };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                w!("Flick Fixture cover"),
                WS_POPUP | WS_BORDER,
                180,
                210,
                260,
                90,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(hwnd), 1, LIFETIME_MS, None);
            say(&format!("ready pid={}", std::process::id()));
            let mut msg = MSG::default();
            while flick_windows::hooks::pumped(GetMessageW(&mut msg, None, 0, 0).0)
                == flick_windows::hooks::Pumped::Message
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(())
    }
}
