//! UI Automation on the bound target only: ElementFromHandleBuildCache on each
//! of the target's top-level windows with one cache request (control view,
//! subtree), then `uia::to_ax`. Field values are read afterwards for plain
//! text fields only; a password field, and anything under one, is never read.
//!
//! A Store app is read from its CoreWindow (winlist::owner), never from the
//! frame host that draws every Store app.
//!
//! Acting never touches the pointer: InvokePattern, TogglePattern,
//! SelectionItemPattern, ExpandCollapsePattern, ValuePattern.SetValue and
//! SetFocus on the element the session picked from the table, and as the last
//! press choice LegacyIAccessible DoDefaultAction (classic Win32 controls with
//! none of those patterns). One action is chosen in `uia::plan_act`; never a
//! password field.

use std::time::{Duration, Instant};

use flick_client_core::backend::{Accessibility, AxAction, Hit};
use flick_client_core::privacy::{AxNode, ScreenPart, TASKBAR_LAYER, TargetBinding};
use flick_client_core::protocol::{AxElement, AxFocus};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationElement9,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationTogglePattern, IUIAutomationValuePattern,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapsePatternId, UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId, UIA_InvokePatternId,
    UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_LegacyIAccessiblePatternId, UIA_NamePropertyId,
    UIA_FrameworkIdPropertyId, UIA_IsOffscreenPropertyId, UIA_LegacyIAccessibleDescriptionPropertyId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID, UIA_ProcessIdPropertyId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_TextPatternId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId,
    UIA_ValuePatternId,
};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetForegroundWindow, GetWindowLongPtrW, WS_CAPTION,
    WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::core::{BSTR, Interface};

use super::probe;
use crate::prompt::Prompt;
use crate::uia::{self, Patterns, UiaAct, UiaElement, property};
use crate::winlist::{self, RawWindow};

// The pure module's ids are the SDK's: checked when this compiles for Windows.
const _: () = {
    assert!(UIA_BoundingRectanglePropertyId.0 == property::BOUNDING_RECTANGLE);
    assert!(UIA_ProcessIdPropertyId.0 == property::PROCESS_ID);
    assert!(UIA_ControlTypePropertyId.0 == property::CONTROL_TYPE);
    assert!(UIA_NamePropertyId.0 == property::NAME);
    assert!(UIA_IsEnabledPropertyId.0 == property::IS_ENABLED);
    assert!(UIA_AutomationIdPropertyId.0 == property::AUTOMATION_ID);
    assert!(UIA_HelpTextPropertyId.0 == property::HELP_TEXT);
    assert!(UIA_IsPasswordPropertyId.0 == property::IS_PASSWORD);
    assert!(UIA_HasKeyboardFocusPropertyId.0 == property::HAS_KEYBOARD_FOCUS);
    assert!(UIA_IsOffscreenPropertyId.0 == property::IS_OFFSCREEN);
    assert!(UIA_FrameworkIdPropertyId.0 == property::FRAMEWORK_ID);
    assert!(UIA_LegacyIAccessibleDescriptionPropertyId.0 == property::DESCRIPTION);
    assert!(UIA_SelectionItemIsSelectedPropertyId.0 == property::IS_SELECTED);
    assert!(UIA_ToggleToggleStatePropertyId.0 == property::TOGGLE_STATE);
    assert!(UIA_SelectionItemPatternId.0 == property::SELECTION_ITEM_PATTERN);
    assert!(UIA_TogglePatternId.0 == property::TOGGLE_PATTERN);
};

/// The window class of every window Flick's app makes (app::wnd::CLASS).
pub(super) const FLICK_CLASS: &str = "FlickWindow";

/// The taskbar's windows: the main one, and one on every other display.
pub(super) const TASKBAR_CLASSES: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

/// The desktop and its icons: Explorer's windows, but no window of the app
/// "File Explorer".
pub(super) const DESKTOP_CLASSES: [&str; 2] = ["Progman", "WorkerW"];

/// The child window every Chromium draws a page in, in a browser and in any
/// app that shows one.
pub(super) const PAGE_CLASS: &str = "Chrome_RenderWidgetHostHWND";
/// How long a page's elements may take after they were first asked for.
const PAGE_WAIT: Duration = Duration::from_millis(40);
const PAGE_TRIES: usize = 5;
/// A window behind the one in front is read when it shows at one of this
/// many points in each direction.
const SAMPLES: i32 = 8;

/// How long `read_back` waits for posted keys to land in the field.
const READ_BACK_WAIT: Duration = Duration::from_millis(1500);
/// Characters read from the end of a document besides the typed text.
const READ_BACK_EXTRA: i32 = 400;
/// How long ctrl+l in a browser waits for the address field.
const ADDRESS_WAIT: Duration = Duration::from_millis(1500);

/// Bounds of one read, so a huge app cannot stall the session.
const MAX_NODES: usize = 3000;
const MAX_DEPTH: usize = 40;
/// Parents read above a focused field; a page's may have more.
const MAX_ABOVE: usize = 60;

fn err(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |e| format!("uia: {what}: {e}")
}

pub struct WinAx {
    uia: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    /// Live elements of the last read, indexed by `UiaElement::handle`.
    store: Vec<IUIAutomationElement>,
    last: Vec<UiaElement>,
    /// The processes of each part of the last whole-screen read, by layer.
    parts: Vec<(Option<&'static str>, Vec<u32>)>,
    /// Windows whose page never came: not waited for again.
    pageless: Vec<isize>,
    typed: Option<(TargetBinding, IUIAutomationElement)>,
}

impl WinAx {
    fn keyboard_target(&self, target: TargetBinding) -> Option<(AxFocus, IUIAutomationElement)> {
        if !super::front::in_front(target) || probe::start_time(target.pid) != Some(target.start_time) {
            return None;
        }
        // SAFETY: live UIA reads. Check ownership and password ancestry before
        // reading a name. A focused container does not identify a default action.
        unsafe {
            let e = self.uia.GetFocusedElement().ok()?;
            let walker = self.uia.ControlViewWalker().ok()?;
            let root = self.uia.GetRootElement().ok()?;
            let mut at = e.clone();
            let mut dialog = None;
            for _ in 0..MAX_DEPTH {
                if at.CurrentProcessId().ok()? as u32 != target.pid || at.CurrentIsPassword().ok()?.as_bool() {
                    return None;
                }
                if at.cast::<IUIAutomationElement9>().and_then(|d| d.CurrentIsDialog()).is_ok_and(|b| b.as_bool()) {
                    dialog = Some(at.clone());
                }
                at = walker.GetParentElement(&at).ok()?;
                if self.uia.CompareElements(&at, &root).ok()?.as_bool() {
                    let role = uia::role(e.CurrentControlType().ok()?.0);
                    if !matches!(role, "field" | "button" | "menuitem" | "checkbox" | "radio" | "link")
                        || !e.CurrentHasKeyboardFocus().ok()?.as_bool()
                        || !super::front::in_front(target)
                    {
                        return None;
                    }
                    let title = e.CurrentName().ok()?.to_string();
                    if title.trim().is_empty() || title.chars().count() > 256 {
                        return None;
                    }
                    let context = dialog.as_ref().map(Self::dialog_name);
                    return Some((AxFocus { role: role.into(), title, context, after_cmd: None }, e));
                }
            }
            None
        }
    }

    pub fn new() -> Result<WinAx, String> {
        // SAFETY: COM is initialized (MTA) by win::init.
        unsafe {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(err("CUIAutomation"))?;
            let cache = uia.CreateCacheRequest().map_err(err("cache request"))?;
            for id in property::CACHED {
                cache.AddProperty(UIA_PROPERTY_ID(id)).map_err(err("cache property"))?;
            }
            for id in property::CACHED_PATTERNS {
                cache.AddPattern(UIA_PATTERN_ID(id)).map_err(err("cache pattern"))?;
            }
            cache.SetTreeScope(TreeScope_Subtree).map_err(err("tree scope"))?;
            cache
                .SetTreeFilter(&uia.ControlViewCondition().map_err(err("control view"))?)
                .map_err(err("tree filter"))?;
            Ok(WinAx {
                uia,
                cache,
                store: Vec::new(),
                last: Vec::new(),
                parts: Vec::new(),
                pageless: Vec::new(),
                typed: None,
            })
        }
    }

    /// One cached element to the pure struct; its value read only when allowed.
    fn read(&mut self, e: &IUIAutomationElement, under_password: bool, depth: usize) -> Result<UiaElement, String> {
        // SAFETY: cached reads on an element from this thread's UIA client.
        unsafe {
            let control_type = e.CachedControlType().map(|c| c.0).unwrap_or(0); // unknown: "group", never listed as a control
            let is_password = e.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(true); // unknown: treat as secret
            let r = e.CachedBoundingRectangle().unwrap_or_default();
            let text = |p: i32| {
                let v = e.GetCachedPropertyValue(UIA_PROPERTY_ID(p)).ok();
                v.and_then(|v| BSTR::try_from(&v).ok()).map(|s| s.to_string()).unwrap_or_default()
            };
            let name = e.CachedName().map(|s| s.to_string()).unwrap_or_default();
            let help_text = e.CachedHelpText().map(|s| s.to_string()).unwrap_or_default();
            let mut out = UiaElement {
                handle: self.store.len(),
                control_type,
                offscreen: uia::trusts_offscreen(&text(property::FRAMEWORK_ID))
                    && e.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
                help_text: uia::help_text(&name, help_text, &text(property::DESCRIPTION)),
                name,
                automation_id: e.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                is_enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
                is_password,
                has_focus: e.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
                process_id: e.CachedProcessId().unwrap_or(0) as u32,
                // Screen rect for now; mapped to frame pixels by `tree`.
                rect: [
                    r.left as i64,
                    r.top as i64,
                    (r.right - r.left) as i64,
                    (r.bottom - r.top) as i64,
                ],
                selected: e
                    .GetCachedPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .and_then(|p| p.CachedIsSelected())
                    .is_ok_and(|b| b.as_bool()),
                on: e
                    .GetCachedPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .and_then(|p| p.CachedToggleState())
                    .ok()
                    .and_then(|t| uia::toggle_on(t.0)),
                ..Default::default()
            };
            self.store.push(e.clone());
            if uia::reads_value(control_type, is_password, under_password)
                && let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                && let Ok(v) = p.CurrentValue()
            {
                out.value = Some(uia::clip_value(&v.to_string()));
            }
            if depth < MAX_DEPTH
                && self.store.len() < MAX_NODES
                && let Ok(children) = e.GetCachedChildren()
            {
                let n = children.Length().unwrap_or(0);
                for i in 0..n {
                    if self.store.len() >= MAX_NODES {
                        break;
                    }
                    if let Ok(c) = children.GetElement(i) {
                        let child = self.read(&c, under_password || is_password, depth + 1)?;
                        out.children.push(child);
                    }
                }
            }
            Ok(out)
        }
    }

    /// One top-level window's cached subtree, in screen pixels. A Store app
    /// is read from its CoreWindow. None: it closed meanwhile.
    fn read_window(&mut self, hwnd: isize) -> Result<Option<UiaElement>, String> {
        let (_, root) = probe::owner_of(probe::hwnd(hwnd));
        let first = self.store.len();
        for tried in 0.. {
            // SAFETY: a top-level window handle from this process's own listing.
            let root = match unsafe { self.uia.ElementFromHandleBuildCache(probe::hwnd(root), &self.cache) } {
                Ok(r) => r,
                Err(_) => return Ok(None),
            };
            let e = self.read(&root, false, 0)?;
            // The first question makes Chromium build the page's elements;
            // without another look an unchanged screen kept a table without them.
            if self.pageless.contains(&hwnd) || !uia::page_missing(&e) || !probe::has_child(probe::hwnd(hwnd), PAGE_CLASS) {
                return Ok(Some(e));
            }
            if tried == PAGE_TRIES {
                self.pageless.push(hwnd);
                return Ok(Some(e));
            }
            self.store.truncate(first);
            std::thread::sleep(PAGE_WAIT);
        }
        Ok(None)
    }

    /// The app's windows on screen behind the one in front, front to back: a
    /// document behind a dialog or a floating panel that has the keyboard.
    /// Not one that is blocked by a dialog, or that nothing shows of.
    fn behind(raws: &[RawWindow], front: isize, app: u32) -> Vec<isize> {
        let Some(at) = raws.iter().position(|w| w.hwnd == front) else {
            return Vec::new();
        };
        raws[at + 1..]
            .iter()
            .filter(|w| w.on_screen() && belongs(w, app))
            .filter(|w| {
                let class = w.class.as_str();
                class != FLICK_CLASS && !TASKBAR_CLASSES.contains(&class) && !DESKTOP_CLASSES.contains(&class)
            })
            .filter(|w| !see_through(w.hwnd))
            // SAFETY: a plain query; a stale handle answers false.
            .filter(|w| unsafe { IsWindowEnabled(probe::hwnd(w.hwnd)) }.as_bool())
            .filter(|w| {
                let [l, t, r, b] = w.bounds;
                (0..SAMPLES * SAMPLES).any(|i| {
                    let part = |from: i32, to: i32, k: i32| (from + (to - from) * (2 * k + 1) / (2 * SAMPLES)) as i64;
                    on_top(part(l, r, i % SAMPLES), part(t, b, i / SAMPLES)) == Some(w.hwnd)
                })
            })
            .map(|w| w.hwnd)
            .collect()
    }

    /// The text of the target's field that takes keys (input::focus_window),
    /// for a document only its end. None: no such field, a password field,
    /// or it cannot be read.
    fn field_text(&self, target: TargetBinding, typed: &str) -> Option<String> {
        if probe::start_time(target.pid) != Some(target.start_time) {
            return None;
        }
        let h = super::input::focus_window(target).ok()?;
        // SAFETY: a plain UIA read of a window of the target (focus_window
        // checked its owner).
        let e = unsafe { self.uia.ElementFromHandle(h).ok()? };
        // SAFETY: as above.
        if unsafe { e.CurrentProcessId().ok()? } as u32 != target.pid {
            return None;
        }
        Self::element_text(&e, typed)
    }

    /// The text of a field, for a document only its end; never a password
    /// field, None for anything that is not a field.
    /// The keyboard is in a field of the browser itself, not of its page.
    fn address_field_focused(&self) -> Option<bool> {
        // SAFETY: plain UIA reads of live elements.
        unsafe {
            let e = self.uia.GetFocusedElement().ok()?;
            let walker = self.uia.RawViewWalker().ok()?;
            let root = self.uia.GetRootElement().ok()?;
            let mut above = Vec::new();
            let mut at = e.clone();
            loop {
                at = walker.GetParentElement(&at).ok()?;
                if self.uia.CompareElements(&at, &root).ok()?.as_bool() {
                    break;
                }
                above.push(at.CurrentControlType().ok()?.0);
                if above.len() > MAX_ABOVE {
                    return None; // too deep to be a toolbar's field
                }
            }
            Some(uia::is_address_field(e.CurrentControlType().ok()?.0, above))
        }
    }

    fn element_text(e: &IUIAutomationElement, typed: &str) -> Option<String> {
        // SAFETY: plain UIA reads of a live element; never a password field.
        unsafe {
            let is_password = e.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true); // unknown: treat as secret
            if !uia::reads_back(e.CurrentControlType().ok()?.0, is_password) {
                return None;
            }
            if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                // Only the end, where the keys went: start moved to the end,
                // then back by the typed text and some more.
                let r = p.DocumentRange().ok()?;
                r.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &r, TextPatternRangeEndpoint_End)
                    .ok()?;
                let back = typed.chars().count() as i32 + READ_BACK_EXTRA;
                r.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -back)
                    .ok()?;
                return Some(r.GetText(-1).ok()?.to_string());
            }
            let p = e
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?;
            Some(p.CurrentValue().ok()?.to_string())
        }
    }

    fn patterns(e: &IUIAutomationElement) -> Patterns {
        // SAFETY: pattern queries on a live element; failures mean "not supported".
        unsafe {
            Patterns {
                invoke: e
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_ok(),
                toggle: e
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .is_ok(),
                selection_item: e
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .is_ok(),
                expand_collapse: e
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                    .is_ok(),
                value: e
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .is_ok(),
                default_action: e
                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                    .and_then(|p| p.CurrentDefaultAction())
                    .is_ok_and(|a| !a.is_empty()),
            }
        }
    }
    /// One element's own properties, read live (no cache), screen rect.
    fn current(e: &IUIAutomationElement) -> UiaElement {
        // SAFETY: plain UIA reads of a live element.
        unsafe {
            let r = e.CurrentBoundingRectangle().unwrap_or_default();
            UiaElement {
                control_type: e.CurrentControlType().map(|c| c.0).unwrap_or(0),
                name: e.CurrentName().map(|s| s.to_string()).unwrap_or_default(),
                automation_id: e.CurrentAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                help_text: e.CurrentHelpText().map(|s| s.to_string()).unwrap_or_default(),
                is_enabled: e.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false),
                is_password: e.CurrentIsPassword().map(|b| b.as_bool()).unwrap_or(true), // unknown: treat as secret
                process_id: e.CurrentProcessId().unwrap_or(0) as u32,
                rect: [
                    r.left as i64,
                    r.top as i64,
                    (r.right - r.left) as i64,
                    (r.bottom - r.top) as i64,
                ],
                ..Default::default()
            }
        }
    }

    /// What a click at `point` presses, for the brain's safety gate
    /// (`uia::at_point`): ElementFromPoint, then up the control view to
    /// the dialog it sits in, if any (one UI Automation calls a dialog, or
    /// a classic #32770 dialog box). `only`: that app's elements only.
    /// `named`: the window counts as a dialog.
    fn pressed_at(
        &self,
        point: (f64, f64),
        region: [f64; 4],
        frame: [u32; 2],
        only: Option<TargetBinding>,
        named: bool,
    ) -> Option<AxElement> {
        let pt = POINT {
            x: point.0.floor() as i32,
            y: point.1.floor() as i32,
        };
        // SAFETY: plain UIA reads at a screen point and up its ancestors, and
        // plain window queries (a stale handle answers 0 or an empty class).
        unsafe {
            let first = self.uia.ElementFromPoint(pt).ok()?;
            if let Some(t) = only {
                let pid = first.CurrentProcessId().ok()? as u32;
                if pid != t.pid || probe::start_time(pid) != Some(t.start_time) {
                    return None;
                }
            }
            let walker = self.uia.ControlViewWalker().ok()?;
            let root = self.uia.GetRootElement().ok()?;
            let mut chain = Vec::new();
            let mut dialog = None;
            let mut next = Some(first);
            for depth in 0..MAX_DEPTH {
                let Some(e) = next.take() else { break };
                if self.uia.CompareElements(&e, &root).is_ok_and(|b| b.as_bool()) {
                    break;
                }
                if depth <= uia::AT_POINT_DEPTH {
                    chain.push(Self::current(&e));
                }
                if e.cast::<IUIAutomationElement9>()
                    .and_then(|e9| e9.CurrentIsDialog())
                    .is_ok_and(|b| b.as_bool())
                {
                    dialog = Some(Self::dialog_name(&e));
                    break;
                }
                next = walker.GetParentElement(&e).ok();
            }
            let top = GetAncestor(WindowFromPoint(pt), GA_ROOT);
            if dialog.is_none()
                && !top.0.is_null()
                && (named || probe::class_name(top) == "#32770")
                && let Ok(e) = self.uia.ElementFromHandle(top)
            {
                dialog = Some(Self::dialog_name(&e));
            }
            uia::at_point(&chain, dialog, region, frame)
        }
    }

    /// A password field anywhere in the window; not known counts as one.
    fn holds_password(&self, h: HWND) -> bool {
        // SAFETY: plain UIA reads of a window.
        unsafe {
            let password = self.uia.CreatePropertyCondition(UIA_IsPasswordPropertyId, &true.into());
            let (Ok(password), Ok(window)) = (password, self.uia.ElementFromHandle(h)) else { return true };
            window.FindAll(TreeScope_Subtree, &password).and_then(|all| all.Length()).map_or(true, |n| n > 0)
        }
    }

    /// A dialog's title, or "dialog" when it has none (it is still one).
    fn dialog_name(e: &IUIAutomationElement) -> String {
        // SAFETY: a plain UIA read of a live element.
        let name = unsafe { e.CurrentName() }.map(|s| s.to_string()).unwrap_or_default();
        if name.trim().is_empty() { "dialog".into() } else { name }
    }

    /// One pattern action on a live element (never `Type`: the caller types).
    fn perform(live: &IUIAutomationElement, act: &UiaAct) -> Result<(), String> {
        // SAFETY: pattern calls on a live element the session picked from a table.
        unsafe {
            match act {
                UiaAct::Invoke => live
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke()),
                UiaAct::Toggle => live
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .and_then(|p| p.Toggle()),
                UiaAct::Select => live
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .and_then(|p| p.Select()),
                UiaAct::Expand => live
                    .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                    .and_then(|p| p.Expand()),
                UiaAct::DefaultAction => live
                    .GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId)
                    .and_then(|p| p.DoDefaultAction()),
                UiaAct::Focus => live.SetFocus(),
                UiaAct::Type(_) => unreachable!("the caller types"),
            }
        }
        .map_err(err("act"))
    }
}

/// The window is the app's: its own process's, or owned by a window of it (a
/// page's menu in a process of its own).
fn belongs(w: &RawWindow, app: u32) -> bool {
    // SAFETY: a plain query; a stale handle answers a null window, process 0.
    winlist::owner(w).0 == app || probe::pid_of(unsafe { GetAncestor(probe::hwnd(w.hwnd), GA_ROOTOWNER) }) == app
}

/// Clicks go through it: a shadow or an overlay, it covers nothing.
fn see_through(hwnd: isize) -> bool {
    // SAFETY: a plain query; a stale handle answers 0.
    unsafe { GetWindowLongPtrW(probe::hwnd(hwnd), GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0 }
}

/// The top-level window at a screen point, without those clicks go through.
/// None: there is none, or it is Flick's own, which covers nothing
/// (`act_screen` reaches what is under it).
fn on_top(x: i64, y: i64) -> Option<isize> {
    let pt = POINT { x: x as i32, y: y as i32 };
    // SAFETY: plain window queries.
    let root = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) };
    (!root.0.is_null() && probe::class_name(root) != FLICK_CLASS).then_some(root.0 as isize)
}

fn map_rects(e: &mut UiaElement, region: [f64; 4], frame: [u32; 2]) {
    let r = e.rect;
    e.rect = uia::frame_rect([r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64], region, frame);
    for c in &mut e.children {
        map_rects(c, region, frame);
    }
}

fn after_focus(error: String) -> String {
    if error.starts_with("off_target_window") {
        "target_changed".into()
    } else {
        error
    }
}

mod commands;
impl Accessibility for WinAx {
    fn focus(&self, target: TargetBinding) -> Option<AxFocus> {
        self.keyboard_target(target).map(|(focus, _)| focus)
    }

    fn typed_on_screen(&mut self, element: &AxElement) {
        let start = probe::memo_start_time();
        self.typed = uia::locate_any(&self.last, element, &start).and_then(|e| {
            let pid = e.process_id;
            let target = TargetBinding { pid, start_time: start(pid)? };
            Some((target, self.store.get(e.handle)?.clone()))
        });
    }

    fn still_typing(&mut self, title: &str) -> bool {
        let Some((target, typed)) = self.typed.take() else { return false };
        let Some((focus, live)) = self.keyboard_target(target) else { return false };
        focus.role == "field" && focus.title == title && focus.context.is_none()
            // SAFETY: compare live UIA identities, never names alone.
            && unsafe { self.uia.CompareElements(&typed, &live) }.is_ok_and(|same| same.as_bool())
            && super::front::in_front(target)
    }

    fn capabilities(&self) -> &'static [&'static str] {
        &["menus", "set", "media", "ax.typed_focus"]
    }
    fn menus(&mut self, target: Option<TargetBinding>, path: &serde_json::Value) -> serde_json::Value {
        self.menu_list(target, path, None)
            .unwrap_or_else(|_| serde_json::json!({"entries":[],"complete":false}))
    }
    fn command(
        &mut self,
        target: Option<TargetBinding>,
        line: &flick_client_core::lines::Line,
        element: Option<&AxElement>,
    ) -> Result<serde_json::Value, String> {
        self.execute_control(target, line, element)
    }
    fn describe(&self, element: &AxElement) -> Option<serde_json::Value> {
        self.describe_control(element)
    }

    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.store.clear();
        self.last.clear();
        if probe::start_time(target.pid) != Some(target.start_time) {
            return Err("uia: the target app exited".into());
        }
        // Only the target's own top-level windows: no other process is read.
        let windows = probe::windows();
        for (hwnd, _) in winlist::paint_order(&windows, target).into_iter().rev() {
            // A Store app is read from its CoreWindow: the frame around it
            // belongs to the frame host, and to_ax drops other processes' nodes.
            let (pid, root) = probe::owner_of(probe::hwnd(hwnd));
            if pid != target.pid {
                continue; // changed owner between the list and the read
            }
            // SAFETY: a window of the target, checked just above.
            let root = match unsafe { self.uia.ElementFromHandleBuildCache(probe::hwnd(root), &self.cache) } {
                Ok(r) => r,
                Err(_) => continue, // closed between the list and the read
            };
            let mut e = self.read(&root, false, 0)?;
            map_rects(&mut e, region, frame);
            self.last.push(e);
        }
        let start = probe::memo_start_time();
        Ok(self.last.iter().map(|e| uia::to_ax(e, &start)).collect())
    }

    /// The whole screen, for a session that shares all of it: the taskbar and
    /// every window of the app in front that shows, front to back (a menu, a
    /// drop-down, a floating panel, the document behind a dialog), each
    /// without what is scrolled away or under another window
    /// (`uia::keep_seen`). No other app is read. Password fields and what is
    /// under them are never read, as in `tree`.
    fn screen(&mut self, region: [f64; 4], frame: [u32; 2]) -> Result<Option<Vec<ScreenPart>>, String> {
        self.store.clear();
        self.last.clear();
        let start = probe::memo_start_time();
        let mut read: Vec<(Option<&'static str>, Option<Prompt>, UiaElement)> = Vec::new();
        // The taskbar first: it is small, and MAX_NODES then cuts a huge app, not it.
        let mut bars: Vec<isize> = Vec::new();
        let raws = probe::raw_windows();
        for w in &raws {
            if w.visible && !w.cloaked && TASKBAR_CLASSES.contains(&w.class.as_str()) {
                bars.push(w.hwnd);
                if let Some(e) = self.read_window(w.hwnd)? {
                    read.push((Some(TASKBAR_LAYER), None, e));
                }
            }
        }
        // SAFETY: a plain read.
        let front = unsafe { GetForegroundWindow() };
        let front_raw = front.0 as isize;
        if !front.0.is_null() && !bars.contains(&front_raw) {
            let (pid, _) = probe::owner_of(front);
            let at = raws.iter().position(|w| w.hwnd == front_raw).unwrap_or(0);
            let above = raws[..at].iter().filter(|w| w.on_screen() && belongs(w, pid) && !see_through(w.hwnd));
            // A window with a title bar is a panel that stays; without one it
            // is a menu, a drop-down or a tip.
            // SAFETY: a plain query; a stale handle answers 0.
            let titled = |h| unsafe { GetWindowLongPtrW(probe::hwnd(h), GWL_STYLE) } & WS_CAPTION.0 as isize == WS_CAPTION.0 as isize;
            let mut order: Vec<(isize, Option<&'static str>)> =
                above.map(|w| (w.hwnd, (!titled(w.hwnd)).then_some("menu"))).collect();
            order.push((front_raw, None));
            order.extend(Self::behind(&raws, front_raw, pid).into_iter().map(|h| (h, None)));
            let mut hollow: Vec<(isize, [i32; 4])> = Vec::new();
            for (h, layer) in order {
                let Some(mut e) = self.read_window(h)? else { continue };
                let prompt = probe::prompt(probe::hwnd(h)).map(|p| if uia::has_password(&e) { Prompt::Secret } else { p });
                let mut lifted = Vec::new();
                uia::keep_seen(&mut e, h, &on_top, &hollow, &mut lifted);
                if e.children.is_empty() {
                    hollow.extend(raws.iter().find(|w| w.hwnd == h).map(|w| (h, w.bounds)));
                }
                read.extend(lifted.into_iter().map(|(_, e)| (Some("menu"), prompt, e)));
                read.push((layer, prompt, e));
            }
        }
        for (_, _, e) in &mut read {
            map_rects(e, region, frame);
        }
        let parts = read
            .iter()
            .map(|(layer, prompt, e)| ScreenPart {
                layer: *layer,
                roots: vec![uia::to_ax(e, &start)],
                system: prompt.is_some(),
                secret: *prompt == Some(Prompt::Secret),
            })
            .collect();
        self.parts = read
            .iter()
            .map(|(layer, _, e)| {
                let mut pids = Vec::new();
                uia::processes(e, &mut pids);
                if layer.is_none() {
                    // A Store app is read from its CoreWindow; its frame is the frame host's.
                    pids.push(probe::pid_of(front));
                }
                (*layer, pids)
            })
            .collect();
        self.last = read.into_iter().map(|(_, _, e)| e).collect();
        Ok(Some(parts))
    }

    /// Flick's own windows that take clicks (the strip's pill, the question
    /// card, Settings) are its own; a see-through one is skipped by the hit
    /// test, and one that is not is never clicked. Anything else must be the
    /// element's own app, as UI Automation sees the point.
    fn hit(&mut self, layer: Option<&str>, point: (f64, f64)) -> Result<Hit, String> {
        let pt = POINT {
            x: point.0.floor() as i32,
            y: point.1.floor() as i32,
        };
        // SAFETY: plain window queries; a stale handle answers 0 or an empty class.
        let flick = unsafe {
            let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
            !root.0.is_null()
                && probe::class_name(root) == FLICK_CLASS
                && GetWindowLongPtrW(root, GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize == 0
        };
        // SAFETY: a plain UIA read at a screen point.
        let pid = unsafe { self.uia.ElementFromPoint(pt).and_then(|e| e.CurrentProcessId()) }
            .ok()
            .map(|p| p as u32);
        Ok(uia::classify_hit(flick, pid, &uia::hit_processes(&self.parts, layer)))
    }

    /// Flick's own window is over the element: press or focus it through
    /// its pattern, as `act` does for a bound target, never by the pointer.
    fn act_screen(&mut self, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        if matches!(action, AxAction::Insert(_)) {
            return Err("bad_command: whole-screen text goes by keys".into());
        }
        let start = probe::memo_start_time();
        let found = uia::locate_any(&self.last, element, &start)
            .ok_or("stale_target")?
            .clone();
        let live = self.store.get(found.handle).ok_or("stale_target")?.clone();
        let mut e = found;
        e.patterns = Self::patterns(&live);
        let act = uia::plan_act(&e, action)?;
        Self::perform(&live, &act)?;
        Ok(act.via())
    }

    /// What a click at `point` presses (`pressed_at`), marked when it is in a
    /// prompt of Windows itself, also when that does not say what is there.
    fn element_at(
        &mut self,
        point: (f64, f64),
        region: [f64; 4],
        frame: [u32; 2],
        only: Option<TargetBinding>,
    ) -> Option<AxElement> {
        let pt = POINT {
            x: point.0.floor() as i32,
            y: point.1.floor() as i32,
        };
        // SAFETY: plain window queries.
        let top = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) };
        let prompt = if only.is_some() { None } else { probe::prompt(top) };
        let found = self.pressed_at(point, region, frame, only, prompt.is_some());
        let Some(prompt) = prompt else { return found };
        let mut e = found.unwrap_or_else(|| {
            let [x, y, w, h] = uia::frame_rect([point.0, point.1, 1., 1.], region, frame);
            AxElement { role: "button".into(), x, y, w, h, ..Default::default() }
        });
        e.system = Some(true);
        e.secret = (prompt == Prompt::Secret || self.holds_password(top)).then_some(true);
        Some(e)
    }

    fn address_field_ready(&mut self) -> bool {
        // SAFETY: a plain read.
        let front = unsafe { GetForegroundWindow() };
        if super::launch::browser_of(probe::pid_of(front)).is_none() {
            return true;
        }
        let deadline = Instant::now() + ADDRESS_WAIT;
        loop {
            if self.address_field_focused().unwrap_or(false) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// After a whole-screen `type #N`: the field that has the keyboard now,
    /// in whatever app, until it holds the typed text or READ_BACK_WAIT runs
    /// out. Never a password field.
    fn read_back_focused(&mut self, typed: &str) -> Option<String> {
        let deadline = Instant::now() + READ_BACK_WAIT;
        loop {
            // SAFETY: a plain UIA read of the focused element.
            let e = unsafe { self.uia.GetFocusedElement().ok()? };
            let value = Self::element_text(&e, typed)?;
            if uia::holds_typed(&value, typed) || Instant::now() >= deadline {
                return Some(uia::unify_breaks(&value));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let start = probe::memo_start_time();
        self.typed = None;
        let found = uia::locate(&self.last, element, &start, target)
            .ok_or("stale_target")?
            .clone();
        let live = self.store.get(found.handle).ok_or("stale_target")?.clone();
        let mut e = found;
        e.patterns = Self::patterns(&live);
        // A read-only field takes no text (never asked of a password field:
        // plan_act refuses those before anything is read or written).
        if matches!(action, AxAction::Insert(_)) && !e.is_password {
            // SAFETY: ValuePattern on a live, non-password element of the target.
            let read_only = unsafe {
                live.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .ok()
                    .map(|p| p.CurrentIsReadOnly().map(|b| b.as_bool()).unwrap_or(true))
            };
            if read_only == Some(true) {
                return Err("bad_command: the field is read-only".into());
            }
        }
        let act = uia::plan_act(&e, action)?;
        if let UiaAct::Type(text) = &act {
            // As a person does it: the app to the front, the field focused,
            // then the keyboard. Keys go only to the target in front.
            super::front::bring(target)?;
            // SAFETY: SetFocus on a live element of the bound target.
            unsafe { live.SetFocus() }.map_err(err("focus"))?;
            if !super::front::in_front(target) {
                return Err("target_changed".into());
            }
            if element.role == "field" {
                // A one-line field: the text replaces what it held.
                super::input::select_all(target).map_err(after_focus)?;
            }
            super::input::type_burst(text, target).map_err(after_focus)?;
            self.typed = Some((target, live));
            return Ok(act.via());
        }
        Self::perform(&live, &act)?;
        Ok(act.via())
    }

    /// Keys were posted, not waited for: read the field until it holds the
    /// typed text or READ_BACK_WAIT runs out, then report what it holds.
    fn read_back(&mut self, target: TargetBinding, typed: &str) -> Option<String> {
        let deadline = Instant::now() + READ_BACK_WAIT;
        loop {
            let value = self.field_text(target, typed)?;
            if uia::holds_typed(&value, typed) || Instant::now() >= deadline {
                return Some(uia::unify_breaks(&value));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
