//! The AT-SPI bus over zbus (Linux only): the registry's applications, the
//! pid behind each connection, and per-object Accessible, Component, Text,
//! Action and EditableText calls. The walk rules live in `atspi`.
//!

use std::collections::HashMap;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use zbus::blocking::Connection;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Type, Value};

use crate::atspi::{NodeInfo, ObjRef, Source};

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE: &str = "org.a11y.atspi.EditableText";
const ACTION: &str = "org.a11y.atspi.Action";
/// ATSPI_COORD_TYPE_SCREEN.
const COORD_SCREEN: u32 = 0;
/// A busy application must not stall the client.
const CALL_TIMEOUT: Duration = Duration::from_millis(1500);

fn e<E: std::fmt::Display>(err: E) -> String {
    format!("at-spi: {err}")
}

#[derive(Clone)]
pub struct DbusSource {
    pub focused_object: Option<ObjRef>,
    conn: Connection,
    pub focus: Option<flick_client_core::protocol::AxFocus>,
    pub front: Option<crate::TargetBinding>,
    editor: Option<(crate::TargetBinding, bool)>,
}

impl DbusSource {
    /// Connect to the accessibility bus (its address comes from the session
    /// bus), turning toolkit accessibility on for apps that wait for it.
    /// X11 also uses this for password geometry.
    pub fn connect() -> Result<DbusSource, String> {
        let session = Connection::session().map_err(e)?;
        // org.a11y.Status.IsEnabled = true: GTK4 and Qt only expose their
        // trees once an assistive technology is announced. Best effort.
        let _ = session.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &("org.a11y.Status", "IsEnabled", Value::from(true)),
        );
        let address: String = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .map_err(e)?
            .body()
            .deserialize()
            .map_err(e)?;
        let conn = zbus::blocking::connection::Builder::address(address.as_str())
            .map_err(e)?
            .method_timeout(CALL_TIMEOUT)
            .build()
            .map_err(e)?;
        Ok(DbusSource {
            conn,
            focus: None,
            focused_object: None,
            front: None,
            editor: None,
        })
    }

    fn call<B, R>(&self, dest: &str, path: &str, iface: &str, method: &str, body: &B) -> Result<R, String>
    where
        B: Serialize + DynamicType,
        R: DeserializeOwned + Type,
    {
        self.conn
            .call_method(Some(dest), path, Some(iface), method, body)
            .map_err(e)?
            .body()
            .deserialize::<R>()
            .map_err(e)
    }

    fn prop<T>(&self, dest: &str, path: &str, iface: &str, name: &str) -> Result<T, String>
    where
        T: TryFrom<OwnedValue>,
        T::Error: std::fmt::Display,
    {
        let v: OwnedValue = self.call(dest, path, "org.freedesktop.DBus.Properties", "Get", &(iface, name))?;
        T::try_from(v).map_err(e)
    }

    /// Application names for `--private`, with each application's pid.
    pub fn app_names(&mut self) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        for app in self.apps().unwrap_or_default() {
            if let (Some(pid), Some(name)) = (
                self.pid(&app.bus),
                self.prop::<String>(&app.bus, &app.path, ACCESSIBLE, "Name").ok(),
            ) {
                out.push((pid, name));
            }
        }
        out
    }
}

impl Source for DbusSource {
    fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
        let kids: Vec<(String, OwnedObjectPath)> = self.call(REGISTRY, ROOT, ACCESSIBLE, "GetChildren", &())?;
        Ok(kids
            .into_iter()
            // Qt can return ATSPI_DBUS_PATH_NULL for an empty slot.
            .filter(|(_, path)| path.as_str() != "/org/a11y/atspi/null")
            .map(|(bus, path)| ObjRef {
                bus,
                path: path.as_str().to_string(),
            })
            .collect())
    }

    fn pid(&mut self, bus: &str) -> Option<u32> {
        self.call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            &(bus,),
        )
        .ok()
    }

    fn info(&mut self, o: &ObjRef) -> Result<NodeInfo, String> {
        let (b, p) = (o.bus.as_str(), o.path.as_str());
        let interfaces: Vec<String> = self.call(b, p, ACCESSIBLE, "GetInterfaces", &())?;
        let extents = if interfaces.iter().any(|i| i == COMPONENT) {
            self.call::<_, (i32, i32, i32, i32)>(b, p, COMPONENT, "GetExtents", &(COORD_SCREEN,))
                .ok()
                .map(|(x, y, w, h)| [x, y, w, h])
        } else {
            None
        };
        let role = self.call(b, p, ACCESSIBLE, "GetRole", &())?;
        let role_name: String = self.call(b, p, ACCESSIBLE, "GetRoleName", &())?;
        let secure = role == crate::atspi::ROLE_PASSWORD_TEXT || crate::atspi::role(&role_name).1;
        Ok(NodeInfo {
            role,
            role_name,
            name: if secure {
                String::new()
            } else {
                self.prop(b, p, ACCESSIBLE, "Name").unwrap_or_default()
            },
            description: if secure {
                String::new()
            } else {
                self.prop(b, p, ACCESSIBLE, "Description").unwrap_or_default()
            },
            states: self.call(b, p, ACCESSIBLE, "GetState", &())?,
            interfaces,
            extents,
        })
    }

    fn children(&mut self, o: &ObjRef) -> Result<Vec<ObjRef>, String> {
        let kids: Vec<(String, OwnedObjectPath)> = self.call(&o.bus, &o.path, ACCESSIBLE, "GetChildren", &())?;
        Ok(kids
            .into_iter()
            // Qt can return ATSPI_DBUS_PATH_NULL for an empty slot.
            .filter(|(_, path)| path.as_str() != "/org/a11y/atspi/null")
            .map(|(bus, path)| ObjRef {
                bus,
                path: path.as_str().to_string(),
            })
            .collect())
    }

    fn text(&mut self, o: &ObjRef, max: i32) -> Option<String> {
        self.call(&o.bus, &o.path, TEXT, "GetText", &(0i32, max)).ok()
    }

    fn do_action(&mut self, o: &ObjRef, preferred: &[&str]) -> Result<(), String> {
        let actions: Vec<(String, String, String)> = self.call(&o.bus, &o.path, ACTION, "GetActions", &())?;
        if actions.is_empty() {
            return Err("bad_command: the element has no action".into());
        }
        let names: HashMap<String, i32> = actions
            .iter()
            .enumerate()
            .map(|(i, a)| (a.0.to_lowercase(), i as i32))
            .collect();
        // Only a known press-like action: the first action of an unknown
        // element could do anything (delete, expand, open a menu).
        let index = preferred
            .iter()
            .find_map(|p| names.get(*p).copied())
            .ok_or("bad_command: the element has no press action (click, press, activate, toggle, jump or open)")?;
        let ok: bool = self.call(&o.bus, &o.path, ACTION, "DoAction", &(index,))?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: the action was refused".into())
        }
    }

    fn grab_focus(&mut self, o: &ObjRef) -> Result<(), String> {
        let ok: bool = self.call(&o.bus, &o.path, COMPONENT, "GrabFocus", &())?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: focus was refused".into())
        }
    }

    fn insert_text(&mut self, o: &ObjRef, text: &str) -> Result<(), String> {
        let caret: i32 = self.prop(&o.bus, &o.path, TEXT, "CaretOffset").unwrap_or(-1);
        let position = if caret >= 0 {
            caret
        } else {
            self.prop(&o.bus, &o.path, TEXT, "CharacterCount").unwrap_or(0)
        };
        let length = text.chars().count() as i32;
        let ok: bool = self.call(&o.bus, &o.path, EDITABLE, "InsertText", &(position, text, length))?;
        if ok {
            Ok(())
        } else {
            Err("bad_command: the field refused the text".into())
        }
    }
}

// Read password geometry for all exposed apps and focus only for the active
// process. Never fetch text or names of protected controls. An incomplete scan withholds the frame.
impl DbusSource {
    pub fn passwords(&mut self, target: Option<crate::TargetBinding>) -> Result<Vec<[i32; 4]>, String> {
        use crate::atspi::{ROLE_PASSWORD_TEXT, has_state, state};
        self.focus = None;
        self.focused_object = None;
        let mut multiple = false;
        let mut stack = Vec::new();
        for app in self.apps()? {
            if let Some(t) = target
                && self.pid(&app.bus) != Some(t.pid)
            {
                continue;
            }
            let active = self.front.is_some_and(|f| self.pid(&app.bus) == Some(f.pid));
            stack.push((app, true, active, false, false));
        }
        let mut seen = std::collections::HashSet::new();
        let mut fields = Vec::new();
        while let Some((o, root, active, mut document, mut dialog)) = stack.pop() {
            if !seen.insert((o.bus.clone(), o.path.clone())) {
                continue;
            }
            if seen.len() > 10000 {
                return Err("Accessibility tree too large to check for passwords".into());
            }
            let (b, p) = (&o.bus, &o.path);
            if !root {
                let states: Vec<u32> = self.call(b, p, ACCESSIBLE, "GetState", &())?;
                if !has_state(&states, state::SHOWING) {
                    continue;
                }
                let role: u32 = self.call(b, p, ACCESSIBLE, "GetRole", &())?;
                if role == ROLE_PASSWORD_TEXT {
                    let (x, y, w, h): (i32, i32, i32, i32) =
                        self.call(b, p, COMPONENT, "GetExtents", &(COORD_SCREEN,))?;
                    if w <= 0 || h <= 0 {
                        return Err("Missing password field bounds".into());
                    }
                    fields.push([x, y, w, h]);
                    continue;
                }
                if active {
                    // AtspiRole DOCUMENT_TEXT, DIALOG, ALERT. A terminal,
                    // single-line entry or embedded dialog is never an editor.
                    document |= role == 94;
                    dialog |= matches!(role, 2 | 16);
                    if has_state(&states, 12) {
                        // ATSPI_STATE_FOCUSED
                        let role_name: String = self.call(b, p, ACCESSIBLE, "GetRoleName", &())?;
                        if crate::atspi::role(&role_name).1 {
                            return Err("Unrecognized password role".into());
                        }
                        let title = self.prop::<String>(b, p, ACCESSIBLE, "Name").unwrap_or_default();
                        let mut kind = crate::atspi::role(&role_name).0;
                        let plain_text = role == 61 && has_state(&states, 17) && has_state(&states, 7);
                        if !dialog
                            && (plain_text || (document && matches!(role, 61 | 73 | 94)))
                            && let Some(t) = self.front
                        {
                            if self.editor.is_none_or(|(old, _)| old != t) {
                                self.editor = Some((t, system_editor(t.pid)));
                            }
                            if self.editor == Some((t, true)) {
                                kind = "document"
                            }
                        }
                        if self.focus.is_some() {
                            multiple = true
                        }
                        if matches!(
                            kind,
                            "field" | "document" | "button" | "checkbox" | "combobox" | "radio" | "menuitem"
                        ) {
                            self.focused_object = Some(o.clone());
                            self.focus = Some(flick_client_core::protocol::AxFocus {
                                role: kind.into(),
                                title: title.chars().take(160).collect(),
                                context: dialog.then(|| "dialog".into()),
                                after_cmd: None,
                            });
                        }
                    }
                }
            }
            for child in self.children(&o)? {
                if target.is_none() || child.bus == o.bus {
                    let own = child.bus == o.bus;
                    stack.push((child, false, active && own, document, dialog))
                }
            }
        }
        if multiple {
            self.focus = None;
        }
        Ok(fields)
    }
}

// A desktop entry supplied by the system, never one from the user's
// application directory. Resolve launchers and executables, not titles.
fn system_editor(pid: u32) -> bool {
    use std::{fs, path::Path};
    let Ok(exe) = fs::read_link(format!("/proc/{pid}/exe")) else {
        return false;
    };
    let Ok(entries) = fs::read_dir("/usr/share/applications") else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        if !path.extension().is_some_and(|x| x == "desktop") {
            return false;
        }
        let Ok(data) = fs::read_to_string(path) else {
            return false;
        };
        let lines = data
            .lines()
            .skip_while(|l| *l != "[Desktop Entry]")
            .skip(1)
            .take_while(|l| !l.starts_with('['));
        let value = |key: &str| lines.clone().find_map(|l| l.strip_prefix(key));
        let categories = value("Categories=").unwrap_or("");
        if !categories
            .split(';')
            .any(|c| matches!(c, "TextEditor" | "WordProcessor"))
        {
            return false;
        }
        let Some(cmd) = value("Exec=").and_then(|v| v.split_whitespace().next()) else {
            return false;
        };
        let Ok(bin) = fs::canonicalize(Path::new("/usr/bin").join(cmd)) else {
            return false;
        };
        bin == exe
            || (categories.split(';').any(|c| c == "WordProcessor")
                && bin.starts_with("/usr/lib")
                && bin.parent() == exe.parent()
                && exe.file_stem() == bin.file_name())
    })
}

use flick_client_core::protocol::brain::MenuEntry;
const VALUE: &str = "org.a11y.atspi.Value";

impl DbusSource {
    /// Inspect only the active top-level window. Menu descendants are
    /// normally hidden until opened, so SHOWING is not required there.
    pub fn commands(&mut self, pid: u32) -> Result<Vec<(MenuEntry, ObjRef)>, String> {
        use crate::atspi::{has_state, state};
        let start = std::time::Instant::now();
        let mut todo = std::collections::VecDeque::new();
        for app in self.apps()? {
            if self.pid(&app.bus) != Some(pid) {
                continue;
            }
            for win in self.children(&app)? {
                if win.bus != app.bus {
                    continue;
                }
                let states: Vec<u32> = self.call(&win.bus, &win.path, ACCESSIBLE, "GetState", &())?;
                if has_state(&states, 1) {
                    todo.push_back((win, None::<Vec<String>>, 0, true));
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut rows = Vec::new();
        while let Some((obj, path, depth, enabled)) = todo.pop_front() {
            if !seen.insert(obj.clone()) {
                continue;
            }
            if seen.len() > 4096 || rows.len() >= 2500 || start.elapsed() > Duration::from_secs(2) {
                return Err("menu_not_found".into());
            }
            let (b, p) = (&obj.bus, &obj.path);
            let role: String = self.call(b, p, ACCESSIBLE, "GetRoleName", &())?;
            if crate::atspi::role(&role).1 {
                continue;
            }
            let mut next = path;
            let mut active = enabled;
            if role == "menu bar" {
                next = Some(vec![])
            } else if let Some(parts) = next.as_mut() {
                if !matches!(
                    role.as_str(),
                    "menu" | "menu item" | "check menu item" | "radio menu item"
                ) {
                    continue;
                }
                let name: String = self.prop(b, p, ACCESSIBLE, "Name")?;
                if name.contains(" > ") || name.chars().any(char::is_control) || name.len() > 400 {
                    continue;
                }
                if !name.trim().is_empty() {
                    parts.push(name.trim().to_owned())
                } else if role != "menu" {
                    continue;
                }
                let states: Vec<u32> = self.call(b, p, ACCESSIBLE, "GetState", &())?;
                active &= has_state(&states, state::ENABLED) || has_state(&states, state::SENSITIVE);
                if role != "menu" && parts.len() >= 2 {
                    let key = self
                        .call::<_, String>(b, p, ACTION, "GetKeyBinding", &(0i32,))
                        .ok()
                        .and_then(|s| shortcut(&s));
                    // AT-SPI has no standard data flag. Treat unbound
                    // submenu leaves as possible personal entries.
                    let data = key.is_none() && (parts.len() > 2 || name.contains('/') || name.contains("://"));
                    rows.push((
                        MenuEntry {
                            path: parts.clone(),
                            enabled: (!active).then_some(false),
                            checked: matches!(role.as_str(), "check menu item" | "radio menu item")
                                .then(|| has_state(&states, 4)),
                            key,
                            data: data.then_some(true),
                        },
                        obj.clone(),
                    ));
                }
            } else if depth > 6
                || !matches!(
                    role.as_str(),
                    "frame" | "window" | "panel" | "filler" | "root pane" | "layered pane" | "grouping" | "section"
                )
            {
                continue;
            }
            if depth >= 16 {
                continue;
            }
            for child in self.children(&obj)? {
                if child.bus == obj.bus {
                    todo.push_back((child, next.clone(), depth + 1, active))
                }
            }
        }
        Ok(rows)
    }

    pub fn set_range(&self, o: &ObjRef, text: &str) -> Result<String, String> {
        let read = |key| {
            self.prop::<f64>(&o.bus, &o.path, VALUE, key)
                .map_err(|_| "set_no_range".to_string())
        };
        let (lo, hi) = (read("MinimumValue")?, read("MaximumValue")?);
        let wanted = position(text, lo, hi)?;
        let current = || read("CurrentValue");
        if current()? != wanted {
            self.call::<_, ()>(
                &o.bus,
                &o.path,
                "org.freedesktop.DBus.Properties",
                "Set",
                &(VALUE, "CurrentValue", Value::from(wanted)),
            )
            .map_err(|_| "set_failed")?;
        }
        for i in 0..=10 {
            let actual = current()?;
            let shown = format!("{actual} (it runs from {lo} to {hi})");
            if (actual - wanted).abs() <= 1e-7 {
                return Ok(shown);
            }
            if i == 10 {
                return Err(format!("set_failed: it is at {shown}"));
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        unreachable!()
    }
}
fn shortcut(raw: &str) -> Option<String> {
    let s = raw
        .split(';')
        .nth(2)?
        .trim()
        .to_lowercase()
        .replace("<control>", "ctrl+")
        .replace("<primary>", "ctrl+")
        .replace("<shift>", "shift+")
        .replace("<alt>", "alt+");
    (!s.is_empty() && !s.contains(['<', '>'])).then_some(s)
}

fn position(text: &str, lo: f64, hi: f64) -> Result<f64, String> {
    if !lo.is_finite() || !hi.is_finite() || hi <= lo {
        return Err("set_no_range".into());
    }
    let number = |s: &str| {
        if s.contains(['e', 'E']) {
            return Err("bad_command: set needs a value");
        }
        s.trim()
            .replace(',', ".")
            .parse::<f64>()
            .map_err(|_| "bad_command: set needs a value")
    };
    let t = text.trim();
    let v = if let Some(percent) = t.strip_suffix('%') {
        lo + (hi - lo) * number(percent)? / 100.
    } else if t.contains(':') {
        let mut seconds = 0.;
        for (i, s) in t.split(':').enumerate() {
            let n = number(s)?;
            if i > 2 || n < 0. || (i > 0 && n >= 60.) {
                return Err("set_out_of_range".into());
            }
            seconds = seconds * 60. + n;
        }
        seconds
    } else {
        number(t)?
    };
    if !(lo..=hi).contains(&v) {
        return Err("set_out_of_range".into());
    }
    Ok(v)
}
#[cfg(test)]
mod ranges {
    use super::*;
    #[test]
    fn exact_values() {
        assert_eq!(position("0,5", 0., 1.), Ok(0.5));
        assert_eq!(position("35 %", 0., 100.), Ok(35.));
        assert_eq!(position("35%", 10., 110.), Ok(45.));
        assert_eq!(position("1:02:03", 0., 4000.), Ok(3723.));
        assert_eq!(position("-3.5", -5., 0.), Ok(-3.5));
        for t in ["101%", "NaN", "1e1", "1:60", "-1"] {
            assert!(position(t, 0., 100.).is_err())
        }
        assert!(position("5", 5., 5.).is_err());
        assert_eq!(shortcut("x;;<Control><Shift>x").as_deref(), Some("ctrl+shift+x"));
    }
}
