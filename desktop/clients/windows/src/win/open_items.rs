//! Window and browser chrome discovery. UIA calls run in a separate COM
//! apartment. Neither native identities nor diagnostic text leave it.
use super::{launch, probe};
use flick_client_core::privacy::TargetBinding;
use serde_json::{Value, json};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
};

const LIMIT: usize = 32;
const BUDGET: Duration = Duration::from_millis(750);
type Bound = Option<TargetBinding>;

#[derive(Default)]
pub(super) struct Catalog {
    worker: Option<SyncSender<Job>>,
    pending: Option<Receiver<(Vec<Item>, Instant)>>,
    next: Option<Instant>,
    items: Vec<Item>,
    revision: u64,
    fresh: bool,
}
enum Job {
    Scan(Bound, bool, Instant, SyncSender<(Vec<Item>, Instant)>),
    Focus(Item, Instant, SyncSender<bool>),
}

#[derive(Clone, PartialEq)]
struct Item {
    hwnd: isize,
    owner: TargetBinding,
    app: String,
    bundle: String,
    title: String,
    tab: Option<Vec<i32>>,
    window: usize,
    active: bool,
    front: bool,
}

fn private(s: &str) -> bool {
    let s = s.to_lowercase();
    [
        "incognito",
        "inprivate",
        "private browsing",
        "private window",
        "private mode",
    ]
    .iter()
    .any(|x| s.contains(x))
}
fn plain(s: &str) -> String {
    if s.split_whitespace().any(|word| {
        word.contains("://")
            || word.to_ascii_lowercase().starts_with("www.")
            || word.starts_with("data:")
            || word.starts_with("file:")
    }) {
        return String::new();
    }
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}
impl Item {
    fn wire(&self, n: usize, local: bool) -> Value {
        let mut item = json!({"n":n,"kind":if self.tab.is_some(){"tab"}else{"window"},
            "app":plain(&self.app),"bundle":self.bundle,"window":self.window,"active":self.active,"front":self.front,"privacy":"unknown"});
        if local {
            item["title"] = plain(&self.title).into();
        }
        item
    }
}
impl Catalog {
    pub(super) fn poll(&mut self, bound: Bound, local: bool) -> Option<Value> {
        let now = Instant::now();
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((items, deadline)) => {
                    self.pending = None;
                    if now <= deadline && (!self.fresh || self.items != items) {
                        self.items = items;
                        self.revision += 1;
                        self.fresh = true;
                        let items: Vec<_> = self
                            .items
                            .iter()
                            .enumerate()
                            .map(|(i, x)| x.wire(i + 1, local))
                            .collect();
                        return Some(json!({"revision":self.revision,"items":items}));
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
        if self.next.is_none_or(|t| now >= t) {
            let worker = self.worker.get_or_insert_with(|| {
                let (tx, rx) = mpsc::sync_channel(1);
                std::thread::spawn(move || run(rx));
                tx
            });
            let (tx, rx) = mpsc::sync_channel(1);
            if worker.try_send(Job::Scan(bound, local, now + BUDGET, tx)).is_ok() {
                self.pending = Some(rx);
            }
            self.next = Some(now + Duration::from_secs(4));
        }
        None
    }
    pub(super) fn focus(&mut self, revision: Option<u64>, n: u32, bound: Bound) -> Result<(), String> {
        let valid = self.fresh && revision == Some(self.revision);
        self.fresh = false;
        self.pending = None;
        self.next = None;
        let stale = || "stale_target".to_string();
        let item = self
            .items
            .get((n as usize).wrapping_sub(1))
            .filter(|x| valid && bound.is_none_or(|b| b == x.owner))
            .ok_or_else(stale)?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.worker
            .as_ref()
            .ok_or_else(stale)?
            .try_send(Job::Focus(item.clone(), Instant::now() + BUDGET, tx))
            .map_err(|_| stale())?;
        rx.recv_timeout(BUDGET).unwrap_or(false).then_some(()).ok_or_else(stale)
    }
}

fn run(rx: Receiver<Job>) {
    // SAFETY: all automation interfaces are created, used and dropped on this thread.
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        let ui: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        for job in rx {
            match job {
                Job::Scan(bound, local, until, tx) => {
                    let _ = tx.send((scan(ui.as_ref(), bound, local, until), until));
                }
                Job::Focus(item, until, tx) => {
                    let _ = tx.send(focus(ui.as_ref(), &item, until));
                }
            }
        }
        drop(ui);
        CoUninitialize();
    }
}

// Stable identity for rechecking a tab, never serialized.
fn runtime(e: &IUIAutomationElement) -> Option<Vec<i32>> {
    use windows::Win32::System::Ole::*;
    // SAFETY: UIA returns an owned one-dimensional SAFEARRAY of LONGs.
    unsafe {
        let a = e.GetRuntimeId().ok()?;
        if a.is_null() {
            return None;
        }
        let result = (|| {
            let lo = SafeArrayGetLBound(a, 1).ok()?;
            let hi = SafeArrayGetUBound(a, 1).ok()?;
            if !(0..64).contains(&hi.checked_sub(lo)?) {
                return None;
            }
            (lo..=hi)
                .map(|i| {
                    let mut v = 0i32;
                    SafeArrayGetElement(a, &i, (&mut v as *mut i32).cast()).ok()?;
                    Some(v)
                })
                .collect()
        })();
        let _ = SafeArrayDestroy(a);
        result
    }
}
struct Tab {
    id: Vec<i32>,
    title: String,
    active: bool,
    pattern: IUIAutomationSelectionItemPattern,
}
fn tabs(ui: &IUIAutomation, h: isize, until: Instant) -> Option<Vec<Tab>> {
    // SAFETY: bounded traversal of chrome only. Never focus, expand, or enter a document.
    unsafe {
        let root = ui.ElementFromHandle(probe::hwnd(h)).ok()?;
        let walk = ui.ControlViewWalker().ok()?;
        let mut queue = std::collections::VecDeque::from([root]);
        let mut out = Vec::new();
        let mut remaining = 240;
        while let Some(parent) = queue.pop_front() {
            if Instant::now() >= until {
                return None;
            }
            let mut child = walk.GetFirstChildElement(&parent);
            while let Ok(e) = child {
                if remaining == 0 || Instant::now() >= until {
                    return None;
                }
                remaining -= 1;
                child = walk.GetNextSiblingElement(&e);
                let Ok(kind) = e.CurrentControlType() else { continue };
                if kind == UIA_DocumentControlTypeId || e.CurrentIsPassword().is_ok_and(|v| v.as_bool()) {
                    continue;
                }
                if kind == UIA_TabItemControlTypeId {
                    let title = e.CurrentName().ok()?.to_string();
                    if title.is_empty() || private(&title) {
                        continue;
                    }
                    if let (Some(id), Ok(pattern)) = (
                        runtime(&e),
                        e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId),
                    ) {
                        let active = pattern.CurrentIsSelected().ok()?.as_bool();
                        out.push(Tab {
                            id,
                            title,
                            active,
                            pattern,
                        });
                    }
                    if out.len() >= LIMIT {
                        break;
                    }
                } else if kind == UIA_ButtonControlTypeId || kind == UIA_TextControlTypeId {
                    if e.CurrentName().is_ok_and(|s| private(&s.to_string())) {
                        return None;
                    }
                } else if kind != UIA_EditControlTypeId && kind != UIA_ListControlTypeId {
                    queue.push_back(e);
                }
            }
        }
        Some(out)
    }
}
fn scan(ui: Option<&IUIAutomation>, bound: Bound, local: bool, until: Instant) -> Vec<Item> {
    let mut out = Vec::new();
    // SAFETY: read-only.
    let front = unsafe { GetForegroundWindow() }.0 as isize;
    for raw in probe::raw_windows() {
        if out.len() >= LIMIT || Instant::now() >= until {
            break;
        }
        if !raw.visible || raw.cloaked || raw.tool {
            continue;
        }
        let (pid, _) = crate::winlist::owner(&raw);
        if pid == std::process::id() || bound.is_some_and(|b| b.pid != pid) {
            continue;
        }
        let Some(start_time) = probe::start_time(pid) else {
            continue;
        };
        let owner = TargetBinding { pid, start_time };
        if bound.is_some_and(|b| b != owner) {
            continue;
        }
        let hwnd = raw.hwnd;
        let title = launch::title(hwnd);
        if title.is_empty() || private(&title) {
            continue;
        }
        let Some(path) = probe::image_path(pid) else { continue };
        let app = probe::program_name(&path).unwrap_or_else(|| crate::launch::exe_stem(&path));
        if app.is_empty() || private(&app) {
            continue;
        }
        let Some(exe) = std::path::Path::new(&path).file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if exe.chars().count() > 256 || exe.chars().any(char::is_control) {
            continue;
        }
        let browser = launch::browser_of(pid).is_some();
        let children = if browser && local {
            let Some(tabs) = ui.and_then(|u| tabs(u, hwnd, until)) else {
                continue;
            };
            tabs
        } else {
            Vec::new()
        };
        let window = out.len() + 1;
        let item = Item {
            hwnd,
            owner,
            app,
            bundle: exe.to_owned(),
            title,
            tab: None,
            window,
            active: hwnd == front,
            front: hwnd == front,
        };
        out.push(item.clone());
        for tab in children.into_iter().take(LIMIT - out.len()) {
            out.push(Item {
                tab: Some(tab.id),
                title: tab.title,
                active: tab.active,
                ..item.clone()
            });
        }
    }
    out
}
/// An active frame is not enough: verify the keyboard focus of its
/// foreground input queue and the exact root, including hosted Store apps.
fn has_focus(item: &Item) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GUITHREADINFO, GetAncestor, GetGUIThreadInfo};
    let root = probe::hwnd(item.hwnd);
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only query for the foreground input queue.
    unsafe {
        GetGUIThreadInfo(0, &mut gui).is_ok()
            && !gui.hwndFocus.is_invalid()
            && GetAncestor(gui.hwndFocus, GA_ROOT) == root
            && GetForegroundWindow() == root
            && probe::owner_of(root).0 == item.owner.pid
            && probe::start_time(item.owner.pid) == Some(item.owner.start_time)
    }
}

fn focus(ui: Option<&IUIAutomation>, item: &Item, until: Instant) -> bool {
    let hwnd = probe::hwnd(item.hwnd);
    let live = || {
        probe::owner_of(hwnd).0 == item.owner.pid && probe::start_time(item.owner.pid) == Some(item.owner.start_time)
    };
    if !live() {
        return false;
    }
    let title = launch::title(item.hwnd);
    if private(&title) || title.is_empty() {
        return false;
    }
    let tab = if let Some(id) = &item.tab {
        let Some(t) = ui
            .and_then(|u| tabs(u, item.hwnd, until))
            .and_then(|ts| ts.into_iter().find(|t| t.id == *id && t.title == item.title))
        else {
            return false;
        };
        Some(t)
    } else {
        if title != item.title {
            return false;
        }
        None
    };
    if !live() || Instant::now() >= until {
        return false;
    }
    // SAFETY: exact window and owner rechecked. Never fall back to another window.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        if GetForegroundWindow() != hwnd {
            let _ = SetForegroundWindow(hwnd);
        }
        if GetForegroundWindow() != hwnd || !live() || Instant::now() >= until {
            return false;
        }
        if let Some(t) = tab {
            return t.pattern.Select().is_ok()
                && t.pattern.CurrentIsSelected().is_ok_and(|s| s.as_bool())
                && has_focus(item);
        }
        has_focus(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Item {
        Item {
            hwnd: 98765,
            owner: TargetBinding {
                pid: 99999,
                start_time: 42,
            },
            app: "Fixture".into(),
            bundle: "fixture.exe".into(),
            title: "Local Fixture".into(),
            tab: None,
            window: 1,
            active: true,
            front: true,
        }
    }

    #[test]
    fn private_indicators_and_wire_redaction() {
        for label in ["InPrivate", "Incognito", "Private Browsing", "Private Window"] {
            assert!(private(label));
        }
        let mut item = example();
        let remote = item.wire(1, false);
        assert_eq!(
            remote,
            json!({"n":1,"app":"Fixture","bundle":"fixture.exe","window":1,"active":true,"front":true,"kind":"window","privacy":"unknown"})
        );
        assert_eq!(item.wire(1, true)["title"], "Local Fixture");
        item.title = "Example https://invalid.local/".into();
        assert_eq!(item.wire(1, true)["title"], "");
        assert_eq!(plain(&"x".repeat(121)).len(), 120);
    }

    #[test]
    fn stale_or_off_bound_item_never_reaches_the_worker() {
        for (revision, n, bound) in [
            (None, 1, None),
            (Some(4), 1, None),
            (Some(5), 0, None),
            (Some(5), 2, None),
            (
                Some(5),
                1,
                Some(TargetBinding {
                    pid: 99999,
                    start_time: 43,
                }),
            ),
        ] {
            let (tx, rx) = mpsc::sync_channel(1);
            let mut c = Catalog {
                worker: Some(tx),
                fresh: true,
                items: vec![example()],
                revision: 5,
                ..Default::default()
            };
            assert!(c.focus(revision, n, bound).is_err());
            assert!(rx.try_recv().is_err());
            assert!(!c.fresh && c.next.is_none());
        }
    }

    #[test]
    #[ignore = "needs an isolated, background browser fixture"]
    fn measure_fixture() {
        let pid = std::env::var("FLICK_TEST_WINDOW_PID").unwrap().parse().unwrap();
        let bound = TargetBinding {
            pid,
            start_time: probe::start_time(pid).unwrap(),
        };
        let mut c = Catalog::default();
        for _ in 0..4 {
            let before = unsafe { GetForegroundWindow() };
            assert_ne!(probe::pid_of(before), pid);
            let start = Instant::now();
            c.next = None;
            c.fresh = false;
            loop {
                if let Some(v) = c.poll(Some(bound), true) {
                    let rows = v["items"].as_array().unwrap();
                    println!(
                        "scan_ms={} windows={} tabs={} active={}",
                        start.elapsed().as_millis(),
                        rows.iter().filter(|x| x["kind"] == "window").count(),
                        rows.iter().filter(|x| x["kind"] == "tab").count(),
                        rows.iter()
                            .filter(|x| x["kind"] == "tab" && x["active"] == true)
                            .count()
                    );
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(1));
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(unsafe { GetForegroundWindow() }, before);
        }
    }
}
