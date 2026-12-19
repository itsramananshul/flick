//! The OS seams. Each client implements these for its platform; `fakes`
//! implements them for tests on any OS.

use crate::plan::PlannedEvent;
use crate::privacy::{AxNode, CapturePlan, ProcessProbe, ScreenPart, TargetBinding, WindowInfo};
use crate::protocol::{AxElement, DisplayInfo, Mode};

/// One encoded frame.
#[derive(Debug, Clone)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The process the pixels came from: Some(binding) for a Private-mode
    /// frame built only from that process's windows, None for full screen.
    pub owner: Option<TargetBinding>,
}

pub trait Capture {
    /// Re-read the display layout before bounds are used for a frame
    /// (#748). Default: no-op for backends that already read live
    /// coordinates (X11) or cannot change (portal snapshots). The session
    /// calls this at the top of every capture cycle.
    fn refresh(&mut self) {}
    fn displays(&self) -> Vec<DisplayInfo>;
    /// `[x, y, w, h]` of a display in global points.
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]>;
    /// Top-level windows with their owning process (for Private mode).
    fn windows(&self) -> Vec<WindowInfo>;
    /// Capture what `plan` allows: its region, masked to `plan.keep` when set.
    /// Windows: Windows.Graphics.Capture (per window in Private mode).
    /// Linux: X11 per-window capture, or the ScreenCast portal on Wayland.
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String>;
    /// Why the last `grab` gave no picture although nothing failed: a
    /// password field in it could not be hidden yet. The session asks again
    /// with the next one.
    fn held(&self) -> Option<&'static str> {
        None
    }
    /// No picture is wanted for now (only the microphone is on): let go of
    /// what stays open between grabs. The next grab opens it again.
    fn rest(&mut self) {}
}

#[derive(Debug, Clone, PartialEq)]
pub enum AxAction {
    Press,
    Focus,
    Insert(String),
}

pub trait Accessibility {
    /// Current keyboard target, without field values.
    fn focus(&self, _target: TargetBinding) -> Option<crate::protocol::AxFocus> {
        None
    }
    /// Track the live element for a whole-screen insertion by keys.
    fn typed_on_screen(&mut self, _element: &AxElement) {}
    /// Revalidate the exact field that received the preceding insertion.
    fn still_typing(&mut self, _title: &str) -> bool {
        false
    }

    fn capabilities(&self) -> &'static [&'static str] {
        &[]
    }
    fn menus(&mut self, _target: Option<TargetBinding>, _path: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({"entries":[],"complete":false})
    }
    fn command(
        &mut self,
        _target: Option<TargetBinding>,
        _line: &crate::lines::Line,
        _element: Option<&AxElement>,
    ) -> Result<serde_json::Value, String> {
        Err("bad_command".into())
    }
    fn describe(&self, _element: &AxElement) -> Option<serde_json::Value> {
        None
    }

    /// The bound target's accessibility tree, rects in pixels of the frame
    /// that shows `region` at `frame` size. Reads only that process.
    /// Windows: UI Automation. Linux: AT-SPI.
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String>;
    /// Act on an element without the pointer (invoke, focus, set value).
    /// Returns the `observed.via` value: ax-press, ax-focus, ax-insert, ax-value.
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String>;
    /// What a whole shared screen shows, for a session without a target
    /// app: the window in front, the windows of the same app on top of it,
    /// and the taskbar, rects in pixels of the frame that shows `region` at
    /// `frame` size. None: this backend reads only a bound target, so the
    /// session sends no whole-screen table. Windows: UI Automation.
    fn screen(&mut self, _region: [f64; 4], _frame: [u32; 2]) -> Result<Option<Vec<ScreenPart>>, String> {
        Ok(None)
    }
    /// After `type "text"` went to the bound target: the value of the field
    /// that has the keyboard there, read back once it holds `typed` or a
    /// short wait ran out. None when there is no such field, it is a secure
    /// (password) field, or the client cannot read values.
    fn read_back(&mut self, _target: TargetBinding, _typed: &str) -> Option<String> {
        None
    }
    /// After a whole-screen `type #N`: the value of the field that has the
    /// keyboard now, whatever app it is in, read back once it holds `typed`
    /// or a short wait ran out. None as for `read_back`.
    fn read_back_focused(&mut self, _typed: &str) -> Option<String> {
        None
    }
    /// After ctrl+l: false when a browser is in front and its address field
    /// did not get the keyboard within a short wait. A browser offers ctrl+l
    /// to the page first, so on a busy page what is typed next would land in
    /// the page (a form, a message). True at once in any app but a browser,
    /// and for a client that cannot tell.
    fn address_field_ready(&mut self) -> bool {
        true
    }
    /// Before a whole-screen click on an element of `layer` (None: the
    /// window in front): what is at that global point now. Windows: UI
    /// Automation's ElementFromPoint and its process, not window rectangles,
    /// so a see-through window is never taken for a cover. The default
    /// trusts the point.
    fn hit(&mut self, _layer: Option<&str>, _point: (f64, f64)) -> Result<Hit, String> {
        Ok(Hit::Target)
    }
    /// A whole-screen element acted on without the pointer, for when
    /// Flick's own window is over it: the click would land on Flick. Only
    /// `Press` and `Focus`. Returns the `observed.via` value.
    fn act_screen(&mut self, _element: &AxElement, _action: &AxAction) -> Result<&'static str, String> {
        Err("covered_target".into())
    }
    /// The element a click at this global point would press (`ax.query`
    /// with `at`), for the brain's safety gate: a Close or Quit button asks
    /// in Auto. Rect in pixels of the frame that shows `region` at `frame`
    /// size. `only`: answer only an element of this app (Private mode).
    /// None: nothing there, a password field, another app, or this client
    /// cannot tell. Windows: UI Automation's ElementFromPoint.
    fn element_at(
        &mut self,
        _point: (f64, f64),
        _region: [f64; 4],
        _frame: [u32; 2],
        _only: Option<TargetBinding>,
    ) -> Option<AxElement> {
        None
    }
}

/// What a whole-screen click would land on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hit {
    /// The element's own app (or the taskbar, for a taskbar element).
    #[default]
    Target,
    /// One of Flick's own windows that takes clicks (the strip's pill, the
    /// question card). Never a cover, and never clicked: the element is
    /// acted on another way.
    Own,
    /// Another app's window covers the point.
    Other,
}

pub trait Input {
    /// `input_backend` in session.create.
    fn name(&self) -> &'static str;
    /// Post events. Background mode delivers to `target` only (no pointer
    /// takeover); drive mode posts system input. Returns `observed.via`.
    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String>;
    /// Keys and buttons the agent holds down now (`plan::Held::names`). A
    /// backend that posts system input tracks them, leaves them out of its
    /// "user holds a modifier" check, and lets go of them in `release_all`.
    fn held(&self) -> Vec<String> {
        Vec::new()
    }
    /// Let go of everything the agent holds; returns what was released. The
    /// session calls it on Esc twice, user takeover, a failed post, `release
    /// all` and exit. A backend whose post fails part way through also
    /// releases before returning the error.
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Let go as a stop does (Esc twice, takeover, a failed post, exit): a
    /// held mouse button first goes back to where it went down
    /// (`Held::let_go_events`), so the control it was dragged onto does not
    /// fire. Backends that hold a button override it.
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.release_all()
    }
}

/// An app `open "Name"` started or found open.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    /// The app's name as the system shows it (`observed.opened_app`).
    pub name: String,
    /// It already had a window: nothing was started.
    pub already: bool,
}

/// The refusal of a client that has no launcher.
pub const NO_LAUNCHER: &str = "bad_command: this client cannot open apps or folders yet";

/// `open "Name"`: start an installed app by its name and wait for its window.
/// Names only: never a path, a folder or arguments; a web address goes to
/// [`Launcher::open_link`].
pub trait Launcher {
    fn supports_open_items(&self) -> bool { false }
    /// A completed background snapshot. No native identifiers cross the wire.
    fn open_items(&mut self, _bound: Option<TargetBinding>, _local: bool) -> Option<serde_json::Value> { None }
    fn focus_open(&mut self, _revision: Option<u64>, _n: u32, _bound: Option<TargetBinding>) -> Result<(), String> {
        Err("stale_target".into())
    }
    fn supports_media(&self) -> bool {
        false
    }
    fn media(&mut self, _front: Option<TargetBinding>, _play: bool, _any: bool) -> Result<(), String> {
        Err("no_player".into())
    }
    /// Start the app called `name`, or find it open, and wait until it shows
    /// a window. With `target` (Private mode) the app must be that process:
    /// when it has a window nothing is started. The app comes to the front.
    /// Errors: `open_not_found` (no app has that name), `open_failed`.
    fn open(&mut self, name: &str, target: Option<TargetBinding>) -> Result<Opened, String> {
        let _ = (name, target);
        Err(NO_LAUNCHER.into())
    }

    /// Open a web address in the browser in front, else in the default one.
    /// `url` passed [`crate::link`]: http or https, one word, no options.
    /// With `target` (Private mode) only that app opens it, and only if it
    /// is a browser: anything else is `off_target_app`.
    fn open_link(&mut self, url: &str, target: Option<TargetBinding>) -> Result<(), String> {
        let _ = (url, target);
        Err(NO_LAUNCHER.into())
    }

    /// Private mode: whether `name` is the app of `target` though the names
    /// differ (`open "Calculator"` for CalculatorApp.exe). Default: no.
    fn is_target(&mut self, name: &str, target: TargetBinding) -> bool {
        let _ = (name, target);
        false
    }
}

/// A client without a launcher: `open` is refused as before.
pub struct NoLauncher;

impl Launcher for NoLauncher {}

/// Every OS seam a client needs, boxed so the session is OS-neutral.
pub struct Backends {
    pub capture: Box<dyn Capture>,
    pub ax: Box<dyn Accessibility>,
    pub input: Box<dyn Input>,
    pub probe: Box<dyn ProcessProbe>,
    pub launcher: Box<dyn Launcher>,
}
