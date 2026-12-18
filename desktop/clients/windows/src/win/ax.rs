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
use flick_client_core::protocol::AxElement;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationElement9,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationTogglePattern, IUIAutomationValuePattern,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character, TreeScope_Subtree,
    UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapsePatternId, UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId, UIA_InvokePatternId,
    UIA_IsEnabledPropertyId, UIA_IsPasswordPropertyId, UIA_LegacyIAccessiblePatternId, UIA_NamePropertyId,
    UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_ProcessIdPropertyId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_TextPatternId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId,
    UIA_ValuePatternId,
};

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GWL_EXSTYLE, GetAncestor, GetForegroundWindow, GetWindowLongPtrW, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::Interface;

use super::probe;
use crate::launch;
use crate::uia::{self, Patterns, UiaAct, UiaElement, property};
use crate::winlist;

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
    assert!(UIA_SelectionItemIsSelectedPropertyId.0 == property::IS_SELECTED);
    assert!(UIA_ToggleToggleStatePropertyId.0 == property::TOGGLE_STATE);
    assert!(UIA_SelectionItemPatternId.0 == property::SELECTION_ITEM_PATTERN);
    assert!(UIA_TogglePatternId.0 == property::TOGGLE_PATTERN);
};

/// The window class of every window Flick's app makes (app::wnd::CLASS).
const FLICK_CLASS: &str = "FlickWindow";

/// The taskbar's windows: the main one, and one on every other display.
const TASKBAR_CLASSES: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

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
}

impl WinAx {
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
            let mut out = UiaElement {
                handle: self.store.len(),
                control_type,
                name: e.CachedName().map(|s| s.to_string()).unwrap_or_default(),
                automation_id: e.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                help_text: e.CachedHelpText().map(|s| s.to_string()).unwrap_or_default(),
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

    /// One top-level window's cached subtree, rects mapped to frame pixels.
    /// A Store app is read from its CoreWindow. None: it closed meanwhile.
    fn read_window(&mut self, hwnd: isize, region: [f64; 4], frame: [u32; 2]) -> Result<Option<UiaElement>, String> {
        let (_, root) = probe::owner_of(probe::hwnd(hwnd));
        // SAFETY: a top-level window handle from this process's own listing.
        let root = match unsafe { self.uia.ElementFromHandleBuildCache(probe::hwnd(root), &self.cache) } {
            Ok(r) => r,
            Err(_) => return Ok(None),
        };
        let mut e = self.read(&root, false, 0)?;
        map_rects(&mut e, region, frame);
        Ok(Some(e))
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

fn map_rects(e: &mut UiaElement, region: [f64; 4], frame: [u32; 2]) {
    let r = e.rect;
    e.rect = uia::frame_rect([r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64], region, frame);
    for c in &mut e.children {
        map_rects(c, region, frame);
    }
}

impl Accessibility for WinAx {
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

    /// The whole screen, for a session that shares all of it: the taskbar,
    /// the window in front, and the windows its app shows above it (a menu,
    /// a drop-down, a dialog it owns). Windows of the same app below the one
    /// in front are covered or inactive and are not read; no other app is
    /// read. Password fields and what is under them are never read, as in
    /// `tree`.
    fn screen(&mut self, region: [f64; 4], frame: [u32; 2]) -> Result<Option<Vec<ScreenPart>>, String> {
        self.store.clear();
        self.last.clear();
        let start = probe::memo_start_time();
        let mut read: Vec<(Option<&'static str>, UiaElement)> = Vec::new();
        // The taskbar first: it is small, and MAX_NODES then cuts a huge app, not it.
        let mut bars: Vec<isize> = Vec::new();
        for w in probe::raw_windows() {
            if w.visible && !w.cloaked && TASKBAR_CLASSES.contains(&w.class.as_str()) {
                bars.push(w.hwnd);
                if let Some(e) = self.read_window(w.hwnd, region, frame)? {
                    read.push((Some(TASKBAR_LAYER), e));
                }
            }
        }
        // SAFETY: a plain read.
        let front = unsafe { GetForegroundWindow() };
        let front_raw = front.0 as isize;
        if !front.0.is_null() && !bars.contains(&front_raw) {
            let (pid, _) = probe::owner_of(front);
            // The app's windows on screen, topmost first.
            let order: Vec<isize> = match probe::start_time(pid) {
                Some(start_time) => winlist::paint_order(&probe::windows(), TargetBinding { pid, start_time })
                    .into_iter()
                    .rev()
                    .map(|(h, _)| h)
                    .collect(),
                None => Vec::new(),
            };
            let above = order.iter().position(|h| *h == front_raw).unwrap_or(0);
            for h in &order[..above] {
                if let Some(e) = self.read_window(*h, region, frame)? {
                    read.push((Some("menu"), e));
                }
            }
            if let Some(e) = self.read_window(front_raw, region, frame)? {
                read.push((None, e));
            }
        }
        let parts = read
            .iter()
            .map(|(layer, e)| ScreenPart {
                layer: *layer,
                roots: vec![uia::to_ax(e, &start)],
            })
            .collect();
        self.parts = read
            .iter()
            .map(|(layer, e)| {
                let mut pids = Vec::new();
                uia::processes(e, &mut pids);
                if layer.is_none() {
                    // A Store app is read from its CoreWindow; its frame is the frame host's.
                    pids.push(probe::pid_of(front));
                }
                (*layer, pids)
            })
            .collect();
        self.last = read.into_iter().map(|(_, e)| e).collect();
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

    /// What a click at `point` presses, for the brain's safety gate
    /// (`uia::at_point`): ElementFromPoint, then up the control view to
    /// the dialog it sits in, if any (one UI Automation calls a dialog, or
    /// a classic #32770 dialog box). `only`: that app's elements only.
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
            if dialog.is_none() {
                let top = GetAncestor(WindowFromPoint(pt), GA_ROOT);
                if !top.0.is_null()
                    && probe::class_name(top) == "#32770"
                    && let Ok(e) = self.uia.ElementFromHandle(top)
                {
                    dialog = Some(Self::dialog_name(&e));
                }
            }
            uia::at_point(&chain, dialog, region, frame)
        }
    }

    fn address_field_ready(&mut self) -> bool {
        // SAFETY: a plain read.
        let front = unsafe { GetForegroundWindow() };
        let browser =
            probe::image_path(probe::pid_of(front)).is_some_and(|p| launch::is_browser(&launch::exe_stem(&p)));
        if !browser {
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
                return Err("off_target_window: the target app is not in front".into());
            }
            if element.role == "field" {
                // A one-line field: the text replaces what it held.
                super::input::select_all(target)?;
            }
            super::input::type_burst(text, target)?;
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
