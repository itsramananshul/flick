//! The core's `Accessibility` over AT-SPI: read the bound target's tree, and
//! act on its elements without the pointer (Action, Component.GrabFocus,
//! EditableText). Generic over the D-Bus seam so it is tested on any OS.

use flick_client_core::backend::{Accessibility, AxAction};
use flick_client_core::privacy::{AxNode, ProcessProbe, TargetBinding};
use flick_client_core::protocol::AxElement;

use crate::atspi::{self, Listed, PRESS_ACTIONS, Source};

pub struct AtspiAx<S: Source> {
    pub src: S,
    probe: Box<dyn ProcessProbe>,
    /// Objects behind the last tree read (the session re-reads right before acting).
    listed: Vec<Listed>,
    last_target: Option<TargetBinding>,
}

impl<S: Source> AtspiAx<S> {
    pub fn new(src: S, probe: Box<dyn ProcessProbe>) -> Self {
        AtspiAx {
            src,
            probe,
            listed: Vec::new(),
            last_target: None,
        }
    }
}

impl<S: Source> Accessibility for AtspiAx<S> {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        let (roots, listed) = atspi::read_tree(&mut self.src, target, self.probe.as_ref(), region, frame)?;
        self.listed = listed;
        self.last_target = Some(target);
        Ok(roots)
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        if self.last_target != Some(target) || self.probe.start_time(target.pid) != Some(target.start_time) {
            return Err("stale_target".into());
        }
        let rect = [element.x, element.y, element.w, element.h];
        let found = atspi::find(
            &self.listed,
            &element.role,
            element.title.as_ref(),
            element.label.as_ref(),
            rect,
        )
        .ok_or("stale_target")?
        .obj
        .clone();
        match action {
            AxAction::Press => self.src.do_action(&found, &PRESS_ACTIONS).map(|_| "ax-press"),
            AxAction::Focus => self.src.grab_focus(&found).map(|_| "ax-focus"),
            AxAction::Insert(text) => self.src.insert_text(&found, text).map(|_| "ax-insert"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atspi::tests::{Alive, FakeBus, obj};
    use flick_client_core::privacy::element_table;
    use std::collections::HashMap;

    #[test]
    fn acts_on_the_listed_object_and_refuses_stale_ones() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let mut ax = AtspiAx::new(FakeBus::fixture(), Box::new(Alive(HashMap::from([(10, 7)]))));
        let region = [100.0, 100.0, 400.0, 300.0];
        let roots = ax.tree(target, region, [400, 300]).unwrap();
        let (table, _) = element_table(&roots, target, [400, 300]);
        let go = table.iter().find(|e| e.title.as_deref() == Some("Go")).unwrap().clone();
        let name = table
            .iter()
            .find(|e| e.title.as_deref() == Some("Name"))
            .unwrap()
            .clone();
        assert_eq!(ax.act(target, &go, &AxAction::Press), Ok("ax-press"));
        assert_eq!(ax.act(target, &name, &AxAction::Focus), Ok("ax-focus"));
        assert_eq!(ax.act(target, &name, &AxAction::Insert("hi".into())), Ok("ax-insert"));
        assert_eq!(
            ax.src.acted,
            vec![
                ("press".into(), obj(":1.5", "/go")),
                ("focus".into(), obj(":1.5", "/name")),
                ("insert hi".into(), obj(":1.5", "/name"))
            ]
        );
        let mut moved = go.clone();
        moved.x += 5;
        assert_eq!(ax.act(target, &moved, &AxAction::Press), Err("stale_target".into()));
        let other = TargetBinding { pid: 20, start_time: 9 };
        assert_eq!(ax.act(other, &go, &AxAction::Press), Err("stale_target".into()));
        // A password field is never in the table, so it can not be typed into.
        let pw = AxElement {
            role: "field".into(),
            title: Some("Password".into()),
            x: 10,
            y: 40,
            w: 200,
            h: 24,
            ..Default::default()
        };
        assert_eq!(
            ax.act(target, &pw, &AxAction::Insert("x".into())),
            Err("stale_target".into())
        );
    }
}

#[cfg(target_os = "linux")]
pub struct FrontAx {
    typed: Option<(TargetBinding, crate::atspi::ObjRef)>,
    x: crate::x11::X11,
    ax: AtspiAx<crate::atspi_dbus::DbusSource>,
}
#[cfg(target_os = "linux")]
impl FrontAx {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            typed: None,
            x: crate::x11::X11::connect()?,
            ax: AtspiAx::new(
                crate::atspi_dbus::DbusSource::connect()?,
                Box::new(crate::proc::ProcProbe),
            ),
        })
    }
}
#[cfg(target_os = "linux")]
impl FrontAx {
    fn keyboard_target(
        &self,
        t: TargetBinding,
    ) -> Option<(flick_client_core::protocol::AxFocus, crate::atspi::ObjRef)> {
        if self.x.front() != Some(t) {
            return None;
        }
        let mut bus = self.ax.src.clone();
        bus.front = Some(t);
        bus.passwords(Some(t)).ok()?;
        if self.x.front() != Some(t) {
            return None;
        }
        Some((bus.focus?, bus.focused_object?))
    }
    fn entries(&mut self, t: TargetBinding) -> Vec<flick_client_core::protocol::brain::MenuEntry> {
        if self.x.front() != Some(t) {
            return vec![];
        }
        let result = self.ax.src.commands(t.pid).unwrap_or_default();
        if self.x.front() != Some(t) {
            return vec![];
        }
        result.into_iter().map(|(row, _)| row).collect()
    }
    fn menu(&mut self, t: TargetBinding, path: &[String]) -> Result<(), String> {
        if self.x.front() != Some(t) {
            return Err("stale_target".into());
        }
        let rows = self.ax.src.commands(t.pid).map_err(|_| "menu_not_found")?;
        let mut found = rows.iter().filter(|(row, _)| row.path == path);
        let (item, obj) = found.next().ok_or("menu_not_found")?;
        if found.next().is_some() || self.x.front() != Some(t) {
            return Err("stale_target".into());
        }
        if item.enabled == Some(false) {
            return Err("menu_disabled".into());
        }
        self.ax
            .src
            .do_action(obj, &PRESS_ACTIONS)
            .map_err(|_| "menu_disabled".into())
    }
    fn set_value(&mut self, t: TargetBinding, e: &AxElement, value: &str) -> Result<String, String> {
        if e.role != "slider" {
            return Err("set_no_range".into());
        }
        if self.ax.last_target != Some(t) || self.x.front() != Some(t) {
            return Err("stale_target".into());
        }
        let item = atspi::find(
            &self.ax.listed,
            &e.role,
            e.title.as_ref(),
            e.label.as_ref(),
            [e.x, e.y, e.w, e.h],
        )
        .ok_or("stale_target")?;
        let info = self.ax.src.info(&item.obj)?;
        if info.secure() || atspi::role(&info.role_name).0 != "slider" || self.x.front() != Some(t) {
            return Err("stale_target".into());
        }
        self.ax.src.set_range(&item.obj, value)
    }
}

#[cfg(target_os = "linux")]
impl Accessibility for FrontAx {
    fn focus(&self, t: TargetBinding) -> Option<flick_client_core::protocol::AxFocus> {
        self.keyboard_target(t).map(|(focus, _)| focus)
    }
    fn typed_on_screen(&mut self, e: &AxElement) {
        self.typed = self.ax.last_target.and_then(|t| {
            let item = atspi::find(
                &self.ax.listed,
                &e.role,
                e.title.as_ref(),
                e.label.as_ref(),
                [e.x, e.y, e.w, e.h],
            )?;
            let (focus, live) = self.keyboard_target(t)?;
            (live == item.obj && focus.role == "field" && focus.context.is_none()).then_some((t, live))
        });
    }
    fn still_typing(&mut self, title: &str) -> bool {
        let Some((t, typed)) = self.typed.take() else {
            return false;
        };
        self.keyboard_target(t)
            .is_some_and(|(f, obj)| obj == typed && f.role == "field" && f.title == title && f.context.is_none())
    }
    fn capabilities(&self) -> &'static [&'static str] {
        &["menus", "set", "ax.typed_focus"]
    }
    fn menus(&mut self, _: Option<TargetBinding>, _: &serde_json::Value) -> serde_json::Value {
        let entries = self.x.front().map(|t| self.entries(t)).unwrap_or_default();
        serde_json::json!({"entries":entries,"complete":false})
    }
    fn command(
        &mut self,
        _: Option<TargetBinding>,
        line: &flick_client_core::lines::Line,
        element: Option<&AxElement>,
    ) -> Result<serde_json::Value, String> {
        use flick_client_core::lines::Line;
        let t = self.x.front().ok_or("stale_target")?;
        if self.ax.last_target != Some(t) {
            return Err("stale_target".into());
        }
        match line {
            Line::Menu { path } => {
                self.menu(t, &path.split('>').map(|s| s.trim().to_owned()).collect::<Vec<_>>())?;
                Ok(serde_json::json!({"via":"ax-menu"}))
            }
            Line::Set { value, .. } => {
                let actual = self.set_value(t, element.ok_or("stale_target")?, value)?;
                Ok(serde_json::json!({"via":"ax-set","field_value":actual}))
            }
            _ => Err("bad_command".into()),
        }
    }
    fn tree(&mut self, t: TargetBinding, r: [f64; 4], f: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.ax.tree(t, r, f)
    }
    fn act(&mut self, t: TargetBinding, e: &AxElement, a: &AxAction) -> Result<&'static str, String> {
        self.ax.act(t, e, a)
    }
    fn screen(
        &mut self,
        r: [f64; 4],
        f: [u32; 2],
    ) -> Result<Option<Vec<flick_client_core::privacy::ScreenPart>>, String> {
        let Some(t) = self.x.front() else {
            return Ok(Some(Vec::new()));
        };
        let roots = self.ax.tree(t, r, f)?;
        if self.x.front() != Some(t) {
            return Ok(Some(Vec::new()));
        }
        Ok(Some(vec![flick_client_core::privacy::ScreenPart {
            roots,
            ..Default::default()
        }]))
    }
    fn act_screen(&mut self, e: &AxElement, a: &AxAction) -> Result<&'static str, String> {
        self.ax.act(self.x.front().ok_or("stale_target")?, e, a)
    }
}
