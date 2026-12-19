//! What a client may capture and read.
//!
//! Two capture scopes. Full screen is the default: the display the user picked.
//! Private mode binds the session to one app instance (pid plus process start
//! time) and fails closed: frames hold only that process's windows, a frame
//! from anything else or after the process is gone stops capture for good, and
//! no window means no frame (never a fallback to the full display).
//!
//! Accessibility reads are always limited to the bound target: element tables
//! never hold another process's elements, and secure (password) fields and
//! everything under them are never listed. The OS crates normalize roles
//! (UI Automation control types, AT-SPI roles) before calling in here.

use crate::protocol::{AxElement, DisplayInfo};

/// One app instance. A pid alone can be reused; the start time pins it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetBinding {
    pub pid: u32,
    /// OS process start time (Windows: creation FILETIME, Linux: /proc start ticks).
    pub start_time: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CaptureScope {
    FullScreen {
        display: u32,
    },
    Private {
        display: u32,
        binding: TargetBinding,
        name: String,
    },
}

impl CaptureScope {
    pub fn binding(&self) -> Option<TargetBinding> {
        match self {
            CaptureScope::Private { binding, .. } => Some(*binding),
            CaptureScope::FullScreen { .. } => None,
        }
    }
    pub fn display(&self) -> u32 {
        match self {
            CaptureScope::FullScreen { display } | CaptureScope::Private { display, .. } => *display,
        }
    }
}

/// A top-level window as the OS lists it, rect in global points.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub owner: TargetBinding,
    pub rect: [f64; 4],
    pub on_screen: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CapturePlan {
    /// Area captured, `[x, y, w, h]` in global points.
    pub region: [f64; 4],
    /// Private mode: everything outside these rects (global points) is blacked out.
    pub keep: Option<Vec<[f64; 4]>>,
    /// Private mode: number of the target's windows in the frame.
    pub windows: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Private mode and the target has no on-screen window: capture nothing.
    NoTargetWindow,
}

pub const CROP_PADDING_PT: f64 = 8.0;

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    (x2 > x1 && y2 > y1).then_some([x1, y1, x2 - x1, y2 - y1])
}

/// Windows lists windows topmost first. For the first visible window of
/// this app instance, pick the display showing the largest part of it.
/// On equal areas keep the earlier display (primary first).
pub fn private_display(binding: TargetBinding, displays: &[DisplayInfo], windows: &[WindowInfo]) -> Option<u32> {
    for window in windows.iter().filter(|w| w.owner == binding && w.on_screen) {
        let mut best = None;
        let mut area = 0.0;
        for d in displays {
            let [x, y] = d.origin;
            if let Some([_, _, w, h]) = intersect(window.rect, [x, y, d.width_pt, d.height_pt])
                && w * h > area
            {
                area = w * h;
                best = Some(d.id);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// Decide what one frame may show.
pub fn plan_capture(
    scope: &CaptureScope,
    display_bounds: [f64; 4],
    windows: &[WindowInfo],
) -> Result<CapturePlan, Refusal> {
    let binding = match scope {
        CaptureScope::FullScreen { .. } => {
            return Ok(CapturePlan {
                region: display_bounds,
                keep: None,
                windows: None,
            });
        }
        CaptureScope::Private { binding, .. } => *binding,
    };
    let mine: Vec<[f64; 4]> = windows
        .iter()
        .filter(|w| w.owner == binding && w.on_screen && w.rect[2] > 0.0 && w.rect[3] > 0.0)
        .filter_map(|w| intersect(w.rect, display_bounds))
        .collect();
    if mine.is_empty() {
        return Err(Refusal::NoTargetWindow);
    }
    let (mut x1, mut y1, mut x2, mut y2) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for r in &mine {
        x1 = x1.min(r[0]);
        y1 = y1.min(r[1]);
        x2 = x2.max(r[0] + r[2]);
        y2 = y2.max(r[1] + r[3]);
    }
    let p = CROP_PADDING_PT;
    let region = intersect([x1 - p, y1 - p, x2 - x1 + 2.0 * p, y2 - y1 + 2.0 * p], display_bounds)
        .ok_or(Refusal::NoTargetWindow)?;
    Ok(CapturePlan {
        region,
        windows: Some(mine.len() as u32),
        keep: Some(mine),
    })
}

/// Answers whether a pid is still the same process.
pub trait ProcessProbe {
    fn start_time(&self, pid: u32) -> Option<u64>;
}

/// Checks every frame before it is sent. In Private mode the first frame from
/// another process, or any frame after the target exited or its pid was
/// reused, latches the guard: capture stops for the rest of the session.
#[derive(Debug, Clone)]
pub struct FrameGuard {
    binding: Option<TargetBinding>,
    tripped: Option<String>,
}

impl FrameGuard {
    pub fn new(scope: &CaptureScope) -> Self {
        FrameGuard {
            binding: scope.binding(),
            tripped: None,
        }
    }
    pub fn tripped(&self) -> Option<&str> {
        self.tripped.as_deref()
    }
    /// `owner` is the process the capture backend says the frame came from.
    pub fn allow(&mut self, owner: Option<TargetBinding>, probe: &dyn ProcessProbe) -> bool {
        if self.tripped.is_some() {
            return false;
        }
        let Some(binding) = self.binding else { return true };
        let why = if owner != Some(binding) {
            Some("frame not from the bound target")
        } else if probe.start_time(binding.pid) != Some(binding.start_time) {
            Some("target exited or its pid was reused")
        } else {
            None
        };
        if let Some(why) = why {
            self.tripped = Some(why.to_string());
            return false;
        }
        true
    }
}

/// One accessibility node as an OS backend reads it, rect in frame pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AxNode {
    /// Normalized role: button, field, link, tab, menuitem, cell, row, checkbox,
    /// radio, combobox, slider, text, image, group, window, ...
    pub role: String,
    pub title: Option<String>,
    pub label: Option<String>,
    pub placeholder: Option<String>,
    pub id: Option<String>,
    pub value: Option<String>,
    pub enabled: bool,
    /// It has the keyboard (text fields only).
    pub focused: bool,
    /// A selected tab, row or radio button.
    pub selected: bool,
    /// A checkbox or switch: on or off. None: not an on-off control, or unread.
    pub on: Option<bool>,
    /// Password or other protected text: never listed, nor anything under it.
    pub secure: bool,
    pub owner: Option<TargetBinding>,
    pub rect: [i64; 4],
    pub children: Vec<AxNode>,
}

pub const MAX_ELEMENTS: usize = 150;
const CONTROLS: [&str; 13] = [
    "button", "field", "link", "tab", "menuitem", "cell", "row", "checkbox", "radio", "combobox", "slider", "document",
    "terminal",
];
const CONTENT: [&str; 4] = ["text", "image", "progressbar", "status"];

/// Build the numbered element table of the bound target: enabled controls,
/// then disabled ones, then text and images, each in reading order; at most
/// 150 (`truncated` when more). Nodes of other processes, secure fields and
/// their subtrees, and nodes whose centre is outside the frame are dropped.
pub fn element_table(roots: &[AxNode], binding: TargetBinding, frame: [u32; 2]) -> (Vec<AxElement>, bool) {
    let mut found: Vec<(u8, &AxNode)> = Vec::new();
    fn walk<'a>(n: &'a AxNode, binding: TargetBinding, frame: [u32; 2], out: &mut Vec<(u8, &'a AxNode)>) {
        if n.secure || n.owner != Some(binding) {
            return; // the whole subtree
        }
        let (cx, cy) = (n.rect[0] + n.rect[2] / 2, n.rect[1] + n.rect[3] / 2);
        let inside = cx >= 0 && cy >= 0 && cx < frame[0] as i64 && cy < frame[1] as i64;
        let group = if CONTROLS.contains(&n.role.as_str()) {
            Some(if n.enabled { 0 } else { 1 })
        } else if CONTENT.contains(&n.role.as_str()) {
            Some(2)
        } else {
            None
        };
        if let (Some(g), true) = (group, inside) {
            out.push((g, n));
        }
        for c in &n.children {
            walk(c, binding, frame, out);
        }
    }
    for r in roots {
        walk(r, binding, frame, &mut found);
    }
    found.sort_by_key(|(g, n)| (*g, n.rect[1], n.rect[0]));
    let truncated = found.len() > MAX_ELEMENTS;
    let table = found
        .into_iter()
        .take(MAX_ELEMENTS)
        .enumerate()
        .map(|(i, (_, n))| AxElement {
            n: Some(i as u32 + 1),
            role: n.role.clone(),
            title: n.title.clone(),
            label: n.label.clone(),
            placeholder: n.placeholder.clone(),
            id: n.id.clone(),
            value: wire_value(n),
            enabled: (!n.enabled).then_some(false),
            focused: n.focused.then_some(true),
            selected: n.selected.then_some(true),
            layer: None,
            dialog: None,
            system: None,
            secret: None,
            x: n.rect[0],
            y: n.rect[1],
            w: n.rect[2],
            h: n.rect[3],
        })
        .collect();
    (table, truncated)
}

/// The value a table carries: the field's text, or `on` / `off` for a
/// checkbox or switch (the brain prints those as a state).
fn wire_value(n: &AxNode) -> Option<String> {
    n.value
        .clone()
        .or_else(|| n.on.map(|on| if on { "on" } else { "off" }.to_string()))
}

/// One piece of a whole-screen read: the window in front, a window of the
/// same app on top of it (a menu, a drop-down, a dialog it owns), or the
/// taskbar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScreenPart {
    /// None: the window in front. `menu`, `popover`, `sheet`, `dialog`: on
    /// top of it. `taskbar`: the system's own bar.
    pub layer: Option<&'static str>,
    pub roots: Vec<AxNode>,
    /// A prompt of the system itself, and one only the user can answer.
    pub system: bool,
    pub secret: bool,
}

/// Layers that sit on top of the window in front: listed first.
pub const ON_TOP_LAYERS: [&str; 4] = ["menu", "popover", "sheet", "dialog"];
pub const TASKBAR_LAYER: &str = "taskbar";
/// When a screen has more than MAX_ELEMENTS, the taskbar still gets this many.
pub const TASKBAR_RESERVE: usize = 24;

/// The relevance group of a node in a whole-screen table, lowest first:
/// 0 enabled controls on top, 1 the focused field, 2 the app's enabled
/// controls, 3 the taskbar, 4 disabled controls, 5 text and images.
fn screen_group(n: &AxNode, layer: Option<&str>) -> Option<u8> {
    let role = n.role.as_str();
    if CONTROLS.contains(&role) {
        Some(if !n.enabled {
            4
        } else if layer.is_some_and(|l| ON_TOP_LAYERS.contains(&l)) {
            0
        } else if layer == Some(TASKBAR_LAYER) {
            3
        } else if n.focused {
            1
        } else {
            2
        })
    } else if CONTENT.contains(&role) && layer != Some(TASKBAR_LAYER) {
        Some(5)
    } else {
        None
    }
}

/// Build the numbered element table of a whole shared screen: what is on top
/// first, then the focused field, the controls of the window in front, the
/// taskbar, disabled controls, then text and images; each group in reading
/// order, at most 150 (`truncated` when more). The cap is by relevance: with
/// too many elements the controls keep their place, the taskbar keeps up to
/// TASKBAR_RESERVE, and text takes what is left. `parts` come front to back,
/// and what is in a window behind comes after it in its group. Secure fields and their
/// subtrees, and nodes whose centre is outside the frame, are dropped.
pub fn screen_table(parts: &[ScreenPart], frame: [u32; 2]) -> (Vec<AxElement>, bool) {
    let mut found: Vec<(u8, &ScreenPart, &AxNode)> = Vec::new();
    let mut ranks: Vec<usize> = Vec::new();
    fn walk<'a>(
        n: &'a AxNode,
        part: &'a ScreenPart,
        frame: [u32; 2],
        out: &mut Vec<(u8, &'a ScreenPart, &'a AxNode)>,
    ) {
        if n.secure {
            return; // the whole subtree
        }
        let (cx, cy) = (n.rect[0] + n.rect[2] / 2, n.rect[1] + n.rect[3] / 2);
        let inside =
            n.rect[2] > 0 && n.rect[3] > 0 && cx >= 0 && cy >= 0 && cx < frame[0] as i64 && cy < frame[1] as i64;
        if let (Some(g), true) = (screen_group(n, part.layer), inside) {
            out.push((g, part, n));
        }
        for c in &n.children {
            walk(c, part, frame, out);
        }
    }
    for (rank, p) in parts.iter().enumerate() {
        for r in &p.roots {
            walk(r, p, frame, &mut found);
        }
        ranks.resize(found.len(), rank);
    }
    let mut found: Vec<_> = found.into_iter().zip(ranks).collect();
    found.sort_by_key(|((g, _, n), rank)| (*g, *rank, n.rect[1], n.rect[0]));
    let mut found: Vec<_> = found.into_iter().map(|(f, _)| f).collect();
    let truncated = found.len() > MAX_ELEMENTS;
    if truncated {
        let count = |g: u8| found.iter().filter(|(x, _, _)| *x == g).count();
        let taskbar = count(3).min(TASKBAR_RESERVE);
        let controls = (count(0) + count(1) + count(2)).min(MAX_ELEMENTS - taskbar);
        let disabled = count(4).min(MAX_ELEMENTS - taskbar - controls);
        let content = MAX_ELEMENTS - taskbar - controls - disabled;
        // What each bucket may still take: controls, taskbar, disabled, content.
        let mut left = [controls, taskbar, disabled, content];
        found.retain(|(g, _, _)| {
            let bucket = match *g {
                0..=2 => 0,
                3 => 1,
                4 => 2,
                _ => 3,
            };
            let keep = left[bucket] > 0;
            if keep {
                left[bucket] -= 1;
            }
            keep
        });
    }
    let table = found
        .into_iter()
        .enumerate()
        .map(|(i, (_, part, n))| AxElement {
            n: Some(i as u32 + 1),
            role: n.role.clone(),
            title: n.title.clone(),
            label: n.label.clone(),
            placeholder: n.placeholder.clone(),
            id: n.id.clone(),
            value: wire_value(n),
            enabled: (!n.enabled).then_some(false),
            focused: n.focused.then_some(true),
            selected: n.selected.then_some(true),
            layer: part.layer.map(str::to_string),
            dialog: None,
            system: part.system.then_some(true),
            secret: part.secret.then_some(true),
            x: n.rect[0],
            y: n.rect[1],
            w: n.rect[2],
            h: n.rect[3],
        })
        .collect();
    (table, truncated)
}

/// The element of an older table in a fresh read of the screen: the same
/// role, names and layer at the same place (within a pixel), else the one
/// element with that role, layer and a name that moved (the page scrolled, a
/// window was dragged). None: it is gone, or cannot be told from another.
pub fn same_or_moved(el: &AxElement, now: &[AxElement]) -> Option<AxElement> {
    fn names(e: &AxElement) -> [&Option<String>; 4] {
        [&e.title, &e.label, &e.placeholder, &e.id]
    }
    let alike: Vec<&AxElement> = now
        .iter()
        .filter(|e| e.role == el.role && e.layer == el.layer && names(e) == names(el))
        .collect();
    let near = |e: &AxElement| {
        (e.x - el.x).abs() <= 1 && (e.y - el.y).abs() <= 1 && (e.w - el.w).abs() <= 1 && (e.h - el.h).abs() <= 1
    };
    if let Some(e) = alike.iter().find(|e| near(**e)) {
        return Some(AxElement::clone(e));
    }
    let named = names(el).iter().any(|n| n.is_some());
    match alike.as_slice() {
        [e] if named => Some(AxElement::clone(e)),
        _ => None,
    }
}

/// `client.state.frontmost_app`: the target's name when it is frontmost, else
/// None. Another app's name never leaves the client.
///
/// Private mode: the target's name while it is in front, never another app's.
/// With the whole screen shared the app in front is in the picture anyway:
/// its name is sent, so "search for X" knows a browser is in front.
pub fn frontmost_for_wire(front: Option<&FrontApp>, scope: &CaptureScope) -> Option<String> {
    let front = front?;
    match scope {
        CaptureScope::Private { binding, name, .. } => (front.binding == *binding).then(|| name.clone()),
        CaptureScope::FullScreen { .. } => Some(front.name.clone()),
    }
}

/// The app whose window has the keyboard.
#[derive(Debug, Clone, PartialEq)]
pub struct FrontApp {
    pub binding: TargetBinding,
    /// As people know it ("Google Chrome"), never a window title.
    pub name: String,
    /// The system knows it as a web browser. None: this client cannot tell.
    pub browser: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: TargetBinding = TargetBinding {
        pid: 42,
        start_time: 1000,
    };
    const OTHER: TargetBinding = TargetBinding { pid: 7, start_time: 5 };
    const REUSED: TargetBinding = TargetBinding {
        pid: 42,
        start_time: 2000,
    };

    fn private() -> CaptureScope {
        CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        }
    }

    struct Probe(Option<u64>);
    impl ProcessProbe for Probe {
        fn start_time(&self, _pid: u32) -> Option<u64> {
            self.0
        }
    }

    #[test]
    fn full_screen_is_the_default_scope_and_captures_the_display() {
        let plan = plan_capture(
            &CaptureScope::FullScreen { display: 1 },
            [0.0, 0.0, 1920.0, 1080.0],
            &[],
        )
        .unwrap();
        assert_eq!(
            plan,
            CapturePlan {
                region: [0.0, 0.0, 1920.0, 1080.0],
                keep: None,
                windows: None
            }
        );
    }

    #[test]
    fn private_display_follows_the_top_window_of_the_bound_instance() {
        let display = |id, origin| DisplayInfo {
            id,
            origin,
            width_pt: 1280.0,
            height_pt: 800.0,
            scale: 1.0,
        };
        let displays = [display(1, [0.0, 0.0]), display(7, [-1280.0, -200.0])];
        let win = |owner, rect, on_screen| WindowInfo { owner, rect, on_screen };
        let primary = [50.0, 50.0, 800.0, 500.0];
        let windows = [
            win(OTHER, primary, true),
            win(REUSED, primary, true),
            win(APP, primary, false),
            win(APP, [10.0, -150.0, 100.0, 50.0], true), // gap between displays
            win(APP, [-320.0, 50.0, 400.0, 200.0], true),
            win(APP, primary, true),
        ];
        assert_eq!(private_display(APP, &displays, &windows), Some(7));
        assert_eq!(private_display(APP, &displays, &windows[..4]), None);
        let tie = win(APP, [-100.0, 10.0, 200.0, 50.0], true);
        assert_eq!(private_display(APP, &displays, &[tie]), Some(1));
    }

    #[test]
    fn private_mode_crops_to_the_target_and_fails_closed() {
        let win = |owner, rect, on_screen| WindowInfo { owner, rect, on_screen };
        let windows = [
            win(APP, [100.0, 100.0, 400.0, 300.0], true),
            win(APP, [600.0, 120.0, 100.0, 100.0], true),
            win(OTHER, [0.0, 0.0, 1920.0, 1080.0], true),
            win(REUSED, [50.0, 50.0, 10.0, 10.0], true),
            win(APP, [900.0, 900.0, 50.0, 50.0], false),
        ];
        let plan = plan_capture(&private(), [0.0, 0.0, 1920.0, 1080.0], &windows).unwrap();
        assert_eq!(plan.region, [92.0, 92.0, 616.0, 316.0]);
        assert_eq!(plan.windows, Some(2));
        assert_eq!(plan.keep.unwrap().len(), 2);
        // Only other apps' windows, or the target minimized: nothing at all.
        assert_eq!(
            plan_capture(&private(), [0.0, 0.0, 1920.0, 1080.0], &windows[2..]),
            Err(Refusal::NoTargetWindow)
        );
    }

    #[test]
    fn frame_guard_latches_on_a_foreign_frame_or_pid_reuse() {
        let alive = Probe(Some(1000));
        let mut g = FrameGuard::new(&private());
        assert!(g.allow(Some(APP), &alive));
        assert!(!g.allow(Some(OTHER), &alive));
        assert!(!g.allow(Some(APP), &alive), "stays stopped for good");
        let mut g = FrameGuard::new(&private());
        assert!(!g.allow(Some(APP), &Probe(Some(2000))), "pid reused");
        let mut g = FrameGuard::new(&private());
        assert!(!g.allow(None, &alive), "unknown owner");
        let mut g = FrameGuard::new(&CaptureScope::FullScreen { display: 1 });
        assert!(g.allow(None, &Probe(None)));
    }

    fn node(role: &str, title: &str, owner: TargetBinding, rect: [i64; 4]) -> AxNode {
        AxNode {
            role: role.into(),
            title: Some(title.into()),
            enabled: true,
            owner: Some(owner),
            rect,
            ..Default::default()
        }
    }

    #[test]
    fn element_table_holds_only_the_target_and_skips_secure_fields() {
        let mut login = node("group", "login", APP, [0, 0, 400, 300]);
        let mut password = node("field", "Password", APP, [10, 50, 200, 20]);
        password.secure = true;
        password.children.push(node("text", "inner", APP, [12, 52, 10, 10]));
        let mut disabled = node("button", "Later", APP, [10, 10, 50, 20]);
        disabled.enabled = false;
        login.children = vec![
            node("text", "Welcome", APP, [10, 0, 80, 10]),
            password,
            node("button", "Sign in", APP, [100, 100, 60, 20]),
            disabled,
            node("field", "User", APP, [10, 20, 200, 20]),
            node("button", "Other app", OTHER, [10, 200, 60, 20]),
            node("button", "Offscreen", APP, [5000, 5000, 10, 10]),
        ];
        let (table, truncated) = element_table(&[login], APP, [400, 300]);
        let names: Vec<_> = table
            .iter()
            .map(|e| (e.n.unwrap(), e.title.clone().unwrap(), e.enabled))
            .collect();
        assert_eq!(
            names,
            vec![
                (1, "User".to_string(), None),
                (2, "Sign in".to_string(), None),
                (3, "Later".to_string(), Some(false)),
                (4, "Welcome".to_string(), None),
            ]
        );
        assert!(!truncated);
        let many: Vec<AxNode> = (0..200).map(|i| node("button", "b", APP, [i, 0, 1, 1])).collect();
        let (table, truncated) = element_table(&many, APP, [400, 300]);
        assert_eq!((table.len(), truncated), (MAX_ELEMENTS, true));
    }

    #[test]
    fn screen_table_lists_what_is_on_top_first_and_marks_the_taskbar() {
        let mut window = node("window", "Notes", APP, [0, 0, 400, 260]);
        let mut password = node("field", "Password", APP, [10, 200, 200, 20]);
        password.secure = true;
        password.children.push(node("text", "inner", APP, [12, 202, 10, 10]));
        let mut search = node("field", "Search", APP, [10, 40, 200, 20]);
        search.focused = true;
        search.value = Some("cats".into());
        let mut wifi = node("checkbox", "Wi-Fi", APP, [10, 100, 80, 20]);
        wifi.on = Some(true);
        let mut tab = node("tab", "Week", APP, [100, 10, 60, 20]);
        tab.selected = true;
        let mut later = node("button", "Later", APP, [10, 70, 50, 20]);
        later.enabled = false;
        window.children = vec![
            node("text", "Welcome", APP, [10, 130, 80, 10]),
            node("button", "New", APP, [10, 10, 50, 20]),
            tab,
            search,
            later,
            wifi,
            password,
            node("button", "Offscreen", APP, [5000, 5000, 10, 10]),
        ];
        let menu = node("menuitem", "Copy", APP, [20, 150, 100, 20]);
        let mut bar = node("group", "Taskbar", OTHER, [0, 260, 400, 40]);
        bar.children = vec![
            node("button", "Start", OTHER, [0, 262, 40, 36]),
            node("text", "12:00", OTHER, [350, 270, 40, 20]),
        ];
        let parts = [
            ScreenPart { layer: Some(TASKBAR_LAYER), roots: vec![bar], ..Default::default() },
            ScreenPart { layer: None, roots: vec![window], ..Default::default() },
            ScreenPart { layer: Some("menu"), roots: vec![menu], ..Default::default() },
        ];
        let (table, truncated) = screen_table(&parts, [400, 300]);
        let rows: Vec<_> = table
            .iter()
            .map(|e| (e.n.unwrap(), e.title.clone().unwrap(), e.layer.clone()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (1, "Copy".to_string(), Some("menu".to_string())), // on top
                (2, "Search".to_string(), None),                   // has the keyboard
                (3, "New".to_string(), None),
                (4, "Week".to_string(), None),
                (5, "Wi-Fi".to_string(), None),
                (6, "Start".to_string(), Some("taskbar".to_string())),
                (7, "Later".to_string(), None), // disabled
                (8, "Welcome".to_string(), None), // text; the taskbar's clock text is not listed
            ]
        );
        assert!(!truncated);
        assert_eq!((table[1].focused, table[1].value.as_deref()), (Some(true), Some("cats")));
        assert_eq!(table[3].selected, Some(true));
        assert_eq!(table[4].value.as_deref(), Some("on"));
        assert_eq!(table[6].enabled, Some(false));
        assert!(table.iter().all(|e| e.title.as_deref() != Some("Password") && e.title.as_deref() != Some("inner")));
    }

    #[test]
    fn a_window_behind_comes_after_the_one_in_front() {
        let parts = [
            ScreenPart { layer: None, roots: vec![node("button", "Replace", APP, [10, 200, 50, 20])], ..Default::default() },
            ScreenPart { layer: None, roots: vec![node("button", "Bold", APP, [10, 10, 50, 20])], ..Default::default() },
        ];
        let (table, _) = screen_table(&parts, [400, 300]);
        let names: Vec<_> = table.iter().map(|e| e.title.as_deref().unwrap()).collect();
        assert_eq!(names, ["Replace", "Bold"]);
    }

    #[test]
    fn a_crowded_screen_keeps_controls_and_the_taskbar_before_text() {
        let texts: Vec<AxNode> = (0..200).map(|i| node("text", "t", APP, [i, 0, 1, 1])).collect();
        let buttons: Vec<AxNode> = (0..100).map(|i| node("button", "b", APP, [i, 10, 1, 1])).collect();
        let pins: Vec<AxNode> = (0..40).map(|i| node("button", "pin", OTHER, [i, 290, 1, 1])).collect();
        let parts = [
            ScreenPart { layer: None, roots: [texts, buttons].concat(), ..Default::default() },
            ScreenPart { layer: Some(TASKBAR_LAYER), roots: pins, ..Default::default() },
        ];
        let (table, truncated) = screen_table(&parts, [400, 300]);
        let count = |title: &str| table.iter().filter(|e| e.title.as_deref() == Some(title)).count();
        assert!(truncated);
        assert_eq!(table.len(), MAX_ELEMENTS);
        assert_eq!((count("b"), count("pin"), count("t")), (100, TASKBAR_RESERVE, MAX_ELEMENTS - 100 - TASKBAR_RESERVE));
        assert_eq!(table.iter().map(|e| e.n.unwrap()).collect::<Vec<_>>(), (1..=MAX_ELEMENTS as u32).collect::<Vec<_>>());
        // More controls than fit: the taskbar still keeps its share.
        let many: Vec<AxNode> = (0..300).map(|i| node("button", "b", APP, [i, 10, 1, 1])).collect();
        let pins: Vec<AxNode> = (0..40).map(|i| node("button", "pin", OTHER, [i, 290, 1, 1])).collect();
        let parts = [
            ScreenPart { layer: None, roots: many, ..Default::default() },
            ScreenPart { layer: Some(TASKBAR_LAYER), roots: pins, ..Default::default() },
        ];
        let (table, _) = screen_table(&parts, [400, 300]);
        let count = |title: &str| table.iter().filter(|e| e.title.as_deref() == Some(title)).count();
        assert_eq!((count("b"), count("pin")), (MAX_ELEMENTS - TASKBAR_RESERVE, TASKBAR_RESERVE));
    }

    #[test]
    fn an_element_is_found_again_where_it_was_or_where_it_moved() {
        let table = |nodes: Vec<AxNode>| screen_table(&[ScreenPart { layer: None, roots: nodes, ..Default::default() }], [400, 300]).0;
        let before = table(vec![node("button", "Send", APP, [10, 10, 50, 20]), node("button", "Open", APP, [10, 40, 50, 20])]);
        let send = before[0].clone();
        // The same place, a pixel off.
        let now = table(vec![node("button", "Send", APP, [11, 10, 50, 20])]);
        assert_eq!(same_or_moved(&send, &now).map(|e| e.x), Some(11));
        // The page scrolled: the one element with that role and name.
        let now = table(vec![node("button", "Send", APP, [10, 120, 50, 20]), node("button", "Open", APP, [10, 150, 50, 20])]);
        assert_eq!(same_or_moved(&send, &now).map(|e| e.y), Some(120));
        // Two with the name and neither where it was: it cannot be told which.
        let now = table(vec![node("button", "Send", APP, [10, 120, 50, 20]), node("button", "Send", APP, [10, 200, 50, 20])]);
        assert_eq!(same_or_moved(&send, &now), None);
        // Gone.
        assert_eq!(same_or_moved(&send, &table(vec![node("button", "Open", APP, [10, 10, 50, 20])])), None);
        // An unnamed element is only itself at its own place.
        let mut bare = node("button", "", APP, [10, 10, 50, 20]);
        bare.title = None;
        let unnamed = table(vec![bare.clone()])[0].clone();
        bare.rect = [10, 120, 50, 20];
        assert_eq!(same_or_moved(&unnamed, &table(vec![bare])), None);
    }

    #[test]
    fn other_apps_names_never_reach_the_wire() {
        let front = |binding| FrontApp {
            binding,
            name: "Some App".into(),
            browser: None,
        };
        let screen = CaptureScope::FullScreen { display: 1 };
        assert_eq!(
            frontmost_for_wire(Some(&front(APP)), &private()),
            Some("FixtureApp".into())
        );
        assert_eq!(frontmost_for_wire(Some(&front(OTHER)), &private()), None);
        assert_eq!(
            frontmost_for_wire(Some(&front(OTHER)), &screen),
            Some("Some App".into())
        );
        assert_eq!(frontmost_for_wire(None, &screen), None);
    }
}
