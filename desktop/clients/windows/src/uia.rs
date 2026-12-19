//! UI Automation elements to the core's normalized accessibility nodes. Pure:
//! the real backend reads these fields with IUIAutomation (cached properties,
//! a cache request scoped to the target's top-level windows) and hands them
//! here, so the mapping and the privacy rules are tested on any OS.

use flick_client_core::backend::{AxAction, Hit};
use flick_client_core::privacy::{AxNode, TASKBAR_LAYER, TargetBinding};
use flick_client_core::protocol::AxElement;

/// UIA_*ControlTypeId values.
pub mod control {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const HYPERLINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const MENU_ITEM: i32 = 50011;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SLIDER: i32 = 50015;
    pub const SPINNER: i32 = 50016;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TREE_ITEM: i32 = 50024;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const WINDOW: i32 = 50032;
}

/// The focused element is a browser's own one-line field, not one of the
/// page: no document above it. By place, not by name: the name is in the
/// browser's language. `above`: its parents' control types, nearest first.
pub fn is_address_field(control_type: i32, above: impl IntoIterator<Item = i32>) -> bool {
    matches!(control_type, control::EDIT | control::COMBO_BOX)
        && !above.into_iter().any(|parent| parent == control::DOCUMENT)
}

pub fn role(control_type: i32) -> &'static str {
    use control::*;
    match control_type {
        BUTTON | SPLIT_BUTTON => "button",
        EDIT => "field",
        DOCUMENT => "document", // a whole page or document: not a text field for the focus floor
        HYPERLINK => "link",
        TAB_ITEM => "tab",
        MENU_ITEM => "menuitem",
        DATA_ITEM => "cell",
        LIST_ITEM | TREE_ITEM => "row",
        CHECK_BOX => "checkbox",
        RADIO_BUTTON => "radio",
        COMBO_BOX => "combobox",
        SLIDER | SPINNER => "slider",
        50012 => "progressbar",
        50017 => "status",
        TEXT => "text",
        IMAGE => "image",
        WINDOW => "window",
        _ => "group",
    }
}

/// UIA_*PropertyId values the backend's one cache request holds. The value
/// (ValuePattern.Value) is deliberately not cached: it is read afterwards for
/// text fields only, and never for a password field or anything under it.
pub mod property {
    pub const BOUNDING_RECTANGLE: i32 = 30001;
    pub const PROCESS_ID: i32 = 30002;
    pub const CONTROL_TYPE: i32 = 30003;
    pub const NAME: i32 = 30005;
    pub const IS_ENABLED: i32 = 30010;
    pub const AUTOMATION_ID: i32 = 30011;
    pub const HELP_TEXT: i32 = 30013;
    pub const IS_PASSWORD: i32 = 30019;
    pub const HAS_KEYBOARD_FOCUS: i32 = 30008;
    pub const IS_OFFSCREEN: i32 = 30022;
    pub const FRAMEWORK_ID: i32 = 30024;
    /// LegacyIAccessible.Description: what a button with a picture and no
    /// name does, in apps without UI Automation of their own (Qt).
    pub const DESCRIPTION: i32 = 30094;

    /// SelectionItemPattern.IsSelected and TogglePattern.ToggleState.
    pub const IS_SELECTED: i32 = 30079;
    pub const TOGGLE_STATE: i32 = 30086;

    pub const CACHED: [i32; 14] = [
        BOUNDING_RECTANGLE,
        PROCESS_ID,
        CONTROL_TYPE,
        NAME,
        IS_ENABLED,
        AUTOMATION_ID,
        HELP_TEXT,
        IS_PASSWORD,
        HAS_KEYBOARD_FOCUS,
        IS_OFFSCREEN,
        FRAMEWORK_ID,
        DESCRIPTION,
        IS_SELECTED,
        TOGGLE_STATE,
    ];

    /// The patterns cached with them: SelectionItem and Toggle.
    pub const SELECTION_ITEM_PATTERN: i32 = 10010;
    pub const TOGGLE_PATTERN: i32 = 10015;
    pub const CACHED_PATTERNS: [i32; 2] = [SELECTION_ITEM_PATTERN, TOGGLE_PATTERN];
}

/// TogglePattern.ToggleState to on or off; indeterminate is neither.
pub fn toggle_on(state: i32) -> Option<bool> {
    match state {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Longest field value put in an element table.
pub const MAX_VALUE_CHARS: usize = 200;

/// Is the value of this element read for the table? Text fields and combo
/// boxes only, never a password field, never anything under one.
pub fn reads_value(control_type: i32, is_password: bool, under_password: bool) -> bool {
    !is_password && !under_password && matches!(control_type, control::EDIT | control::COMBO_BOX)
}

/// A field value as the table holds it: at most MAX_VALUE_CHARS characters.
pub fn clip_value(v: &str) -> String {
    v.chars().take(MAX_VALUE_CHARS).collect()
}

/// Can the field that has the keys be read back after `type`? Text fields,
/// combo boxes and documents (Notepad's text area), never a password field.
pub fn reads_back(control_type: i32, is_password: bool) -> bool {
    !is_password && matches!(control_type, control::EDIT | control::COMBO_BOX | control::DOCUMENT)
}

/// Line breaks as one `\n`, so typed text and a field's text compare.
pub fn unify_breaks(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// The field holds the typed text, whichever line breaks either uses.
pub fn holds_typed(value: &str, typed: &str) -> bool {
    unify_breaks(value).contains(&unify_breaks(typed))
}

/// The control patterns an element supports, asked at act time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Patterns {
    pub invoke: bool,
    pub toggle: bool,
    pub selection_item: bool,
    pub expand_collapse: bool,
    pub value: bool,
    /// LegacyIAccessiblePattern: classic Win32 controls that offer none of
    /// the patterns above still have a default action (from public #75).
    pub default_action: bool,
}

/// The UIA properties the backend caches for each element.
#[derive(Debug, Clone, Default)]
pub struct UiaElement {
    /// Index of the live IUIAutomationElement in the backend's store.
    pub handle: usize,
    pub patterns: Patterns,
    pub control_type: i32,
    pub name: String,
    pub automation_id: String,
    pub help_text: String,
    /// ValuePattern.Value; never read for password fields.
    pub value: Option<String>,
    pub is_enabled: bool,
    /// UIA_IsPasswordPropertyId.
    pub is_password: bool,
    /// UIA_HasKeyboardFocusPropertyId.
    pub has_focus: bool,
    /// SelectionItemPattern.IsSelected: a selected tab, list item or radio button.
    pub selected: bool,
    /// TogglePattern.ToggleState: a checkbox or toggle button on or off.
    pub on: Option<bool>,
    /// UIA_IsOffscreenPropertyId, where it can be trusted (`trusts_offscreen`).
    pub offscreen: bool,
    pub process_id: u32,
    /// BoundingRectangle mapped to frame pixels by the backend.
    pub rect: [i64; 4],
    pub children: Vec<UiaElement>,
}

/// Chromium calls the entries of an open menu off screen when they lie
/// outside the menu button that holds them, so its word is not taken.
pub fn trusts_offscreen(framework: &str) -> bool {
    framework != CHROMIUM
}

/// The FrameworkId of web content, in a browser and in any app that shows
/// a page (Electron, WebView2, CEF).
pub const CHROMIUM: &str = "Chrome";

/// What an unnamed element says it is: its help text, else the first line of
/// its legacy description.
pub fn help_text(name: &str, help: String, description: &str) -> String {
    if !name.trim().is_empty() || !help.trim().is_empty() {
        return help;
    }
    description.lines().next().unwrap_or_default().trim().to_string()
}

/// How far an element's frame may be from a window's to be that window's
/// content: borders and shadows are counted differently.
const SAME_FRAME: i64 = 12;

/// What of one window's tree is on screen, before its rects are mapped to
/// the frame. An element that is scrolled out of view, or whose centre shows
/// another window, gets an empty rect: no table lists it, and what it holds
/// is judged by itself. `on_top`: the top-level window at a point, None where
/// there is none. `hollow`: windows above this one that say nothing about
/// themselves, with their bounds; an app may list such a popup's entries in
/// its main window (Office), and those go to `lifted` with the popup's handle.
pub fn keep_seen(
    e: &mut UiaElement,
    window: isize,
    on_top: &dyn Fn(i64, i64) -> Option<isize>,
    hollow: &[(isize, [i32; 4])],
    lifted: &mut Vec<(isize, UiaElement)>,
) {
    let [x, y, w, h] = e.rect;
    if e.offscreen || (w > 0 && h > 0 && on_top(x + w / 2, y + h / 2).is_some_and(|top| top != window)) {
        e.rect = [0; 4];
    }
    let mut i = 0;
    while i < e.children.len() {
        let [x, y, w, h] = e.children[i].rect;
        let popup = hollow.iter().find(|(_, b)| {
            let near = |a: i64, b: i32| (a - b as i64).abs() <= SAME_FRAME;
            near(x, b[0]) && near(y, b[1]) && near(x + w, b[2]) && near(y + h, b[3])
        });
        match popup {
            Some((popup, _)) => {
                let mut part = e.children.remove(i);
                keep_seen(&mut part, *popup, on_top, &[], lifted);
                lifted.push((*popup, part));
            }
            None => {
                keep_seen(&mut e.children[i], window, on_top, hollow, lifted);
                i += 1;
            }
        }
    }
}

/// The tree shows web content but not yet the page itself: Chromium builds
/// it only after somebody asked the first time.
pub fn page_missing(e: &UiaElement) -> bool {
    e.control_type != control::DOCUMENT && e.children.iter().all(page_missing)
}

fn non_empty(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_string())
}

/// `start_time` answers the start time of a pid (GetProcessTimes), so each
/// node carries the app instance it belongs to and the core can drop nodes
/// of any other process.
pub fn to_ax(e: &UiaElement, start_time: &dyn Fn(u32) -> Option<u64>) -> AxNode {
    AxNode {
        role: role(e.control_type).to_string(),
        title: non_empty(&e.name),
        label: non_empty(&e.help_text),
        placeholder: None,
        id: non_empty(&e.automation_id),
        value: if e.is_password { None } else { e.value.clone() },
        enabled: e.is_enabled,
        // Only a text control says it has the keyboard: a focused button or
        // list is not where typing goes.
        focused: e.has_focus && matches!(e.control_type, control::EDIT | control::COMBO_BOX | control::DOCUMENT),
        selected: e.selected,
        on: e.on,
        secure: e.is_password,
        owner: start_time(e.process_id).map(|start_time| TargetBinding {
            pid: e.process_id,
            start_time,
        }),
        rect: e.rect,
        children: if e.is_password {
            Vec::new()
        } else {
            e.children.iter().map(|c| to_ax(c, start_time)).collect()
        },
    }
}

/// A BoundingRectangle (`[left, top, width, height]` in screen pixels) to
/// pixels of the frame that shows `region` (global points; on Windows the
/// client is per-monitor DPI aware, so points are physical pixels) at `frame`.
pub fn frame_rect(screen: [f64; 4], region: [f64; 4], frame: [u32; 2]) -> [i64; 4] {
    let sx = frame[0] as f64 / region[2];
    let sy = frame[1] as f64 / region[3];
    [
        ((screen[0] - region[0]) * sx).round() as i64,
        ((screen[1] - region[1]) * sy).round() as i64,
        (screen[2] * sx).round() as i64,
        (screen[3] * sy).round() as i64,
    ]
}

/// The live element the session picked from the table: walked with the same
/// rules as the table (other processes and password subtrees skipped), same
/// role and names, rect within a pixel. None when it is gone.
pub fn locate<'a>(
    roots: &'a [UiaElement],
    el: &AxElement,
    start_time: &dyn Fn(u32) -> Option<u64>,
    target: TargetBinding,
) -> Option<&'a UiaElement> {
    locate_where(roots, el, start_time, &|e| {
        start_time(e.process_id) == Some(target.start_time) && e.process_id == target.pid
    })
}

/// `locate` in a whole-screen read, where no one app is bound.
pub fn locate_any<'a>(
    roots: &'a [UiaElement],
    el: &AxElement,
    start_time: &dyn Fn(u32) -> Option<u64>,
) -> Option<&'a UiaElement> {
    locate_where(roots, el, start_time, &|_| true)
}

fn locate_where<'a>(
    roots: &'a [UiaElement],
    el: &AxElement,
    start_time: &dyn Fn(u32) -> Option<u64>,
    keep: &dyn Fn(&UiaElement) -> bool,
) -> Option<&'a UiaElement> {
    fn walk<'a>(
        e: &'a UiaElement,
        el: &AxElement,
        start_time: &dyn Fn(u32) -> Option<u64>,
        keep: &dyn Fn(&UiaElement) -> bool,
    ) -> Option<&'a UiaElement> {
        if e.is_password || !keep(e) {
            return None;
        }
        let n = to_ax(
            &UiaElement {
                children: Vec::new(),
                ..e.clone()
            },
            start_time,
        );
        let close = |a: i64, b: i64| (a - b).abs() <= 1;
        if n.role == el.role
            && (n.title.as_ref(), n.label.as_ref(), n.id.as_ref())
                == (el.title.as_ref(), el.label.as_ref(), el.id.as_ref())
            && close(n.rect[0], el.x)
            && close(n.rect[1], el.y)
            && close(n.rect[2], el.w)
            && close(n.rect[3], el.h)
        {
            return Some(e);
        }
        e.children.iter().find_map(|c| walk(c, el, start_time, keep))
    }
    roots.iter().find_map(|r| walk(r, el, start_time, keep))
}

/// A password field anywhere in a read subtree.
pub fn has_password(e: &UiaElement) -> bool {
    e.is_password || e.children.iter().any(has_password)
}

/// Every process in a read subtree (a Store app's frame host and the app,
/// a browser's processes), each once.
pub fn processes(e: &UiaElement, out: &mut Vec<u32>) {
    if !out.contains(&e.process_id) {
        out.push(e.process_id);
    }
    for c in &e.children {
        processes(c, out);
    }
}

/// The processes a whole-screen click on an element of `layer` may land
/// on: the taskbar's for a taskbar element, else those of the app in front
/// (its window and the menus it shows above it).
pub fn hit_processes(parts: &[(Option<&str>, Vec<u32>)], layer: Option<&str>) -> Vec<u32> {
    let taskbar = layer == Some(TASKBAR_LAYER);
    parts
        .iter()
        .filter(|(l, _)| (*l == Some(TASKBAR_LAYER)) == taskbar)
        .flat_map(|(_, p)| p.iter().copied())
        .collect()
}

/// What a whole-screen click lands on. `flick`: the top-level window under
/// the point is one of Flick's own that takes clicks (a see-through one is
/// skipped by the hit test and never found). `pid`: the process of the
/// element UI Automation finds at the point.
pub fn classify_hit(flick: bool, pid: Option<u32>, target: &[u32]) -> Hit {
    if flick {
        return Hit::Own;
    }
    match pid {
        Some(p) if target.contains(&p) => Hit::Target,
        _ => Hit::Other,
    }
}

/// Ancestors of the element under a point that may stand for it (the icon
/// or text inside a button is the button).
pub const AT_POINT_DEPTH: usize = 4;

/// What a click at a point presses, from the element UI Automation finds
/// there and its ancestors (innermost first, at most AT_POINT_DEPTH + 1):
/// the nearest button, menu item, tab, link, checkbox or radio button, else
/// the innermost element. Its role and own names, rect mapped to frame
/// pixels, `dialog` when it sits in one. None when nothing is there or any
/// of them is a password field (never named).
pub fn at_point(chain: &[UiaElement], dialog: Option<String>, region: [f64; 4], frame: [u32; 2]) -> Option<AxElement> {
    let chain = &chain[..chain.len().min(AT_POINT_DEPTH + 1)];
    if chain.iter().any(|e| e.is_password) {
        return None;
    }
    let pressed = ["button", "menuitem", "tab", "link", "checkbox", "radio"];
    let e = chain
        .iter()
        .find(|e| pressed.contains(&role(e.control_type)))
        .or(chain.first())?;
    let r = e.rect.map(|v| v as f64);
    let [x, y, w, h] = frame_rect(r, region, frame);
    Some(AxElement {
        role: role(e.control_type).to_string(),
        title: non_empty(&e.name),
        label: non_empty(&e.help_text),
        id: non_empty(&e.automation_id),
        enabled: (!e.is_enabled).then_some(false),
        dialog: dialog.and_then(|d| non_empty(&d)),
        x,
        y,
        w,
        h,
        ..Default::default()
    })
}

/// What the backend does through UI Automation for one action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiaAct {
    Invoke,
    Toggle,
    Select,
    Expand,
    /// LegacyIAccessiblePattern.DoDefaultAction: the last press fallback.
    DefaultAction,
    Focus,
    /// Focus the field, then type the text with the keyboard (one burst),
    /// as a person does: it goes in at the caret and replaces a selection.
    Type(String),
}

impl UiaAct {
    /// `observed.via` for the result.
    pub fn via(&self) -> &'static str {
        match self {
            UiaAct::Invoke | UiaAct::Toggle | UiaAct::Select | UiaAct::Expand | UiaAct::DefaultAction => "ax-press",
            UiaAct::Focus => "ax-focus",
            UiaAct::Type(_) => "ax-type",
        }
    }
}

/// Pick the pattern for an action, without the pointer. Typing into a
/// field focuses it and types with the keyboard (the planner's `type #N`:
/// focus field #N and type into it). Never for a password field.
pub fn plan_act(e: &UiaElement, action: &AxAction) -> Result<UiaAct, String> {
    if e.is_password {
        return Err("bad_command: secure text fields are never read or typed by element".into());
    }
    let p = e.patterns;
    let field = matches!(role(e.control_type), "field" | "combobox" | "document");
    Ok(match action {
        AxAction::Focus => UiaAct::Focus,
        AxAction::Press if p.invoke => UiaAct::Invoke,
        AxAction::Press if p.toggle => UiaAct::Toggle,
        AxAction::Press if p.selection_item => UiaAct::Select,
        AxAction::Press if p.expand_collapse => UiaAct::Expand,
        // "press #N" on a text field focuses it (the planner prompt says so).
        AxAction::Press if field => UiaAct::Focus,
        // Only when no modern pattern is there: one action, chosen here, never a try-and-fall-through.
        AxAction::Press if p.default_action => UiaAct::DefaultAction,
        AxAction::Press => return Err("bad_command: element has no press action".into()),
        AxAction::Insert(text) if p.value => UiaAct::Type(text.clone()),
        AxAction::Insert(_) => return Err("bad_command: element takes no text".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_field_is_outside_the_page() {
        use control::*;
        const PANE: i32 = 50033;
        const TOOL_BAR: i32 = 50021;
        assert!(
            is_address_field(EDIT, [PANE, TOOL_BAR, PANE, WINDOW]),
            "Chrome and Edge"
        );
        assert!(is_address_field(EDIT, [COMBO_BOX, TOOL_BAR, WINDOW]), "Firefox");
        assert!(
            !is_address_field(EDIT, [50026, DOCUMENT, PANE, WINDOW]),
            "a field of the page"
        );
        assert!(!is_address_field(DOCUMENT, [PANE, WINDOW]), "the page itself");
        assert!(!is_address_field(BUTTON, [TOOL_BAR, WINDOW]), "the browser's button");
    }

    #[test]
    fn selected_and_on_off_states_reach_the_table_node() {
        assert_eq!(
            (toggle_on(0), toggle_on(1), toggle_on(2)),
            (Some(false), Some(true), None)
        );
        let e = UiaElement {
            control_type: control::CHECK_BOX,
            on: Some(true),
            selected: true,
            ..Default::default()
        };
        let n = to_ax(&e, &|_| None);
        assert_eq!((n.on, n.selected), (Some(true), true));
        let n = to_ax(&UiaElement::default(), &|_| None);
        assert_eq!((n.on, n.selected), (None, false));
    }

    #[test]
    fn a_whole_screen_click_lands_on_its_app_on_flick_or_on_a_cover() {
        let parts = [
            (Some(TASKBAR_LAYER), vec![10]),
            (Some("menu"), vec![20]),
            (None, vec![20, 21]),
        ];
        let front = hit_processes(&parts, None);
        assert_eq!(front, [20, 20, 21]);
        assert_eq!(hit_processes(&parts, Some("menu")), front);
        assert_eq!(hit_processes(&parts, Some(TASKBAR_LAYER)), [10]);
        assert_eq!(classify_hit(false, Some(21), &front), Hit::Target);
        // Explorer under a front-window element: another window covers it.
        assert_eq!(classify_hit(false, Some(10), &front), Hit::Other);
        assert_eq!(classify_hit(false, None, &front), Hit::Other);
        // Flick's pill over the element: its own, never a cover, never clicked.
        assert_eq!(classify_hit(true, Some(99), &front), Hit::Own);
        assert_eq!(classify_hit(true, Some(21), &front), Hit::Own);
    }

    fn shown(control_type: i32, name: &str, rect: [i64; 4], children: Vec<UiaElement>) -> UiaElement {
        UiaElement { control_type, name: name.into(), is_enabled: true, rect, children, ..Default::default() }
    }

    /// The names of what has a rect left, in tree order.
    fn seen(e: &UiaElement) -> Vec<&str> {
        let own = (e.rect[2] > 0).then_some(e.name.as_str());
        own.into_iter().chain(e.children.iter().flat_map(seen)).collect()
    }

    #[test]
    fn what_is_scrolled_away_or_under_another_window_is_not_seen() {
        let mut gone = shown(control::BUTTON, "Scrolled away", [300, 300, 20, 20], vec![]);
        gone.offscreen = true;
        gone.children = vec![shown(control::TEXT, "Inside it", [10, 60, 20, 20], vec![])];
        let mut e = shown(control::WINDOW, "Main", [0, 0, 400, 400], vec![
            shown(control::BUTTON, "Open", [10, 10, 20, 20], vec![]),
            shown(control::BUTTON, "Covered", [110, 110, 20, 20], vec![]),
            // Its middle is covered, what sticks out is not.
            shown(control::LIST_ITEM, "Row", [0, 100, 400, 40], vec![shown(control::BUTTON, "Edge", [350, 110, 20, 20], vec![])]),
            gone,
        ]);
        // Window 2 covers 100..300; nothing at all is at x >= 1000.
        let at = |x: i64, y: i64| (x < 1000).then_some(if (100..300).contains(&x) && (100..300).contains(&y) { 2 } else { 1 });
        let mut lifted = Vec::new();
        keep_seen(&mut e, 1, &at, &[], &mut lifted);
        assert_eq!(seen(&e), ["Open", "Edge", "Inside it"]);
        assert!(lifted.is_empty());
        // No window at the point (Flick's own is over it): it stays.
        let mut alone = shown(control::BUTTON, "Under the strip", [2000, 0, 20, 20], vec![]);
        keep_seen(&mut alone, 1, &at, &[], &mut lifted);
        assert_eq!(seen(&alone), ["Under the strip"]);
    }

    #[test]
    fn a_popup_that_is_listed_in_the_main_window_is_found_there() {
        let popup = shown(50033, "Popup", [101, 99, 198, 202], vec![
            shown(control::MENU_ITEM, "Format Background", [110, 110, 100, 20], vec![]),
        ]);
        let under = shown(control::BUTTON, "Under the popup", [150, 150, 20, 20], vec![]);
        let mut e = shown(control::WINDOW, "Main", [0, 0, 250, 250], vec![popup, under]);
        let at = |x: i64, y: i64| Some(if (100..300).contains(&x) && (100..300).contains(&y) { 2 } else { 1 });
        let mut lifted = Vec::new();
        keep_seen(&mut e, 1, &at, &[(2, [100, 100, 300, 300])], &mut lifted);
        // The window's own middle is covered too: it is no control, and what it holds is judged by itself.
        assert_eq!(seen(&e), Vec::<&str>::new());
        assert_eq!(lifted.len(), 1);
        assert_eq!((lifted[0].0, seen(&lifted[0].1)), (2, vec!["Popup", "Format Background"]));
    }

    #[test]
    fn an_unnamed_button_is_named_by_its_description() {
        let d = "Play\nIf the playlist is empty, open a medium";
        assert_eq!(help_text("", String::new(), d), "Play");
        assert_eq!(help_text("", "Start".into(), d), "Start");
        assert_eq!(help_text("Close", String::new(), "Closes the window"), "");
        assert_eq!(help_text("", String::new(), ""), "");
    }

    #[test]
    fn a_page_that_is_not_there_yet_is_missed() {
        let page = shown(control::DOCUMENT, "Page", [0, 0, 10, 10], vec![]);
        let frame = |children| shown(control::WINDOW, "Browser", [0, 0, 10, 10], vec![shown(50033, "", [0, 0, 10, 10], children)]);
        assert!(page_missing(&frame(vec![])));
        assert!(!page_missing(&frame(vec![page])));
        assert!(trusts_offscreen("XAML") && trusts_offscreen("") && !trusts_offscreen(CHROMIUM));
    }

    #[test]
    fn locate_any_finds_an_element_of_any_app_but_never_a_password_field() {
        let leaf = |pid, name: &str, password| UiaElement {
            control_type: control::BUTTON,
            name: name.into(),
            process_id: pid,
            is_password: password,
            is_enabled: true,
            rect: [10, 10, 20, 20],
            ..Default::default()
        };
        let roots = [UiaElement {
            process_id: 7,
            children: vec![leaf(8, "OK", false), leaf(8, "Secret", true)],
            ..Default::default()
        }];
        let start = |_| Some(1);
        let el = |name: &str| AxElement {
            n: Some(1),
            role: "button".into(),
            title: Some(name.into()),
            x: 10,
            y: 10,
            w: 20,
            h: 20,
            ..Default::default()
        };
        assert_eq!(locate_any(&roots, &el("OK"), &start).map(|e| e.process_id), Some(8));
        assert!(locate_any(&roots, &el("Secret"), &start).is_none());
    }
    use flick_client_core::privacy::element_table;

    #[test]
    fn read_back_takes_text_fields_and_documents_but_never_passwords() {
        assert!(reads_back(control::DOCUMENT, false));
        assert!(reads_back(control::EDIT, false));
        assert!(!reads_back(control::EDIT, true));
        assert!(!reads_back(control::DOCUMENT, true));
        assert!(!reads_back(50032, false)); // a window
        assert!(holds_typed("x\r\nHello from Flick", "Hello from Flick"));
        assert!(holds_typed("a\rb", "a\nb"));
        assert!(!holds_typed("Hello from Fli", "Hello from Flick"));
    }

    #[test]
    fn a_document_is_not_a_text_field() {
        // The brain treats "field" as a text field that keeps focus; a
        // Document is a whole web page or document.
        assert_eq!(role(control::DOCUMENT), "document");
        assert_eq!(role(control::EDIT), "field");
    }

    #[test]
    fn maps_controls_and_never_lists_password_fields_or_other_processes() {
        let me = TargetBinding {
            pid: 10,
            start_time: 99,
        };
        let el = |control_type, name: &str, pid, rect| UiaElement {
            control_type,
            name: name.into(),
            is_enabled: true,
            process_id: pid,
            rect,
            ..Default::default()
        };
        let mut pw = el(control::EDIT, "Password", 10, [0, 40, 100, 20]);
        pw.is_password = true;
        pw.value = Some("hunter2".into());
        let mut window = el(control::WINDOW, "Sign in", 10, [0, 0, 400, 300]);
        window.children = vec![
            el(control::EDIT, "User", 10, [0, 10, 100, 20]),
            pw,
            el(control::BUTTON, "OK", 10, [0, 80, 50, 20]),
            el(control::BUTTON, "Injected", 11, [0, 120, 50, 20]),
        ];
        let start = |pid: u32| Some(if pid == 10 { 99 } else { 1 });
        let node = to_ax(&window, &start);
        assert_eq!(node.children[1].value, None);
        let (table, _) = element_table(&[node], me, [400, 300]);
        let names: Vec<_> = table
            .iter()
            .map(|e| (e.role.as_str(), e.title.clone().unwrap()))
            .collect();
        assert_eq!(names, vec![("field", "User".to_string()), ("button", "OK".to_string())]);
        assert_eq!(role(control::SPLIT_BUTTON), "button");
        assert_eq!(role(12345), "group");
    }

    #[test]
    fn rects_map_into_the_frame() {
        // A 2560-wide region shown in a 1280-wide frame, offset by its origin.
        assert_eq!(
            frame_rect([300.0, 200.0, 100.0, 40.0], [100.0, 100.0, 2560.0, 1600.0], [1280, 800]),
            [100, 50, 50, 20]
        );
        assert_eq!(
            frame_rect([0.0, 0.0, 10.0, 10.0], [0.0, 0.0, 100.0, 100.0], [100, 100]),
            [0, 0, 10, 10]
        );
    }

    fn fixture() -> (UiaElement, TargetBinding) {
        let me = TargetBinding {
            pid: 10,
            start_time: 99,
        };
        let mut field = UiaElement {
            handle: 1,
            control_type: control::EDIT,
            name: "Name".into(),
            is_enabled: true,
            process_id: 10,
            rect: [10, 20, 200, 24],
            ..Default::default()
        };
        field.patterns.value = true;
        let mut button = UiaElement {
            handle: 2,
            control_type: control::BUTTON,
            name: "Press me".into(),
            is_enabled: true,
            process_id: 10,
            rect: [10, 100, 90, 30],
            ..Default::default()
        };
        button.patterns.invoke = true;
        let mut pw = UiaElement {
            handle: 3,
            control_type: control::EDIT,
            name: "Press me".into(),
            is_password: true,
            is_enabled: true,
            process_id: 10,
            rect: [10, 100, 90, 30],
            ..Default::default()
        };
        pw.patterns = Patterns {
            invoke: true,
            value: true,
            ..Default::default()
        };
        let window = UiaElement {
            handle: 0,
            control_type: control::WINDOW,
            name: "Fixture".into(),
            is_enabled: true,
            process_id: 10,
            rect: [0, 0, 400, 300],
            children: vec![pw, field, button],
            ..Default::default()
        };
        (window, me)
    }

    #[test]
    fn locate_finds_the_table_element_and_never_a_password_field() {
        let (window, me) = fixture();
        let start = |pid: u32| (pid == 10).then_some(99);
        let (table, _) = element_table(&[to_ax(&window, &start)], me, [400, 300]);
        let button = table.iter().find(|e| e.role == "button").unwrap();
        // The password field has the same name and rect; it is skipped, the button found.
        assert_eq!(
            locate(std::slice::from_ref(&window), button, &start, me)
                .unwrap()
                .handle,
            2
        );
        let mut moved = button.clone();
        moved.y += 5;
        assert!(locate(std::slice::from_ref(&window), &moved, &start, me).is_none());
        let reused = TargetBinding { pid: 10, start_time: 1 };
        assert!(
            locate(std::slice::from_ref(&window), button, &start, reused).is_none(),
            "pid reused"
        );
    }

    #[test]
    fn actions_pick_a_pattern_without_the_pointer() {
        let (window, _) = fixture();
        let [pw, field, button] = [&window.children[0], &window.children[1], &window.children[2]];
        assert_eq!(plan_act(button, &AxAction::Press).unwrap(), UiaAct::Invoke);
        assert_eq!(plan_act(button, &AxAction::Focus).unwrap().via(), "ax-focus");
        assert!(plan_act(button, &AxAction::Insert("x".into())).is_err());
        assert_eq!(plan_act(field, &AxAction::Press).unwrap(), UiaAct::Focus);
        let insert = AxAction::Insert("lo".into());
        let typed = plan_act(field, &insert).unwrap();
        assert_eq!((typed.via(), typed), ("ax-type", UiaAct::Type("lo".into())));
        assert!(plan_act(pw, &AxAction::Insert("secret".into())).is_err());
        assert!(plan_act(pw, &AxAction::Press).is_err());
        let mut check = UiaElement {
            control_type: control::CHECK_BOX,
            ..Default::default()
        };
        check.patterns.toggle = true;
        assert_eq!(plan_act(&check, &AxAction::Press).unwrap(), UiaAct::Toggle);
        let text = UiaElement {
            control_type: control::TEXT,
            ..Default::default()
        };
        assert!(plan_act(&text, &AxAction::Press).is_err());
    }

    #[test]
    fn default_action_is_the_last_press_fallback_and_never_for_passwords() {
        // A classic Win32 control with only LegacyIAccessible: pressable without the pointer.
        let mut legacy = UiaElement {
            control_type: control::BUTTON,
            ..Default::default()
        };
        legacy.patterns.default_action = true;
        let act = plan_act(&legacy, &AxAction::Press).unwrap();
        assert_eq!((act.via(), act), ("ax-press", UiaAct::DefaultAction));
        // A modern pattern always wins; a text field is still focused, not "pressed".
        legacy.patterns.invoke = true;
        assert_eq!(plan_act(&legacy, &AxAction::Press).unwrap(), UiaAct::Invoke);
        let mut field = UiaElement {
            control_type: control::EDIT,
            ..Default::default()
        };
        field.patterns.default_action = true;
        assert_eq!(plan_act(&field, &AxAction::Press).unwrap(), UiaAct::Focus);
        // Never on a password field, and never for typing.
        let mut pw = UiaElement {
            control_type: control::EDIT,
            is_password: true,
            ..Default::default()
        };
        pw.patterns.default_action = true;
        assert!(plan_act(&pw, &AxAction::Press).is_err());
        let mut other = UiaElement {
            control_type: control::BUTTON,
            ..Default::default()
        };
        other.patterns.default_action = true;
        assert!(plan_act(&other, &AxAction::Insert("x".into())).is_err());
    }

    #[test]
    fn values_are_read_for_plain_fields_only() {
        assert!(reads_value(control::EDIT, false, false));
        assert!(!reads_value(control::EDIT, true, false), "password field");
        assert!(!reads_value(control::EDIT, false, true), "under a password field");
        assert!(!reads_value(control::BUTTON, false, false));
        assert!(!reads_value(control::DOCUMENT, false, false), "documents can be huge");
        assert_eq!(clip_value(&"x".repeat(500)).len(), MAX_VALUE_CHARS);
        assert!(
            !property::CACHED.contains(&30045),
            "the value is never in the cache request"
        );
    }
    #[test]
    fn focus_and_press_on_a_field_run_in_the_foreground() {
        let button = UiaElement {
            control_type: control::BUTTON,
            patterns: Patterns {
                invoke: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let field = UiaElement {
            control_type: control::EDIT,
            patterns: Patterns {
                value: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(plan_act(&button, &AxAction::Focus).unwrap(), UiaAct::Focus);
        assert_eq!(plan_act(&field, &AxAction::Press).unwrap(), UiaAct::Focus);
        assert_eq!(plan_act(&button, &AxAction::Press).unwrap(), UiaAct::Invoke);
        assert!(matches!(
            plan_act(&field, &AxAction::Insert("x".into())).unwrap(),
            UiaAct::Type(_)
        ));
    }

    #[test]
    fn a_point_names_the_button_it_presses_and_never_a_password_field() {
        let el = |control_type, name: &str, rect| UiaElement {
            control_type,
            name: name.into(),
            is_enabled: true,
            rect,
            ..Default::default()
        };
        let region = [0.0, 0.0, 2000.0, 1000.0];
        let frame = [1000, 500];
        // The glyph inside the title bar's Close button stands for the button.
        let chain = [
            el(control::TEXT, "", [1900, 0, 40, 30]),
            UiaElement {
                automation_id: "Close".into(),
                ..el(control::BUTTON, "Close Calculator", [1880, 0, 60, 30])
            },
            el(control::WINDOW, "Calculator", [1000, 0, 940, 600]),
        ];
        let got = at_point(&chain, None, region, frame).unwrap();
        assert_eq!(got.role, "button");
        assert_eq!(got.title.as_deref(), Some("Close Calculator"));
        assert_eq!(got.id.as_deref(), Some("Close"));
        assert_eq!([got.x, got.y, got.w, got.h], [940, 0, 30, 15]);
        assert_eq!(got.dialog, None);
        // Nothing pressable: the innermost element, with its dialog.
        let got = at_point(&chain[2..], Some("Save As".into()), region, frame).unwrap();
        assert_eq!((got.role.as_str(), got.dialog.as_deref()), ("window", Some("Save As")));
        // A password field, or anything in one, is never named.
        let pw = UiaElement {
            is_password: true,
            ..el(control::EDIT, "Password", [0, 0, 100, 20])
        };
        assert!(at_point(&[pw], None, region, frame).is_none());
        assert!(at_point(&[], None, region, frame).is_none());
    }
}
