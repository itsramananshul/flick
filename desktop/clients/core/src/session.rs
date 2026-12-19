//! One client session with the brain: send frames and element tables, run the
//! brain's commands through the mode gate, answer confirmations and queries.
//!
//! Defaults are the safe ones: dry-run mode (plan, post nothing), full-screen
//! capture unless the user picks Private mode, confirmations denied by a
//! client without UI, Esc twice stops everything.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::backend::{AxAction, Backends, Hit};
use crate::lines::{self, Line};
use crate::link;
use crate::media::{self, MediaKind};
use crate::owner;
use crate::plan::{self, Mapping};
use crate::privacy::{self, CaptureScope, FrameGuard, FrontApp, TargetBinding};
use crate::protocol::*;
use crate::safety::{self, ConfirmPolicy, Decision, InputArbiter, UserEvent};
use crate::transport::{Incoming, Transport};

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// `client` in session.create, e.g. "flick-windows/0.2".
    pub client_name: String,
    pub mode: Mode,
    pub scope: CaptureScope,
    pub confirm: ConfirmPolicy,
    /// `platform` in session.create (macos, windows, linux): the brain plans
    /// ctrl shortcuts on Windows and Linux. From the client name by default.
    pub platform: Option<String>,
    /// false (Full access): ask the brain never to stop for a confirmation.
    /// The brain honours it only with a valid owner proof.
    pub confirmations: bool,
    /// Set by the app that started the brain: prove it, and require the
    /// brain to prove it back before anything is sent.
    pub owner: Option<crate::owner::Owner>,
    /// false: a whole-screen session sends no element table (screenshot
    /// only), to compare the two.
    pub screen_elements: bool,
    /// The client's microphone can stay on (docs/talk.md): ask for the words
    /// as they are said and the decision on each utterance.
    pub talk: bool,
    /// Private mode: the system knows the target app as a web browser.
    /// None: this client cannot tell.
    pub target_browser: Option<bool>,
    /// Only set by the app that spawned and authenticated its bundled brain.
    pub bundled_child: bool,
}

impl ClientConfig {
    pub fn new(client_name: &str) -> Self {
        ClientConfig {
            client_name: client_name.to_string(),
            mode: Mode::DryRun,
            scope: CaptureScope::FullScreen { display: 1 },
            confirm: ConfirmPolicy::Deny,
            platform: platform_of(client_name).map(str::to_string),
            confirmations: true,
            owner: None,
            screen_elements: true,
            talk: false,
            target_browser: None,
            bundled_child: false,
        }
    }
}

/// `drive_consent` in session.create and client.state: a session in Drive
/// (the foreground: the user's own mouse and keyboard) asks for it. The app
/// chose the mode; there is no separate consent step. The brain gives it
/// only to the app that started it (or when its config allows).
fn drive_consent(mode: Mode) -> Option<bool> {
    (mode == Mode::Drive).then_some(true)
}

/// Drains the user's input since the last call (the OS monitor).
pub type UserMonitor = Box<dyn FnMut() -> Vec<UserEvent>>;

/// How long after `open` the app may take to come to the front.
const OPENED_FRONT_WAIT: Duration = Duration::from_secs(5);

/// Frames held back this long are reported (`frames_held`), as on the Mac:
/// confirming where a password field is takes less.
pub const HOLD_REPORTED: f64 = 2.0;

/// What `report_front` last told the brain.
type Reported = (Option<String>, Vec<String>, Option<bool>, Option<&'static str>);

/// Frames whose mapping a command may still name: 16 s at 4 frames a
/// second, longer than a slow model turn (a turn names the frame it saw).
const KEEP_FRAMES: usize = 64;
/// Tables a command may still name. A turn writes up to 20 element lines
/// against one table, and every press that changes the screen (a calculator
/// key) publishes a new one: with 8 kept, the 13th key of a sum named a
/// table that was gone and failed as `stale_target` (seen live on the Mac).
/// Each line is still checked against the live element before it acts.
const KEEP_TABLES: usize = 64;

/// The element table is read again for a changed frame while the agent is
/// acting (a command ran in the last TABLE_ACTIVE) and otherwise at most
/// every TABLE_EVERY, so a playing video does not keep the session reading
/// the tree (a read after a page change takes about 300 ms on Windows). A
/// frame that shows nothing new is sent with the last table, unread, unless
/// a change was skipped: then the screen has settled and it is read once.
const TABLE_ACTIVE: Duration = Duration::from_secs(2);
const TABLE_EVERY: Duration = Duration::from_secs(1);
/// Whole-screen `type #N`: how long the click gets to move the keyboard to
/// the field before the keys are posted.
const SCREEN_FOCUS_WAIT: Duration = Duration::from_millis(120);

/// When the element table must be read for a frame (TABLE_ACTIVE).
/// `same`: the frame shows what the last one did; `behind`: a changed frame
/// went out with an unread table.
pub fn read_table(same: bool, behind: bool, since_command: Option<Duration>, since_read: Option<Duration>) -> bool {
    let Some(since_read) = since_read else {
        return true;
    };
    if same {
        return behind;
    }
    since_command.is_some_and(|t| t < TABLE_ACTIVE) || since_read >= TABLE_EVERY
}

fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// How much of a read-back field value goes on the wire besides the text
/// just typed: its end, where that text is (at most 2000 characters).
pub const FIELD_TAIL: usize = 200;

/// The Mac client's answer too (`Executor.addressBarMissed`).
const ADDRESS_BAR_MISSED: &str = "address_bar_missed: the browser's address field did not take the keyboard";

/// ctrl+l, by any name the key table takes for ctrl (the brain says "control").
fn is_address_chord(keys: &[String]) -> bool {
    matches!(keys, [ctrl, l] if matches!(ctrl.as_str(), "control" | "ctrl" | "ctl" | "\u{2303}") && l == "l")
}

fn field_tail(value: &str, typed: &str) -> String {
    let keep = (typed.chars().count() + FIELD_TAIL).min(2000);
    let n = value.chars().count();
    value.chars().skip(n.saturating_sub(keep)).collect()
}

pub struct Client<T: Transport> {
    pub cfg: ClientConfig,
    t: T,
    b: Backends,
    started: Instant,
    ids: u64,
    pub session: Option<String>,
    open_items: bool,
    seq: u32,
    frames: VecDeque<(u32, Mapping)>,
    resized_at: u32,
    guard: FrameGuard,
    tables: VecDeque<(String, Vec<AxElement>)>,
    last_table: Option<(Vec<AxElement>, [u32; 2])>,
    table_serial: u32,
    /// The last frame sent (its digest and size), when the table was last
    /// read, whether a changed frame went out with an unread table, and
    /// when the last command ran (read_table).
    shown: Option<(u64, [u32; 2])>,
    table_read: Option<Instant>,
    table_behind: bool,
    commanded: Option<Instant>,
    /// A session that shares the whole screen sends its table too, until the
    /// backend says it reads only a bound target (`Accessibility::screen`).
    screen_tables: bool,
    arbiter: InputArbiter,
    /// Commands not finished yet, the running one first.
    queue: VecDeque<WireCommand>,
    /// When the `wait` at the front of the queue is over.
    wake: Option<Instant>,
    /// Results not sent yet.
    finished: Vec<CommandResult>,
    stopped: bool,
    /// The brain works on a task: from its label Thinking or Working until
    /// another one. The user can take over then too, not only while a
    /// command runs. Off while it waits for the user (a confirmation).
    planning: bool,
    /// The user took over and the brain has not ended the task yet: what it
    /// still sends for it never runs.
    taken_over: bool,
    /// The OS user-input monitor (low-level hooks on Windows), polled between
    /// brain messages and before every command, so takeover and Esc twice
    /// fire while a batch runs.
    monitor: Option<UserMonitor>,
    interactive_confirmations: bool,
    pending_confirm: Option<String>,
    pointer: Option<Box<dyn FnMut(i32, i32, String)>>,
    /// Microphone chunks sent (their own sequence, as on macOS).
    audio_seq: u32,
    /// The app in front, the held keys, `sound_playing` and why pictures
    /// are held back, as last reported (`report_front`).
    reported: Option<Reported>,
    /// Pictures are held back (`Capture::held`): why, and since when.
    hold: Option<(&'static str, f64)>,
    /// Another app plays sound, or just did. None: the client cannot tell.
    pub sound_playing: Option<bool>,
    /// Report the state again after this long, also when it is the same.
    pub state_every: Option<Duration>,
    state_sent: Instant,
    last_ran: Option<String>,
    front: Option<TargetBinding>,
    /// An app `open` started, until it is seen in front: its name, whether
    /// it was open already, and when.
    opening: Option<(String, bool, Instant)>,
    /// The app `open` last brought forward, and the name it was opened by.
    opened: Option<(TargetBinding, String)>,
    /// Local-only notes (never sent to the brain or a model).
    pub log: Vec<String>,
    pub said: Vec<String>,
    pub labels: Vec<String>,
    pub results: Vec<CommandResult>,
}

impl<T: Transport> Client<T> {
    pub fn new(cfg: ClientConfig, t: T, b: Backends) -> Self {
        let screen_tables = cfg.screen_elements;
        let guard = FrameGuard::new(&cfg.scope);
        Client {
            cfg,
            t,
            b,
            started: Instant::now(),
            ids: 0,
            session: None,
            open_items: false,
            seq: 0,
            frames: VecDeque::new(),
            resized_at: 0,
            guard,
            tables: VecDeque::new(),
            last_table: None,
            table_serial: 0,
            shown: None,
            table_read: None,
            table_behind: false,
            commanded: None,
            screen_tables,
            arbiter: InputArbiter::new(),
            queue: VecDeque::new(),
            wake: None,
            finished: Vec::new(),
            stopped: false,
            planning: false,
            taken_over: false,
            monitor: None,
            interactive_confirmations: false,
            pending_confirm: None,
            pointer: None,
            audio_seq: 0,
            reported: None,
            hold: None,
            sound_playing: None,
            state_every: None,
            state_sent: Instant::now(),
            last_ran: None,
            front: None,
            opening: None,
            opened: None,
            log: Vec::new(),
            said: Vec::new(),
            labels: Vec::new(),
            results: Vec::new(),
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    fn send(&mut self, kind: &str, data: &impl Serialize) -> Result<(), String> {
        self.ids += 1;
        let text = encode(kind, self.session.as_deref(), self.now(), self.ids, data);
        self.t.send_text(text)
    }

    pub fn invalidate_screen_table(&mut self) {
        self.last_table = None;
        self.tables.clear();
    }

    fn binding(&self) -> Option<TargetBinding> {
        self.cfg.scope.binding()
    }

    /// Send `session.create` and wait for `session.created`.
    pub fn start(&mut self, timeout: Duration) -> Result<SessionCreated, String> {
        let mut modes = vec![Mode::DryRun];
        if self.cfg.mode != Mode::DryRun {
            modes.push(self.cfg.mode);
        }
        let target_app = match &self.cfg.scope {
            CaptureScope::Private { name, .. } => Some(name.clone()),
            CaptureScope::FullScreen { .. } => None,
        };
        let offer_items = self.cfg.mode == Mode::Drive && self.b.launcher.supports_open_items();
        self.open_items = false;
        let mut capabilities = vec![CAPABILITIES[0].to_string()];
        if offer_items {
            capabilities.push("open.items.v1".into());
        }
        if target_app.is_some() {
            capabilities.push(CAPABILITIES[1].to_string()); // element tables need a bound target
        }
        capabilities.extend(self.b.ax.capabilities().iter().map(|s| s.to_string()));
        if self.cfg.mode == Mode::Drive
            && matches!(self.cfg.scope, CaptureScope::FullScreen { .. })
            && self.b.launcher.supports_media()
        {
            capabilities.push("media".into());
        }
        capabilities.push(CAPABILITIES[2].to_string()); // ax.hit: the element under a click
        if self.cfg.talk {
            capabilities.extend(TALK_CAPABILITIES.map(String::from));
        }
        // The brain uses the first display until the frame metadata arrives.
        let mut displays = self.b.capture.displays();
        if self.cfg.platform.as_deref() == Some("windows")
            && let CaptureScope::Private { display, .. } = self.cfg.scope
            && let Some(index) = displays.iter().position(|d| d.id == display)
        {
            displays[..=index].rotate_right(1);
        }
        let create = SessionCreate {
            client: self.cfg.client_name.clone(),
            displays,
            modes,
            mode: self.cfg.mode,
            input_backend: if self.cfg.mode.posts_nothing() {
                "dry-run".into()
            } else {
                self.b.input.name().into()
            },
            target_app,
            capabilities,
            drive_consent: drive_consent(self.cfg.mode),
            platform: self.cfg.platform.clone(),
            confirmations: (!self.cfg.confirmations).then_some(false),
            owner_nonce: self.cfg.owner.as_ref().map(|o| o.nonce.clone()),
            owner_proof: self
                .cfg
                .owner
                .as_ref()
                .map(|o| owner::proof(&o.token, owner::APP_ROLE, &o.nonce)),
        };
        self.send(ev::SESSION_CREATE, &create)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(BrainEvent::SessionCreated(c)) = self.pump(deadline - Instant::now())? {
                // The brain this app started must prove it holds the token;
                // anything else on its port gets no frame and no input.
                if let Some(o) = &self.cfg.owner {
                    let expected = owner::proof(&o.token, owner::BRAIN_ROLE, &o.nonce);
                    if !c
                        .owner_proof
                        .as_deref()
                        .is_some_and(|p| owner::proofs_match(p, &expected))
                    {
                        self.session = None;
                        return Err("another program answered as the brain".into());
                    }
                }
                self.open_items = offer_items && c.open_items;
                self.poll_open_items()?;
                return Ok(c);
            }
        }
        Err("no session.created from the brain".into())
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send(ev::INPUT_TEXT_APPEND, &json!({ "text": text }))
    }

    /// One chunk of an utterance: PCM16 24 kHz mono, little endian.
    /// Nothing is sent once the session stopped.
    pub fn send_audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        if self.stopped || pcm.is_empty() {
            return Ok(());
        }
        self.audio_seq += 1;
        self.t
            .send_binary(media::encode(MediaKind::AudioIn, self.now(), self.audio_seq, pcm))
    }

    /// One utterance of the open microphone is over (docs/talk.md). Carries
    /// the pointer at that moment (global pixels), so a spoken "click here"
    /// lands where the user points.
    pub fn end_audio(&mut self, pointer: Option<(i32, i32)>) -> Result<(), String> {
        let mut data = json!({ "hands_free": true });
        if let Some((x, y)) = pointer {
            data["pointer"] = json!({ "x": x, "y": y });
        }
        self.send(ev::INPUT_AUDIO_END, &data)
    }

    /// The microphone went off in the middle of an utterance: forget it.
    pub fn cancel_audio(&mut self) -> Result<(), String> {
        self.send(ev::INPUT_AUDIO_END, &json!({ "cancel": true }))
    }

    /// No frame is wanted for now: what the capture keeps open may close.
    pub fn rest_capture(&mut self) {
        self.hold = None;
        self.b.capture.rest();
    }

    /// Why the last frame was held back, and for how many seconds frames
    /// have been: a password field that could not be hidden.
    pub fn frames_held(&self) -> Option<(&'static str, f64)> {
        self.hold.map(|(why, since)| (why, self.now() - since))
    }

    /// Capture and send one frame if the scope allows it, then the target's
    /// element table (Private mode). Returns whether a frame was sent.
    pub fn capture_once(&mut self) -> Result<bool, String> {
        if self.stopped || self.guard.tripped().is_some() {
            return Ok(false);
        }
        // Live layout first (#748): bounds, windows and input must agree
        // with the OS right now, not with startup coordinates.
        self.b.capture.refresh();
        let display = self.cfg.scope.display();
        let bounds = self.b.capture.display_bounds(display).ok_or("unknown display")?;
        let windows = self.b.capture.windows();
        let plan = match privacy::plan_capture(&self.cfg.scope, bounds, &windows) {
            Ok(p) => p,
            Err(why) => {
                self.log.push(format!("no frame: {why:?}"));
                return Ok(false);
            }
        };
        // Commands run in this same loop, so every input acknowledged so far
        // was posted before this instant and none during the grab.
        let captured = self.now();
        let frame = match (self.b.capture.grab(display, &plan), self.b.capture.held()) {
            (Ok(f), _) => f,
            (Err(_), Some(why)) => {
                if self.hold.is_none_or(|(before, _)| before != why) {
                    self.log.push(why.into());
                }
                self.hold = Some((why, self.hold.map_or(captured, |(_, since)| since)));
                return Ok(false);
            }
            (Err(e), None) => return Err(e),
        };
        if self.hold.take().is_some_and(|(_, since)| captured - since >= HOLD_REPORTED) {
            self.log.push("frames flow again".into());
        }
        if !self.guard.allow(frame.owner, self.b.probe.as_ref()) {
            self.log
                .push(format!("capture stopped: {}", self.guard.tripped().unwrap_or("guard")));
            return Ok(false);
        }
        self.seq += 1;
        let seq = self.seq;
        let size = [frame.width, frame.height];
        let shown = (digest(&frame.jpeg), size);
        let same = self.shown == Some(shown);
        self.shown = Some(shown);
        self.t
            .send_binary(media::encode(MediaKind::ScreenFrame, self.now(), seq, &frame.jpeg))?;
        let private = plan.keep.is_some();
        let meta = FrameMeta {
            seq,
            width: frame.width,
            height: frame.height,
            display,
            scale: frame.width as f64 / plan.region[2],
            changed_rect: None,
            region: private.then_some(plan.region),
            windows: plan.windows,
            captured: Some(captured),
        };
        self.send(ev::FRAME_META, &meta)?;
        if self.frames.back().is_some_and(|(_, m)| m.frame != size) {
            self.resized_at = seq;
        }
        self.frames.push_back((
            seq,
            Mapping {
                region: plan.region,
                frame: size,
            },
        ));
        while self.frames.len() > KEEP_FRAMES {
            self.frames.pop_front();
        }
        // Element first: a bound target sends its own table; a session that
        // shares the whole screen sends what that screen shows (the window in
        // front, what is on top of it, the taskbar), on the same cadence.
        let binding = self.binding();
        let whole_screen =
            binding.is_none() && self.screen_tables && matches!(self.cfg.scope, CaptureScope::FullScreen { .. });
        if binding.is_some() || whole_screen {
            let since = |t: Option<Instant>| t.map(|t| t.elapsed());
            let fits = self.last_table.as_ref().is_some_and(|(_, s)| *s == size);
            let read = !fits || read_table(same, self.table_behind, since(self.commanded), since(self.table_read));
            if read {
                self.table_read = Some(Instant::now());
                self.table_behind = false;
                match binding {
                    Some(target) => self.send_table(target, seq, plan.region, size)?,
                    None => self.send_screen_table(seq, plan.region, size)?,
                }
            } else if !self.tables.is_empty() {
                // (No table yet: the first whole-screen read failed, and there is nothing to stand.)
                self.table_behind |= !same;
                self.send_unchanged(seq, size)?;
            }
        }
        Ok(true)
    }

    /// The last table still stands for frame `seq`.
    fn send_unchanged(&mut self, seq: u32, size: [u32; 2]) -> Result<(), String> {
        let table = self.tables.back().map(|(t, _)| t.clone()).unwrap_or_default();
        self.send(
            ev::AX_ELEMENTS,
            &AxElements {
                table,
                frame_seq: seq,
                frame: size,
                elements: None,
                truncated: None,
                unchanged: Some(true),
            },
        )
    }

    fn send_table(&mut self, target: TargetBinding, seq: u32, region: [f64; 4], size: [u32; 2]) -> Result<(), String> {
        let tree = self.b.ax.tree(target, region, size)?;
        let (elements, truncated) = privacy::element_table(&tree, target, size);
        self.send_elements(elements, truncated, seq, size)
    }

    /// The table of a whole shared screen. A backend that reads only a bound
    /// target is not asked again; a failed read is logged and tried again
    /// with the next frame, never fatal.
    fn send_screen_table(&mut self, seq: u32, region: [f64; 4], size: [u32; 2]) -> Result<(), String> {
        let parts = match self.b.ax.screen(region, size) {
            Ok(Some(parts)) => parts,
            Ok(None) => {
                self.screen_tables = false;
                return Ok(());
            }
            Err(e) => {
                self.log.push(format!("screen table: {e}"));
                return Ok(());
            }
        };
        let (elements, truncated) = privacy::screen_table(&parts, size);
        self.send_elements(elements, truncated, seq, size)
    }

    fn send_elements(
        &mut self,
        elements: Vec<AxElement>,
        truncated: bool,
        seq: u32,
        size: [u32; 2],
    ) -> Result<(), String> {
        let details: Vec<_> = elements.iter().map(|e| self.b.ax.describe(e)).collect();
        if details.iter().all(Option::is_none)
            && self.last_table.as_ref() == Some(&(elements.clone(), size)) && !self.tables.is_empty() {
            return self.send_unchanged(seq, size);
        }
        self.table_serial += 1;
        let table = format!("t{}", self.table_serial);
        self.tables.push_back((table.clone(), elements.clone()));
        while self.tables.len() > KEEP_TABLES {
            self.tables.pop_front();
        }
        self.last_table = Some((elements.clone(), size));
        let mut data = serde_json::to_value(AxElements {
            table,
            frame_seq: seq,
            frame: size,
            elements: Some(elements),
            truncated: truncated.then_some(true),
            unchanged: None,
        })
        .map_err(|e| e.to_string())?;
        for (index, detail) in details.into_iter().enumerate() {
            if let Some(Value::Object(fields)) = detail {
                data["elements"][index].as_object_mut().unwrap().extend(fields);
            }
        }
        self.send(ev::AX_ELEMENTS, &data)
    }

    fn poll_open_items(&mut self) -> Result<(), String> {
        if self.open_items && !self.stopped {
            let local = self.cfg.bundled_child && self.cfg.owner.is_some();
            if let Some(items) = self.b.launcher.open_items(self.binding(), local) {
                self.send("open.items", &items)?;
            }
        }
        Ok(())
    }

    /// Receive and handle at most one message, and carry on after a `wait`
    /// that is over. Returns early when a `wait` ends before `timeout`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<BrainEvent>, String> {
        self.poll_open_items()?;
        let left = |t: Instant| t.saturating_duration_since(Instant::now());
        let timeout = self.wake.map_or(timeout, |t| timeout.min(left(t)));
        let text = match self.t.recv(timeout)? {
            // Only when nothing has arrived: a stop already sent comes first.
            None => return self.run_queue().map(|_| None),
            Some(Incoming::Binary(_)) => return Ok(None), // agent voice: not in this skeleton
            Some(Incoming::Closed) => return Err("brain closed the session".into()),
            Some(Incoming::Text(t)) => t,
        };
        let event = BrainEvent::parse(&text)?;
        // The strip consumes the returned event too. Hide a late question
        // or batch there as well as in the command executor.
        if self.taken_over && matches!(event, BrainEvent::Commands(_) | BrainEvent::ConfirmRequest(_)) {
            return Ok(None);
        }
        self.handle(&event)?;
        Ok(Some(event))
    }

    fn handle(&mut self, event: &BrainEvent) -> Result<(), String> {
        match event {
            BrainEvent::SessionCreated(c) => self.session = Some(c.session.clone()),
            BrainEvent::Label(l) => {
                self.planning = matches!(l.label.as_str(), "Thinking" | "Working");
                if matches!(l.label.as_str(), "Paused" | "Listening") {
                    // The task ended. As on macOS, what is left never runs and
                    // nothing stays held; the brain forgets its holds here too.
                    self.queue.clear();
                    self.wake = None;
                    self.release_input();
                    self.taken_over = false;
                }
                self.labels.push(l.label.clone());
            }
            BrainEvent::Say(s) => self.said.push(s.text.clone()),
            BrainEvent::Error(e) => self.log.push(format!("brain error {}: {}", e.code, e.message)),
            // Sent before the brain heard that the user took over.
            BrainEvent::Commands(_) | BrainEvent::ConfirmRequest(_) if self.taken_over => {}
            BrainEvent::Commands(c) => {
                if self.cfg.platform.as_deref() == Some("linux") {
                    // A spoken approval can arrive before a button click.
                    self.pending_confirm = None;
                }
                self.queue.extend(c.cmds.iter().cloned());
                self.run_queue()?;
            }
            BrainEvent::ConfirmRequest(r) if self.interactive_confirmations && !self.stopped => {
                if let Some(id) = self.pending_confirm.take() {
                    self.confirm_reply(id, false)?;
                }
                self.pending_confirm = Some(r.confirm_id.clone());
            }
            BrainEvent::ConfirmRequest(r) => {
                let approved = self.cfg.confirm == ConfirmPolicy::Approve && !self.stopped;
                self.log.push(format!("confirm {:?}: {}", approved, r.summary));
                self.send(
                    ev::CONFIRM_REPLY,
                    &ConfirmReply {
                        confirm_id: r.confirm_id.clone(),
                        approved,
                    },
                )?;
            }
            BrainEvent::MenusQuery(q) => {
                let mut result = self.b.ax.menus(self.binding(), &q["path"]);
                result["query_id"] = q["query_id"].clone();
                self.send(ev::MENUS_RESULT, &result)?;
            }
            BrainEvent::AxQuery(q) => {
                // Only the bound target's elements; without one, nothing (no other app is read).
                // With `at`: only the element under that point, the bound target's in
                // Private mode, whatever app shows there with the whole screen shared.
                let newest = self.frames.back().map(|(_, m)| *m);
                let (elements, frame) = match (q.at, self.binding(), newest) {
                    (Some([x, y]), only, Some(m))
                        if only.is_some() || matches!(self.cfg.scope, CaptureScope::FullScreen { .. }) =>
                    {
                        let found = match m.to_global(x, y) {
                            Ok(point) => self.b.ax.element_at(point, m.region, m.frame, only),
                            Err(_) => None,
                        };
                        (found.into_iter().collect(), Some(m.frame))
                    }
                    (Some(_), _, _) => (Vec::new(), None),
                    (None, Some(target), Some(m)) => {
                        let tree = self.b.ax.tree(target, m.region, m.frame)?;
                        (privacy::element_table(&tree, target, m.frame).0, Some(m.frame))
                    }
                    (None, _, _) => (Vec::new(), None),
                };
                let app = match &self.cfg.scope {
                    CaptureScope::Private { name, .. } => Some(name.clone()),
                    CaptureScope::FullScreen { .. } => None,
                };
                self.send(
                    ev::AX_RESULT,
                    &AxResult {
                        query_id: q.query_id.clone(),
                        app,
                        elements,
                        frame,
                    },
                )?;
            }
            BrainEvent::TaskUpdated(_) | BrainEvent::Transcript(_) | BrainEvent::Other(_) => {}
        }
        Ok(())
    }

    /// Run queued commands up to a `wait` that is not over, and send their
    /// results. It never sleeps: frames, queries and stop go on meanwhile.
    fn run_queue(&mut self) -> Result<(), String> {
        while let Some(c) = self.queue.front().cloned() {
            // The user moves first: a takeover or Esc twice since the last
            // command NACKs the rest, which then never run.
            if self.poll_user()? != Decision::Ignore {
                break;
            }
            if let Ok(Line::Wait { ms }) = lines::parse(&c.line)
                && !self.stopped
            {
                let now = Instant::now();
                if now < *self.wake.get_or_insert(now + Duration::from_millis(ms)) {
                    break;
                }
                self.wake = None;
            }
            let result = self.execute(&c);
            self.last_ran = Some(c.cmd_id.clone());
            self.commanded = Some(Instant::now());
            self.finished.push(result);
            self.queue.pop_front();
        }
        self.send_results()
    }

    fn send_results(&mut self) -> Result<(), String> {
        if self.finished.is_empty() {
            return Ok(());
        }
        let results = std::mem::take(&mut self.finished);
        self.results.extend(results.iter().cloned());
        self.send(ev::COMMAND_RESULTS, &CommandResults { results })
    }

    /// Only an interactive host can defer a decision. Headless sessions keep
    /// the existing immediate policy. Keep polling the stop monitor throughout.
    pub fn enable_interactive_confirmations(&mut self) {
        self.interactive_confirmations = true;
    }

    pub fn answer_confirmation(&mut self, id: &str, approved: bool) -> Result<(), String> {
        if self.pending_confirm.as_deref() != Some(id) {
            return Err("Expired confirmation".into());
        }
        // Consume the answering click while the question still owns pointer input.
        // Do not mute events for a timer after approval. The next click is takeover.
        if self.cfg.platform.as_deref() == Some("linux") {
            self.poll_user()?;
        }
        self.pending_confirm = None;
        self.confirm_reply(id.into(), approved && !self.stopped)
    }

    fn confirm_reply(&mut self, confirm_id: String, approved: bool) -> Result<(), String> {
        self.send(ev::CONFIRM_REPLY, &ConfirmReply { confirm_id, approved })
    }

    /// Visual feedback for completed commands only. Never feeds the OS input backend.
    pub fn set_pointer_observer(&mut self, observer: impl FnMut(i32, i32, String) + 'static) {
        self.pointer = Some(Box::new(observer));
    }

    fn pointer_position(&self, c: &WireCommand) -> Option<(i32, i32, String)> {
        let line = lines::parse(&c.line).ok()?;
        let (point, mut label) = match lines::guide_point(&c.line) {
            Some(p) => p,
            None if line.posts_input() => (line.point(), c.line.split_whitespace().next()?.to_string()),
            None => return None,
        };
        let (x, y) = if let Some(p) = point {
            p
        } else {
            let r = c.element.as_ref()?;
            let (_, table) = self.tables.iter().find(|(id, _)| *id == r.table)?;
            let el = table.iter().find(|e| e.n == Some(r.n))?;
            if label.is_empty() {
                label = el.title.clone().unwrap_or_else(|| el.role.clone());
            }
            (el.x + el.w / 2, el.y + el.h / 2)
        };
        let (_, mapping) = match c.frame_seq.or(c.seq) {
            Some(seq) => self.frames.iter().find(|(id, _)| *id == seq)?,
            None => self.frames.back()?,
        };
        let (x, y) = mapping.to_global(x, y).ok()?;
        if label.is_empty() {
            label = "Here".into();
        }
        Some((x.floor() as i32, y.floor() as i32, label))
    }

    fn execute(&mut self, c: &WireCommand) -> CommandResult {
        let outcome = self.run(c);
        if outcome.is_ok()
            && self.pointer.is_some()
            && let Some((x, y, label)) = self.pointer_position(c)
            && let Some(observer) = &mut self.pointer
        {
            observer(x, y, label);
        }
        let at = self.now();
        match outcome {
            Ok(observed) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: true,
                at,
                error: None,
                observed: Some(observed),
            },
            Err(error) => CommandResult {
                cmd_id: c.cmd_id.clone(),
                ok: false,
                at,
                error: Some(error),
                observed: None,
            },
        }
    }

    fn run(&mut self, c: &WireCommand) -> Result<Value, String> {
        if self.stopped {
            return Err("bad_command: stopped by the user".into());
        }
        if let Some(number) = c.line.strip_prefix("focus_open ") {
            if !self.open_items || self.cfg.mode != Mode::Drive {
                return Err("bad_command".into());
            }
            let bound = self.binding();
            safety::check_mode(self.cfg.mode, c.mode, bound.is_some())?;
            let n = number.parse::<u32>().unwrap_or(0);
            // Windows emits integer revisions. A string, even "7" for 7, is stale.
            let revision = c.revision.as_ref().and_then(Value::as_u64);
            let result = self.b.launcher.focus_open(revision, n, bound);
            self.poll_open_items()?;
            result?;
            self.invalidate_screen_table();
            return Ok(json!({"via":"focus_open"}));
        }
        let line = lines::parse(&c.line).map_err(|e| format!("bad_command: {e}"))?;
        if !line.posts_input() {
            return Ok(json!({ "via": "noop" }));
        }
        let target = self.binding();
        safety::check_mode(self.cfg.mode, c.mode, target.is_some())?;
        if !matches!(line, Line::Release { .. } | Line::Open { .. })
            && c.frame_seq.or(c.seq).is_some_and(|seq| seq < self.resized_at)
        {
            return Err("no_frame_mapping".into());
        }
        if matches!(line, Line::Menu { .. } | Line::Media { .. }) {
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({"via":"dry-run"}));
            }
            if self.cfg.mode != Mode::Drive {
                return Err("bad_command".into());
            }
            if let Line::Media { action } = &line
                && matches!(self.cfg.scope, CaptureScope::FullScreen { .. })
                && self.b.launcher.supports_media()
            {
                self.b
                    .launcher
                    .media(self.front, action.starts_with("play"), action == "play any")?;
                return Ok(json!({"via":"media"}));
            }
            return self.b.ax.command(target, &line, None);
        }
        if line.is_element() {
            return self.run_element(c, &line);
        }
        if matches!(&line, Line::Release { key } if key == "all") {
            if self.cfg.mode == Mode::DryRun {
                return Ok(json!({ "via": "dry-run", "planned": ["release all"] }));
            }
            // The brain's own `release all` ends a drag where the pointer is.
            let released = self.release(false);
            return Ok(json!({ "via": "hid-events", "released": released }));
        }
        if let Line::Open { target } = &line {
            return self.open(target);
        }
        if let Some(title) = &c.typed_focus
            && !matches!(line, Line::Release { .. })
            && !self.b.ax.still_typing(title)
        {
            return Err("stale_target".into());
        }
        let seq = c.frame_seq.or(c.seq).ok_or("no_frame_mapping")?;
        let named = self.frames.iter().find(|(s, _)| *s == seq).map(|(_, m)| *m);
        // Only a point needs the frame the model saw. Keys, text, holds and
        // waits use no mapping: a turn slower than KEEP_FRAMES (a cold Codex
        // start took 25 s) still presses its keys, as on the Mac.
        let points = matches!(
            line,
            Line::Move { .. } | Line::Click { .. } | Line::Double { .. } | Line::Drag { .. } | Line::Scroll { .. }
        );
        let mapping = match named {
            Some(m) => m,
            None if !points => self.frames.back().map(|(_, m)| *m).ok_or("no_frame_mapping")?,
            None => return Err("no_frame_mapping".into()),
        };
        let events = plan::plan(&line, &mapping)?;
        if self.cfg.mode == Mode::DryRun {
            let planned: Vec<String> = events.iter().map(ToString::to_string).collect();
            return Ok(json!({ "via": "dry-run", "planned": planned }));
        }
        match self.b.input.post(&events, self.cfg.mode, target) {
            Ok(via) => {
                if matches!(&line, Line::Press { keys } if is_address_chord(keys))
                    && !self.b.ax.address_field_ready()
                {
                    // Refused, so a `type` and Return after it never reach the page.
                    return Err(ADDRESS_BAR_MISSED.into());
                }
                let mut observed = json!({ "via": via });
                // Typed text is posted, not waited for: read the field back so
                // the brain sees what it holds now, not an older frame.
                if let (Line::Type { text }, Some(t)) = (&line, target)
                    && let Some(value) = self.b.ax.read_back(t, text)
                {
                    observed["field_value"] = json!(field_tail(&value, text));
                }
                Ok(observed)
            }
            Err(e) => {
                // Part of the events may have gone out: let go of anything
                // the agent still holds before reporting the failure.
                let released = self.release_input();
                if !released.is_empty() {
                    self.log.push(format!("released after a failed post: {released:?}"));
                }
                Err(e)
            }
        }
    }

    /// Let go of every key and button the agent holds (drive mode), as a stop
    /// does: a held mouse button goes back to where it went down first.
    /// Returns the names released; a failure is logged, never fatal.
    pub fn release_input(&mut self) -> Vec<String> {
        self.release(true)
    }

    fn release(&mut self, back: bool) -> Vec<String> {
        if self.cfg.mode.posts_nothing() {
            return Vec::new();
        }
        let res = if back {
            self.b.input.let_go()
        } else {
            self.b.input.release_all()
        };
        match res {
            Ok(names) => names,
            Err(e) => {
                self.log.push(format!("release failed: {e}"));
                Vec::new()
            }
        }
    }

    /// The OS user-input monitor, polled between brain messages and before
    /// every command.
    pub fn set_user_monitor(&mut self, monitor: UserMonitor) {
        self.monitor = Some(monitor);
    }

    /// Feed everything the user did since the last poll to the session.
    /// Returns the strongest decision (KillAll over Interrupt over Ignore).
    pub fn poll_user(&mut self) -> Result<Decision, String> {
        let events = match self.monitor.as_mut() {
            Some(m) => m(),
            None => return Ok(Decision::Ignore),
        };
        let mut strongest = Decision::Ignore;
        for e in events {
            match self.on_user_event(e)? {
                Decision::KillAll => strongest = Decision::KillAll,
                Decision::Interrupt if strongest == Decision::Ignore => strongest = Decision::Interrupt,
                _ => {}
            }
        }
        Ok(strongest)
    }

    /// `open "name"`: no input events. A session with a target app opens only
    /// that app (`Notepad` is `notepad.exe`; the launcher may know that
    /// `Calculator` is CalculatorApp.exe), and only finds it open: the
    /// target is already running. Dry-run plans it. Acting goes through the
    /// client's launcher (`Backends::launcher`), which starts the app by its
    /// name and waits for its window; a client without one refuses.
    ///
    /// A web address ([`link`]) opens in the browser in front, else in the
    /// default one. A Private session opens it only in its own app, if that
    /// is a browser. A bare host is an address only when no app has that
    /// name ("Paint.NET").
    fn open(&mut self, name: &str) -> Result<Value, String> {
        if self.cfg.mode == Mode::Background {
            return self.open_app(name);
        }
        if let Some(url) = link::explicit(name)? {
            return self.open_link(&url);
        }
        match (self.open_app(name), link::bare(name)) {
            (Err(e), Some(url)) if e == "off_target_app" || e.starts_with("open_not_found") => self.open_link(&url),
            (opened, _) => opened,
        }
    }

    fn open_link(&mut self, url: &str) -> Result<Value, String> {
        if self.cfg.mode == Mode::DryRun {
            return Ok(json!({ "via": "dry-run", "planned": ["open"] }));
        }
        let target = self.binding();
        self.b.launcher.open_link(url, target)?;
        Ok(json!({ "via": "launch", "open": "url" }))
    }

    fn open_app(&mut self, name: &str) -> Result<Value, String> {
        let app = |s: &str| s.trim().to_lowercase().trim_end_matches(".exe").to_string();
        let target = self.binding();
        if let (CaptureScope::Private { name: target_name, .. }, Some(binding)) = (&self.cfg.scope, target)
            && app(name) != app(target_name)
            && (self.cfg.mode == Mode::DryRun || !self.b.launcher.is_target(name, binding))
        {
            return Err("off_target_app".into());
        }
        if self.cfg.mode == Mode::DryRun {
            return Ok(json!({ "via": "dry-run", "planned": ["open"] }));
        }
        let opened = self.b.launcher.open(name, target)?;
        self.opening = Some((opened.name.clone(), opened.already, Instant::now()));
        let via = if opened.already { "already-open" } else { "launch" };
        Ok(json!({ "via": via, "opened_app": opened.name }))
    }

    /// An element line in a session that shares the whole screen. The
    /// element is found again in a fresh read of the screen (where it was,
    /// or where it moved to), then acted on as a person would, in the
    /// foreground: the real pointer goes to its centre and clicks. Typing
    /// clicks the field, selects what a one-line field holds, and types.
    /// Never a background action, and never a pattern call: what the user
    /// sees is what happened.
    fn run_screen_element(&mut self, c: &WireCommand, line: &Line) -> Result<Value, String> {
        // No whole-screen table was ever sent (Private capture, or a backend
        // that reads only a bound target): there is nothing an id could mean.
        if !matches!(self.cfg.scope, CaptureScope::FullScreen { .. }) || self.tables.is_empty() {
            return Err("no_target_app".into());
        }
        let r = c.element.as_ref().ok_or("bad_command: element line without a table")?;
        let n = match line {
            Line::Set { n, .. } | Line::PressElement { n } | Line::TypeElement { n, .. } | Line::FocusElement { n } => {
                *n
            }
            _ => unreachable!(),
        };
        if n != r.n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let (_, table) = self.tables.iter().find(|(t, _)| *t == r.table).ok_or("stale_target")?;
        let el = table.iter().find(|e| e.n == Some(n)).cloned().ok_or("stale_target")?;
        let m = self.frames.back().map(|(_, m)| *m).ok_or("no_frame_mapping")?;
        let parts = self.b.ax.screen(m.region, m.frame)?.ok_or("stale_target")?;
        let (now, _) = privacy::screen_table(&parts, m.frame);
        let current = privacy::same_or_moved(&el, &now).ok_or("stale_target")?;
        if current.enabled == Some(false) && !matches!(line, Line::FocusElement { .. }) {
            return Err("element_disabled".into());
        }
        if matches!(line, Line::Set { .. }) {
            return self.set_range(line, &current);
        }
        let bad = |e| format!("bad_command: {e}");
        let (x, y) = (current.x + current.w / 2, current.y + current.h / 2);
        let click = plan::plan(&lines::parse(&format!("click {x} {y}")).map_err(bad)?, &m)?;
        let mut keys = Vec::new();
        if let Line::TypeElement { text, .. } = line {
            if current.role == "field" {
                // A one-line field: the text replaces what it held.
                keys.extend(plan::plan(&lines::parse("press ctrl+a").map_err(bad)?, &m)?);
            }
            keys.extend(plan::plan(&Line::Type { text: text.clone() }, &m)?);
        }
        let read_back = json!({ "role": current.role, "title": current.title, "label": current.label });
        if self.cfg.mode == Mode::DryRun {
            let planned: Vec<String> = click.iter().chain(keys.iter()).map(ToString::to_string).collect();
            return Ok(json!({ "via": "dry-run", "planned": planned, "element": read_back }));
        }
        // What the click would land on now: another app's window is a cover;
        // Flick's own window over the element is never clicked.
        let mut posted = match self.b.ax.hit(current.layer.as_deref(), m.to_global(x, y)?)? {
            Hit::Other => return Err("covered_target".into()),
            Hit::Own => {
                let action = match line {
                    Line::PressElement { .. } => AxAction::Press,
                    _ => AxAction::Focus,
                };
                self.b.ax.act_screen(&current, &action)
            }
            Hit::Target => self.b.input.post(&click, self.cfg.mode, None),
        };
        if posted.is_ok() && !keys.is_empty() {
            // The click moves the keyboard to the field before the keys go.
            std::thread::sleep(SCREEN_FOCUS_WAIT);
            posted = self.b.input.post(&keys, self.cfg.mode, None);
        }
        match posted {
            Ok(via) => {
                let mut observed = json!({ "via": via, "element": read_back });
                if matches!(line, Line::TypeElement { .. }) {
                    self.b.ax.typed_on_screen(&current);
                }
                // As for a bound `type`: what the field holds now, not an older frame.
                if let Line::TypeElement { text, .. } = line
                    && let Some(value) = self.b.ax.read_back_focused(text)
                {
                    observed["field_value"] = json!(field_tail(&value, text));
                }
                Ok(observed)
            }
            Err(e) => {
                let released = self.release_input();
                if !released.is_empty() {
                    self.log.push(format!("released after a failed post: {released:?}"));
                }
                Err(e)
            }
        }
    }

    fn set_range(&mut self, line: &Line, element: &AxElement) -> Result<Value, String> {
        match self.cfg.mode {
            Mode::DryRun => Ok(json!({"via":"dry-run"})),
            Mode::Drive => self.b.ax.command(self.binding(), line, Some(element)),
            _ => Err("bad_command".into()),
        }
    }

    fn run_element(&mut self, c: &WireCommand, line: &Line) -> Result<Value, String> {
        let Some(target) = self.binding() else {
            return self.run_screen_element(c, line);
        };
        let r = c.element.as_ref().ok_or("bad_command: element line without a table")?;
        let n = match line {
            Line::Set { n, .. } | Line::PressElement { n } | Line::TypeElement { n, .. } | Line::FocusElement { n } => {
                *n
            }
            _ => unreachable!(),
        };
        if n != r.n {
            return Err("bad_command: element id differs from the table reference".into());
        }
        let (_, table) = self.tables.iter().find(|(t, _)| *t == r.table).ok_or("stale_target")?;
        let el = table.iter().find(|e| e.n == Some(n)).cloned().ok_or("stale_target")?;
        // Re-read: the element must still be there with the same role, name and frame.
        let m = self.frames.back().map(|(_, m)| *m).ok_or("no_frame_mapping")?;
        let tree = self.b.ax.tree(target, m.region, m.frame)?;
        let (now, _) = privacy::element_table(&tree, target, m.frame);
        let same = |e: &AxElement| {
            e.role == el.role
                && (
                    e.title.as_ref(),
                    e.label.as_ref(),
                    e.placeholder.as_ref(),
                    e.id.as_ref(),
                ) == (
                    el.title.as_ref(),
                    el.label.as_ref(),
                    el.placeholder.as_ref(),
                    el.id.as_ref(),
                )
                && (e.x - el.x).abs() <= 1
                && (e.y - el.y).abs() <= 1
                && (e.w - el.w).abs() <= 1
                && (e.h - el.h).abs() <= 1
        };
        let current = now.into_iter().find(same).ok_or("stale_target")?;
        if matches!(line, Line::Set { .. }) {
            return self.set_range(line, &current);
        }
        let action = match line {
            Line::PressElement { .. } => AxAction::Press,
            Line::FocusElement { .. } => AxAction::Focus,
            Line::TypeElement { text, .. } => AxAction::Insert(text.clone()),
            _ => unreachable!(),
        };
        if current.enabled == Some(false) && action != AxAction::Focus {
            return Err("element_disabled".into());
        }
        // Background mode must not steal foreground focus (#747): a Focus
        // action (or Press on a text field, which focuses) is refused
        // recoverably so the planner can use coordinates or ask for Drive.
        // Dry-run above already planned it without posting anything.
        if self.cfg.mode == Mode::Background
            && (matches!(action, AxAction::Focus)
                || (matches!(action, AxAction::Press)
                    && matches!(current.role.as_str(), "field" | "combobox" | "document")))
        {
            return Err(
                "background_focus: focusing would steal the foreground in Background mode; use coordinates or Drive mode"
                    .into(),
            );
        }
        let read_back = json!({ "role": current.role, "title": current.title, "label": current.label });
        if self.cfg.mode == Mode::DryRun {
            let verb = match action {
                AxAction::Press => "press",
                AxAction::Focus => "focus",
                AxAction::Insert(_) => "insert",
            };
            return Ok(json!({ "via": "dry-run", "planned": [format!("ax {verb} #{n}")], "element": read_back }));
        }
        let via = self.b.ax.act(target, &current, &action)?;
        Ok(json!({ "via": via, "element": read_back }))
    }

    /// The user started or stopped speaking to Flick (the endpointer), at `t`
    /// on the user events' clock: until `AFTER_SPEECH` after it ends, moving
    /// the pointer is not taking over (`InputArbiter::speaking`).
    pub fn speaking(&mut self, on: bool, t: f64) {
        self.arbiter.speaking(on, t);
    }

    /// Feed one user input event from the OS monitor. Esc twice stops the
    /// session for good; other user input NACKs what is in flight.
    ///
    /// Takeover follows the macOS client: it applies from the moment the
    /// brain starts on a task until it ends (planning and waiting included),
    /// while commands are in flight or the agent holds a key or button; once
    /// per task; and not in background or guide mode (the user keeps working
    /// elsewhere there) or while a confirmation waits for the user. Esc twice
    /// applies in every mode. Both let go of whatever the agent holds.
    pub fn on_user_event(&mut self, e: UserEvent) -> Result<Decision, String> {
        let interrupts = !matches!(self.cfg.mode, Mode::Background | Mode::Guide);
        let working = self.planning || !self.queue.is_empty() || !self.b.input.held().is_empty();
        let answering = self.cfg.platform.as_deref() == Some("linux")
            && self.pending_confirm.is_some()
            && matches!(
                e.kind,
                safety::UserEventKind::MouseDown
                    | safety::UserEventKind::MouseMove
                    | safety::UserEventKind::MouseMoveTo { .. }
            );
        let busy = interrupts && working && !answering && !self.taken_over && !self.stopped;
        let d = self.arbiter.observe(e, busy);
        self.apply_decision(d)
    }

    /// An explicit pause releases held input just like a user takeover.
    pub fn pause(&mut self) -> Result<(), String> {
        if !self.taken_over && !self.stopped {
            self.apply_decision(Decision::Interrupt)?;
        }
        Ok(())
    }

    fn apply_decision(&mut self, d: Decision) -> Result<Decision, String> {
        let scope = match d {
            Decision::Ignore => return Ok(d),
            Decision::Interrupt => {
                self.taken_over = true;
                NackScope::UserInput
            }
            Decision::KillAll => {
                self.stopped = true;
                NackScope::Escape
            }
        };
        self.planning = false;
        let released = self.release_input();
        self.wake = None;
        let cmd_ids: Vec<String> = self.queue.drain(..).map(|c| c.cmd_id).collect();
        let at = self.now();
        self.finished.extend(cmd_ids.iter().map(|id| CommandResult {
            cmd_id: id.clone(),
            ok: false,
            at,
            error: Some("bad_command: interrupted by the user".into()),
            observed: None,
        }));
        let nack = InputNack {
            scope,
            cmd_ids,
            released,
        };
        self.send(ev::INPUT_NACK, &nack)?;
        self.send_results()?;
        Ok(d)
    }

    /// Tell the brain which app is in front and what the agent holds, when
    /// either changed since the last report (or `state_every` is over).
    ///
    /// An app `open` just brought forward is reported by the name it was
    /// opened by: the Start menu's "Outlook (classic)" calls itself
    /// "Microsoft Outlook", and the brain compares the two.
    pub fn report_front(&mut self, front: Option<FrontApp>, pointer: Point) -> Result<(), String> {
        let mut refresh = false;
        if let (Some((name, already, at)), Some(f)) = (&self.opening, &front) {
            if *already || Some(f.binding) != self.front {
                refresh = true;
                self.opened = Some((f.binding, name.clone()));
                self.opening = None;
            } else if at.elapsed() > OPENED_FRONT_WAIT {
                self.opening = None;
            }
        }
        let front = front.map(|mut f| {
            if let Some((binding, name)) = &self.opened
                && *binding == f.binding
            {
                f.name = name.clone();
            }
            f
        });
        self.front = front.as_ref().map(|f| f.binding);
        let now = (
            privacy::frontmost_for_wire(front.as_ref(), &self.cfg.scope),
            self.b.input.held(),
            self.sound_playing,
            self.frames_held().filter(|(_, s)| *s >= HOLD_REPORTED).map(|(why, _)| why),
        );
        let due = self.state_every.is_some_and(|every| self.state_sent.elapsed() >= every);
        if !refresh && self.reported.as_ref() == Some(&now) && !due {
            return Ok(());
        }
        self.send_state(now.1.clone(), pointer, front.as_ref())?;
        self.reported = Some(now);
        if refresh {
            self.last_table = None;
            self.capture_once()?;
        }
        Ok(())
    }

    /// `client.state` with the pointer and held keys. `front` is the app in
    /// front; what of it is sent is `privacy::frontmost_for_wire`'s choice.
    pub fn send_state(&mut self, held: Vec<String>, pointer: Point, front: Option<&FrontApp>) -> Result<(), String> {
        let hold = self.hold.filter(|(_, since)| self.now() - since >= HOLD_REPORTED);
        let ax_focus = front
            .filter(|f| {
                self.hold.is_none() && self.binding().map_or(self.screen_tables, |t| t == f.binding)
            })
            .and_then(|f| self.b.ax.focus(f.binding))
            .map(|mut focus| {
                focus.after_cmd = self.last_ran.clone();
                focus
            });
        let state = ClientState {
            ax_focus,
            held,
            frontmost_app: privacy::frontmost_for_wire(front, &self.cfg.scope),
            pointer,
            drive_consent: drive_consent(self.cfg.mode),
            front_is_browser: match self.cfg.scope {
                CaptureScope::Private { .. } => self.cfg.target_browser,
                CaptureScope::FullScreen { .. } => front.and_then(|f| f.browser),
            },
            sound_playing: self.sound_playing,
            frames_held: hold.map(|(why, _)| why.to_string()),
            frames_held_since: hold.map(|(_, since)| since),
        };
        self.state_sent = Instant::now();
        self.send(ev::CLIENT_STATE, &state)
    }
}

/// Exit, an error or a panic: never leave a key or button down.
impl<T: Transport> Drop for Client<T> {
    fn drop(&mut self) {
        let _ = self.release_input();
    }
}
