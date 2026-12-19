use super::*;
use flick_client_core::lines::Line;
use serde_json::{Value, json};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::{IUIAutomationRangeValuePattern, UIA_RangeValuePatternId};
use windows::Win32::UI::WindowsAndMessaging::*;

fn requested(text: &str, low: f64, high: f64) -> Result<f64, String> {
    let invalid = "set_out_of_range";
    let number = |s: &str| s.trim().parse::<f64>().map_err(|_| invalid);
    let value = if let Some(p) = text.strip_suffix('%') {
        let pct = number(p)?;
        if !(0.0..=100.0).contains(&pct) {
            return Err(invalid.into());
        }
        low + (high - low) * pct / 100.0
    } else if text.contains(':') {
        let parts: Vec<_> = text.split(':').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(invalid.into());
        }
        let mut seconds = 0.0;
        for (i, s) in parts.iter().enumerate() {
            let v = number(s)?;
            if v < 0.0 || (i > 0 && v >= 60.0) || (i + 1 < parts.len() && v.fract() != 0.0) {
                return Err(invalid.into());
            }
            seconds = seconds * 60.0 + v;
        }
        seconds
    } else {
        number(text)?
    };
    if value.is_finite() && (low..=high).contains(&value) {
        Ok(value)
    } else {
        Err(invalid.into())
    }
}

// Some providers acknowledge SetValue before publishing the new value.
// Read the same pattern again, never repeat the write. A known mismatch
// stays a failure even if the control disappears during verification.
fn read_range(wanted: f64, mut read: impl FnMut() -> Option<f64>) -> Result<Option<f64>, String> {
    let mut readable = false;
    for attempt in 0..=10 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(actual) = read() {
            readable = true;
            if (actual - wanted).abs() <= 1e-8 * wanted.abs().max(1.0) {
                return Ok(Some(actual));
            }
        }
    }
    if readable { Err("set_failed".into()) } else { Ok(None) }
}

fn range(live: &IUIAutomationElement) -> Option<(IUIAutomationRangeValuePattern, f64, f64, bool)> {
    // SAFETY: live is a non-password element on the UIA worker.
    unsafe {
        let p = live
            .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
            .ok()?;
        let (min, max) = (p.CurrentMinimum().ok()?, p.CurrentMaximum().ok()?);
        let writable = p.CurrentIsReadOnly().is_ok_and(|v| !v.as_bool());
        Some((p, min, max, writable))
    }
}

fn label(s: &str) -> String {
    s.replace("&&", "\0")
        .replace('&', "")
        .replace('\0', "&")
        .trim()
        .to_string()
}

fn personal(name: &str, titles: &[String]) -> bool {
    name.contains(['\\', '/'])
        || name.as_bytes().get(1) == Some(&b':')
        || name
            .rsplit_once('.')
            .is_some_and(|(base, ext)| !base.is_empty() && !ext.is_empty() && ext.chars().all(char::is_alphanumeric))
        || titles.iter().any(|s| s.eq_ignore_ascii_case(name))
}

struct Entry {
    path: Vec<String>,
    enabled: bool,
    checked: bool,
    key: String,
    id: Option<u32>,
    handle: Option<usize>,
}

fn classic(menu: HMENU, path: &mut Vec<String>, enabled: bool, out: &mut Vec<Entry>) -> bool {
    if path.len() > 20 {
        return false;
    }
    // SAFETY: borrowed menu of the foreground window. Each query can fail if it closes.
    unsafe {
        let count = GetMenuItemCount(Some(menu));
        if count < 0 {
            return false;
        }
        let mut complete = true;
        for i in 0..count {
            if out.len() >= 2500 {
                return false;
            }
            let mut buf = [0u16; 1024];
            let n = GetMenuStringW(menu, i as u32, Some(&mut buf), MF_BYPOSITION);
            if n <= 0 {
                continue;
            }
            let raw = String::from_utf16_lossy(&buf[..n as usize]);
            let (name, key) = raw.split_once('\t').unwrap_or((&raw, ""));
            let name = label(name);
            if name.is_empty() {
                continue;
            }
            let flags = GetMenuState(menu, i as u32, MF_BYPOSITION);
            if flags == u32::MAX {
                complete = false;
                continue;
            }
            let enabled = enabled && flags & (MF_DISABLED.0 | MF_GRAYED.0) == 0;
            path.push(name);
            let sub = GetSubMenu(menu, i);
            if !sub.0.is_null() {
                complete &= classic(sub, path, enabled, out);
            } else {
                let id = GetMenuItemID(menu, i);
                out.push(Entry {
                    path: path.clone(),
                    enabled,
                    checked: flags & MF_CHECKED.0 != 0,
                    key: key.into(),
                    id: (id <= 65535).then_some(id),
                    handle: None,
                });
            }
            path.pop();
        }
        complete
    }
}

// A tab elsewhere in the window (such as a document tab) must never
// give its name to unrelated buttons.
fn visible_commands(e: &UiaElement, tab: Option<&str>, wanted: Option<&str>, pid: Option<u32>, out: &mut Vec<Entry>) {
    // A window title bar's system menu is not an application command.
    if e.is_password || e.offscreen || e.control_type == 50037 || out.len() >= 2500 {
        return;
    }
    let name = label(&e.name);
    let tab = if e.control_type == uia::control::TAB_ITEM {
        if !e.selected || name.is_empty() || wanted.is_some_and(|s| !s.eq_ignore_ascii_case(&name)) {
            return;
        }
        Some(name.as_str())
    } else {
        tab
    };
    if !name.is_empty() && pid.is_none_or(|p| e.process_id == p) {
        let path = match (e.control_type, tab) {
            (uia::control::MENU_ITEM, _) if wanted.is_none() => Some(vec![name.clone()]),
            (uia::control::BUTTON, Some(t)) => Some(vec![t.into(), name.clone()]),
            _ => None,
        };
        if let Some(path) = path {
            out.push(Entry {
                path,
                enabled: e.is_enabled,
                checked: e.on.unwrap_or(false),
                key: String::new(),
                id: None,
                handle: Some(e.handle),
            });
        }
    }
    if e.control_type != uia::control::MENU_ITEM {
        for child in &e.children {
            visible_commands(child, tab, wanted, pid, out)
        }
    }
}

fn flatten(mut e: UiaElement, pid: Option<u32>, out: &mut Vec<UiaElement>) {
    if e.is_password || e.offscreen {
        return;
    }
    let children = std::mem::take(&mut e.children);
    if pid.is_none_or(|p| p == e.process_id) {
        out.push(e)
    }
    for child in children {
        flatten(child, pid, out)
    }
}

fn foreground(target: Option<TargetBinding>) -> Result<HWND, String> {
    // SAFETY: only reads the current window.
    let h = unsafe { GetForegroundWindow() };
    if h.0.is_null() || target.is_some_and(|t| !super::super::front::in_front(t) || probe::owner_of(h).0 != t.pid) {
        return Err("off_target_window".into());
    }
    Ok(h)
}

fn invoke(live: &IUIAutomationElement) -> Result<(), String> {
    // SAFETY: the command was resolved against a fresh foreground tree.
    unsafe {
        live.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            .and_then(|p| p.Invoke())
            .map_err(err("invoke"))
    }
}

impl WinAx {
    fn nodes(&mut self, h: HWND, target: Option<TargetBinding>) -> Result<Vec<UiaElement>, String> {
        self.store.clear();
        self.last.clear();
        let root = self.read_window(h.0 as isize)?.ok_or("stale_target")?;
        let mut all = vec![];
        flatten(root, target.map(|t| t.pid), &mut all);
        Ok(all)
    }

    pub(super) fn menu_list(
        &mut self,
        target: Option<TargetBinding>,
        filter: &Value,
        press: Option<&str>,
    ) -> Result<Value, String> {
        let h = foreground(target)?;
        let mut entries = vec![];
        // SAFETY: read only; a null menu means a custom menu or ribbon.
        let menu = unsafe { GetMenu(h) };
        let complete = if !menu.0.is_null() {
            classic(menu, &mut vec![], true, &mut entries)
        } else {
            self.store.clear();
            self.last.clear();
            let root = self.read_window(h.0 as isize)?.ok_or("stale_target")?;
            let wanted = filter.as_str().or_else(|| filter.get(0)?.as_str());
            visible_commands(&root, None, wanted, target.map(|t| t.pid), &mut entries);
            false
        };
        if foreground(target)? != h {
            return Err("off_target_window".into());
        }
        if let Some(path) = press {
            let names: Vec<_> = path.split('>').map(|s| s.trim().to_lowercase()).collect();
            let mut matching = entries
                .iter()
                .filter(|e| e.path.iter().map(|s| s.to_lowercase()).eq(names.iter().cloned()));
            let item = matching.next().ok_or("menu_not_found")?;
            if matching.next().is_some() {
                return Err("menu_not_found".into());
            }
            if !item.enabled {
                return Err("menu_disabled".into());
            }
            if let Some(id) = item.id {
                // SAFETY: a command ID from the same window's own menu, no pointers.
                unsafe { PostMessageW(Some(h), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }.map_err(err("menu"))?;
            } else if let Some(index) = item.handle {
                invoke(&self.store[index])?;
            } else {
                return Err("menu_not_found".into());
            }
            return Ok(json!({"via":"menu"}));
        }
        let titles: Vec<_> = probe::raw_windows()
            .into_iter()
            .filter(|w| target.is_none_or(|t| w.pid == t.pid))
            .filter_map(|w| {
                let mut buf = [0u16; 1024];
                // SAFETY: only the copied caption is used for comparison.
                let n = unsafe { GetWindowTextW(probe::hwnd(w.hwnd), &mut buf) };
                (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
            })
            .collect();
        let rows: Vec<_> = entries.iter().map(|e| json!({
            "path": e.path,
            "key": e.key.to_lowercase(),
            "enabled": e.enabled,
            "checked": e.checked,
            "data": e.path.iter().any(|s| personal(s, &titles))
        })).collect();
        Ok(json!({"entries":rows,"complete":complete}))
    }
}

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Player, GlobalSystemMediaTransportControlsSessionManager as Players,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

fn player_state(player: &Player) -> Option<&'static str> {
    match player.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? {
        Status::Playing => Some("playing"),
        Status::Paused => Some("paused"),
        Status::Stopped => Some("stopped"),
        Status::Changing => Some("busy"),
        _ => None,
    }
}

fn measured_player(h: HWND, target: Option<TargetBinding>, action: &str) -> Option<Player> {
    let any = target.is_none() && action == "play any";
    let id = probe::app_id(probe::owner_of(h).0);
    if !any && id.is_none() {
        return None;
    }
    let manager = Players::RequestAsync().ok()?.join().ok()?;
    let player = manager.GetCurrentSession().ok()?;
    if !any && player.SourceAppUserModelId().ok()?.to_string() != id? {
        return None;
    }
    player_state(&player)?;
    Some(player)
}

fn control_player(player: Player, h: HWND, target: Option<TargetBinding>, action: &str) -> Result<Value, String> {
    let wanted = match action {
        "pause" => "paused",
        "stop" => "stopped",
        _ => "playing",
    };
    let state = player_state(&player).ok_or("no_player")?;
    let satisfied = |s: &str| s == wanted || (wanted == "paused" && s == "stopped");
    let already = satisfied(state);
    if !already {
        if state == "busy" {
            return Err("media_failed".into());
        }
        if foreground(target)? != h {
            return Err("off_target_window".into());
        }
        let op = match action {
            "pause" => player.TryPauseAsync(),
            "stop" => player.TryStopAsync(),
            _ => player.TryPlayAsync(),
        };
        if !op.and_then(|v| v.join()).unwrap_or(false) {
            return Err("media_failed".into());
        }
    }
    for _ in 0..10 {
        if foreground(target).ok() != Some(h) {
            return Err("target_changed".into());
        }
        if let Some(status) = player_state(&player)
            && satisfied(status)
        {
            let mut result = json!({"via":if already{"already"}else{"media-session"},"playback":status});
            if let Ok(t) = player.GetTimelineProperties() {
                if let Ok(pos) = t.Position() {
                    result["position"] = json!(pos.Duration as f64 / 1e7)
                }
                if let Ok(end) = t.EndTime() {
                    result["duration"] = json!(end.Duration as f64 / 1e7)
                }
            }
            return Ok(result);
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    Err("media_failed".into())
}

fn transport(nodes: &[UiaElement]) -> Option<(&'static str, usize)> {
    let mut choices = nodes
        .iter()
        .filter(|e| e.control_type == uia::control::BUTTON && e.is_enabled)
        .filter_map(|e| match e.name.trim().to_ascii_lowercase().as_str() {
            "play" | "resume" => Some(("paused", e.handle)),
            "pause" => Some(("playing", e.handle)),
            _ => None,
        });
    let first = choices.next()?;
    choices.next().is_none().then_some(first)
}

impl WinAx {
    pub(super) fn describe_control(&self, element: &AxElement) -> Option<Value> {
        if element.role == "button" {
            let name = element.title.as_ref().or(element.label.as_ref())?;
            if !matches!(name.trim().to_ascii_lowercase().as_str(), "play" | "pause" | "resume") {
                return None;
            }
        }
        if !matches!(element.role.as_str(), "slider" | "progressbar" | "button") {
            return None;
        }
        let found = uia::locate_any(&self.last, element, &probe::memo_start_time())?;
        if element.role == "button" {
            let (state, _) = transport(std::slice::from_ref(found))?;
            return Some(json!({"playback":state}));
        }
        let (p, min, max, writable) = range(self.store.get(found.handle)?)?;
        // SAFETY: read only, after the password exclusion in locate_any.
        let value = unsafe { p.CurrentValue() }.ok();
        Some(json!({"min":min,"max":max,"value":value.map(|v|v.to_string()),"settable":writable && found.is_enabled}))
    }

    pub(super) fn execute_control(
        &mut self,
        target: Option<TargetBinding>,
        line: &Line,
        element: Option<&AxElement>,
    ) -> Result<Value, String> {
        match line {
            Line::Menu { path } => self.menu_list(target, &Value::Null, Some(path)),
            Line::Set { value, .. } => {
                let el = element.ok_or("stale_target")?;
                let start = probe::memo_start_time();
                let found = match target {
                    Some(t) => uia::locate(&self.last, el, &start, t),
                    None => uia::locate_any(&self.last, el, &start),
                }
                .ok_or("stale_target")?;
                let live = self.store.get(found.handle).ok_or("stale_target")?;
                let (p, min, max, writable) = range(live).ok_or("set_no_range")?;
                let wanted = requested(value, min, max)?;
                if !writable || !found.is_enabled {
                    return Err("set_failed".into());
                }
                // SAFETY: UIA range of the same re-resolved non-password control.
                unsafe {
                    p.SetValue(wanted).map_err(|_| "set_failed")?;
                    match read_range(wanted, || p.CurrentValue().ok())? {
                        Some(actual) => {
                            Ok(json!({"via":"ax-set","field_value":format!("{actual} ({min} to {max})")}))
                        }
                        None => Ok(json!({"via":"ax-set","read_back":"not readable"})),
                    }
                }
            }
            Line::Media { action } => {
                let h = foreground(target)?;
                let nodes = self.nodes(h, target)?;
                let button = transport(&nodes);
                if (button.is_none() || action == "stop")
                    && let Some(player) = measured_player(h, target, action)
                {
                    return control_player(player, h, target, action);
                }
                let (before, handle) = button.ok_or("no_player")?;
                let wanted = if action.starts_with("play") {
                    "playing"
                } else {
                    "paused"
                };
                if wanted == before {
                    return Ok(json!({"via":"already","playback":before}));
                }
                if foreground(target)? != h {
                    return Err("off_target_window".into());
                }
                invoke(&self.store[handle]).map_err(|_| "media_failed")?;
                for _ in 0..8 {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    if foreground(target).ok() != Some(h) {
                        return Err("target_changed".into());
                    }
                    let now = self.nodes(h, target).map_err(|_| "media_failed")?;
                    if transport(&now).is_some_and(|(state, _)| state == wanted) {
                        return Ok(json!({"via":"invoke","playback":wanted}));
                    }
                }
                Err("media_failed".into())
            }
            _ => Err("bad_command".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_tab_descendants_are_listed() {
        let button = UiaElement {
            control_type: uia::control::BUTTON,
            name: "Copy".into(),
            ..Default::default()
        };
        let tab = |selected| UiaElement {
            control_type: uia::control::TAB_ITEM,
            name: "Home".into(),
            selected,
            children: vec![button.clone()],
            ..Default::default()
        };
        let root = UiaElement {
            children: vec![tab(true), tab(false), button.clone()],
            ..Default::default()
        };
        let mut entries = vec![];
        visible_commands(&root, None, Some("Home"), None, &mut entries);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, ["Home", "Copy"]);
        visible_commands(&root, None, Some("Edit"), None, &mut entries);
        assert_eq!(entries.len(), 1);
    }
    #[test]
    fn range_waits_for_the_provider_to_publish_the_write() {
        let mut values = [Some(50.), Some(50.), Some(63.)].into_iter();
        assert_eq!(read_range(63., || values.next().unwrap()), Ok(Some(63.)));
        let mut zero = [None, Some(0.)].into_iter();
        assert_eq!(read_range(0., || zero.next().unwrap()), Ok(Some(0.)));
    }

    #[test]
    fn range_does_not_accept_rounding_or_forget_a_mismatch() {
        assert_eq!(read_range(63.5, || Some(64.)), Err("set_failed".into()));
        let mut value = Some(50.);
        assert_eq!(read_range(63., || value.take()), Err("set_failed".into()));
        assert_eq!(read_range(63., || None), Ok(None));
    }

    #[test]
    fn range_units() {
        assert_eq!(requested("35%", 10., 110.).unwrap(), 45.);
        assert_eq!(requested("1:02:03", 0., 4000.).unwrap(), 3723.);
        for bad in ["1:60", "101%", "NaN", "-1", "1:2:3:4"] {
            assert!(requested(bad, 0., 100.).is_err())
        }
    }
    #[test]
    fn menu_data() {
        assert_eq!(label("&Save && Close"), "Save & Close");
        for s in ["a.png", "D:\\file", "work"] {
            assert!(personal(s, &["Work".into()]))
        }
        assert!(!personal("Save...", &[]));
    }
    #[test]
    fn playback_needs_one_unambiguous_button() {
        let button = |name: &str| UiaElement {
            control_type: uia::control::BUTTON,
            is_enabled: true,
            name: name.into(),
            ..Default::default()
        };
        assert_eq!(transport(&[button("Pause")]), Some(("playing", 0)));
        assert!(transport(&[button("Play"), button("Pause")]).is_none());
        assert!(transport(&[button("Play playlist")]).is_none());
    }
}
