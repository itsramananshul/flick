//! Fake OS backends: a fixture frame, a scripted accessibility tree, an input
//! recorder. They run on any OS and never touch the real screen, pointer or
//! keyboard, so the whole client is testable on a Mac.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::backend::{Accessibility, AxAction, Backends, Capture, Frame, Hit, Input, Launcher, Opened};
use crate::plan::{Held, PlannedEvent};
use crate::privacy::{AxNode, CapturePlan, ProcessProbe, ScreenPart, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, DisplayInfo, Mode};

/// 1280x800 JPEG: white, a blue button-sized block in the middle.
pub const FIXTURE_JPEG: &[u8] = include_bytes!("../fixtures/frame.jpg");
pub const FIXTURE_SIZE: [u32; 2] = [1280, 800];

pub struct FakeCapture {
    pub size: Rc<RefCell<[u32; 2]>>,
    pub display: DisplayInfo,
    pub windows: Vec<WindowInfo>,
    /// The owner the next frames report (Private mode). None = full screen.
    pub owner: Option<TargetBinding>,
    pub grabs: Rc<RefCell<u32>>,
    /// Set: no picture goes, for this reason (`Capture::held`).
    pub held: Rc<RefCell<Option<&'static str>>>,
}

impl FakeCapture {
    pub fn new() -> Self {
        FakeCapture {
            size: Rc::new(RefCell::new(FIXTURE_SIZE)),
            display: DisplayInfo {
                id: 1,
                width_pt: 1280.0,
                height_pt: 800.0,
                scale: 1.0,
                origin: [0.0, 0.0],
            },
            windows: Vec::new(),
            owner: None,
            grabs: Rc::new(RefCell::new(0)),
            held: Rc::default(),
        }
    }
}

impl Default for FakeCapture {
    fn default() -> Self {
        Self::new()
    }
}

impl Capture for FakeCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![self.display.clone()]
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        (display == self.display.id).then_some([
            self.display.origin[0],
            self.display.origin[1],
            self.display.width_pt,
            self.display.height_pt,
        ])
    }
    fn windows(&self) -> Vec<WindowInfo> {
        self.windows.clone()
    }
    fn held(&self) -> Option<&'static str> {
        *self.held.borrow()
    }
    fn grab(&mut self, _display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        *self.grabs.borrow_mut() += 1;
        if let Some(why) = *self.held.borrow() {
            return Err(why.into());
        }
        // The fixture stands in for whatever the plan allows; Private-mode
        // frames report the owner the test set.
        let owner = if plan.keep.is_some() { self.owner } else { None };
        Ok(Frame {
            jpeg: FIXTURE_JPEG.to_vec(),
            width: self.size.borrow()[0],
            height: self.size.borrow()[1],
            owner,
        })
    }
}

#[derive(Default)]
pub struct FakeAccessibility {
    pub tree: Rc<RefCell<Vec<AxNode>>>,
    pub acted: Rc<RefCell<Vec<(String, AxAction)>>>,
    pub reads: Rc<RefCell<Vec<TargetBinding>>>,
    /// What the focused field holds; `read_back` answers with it.
    pub field: Rc<RefCell<Option<String>>>,
    /// The whole screen `screen` reports. None: this fake reads only a
    /// bound target, as before.
    pub screen: Rc<RefCell<Option<Vec<ScreenPart>>>>,
    /// What `hit` answers, and every point it was asked about.
    pub hit: Rc<RefCell<Hit>>,
    pub hits: Rc<RefCell<Vec<(Option<String>, (f64, f64))>>>,
    /// What `element_at` answers, and every point and app it was asked about.
    pub at: Rc<RefCell<Option<AxElement>>>,
    pub asked_at: Rc<RefCell<Vec<((f64, f64), Option<TargetBinding>)>>>,
    /// The page keeps the keyboard after ctrl+l.
    pub address_missed: Rc<RefCell<bool>>,
    pub focus: Rc<RefCell<Option<crate::protocol::AxFocus>>>,
}

impl Accessibility for FakeAccessibility {
    fn focus(&self, _target: TargetBinding) -> Option<crate::protocol::AxFocus> {
        self.focus.borrow().clone()
    }

    fn tree(&mut self, target: TargetBinding, _region: [f64; 4], _frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.reads.borrow_mut().push(target);
        Ok(self.tree.borrow().clone())
    }
    fn act(&mut self, _target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let name = element.title.clone().or(element.label.clone()).unwrap_or_default();
        self.acted.borrow_mut().push((name, action.clone()));
        Ok(match action {
            AxAction::Press => "ax-press",
            AxAction::Focus => "ax-focus",
            AxAction::Insert(_) => "ax-insert",
        })
    }
    fn read_back(&mut self, _target: TargetBinding, _typed: &str) -> Option<String> {
        self.field.borrow().clone()
    }
    fn screen(&mut self, _region: [f64; 4], _frame: [u32; 2]) -> Result<Option<Vec<ScreenPart>>, String> {
        Ok(self.screen.borrow().clone())
    }
    fn read_back_focused(&mut self, _typed: &str) -> Option<String> {
        self.field.borrow().clone()
    }
    fn address_field_ready(&mut self) -> bool {
        !*self.address_missed.borrow()
    }
    fn hit(&mut self, layer: Option<&str>, point: (f64, f64)) -> Result<Hit, String> {
        self.hits.borrow_mut().push((layer.map(str::to_string), point));
        Ok(*self.hit.borrow())
    }
    fn act_screen(&mut self, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let name = element.title.clone().or(element.label.clone()).unwrap_or_default();
        self.acted.borrow_mut().push((name, action.clone()));
        Ok(match action {
            AxAction::Press => "ax-press",
            _ => "ax-focus",
        })
    }
    fn element_at(
        &mut self,
        point: (f64, f64),
        _region: [f64; 4],
        _frame: [u32; 2],
        only: Option<TargetBinding>,
    ) -> Option<AxElement> {
        self.asked_at.borrow_mut().push((point, only));
        self.at.borrow().clone()
    }
}

/// Records what would be posted and what the agent would hold. `fail_after`
/// makes the next post stop after that many events, like a SendInput call
/// that Windows cuts short; the fake then releases, as a real backend must.
#[derive(Default)]
pub struct FakeInput {
    pub posted: Rc<RefCell<Vec<(Mode, PlannedEvent)>>>,
    pub held: Rc<RefCell<Held>>,
    /// Every release, with what it let go of.
    pub released: Rc<RefCell<Vec<Vec<String>>>>,
    pub fail_after: Rc<RefCell<Option<usize>>>,
}

impl Input for FakeInput {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        assert!(
            !mode.posts_nothing(),
            "dry-run and guide must never reach an input backend"
        );
        let cut = self.fail_after.borrow_mut().take();
        for e in events.iter().take(cut.unwrap_or(usize::MAX)) {
            self.posted.borrow_mut().push((mode, e.clone()));
            self.held.borrow_mut().apply(e);
        }
        if cut.is_some_and(|n| n < events.len()) {
            self.release_all()?;
            return Err("input: blocked part way (fake)".into());
        }
        Ok(if mode == Mode::Background && target.is_some() {
            "pid-events"
        } else {
            "hid-events"
        })
    }
    fn held(&self) -> Vec<String> {
        self.held.borrow().names()
    }
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        let ups = self.held.borrow().release_events();
        self.release_with(ups)
    }
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        let ups = self.held.borrow().let_go_events();
        self.release_with(ups)
    }
}

impl FakeInput {
    fn release_with(&mut self, ups: Vec<PlannedEvent>) -> Result<Vec<String>, String> {
        let names = self.held.borrow().names();
        let mode = self.posted.borrow().last().map(|(m, _)| *m).unwrap_or(Mode::Drive);
        self.posted.borrow_mut().extend(ups.into_iter().map(|e| (mode, e)));
        self.held.borrow_mut().clear();
        self.released.borrow_mut().push(names.clone());
        Ok(names)
    }
}

#[derive(Default, Clone)]
pub struct FakeProbe {
    pub alive: Rc<RefCell<HashMap<u32, u64>>>,
}

impl ProcessProbe for FakeProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        self.alive.borrow().get(&pid).copied()
    }
}

/// Handles to inspect the fakes after they are boxed into `Backends`.
/// Every `open` a fake launcher saw: (name, target).
pub type Opens = Rc<RefCell<Vec<(String, Option<TargetBinding>)>>>;

/// A launcher that knows `apps` (lowercased name -> the name it reports and
/// starts), records every open with its target, and finds a bound target open. `aliases`: names the target
/// answers to besides its own.
#[derive(Default)]
pub struct FakeLauncher {
    pub apps: Rc<RefCell<HashMap<String, String>>>,
    pub opened: Opens,
    pub aliases: Rc<RefCell<Vec<String>>>,
    pub links: Rc<RefCell<Vec<String>>>,
    /// Whether the bound target is a browser.
    pub target_browses: Rc<RefCell<bool>>,
}

impl Launcher for FakeLauncher {
    fn open(&mut self, name: &str, target: Option<TargetBinding>) -> Result<Opened, String> {
        self.opened.borrow_mut().push((name.to_string(), target));
        if target.is_some() {
            // Private mode: the bound target is running with its window.
            return Ok(Opened {
                name: name.to_string(),
                already: true,
            });
        }
        match self.apps.borrow().get(&name.to_lowercase()) {
            Some(app) => Ok(Opened {
                name: app.clone(),
                already: false,
            }),
            None => Err(format!("open_not_found: no app named {name:?}")),
        }
    }

    fn open_link(&mut self, url: &str, target: Option<TargetBinding>) -> Result<(), String> {
        if target.is_some() && !*self.target_browses.borrow() {
            return Err("off_target_app".into());
        }
        self.links.borrow_mut().push(url.to_string());
        Ok(())
    }

    fn is_target(&mut self, name: &str, _target: TargetBinding) -> bool {
        self.aliases.borrow().iter().any(|a| a.eq_ignore_ascii_case(name))
    }
}

pub struct FakeHandles {
    pub size: Rc<RefCell<[u32; 2]>>,
    pub grabs: Rc<RefCell<u32>>,
    pub picture_held: Rc<RefCell<Option<&'static str>>>,
    pub tree: Rc<RefCell<Vec<AxNode>>>,
    pub acted: Rc<RefCell<Vec<(String, AxAction)>>>,
    pub ax_reads: Rc<RefCell<Vec<TargetBinding>>>,
    pub field: Rc<RefCell<Option<String>>>,
    pub screen: Rc<RefCell<Option<Vec<ScreenPart>>>>,
    pub hit: Rc<RefCell<Hit>>,
    pub hits: Rc<RefCell<Vec<(Option<String>, (f64, f64))>>>,
    pub at: Rc<RefCell<Option<AxElement>>>,
    pub asked_at: Rc<RefCell<Vec<((f64, f64), Option<TargetBinding>)>>>,
    pub address_missed: Rc<RefCell<bool>>,
    pub focus: Rc<RefCell<Option<crate::protocol::AxFocus>>>,
    pub posted: Rc<RefCell<Vec<(Mode, PlannedEvent)>>>,
    pub held: Rc<RefCell<Held>>,
    pub released: Rc<RefCell<Vec<Vec<String>>>>,
    pub fail_after: Rc<RefCell<Option<usize>>>,
    pub alive: Rc<RefCell<HashMap<u32, u64>>>,
    pub apps: Rc<RefCell<HashMap<String, String>>>,
    pub opened: Opens,
    pub aliases: Rc<RefCell<Vec<String>>>,
    pub links: Rc<RefCell<Vec<String>>>,
    pub target_browses: Rc<RefCell<bool>>,
}

/// Fake backends. `target` makes the fake capture report frames from that
/// app instance and lists one window for it; it is also alive in the probe.
pub fn backends(target: Option<TargetBinding>) -> (Backends, FakeHandles) {
    let mut capture = FakeCapture::new();
    let probe = FakeProbe::default();
    if let Some(t) = target {
        capture.owner = Some(t);
        capture.windows.push(WindowInfo {
            owner: t,
            rect: [100.0, 100.0, 800.0, 500.0],
            on_screen: true,
        });
        probe.alive.borrow_mut().insert(t.pid, t.start_time);
    }
    let ax = FakeAccessibility::default();
    let input = FakeInput::default();
    let launcher = FakeLauncher::default();
    let handles = FakeHandles {
        grabs: capture.grabs.clone(),
        size: capture.size.clone(),
        picture_held: capture.held.clone(),
        tree: ax.tree.clone(),
        acted: ax.acted.clone(),
        ax_reads: ax.reads.clone(),
        field: ax.field.clone(),
        screen: ax.screen.clone(),
        hit: ax.hit.clone(),
        hits: ax.hits.clone(),
        at: ax.at.clone(),
        asked_at: ax.asked_at.clone(),
        address_missed: ax.address_missed.clone(),
        focus: ax.focus.clone(),
        posted: input.posted.clone(),
        held: input.held.clone(),
        released: input.released.clone(),
        fail_after: input.fail_after.clone(),
        alive: probe.alive.clone(),
        apps: launcher.apps.clone(),
        opened: launcher.opened.clone(),
        aliases: launcher.aliases.clone(),
        links: launcher.links.clone(),
        target_browses: launcher.target_browses.clone(),
    };
    (
        Backends {
            capture: Box::new(capture),
            ax: Box::new(ax),
            input: Box::new(input),
            probe: Box::new(probe),
            launcher: Box::new(launcher),
        },
        handles,
    )
}
