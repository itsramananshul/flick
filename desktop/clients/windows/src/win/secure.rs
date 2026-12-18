//! Where the password fields of the windows in a picture are: UI Automation
//! finds them by their own mark (IsPassword), only their places are read,
//! never what is in them. [`crate::mask`] decides what is painted over.
//!
//! As on the Mac, the field with the keyboard fails closed: a focused
//! password field whose place cannot be read holds the picture back, and so
//! does a window in front that cannot say what has the keyboard. The other
//! windows are asked as well as they answer: one that does not answer in
//! time keeps the fields it was last seen with.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_ACCESSDENIED, HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, RGN_ERROR};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    TreeScope_Subtree, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
    UIA_IsPasswordPropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GA_ROOT, GUITHREADINFO, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetForegroundWindow, GetGUIThreadInfo,
    GetLayeredWindowAttributes, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, LAYERED_WINDOW_ATTRIBUTES_FLAGS,
    LWA_COLORKEY, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT,
};
use windows::core::Interface;

use super::ax::{DESKTOP_CLASSES, FLICK_CLASS, PAGE_CLASS, TASKBAR_CLASSES};
use super::probe;
use crate::frame::Bgra;
use crate::mask::{self, Rect, Window};
use crate::winlist::{self, RawWindow};

/// The focused password field says no place.
pub const NO_BOUNDS: &str = "frame held: focused password field has no bounds";
/// What has the keyboard could not be asked.
pub const UNKNOWN: &str = "frame held: the focused element may be a password field and could not be checked";
/// A field is on the move, or a page still builds its accessibility tree.
pub const MOVING: &str = "frame held: a password field is moving";

/// Windows asks for an administrator on a screen of its own.
pub const ADMINISTRATOR: &str = "frame held: Windows asks for an administrator, only the user can answer";

/// One window's answer may take this long.
const ANSWER: u32 = 1000;
const SLIVER: i32 = 3;
/// Chromium builds a page's tree after the first question; a page without
/// one for this long has none.
const PAGE_WAIT: Duration = Duration::from_millis(1500);
/// A tree that was only just built runs behind the page for a moment.
const PAGE_YOUNG: Duration = Duration::from_millis(250);

/// What was asked of one window, and how it looked then.
struct Asked {
    at: Rect,
    fields: Vec<Rect>,
    glance: Option<u64>,
    /// The picture it last looked different in, and when it was last asked.
    changed: Instant,
    asked: Instant,
}

/// The picture the questions are about.
#[derive(Clone, Copy)]
pub struct Shot<'a> {
    pub image: &'a Bgra,
    pub origin: [i32; 2],
    pub taken: Instant,
}

/// To ask from a second thread while the first one waits for it.
pub struct Movable<'a>(pub &'a mut Fields);
// SAFETY: the process's COM apartment is multithreaded (win::init), where UI
// Automation's client objects may be called from any thread; the borrow is
// exclusive, so only one uses them at a time.
unsafe impl Send for Movable<'_> {}

impl Movable<'_> {
    /// The windows that look different in the picture taken at `taken`.
    pub fn read_changed(self, windows: &[Window], taken: Instant) -> (Vec<Window>, Option<&'static str>) {
        let changed = windows.iter().filter(|w| self.0.last.get(&w.hwnd).is_some_and(|l| l.changed == taken));
        let changed: Vec<isize> = changed.map(|w| w.hwnd).collect();
        if changed.is_empty() { (Vec::new(), None) } else { self.0.read(None, &[], Some(&changed)) }
    }
}

pub struct Fields {
    uia: IUIAutomation,
    password: IUIAutomationCondition,
    document: IUIAutomationCondition,
    cache: IUIAutomationCacheRequest,
    /// Windows with a page in them: since when it is asked for, and since when
    /// it is there. None: there, and not new.
    pages: HashMap<isize, Option<(Instant, Option<Instant>)>>,
    last: HashMap<isize, Asked>,
}

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("uia: {what}: {e}")
}

fn rect(r: RECT) -> Rect {
    [r.left, r.top, r.right, r.bottom]
}

fn empty(r: &Rect) -> bool {
    r[2] <= r[0] || r[3] <= r[1]
}

impl Fields {
    pub fn new() -> Result<Fields, String> {
        // SAFETY: COM is initialized (MTA) by win::init.
        unsafe {
            let uia: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(err("CUIAutomation8"))?;
            uia.SetConnectionTimeout(ANSWER).map_err(err("timeout"))?;
            uia.SetTransactionTimeout(ANSWER).map_err(err("timeout"))?;
            let uia: IUIAutomation = uia.cast().map_err(err("CUIAutomation"))?;
            let is = |p, v| uia.CreatePropertyCondition(p, &v).map_err(err("condition"));
            let password = is(UIA_IsPasswordPropertyId, true.into())?;
            let document = is(UIA_ControlTypePropertyId, UIA_DocumentControlTypeId.0.into())?;
            let cache = uia.CreateCacheRequest().map_err(err("cache request"))?;
            for p in [UIA_BoundingRectanglePropertyId, UIA_IsPasswordPropertyId] {
                cache.AddProperty(p).map_err(err("cache property"))?;
            }
            Ok(Fields {
                uia,
                password,
                document,
                cache,
                pages: HashMap::new(),
                last: HashMap::new(),
            })
        }
    }

    /// The windows in the picture, front to back, with their password fields
    /// (no picture: all that are on screen, asked anew).
    /// `only`: just this app's, all of them (Private mode shows no other).
    /// With them why the picture must be held back, if it must.
    /// `before`: where they were right before the picture was taken.
    pub fn read(
        &mut self,
        shot: Option<Shot>,
        before: &[RawWindow],
        only: Option<&[isize]>,
    ) -> (Vec<Window>, Option<&'static str>) {
        let mut out: Vec<Window> = Vec::new();
        // SAFETY: a plain query.
        let front = unsafe { GetForegroundWindow() };
        let mut waits = false;
        let raws = probe::raw_windows();
        for raw in raws.iter().filter(|w| w.on_screen()) {
            if only.is_some_and(|o| !o.contains(&raw.hwnd)) || raw.class == FLICK_CLASS {
                continue;
            }
            let mut window = Window {
                hwnd: raw.hwnd,
                rect: raw.bounds,
                before: before.iter().find(|w| w.hwnd == raw.hwnd).map_or(raw.bounds, |w| w.bounds),
                covers: covers(raw),
                fields: Vec::new(),
            };
            let class = raw.class.as_str();
            let shell = TASKBAR_CLASSES.contains(&class) || DESKTOP_CLASSES.contains(&class);
            // (A strip of a pixel or two beside the window in front shows nothing.)
            let inside = shot.map_or(Some(raw.bounds), |s| {
                let (w, h) = (s.image.width as i32, s.image.height as i32);
                mask::intersect(raw.bounds, [s.origin[0], s.origin[1], s.origin[0] + w, s.origin[1] + h])
            });
            let shows = inside.is_some_and(|r| {
                mask::showing(r, &out).iter().any(|p| p[2] - p[0] > SLIVER && p[3] - p[1] > SLIVER)
            });
            if !shell && shows {
                let (_, root) = winlist::owner(raw);
                waits |= self.page_wait(raw.hwnd, root);
                let glance = shot.and_then(|s| mask::glance(s.image, s.origin, raw.bounds, &out));
                window.fields = self.fields(raw, root, glance, shot.map(|s| s.taken));
            }
            out.push(window);
        }
        self.pages.retain(|h, _| raws.iter().any(|w| w.hwnd == *h));
        self.last.retain(|h, _| raws.iter().any(|w| w.hwnd == *h));
        let mut hold = waits.then_some(MOVING);
        match self.focused(front) {
            Ok(Some((hwnd, field))) => {
                if let Some(w) = out.iter_mut().find(|w| w.hwnd == hwnd)
                    && !w.fields.contains(&field)
                {
                    w.fields.push(field);
                }
            }
            Ok(None) => {}
            Err(why) => hold = Some(why),
        }
        (out, hold)
    }

    fn fields(&mut self, raw: &RawWindow, root: isize, glance: Option<u64>, taken: Option<Instant>) -> Vec<Rect> {
        let asked = Instant::now();
        let last = self.last.get(&raw.hwnd);
        let same = last.filter(|l| glance.is_none() || (l.glance == glance && l.at == raw.bounds));
        // As it was when it was last asked, and the answer was not behind.
        if let Some(l) = same
            && taken.is_some()
            && glance.is_some()
            && l.asked.duration_since(l.changed) >= mask::SETTLE
        {
            return l.fields.clone();
        }
        let changed = same.map_or(taken.unwrap_or(asked), |l| l.changed);
        let glance = glance.or(last.and_then(|l| l.glance));
        // SAFETY: plain UIA reads; a window closed in between answers an error.
        let found = unsafe {
            self.uia
                .ElementFromHandle(probe::hwnd(root))
                .and_then(|e| e.FindAllBuildCache(TreeScope_Subtree, &self.password, &self.cache))
                .and_then(|all| {
                    (0..all.Length()?)
                        .map(|i| all.GetElement(i)?.CachedBoundingRectangle().map(rect))
                        // On its way onto the page or off it: without a place.
                        .filter(|r| !r.as_ref().is_ok_and(empty))
                        .collect::<windows::core::Result<Vec<Rect>>>()
                })
        };
        match found {
            Ok(fields) => {
                let at = raw.bounds;
                self.last.insert(raw.hwnd, Asked { at, fields: fields.clone(), glance, changed, asked });
                fields
            }
            // It did not answer: where they last were in it.
            Err(_) => self.last.get(&raw.hwnd).map_or(Vec::new(), |l| {
                let (x, y) = (raw.bounds[0] - l.at[0], raw.bounds[1] - l.at[1]);
                l.fields.iter().map(|f| [f[0] + x, f[1] + y, f[2] + x, f[3] + y]).collect()
            }),
        }
    }

    /// A page in this window whose tree is not there yet, for a while.
    fn page_wait(&mut self, hwnd: isize, root: isize) -> bool {
        let (since, came) = match self.pages.get(&hwnd) {
            Some(None) => return false,
            Some(Some(t)) => *t,
            None if probe::has_child(probe::hwnd(hwnd), PAGE_CLASS) => (Instant::now(), None),
            None => return false,
        };
        // SAFETY: as in `fields`.
        let there = came.is_some()
            || unsafe {
                self.uia
                    .ElementFromHandle(probe::hwnd(root))
                    .and_then(|e| e.FindFirst(TreeScope_Subtree, &self.document))
                    .is_ok()
            };
        // Just there: the rest of it may still come. At the first question:
        // another program had it built before, so one more look is enough.
        let first = !self.pages.contains_key(&hwnd);
        let came = came.or(there.then(Instant::now));
        let wait = match came {
            None => since.elapsed() < PAGE_WAIT,
            Some(t) => !first && t.elapsed() < PAGE_YOUNG,
        };
        self.pages.insert(hwnd, wait.then_some((since, came)));
        wait || (there && first)
    }

    /// The password field with the keyboard, and the window it is in.
    fn focused(&self, front: HWND) -> Result<Option<(isize, Rect)>, &'static str> {
        if front.0.is_null() || probe::class_name(front) == FLICK_CLASS {
            return Ok(None); // nothing has it (the lock screen, between two windows), or Flick
        }
        let root = front.0 as isize;
        // A classic field tells it by its style, also one of an app that runs
        // as administrator.
        if let Some(h) = keyboard_window(front)
            && probe::class_name(h).to_ascii_lowercase().contains("edit")
        {
            let mut r = RECT::default();
            // SAFETY: plain queries with a valid out pointer.
            let (style, placed) = unsafe { (GetWindowLongPtrW(h, GWL_STYLE), GetWindowRect(h, &mut r)) };
            if style & ES_PASSWORD as isize == 0 {
                return Ok(None);
            }
            return match rect(r) {
                r if placed.is_ok() && !empty(&r) => Ok(Some((root, r))),
                _ => Err(NO_BOUNDS),
            };
        }
        // SAFETY: plain UIA reads.
        let e = match unsafe { self.uia.GetFocusedElementBuildCache(&self.cache) } {
            Ok(e) => e,
            // An app that runs as administrator answers nobody.
            Err(e) if e.code() == E_ACCESSDENIED => return Ok(None),
            Err(_) => return Err(UNKNOWN),
        };
        // SAFETY: both were asked for with the element.
        let (password, place) = unsafe { (e.CachedIsPassword(), e.CachedBoundingRectangle()) };
        if !password.map_err(|_| UNKNOWN)?.as_bool() {
            return Ok(None);
        }
        match place.map(rect) {
            Ok(r) if !empty(&r) => Ok(Some((root, r))),
            _ => Err(NO_BOUNDS),
        }
    }
}

/// The child window that has the keyboard in this one.
fn keyboard_window(front: HWND) -> Option<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized struct; a stale handle gives thread 0 (the front one).
    unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(front, None), &mut info) }.ok()?;
    // SAFETY: a plain query.
    let same = unsafe { GetAncestor(info.hwndFocus, GA_ROOT) } == front;
    (same && !info.hwndFocus.0.is_null()).then_some(info.hwndFocus)
}

/// Nothing under this window shows through it.
fn covers(w: &RawWindow) -> bool {
    let h = probe::hwnd(w.hwnd);
    // SAFETY: plain queries; a stale handle answers zero.
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 || GetWindowRgnBox(h, &mut RECT::default()) != RGN_ERROR {
            return false;
        }
        if ex & WS_EX_LAYERED.0 != 0 {
            let (mut alpha, mut flags) = (0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS::default());
            return GetLayeredWindowAttributes(h, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && alpha == 255
                && flags & LWA_COLORKEY != LWA_COLORKEY;
        }
        // Drawn by the app itself, perhaps with holes: an overlay, unless it
        // has the frame of an ordinary window.
        ex & WS_EX_NOREDIRECTIONBITMAP.0 == 0
            || GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0
            || TASKBAR_CLASSES.contains(&w.class.as_str())
    }
}
