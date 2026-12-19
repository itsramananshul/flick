//! The app: one UI thread with the island, Flick's cursor, the tray icon and
//! Settings, the bundled brain on loopback, and at most one session.
//!
//! Ctrl+Alt+Space turns the microphone on or off (docs/talk.md): on, Flick
//! listens the whole time, also while it works; it is off at launch, unless
//! Flick was restarted for an update while it was on. A click
//! on the island opens a one-line field to type. Esc twice stops everything
//! (the session's keyboard hook).
//!
//! Flags for unattended runs: `--task TEXT` asks once at start,
//! `--mode drive|guide` (Drive, the default: Flick acts in the foreground
//! with the mouse and keyboard; Guide only points), `--private APP`, `--no-voice`,
//! `--exit-when-done`, `--capturable` (screenshots can see Flick's windows),
//! `--screen-elements off` (a whole-screen session sends no element table,
//! screenshot only, to compare),
//! `--demo SCENE` (one island state on screen, no brain), `--settings`,
//! `--setup` (first-run setup again), `--render DIR` (every still as PNG
//! files, drawn offscreen: no window opens).
//!
//! First run (no saved settings): the white setup window, then the brain.

use super::{
    capsule::{Answer, Capsule},
    comp, errors,
    gfx::Gfx,
    island::{Hit, Island},
    link::Link,
    onboard::Onboard,
    pointer::Pointer,
    prefs::{Outcome, Prefs},
    settings::Settings,
    speech::{self, Speech},
    still, style,
    tray::{self, Tray},
    updates::{self, State, Updates},
    view::{self, Mic, Phase, Sheet, View, Who},
    wnd::{self, Away, Edit, WM_APP_CLOSE, WM_APP_LAYOUT, WM_APP_TRAY_POSTED},
    worker::{Brain, Cmd, Plan, Running, Update, data_dir},
};
use flick_client_core::protocol::Mode;
use flick_windows::update::{self, Busy, Handover};
use std::{
    io::Write,
    os::windows::fs::OpenOptionsExt,
    time::{Duration, Instant},
};
use windows::{
    System::DispatcherQueueController,
    Win32::{
        System::Threading::INFINITE,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
            WindowsAndMessaging::*,
        },
    },
};

use super::bindings::{Hotkey, LAUNCH, OFF};
/// Sounds closer together than this are one, for an update that waits.
const HEARD_JUST_NOW: Duration = Duration::from_secs(10);

#[derive(Default, Clone)]
struct Args {
    demo: Option<String>,
    capturable: bool,
    task: Option<String>,
    mode: Option<Mode>,
    private: Option<String>,
    no_voice: bool,
    exit_when_done: bool,
    /// `--screen-elements off`: no whole-screen element table.
    no_screen_elements: bool,
    settings: bool,
    setup: bool,
    render: Option<String>,
    /// Quit on its own after this many seconds (unattended stills).
    quit_after: Option<f32>,
    /// A plain background colour (0xRRGGBB) behind the stills.
    backdrop: Option<u32>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--demo" => a.demo = Some(value()?),
            "--capturable" => a.capturable = true,
            "--task" => a.task = Some(value()?),
            "--mode" => {
                a.mode = Some(match Mode::parse(&value()?) {
                    Some(m @ (Mode::Drive | Mode::Guide)) => m,
                    _ => return Err("mode is drive or guide".into()),
                })
            }
            "--private" => a.private = Some(value()?),
            "--no-voice" => a.no_voice = true,
            "--exit-when-done" => a.exit_when_done = true,
            "--screen-elements" => {
                a.no_screen_elements = match value()?.as_str() {
                    "on" => false,
                    "off" => true,
                    _ => return Err("--screen-elements is on or off".into()),
                }
            }
            "--settings" => a.settings = true,
            "--setup" => a.setup = true,
            "--render" => a.render = Some(value()?),
            "--quit-after" => a.quit_after = Some(value()?.parse().map_err(|_| "--quit-after takes seconds")?),
            "--backdrop" => {
                a.backdrop = Some(
                    u32::from_str_radix(value()?.trim_start_matches('#'), 16)
                        .map_err(|_| "--backdrop takes a colour like 1E1E22")?,
                )
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

/// Local diagnostics only (`%LOCALAPPDATA%\Flick\app.log`), never sent anywhere.
pub(crate) fn log(line: &str) {
    if cfg!(test) {
        return; // the log is the user's, not a test run's
    }
    if let Some(dir) = data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("app.log"))
        {
            let _ = writeln!(
                f,
                "{:?} {line}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
            );
        }
    }
}

struct App {
    g: Gfx,
    _queue: DispatcherQueueController,
    island: Island,
    answer_block: super::answer::Block,
    pointer: Pointer,
    capsule: Capsule,
    tray: Tray,
    prefs: Option<Prefs>,
    updates: Updates,
    release_notice: super::release_notice::Notice,
    speech: Speech,
    link: Link,
    /// The model the running brain says it plans with, for Settings.
    model_used: Option<String>,
    /// The brain runs with on-device speech (`--stt parakeet:v3`).
    brain_stt: bool,
    onboard: Option<Onboard>,
    /// The hotkey registered now, if any.
    hotkey_on: [Option<(i32, Hotkey)>; 4],
    view: View,
    settings: Settings,
    brain: Option<Brain>,
    session: Option<Running>,
    /// The session was told to stop and has not ended yet: what is asked
    /// meanwhile waits for the next one.
    ending: bool,
    waiting_text: Option<String>,
    /// Start the brain again once the session that is ending has ended.
    fresh_brain: bool,
    /// The user turned the microphone on and not off again: every session
    /// listens until then.
    mic_wanted: bool,
    /// The PC is locked, or asleep (or awake again since just now): the
    /// microphone is closed until that is over, then as it was.
    locked: bool,
    asleep: bool,
    awake_at: Option<Instant>,
    /// When the words on the strip go.
    heard_until: Option<Instant>,
    mode: Mode,
    args: Args,
    /// The app in front when Flick was summoned (Drive acts on it).
    front: Option<String>,
    /// Its window: it gets the keyboard back once a request is typed, so
    /// Flick's keys never land in the strip.
    /// A typed request that waits until the sharing text is accepted.
    after_share: Option<String>,
    last_step: String,
    linger: Option<Instant>,
    level: Option<f32>,
    last_tick: Instant,
    quit_at: Option<Instant>,
    /// Flick was last used by voice or did something, for an update that
    /// waits until nobody needs it.
    used_at: Instant,
    /// The microphone hears something, on and off, since then, and last
    /// heard something then.
    noise: (Instant, Instant),
    /// Why that update waits, as the log last said it.
    waits: Option<&'static str>,
    /// It is restarting for an update: what it was doing is kept.
    restarting: bool,
    /// Just started into an update: kept until this version has proved to
    /// run, so the old one can go on the same way if it comes back.
    proven_at: Option<Instant>,
}

pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse(&args) {
        Ok(a) => a,
        Err(e) => {
            log(&format!("bad arguments: {e}"));
            return 2;
        }
    };
    match run(args) {
        Ok(()) => 0,
        Err(e) => {
            log(&format!("error: {e}"));
            1
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    // SAFETY: a process-wide setting, before any window.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Some(dir) = &args.render {
        let _queue = comp::ui_thread().map_err(|e| e.to_string())?;
        let g = Gfx::new().map_err(|e| e.to_string())?;
        for f in still::render_all(&g, std::path::Path::new(dir))? {
            log(&format!("still: {}", f.display()));
        }
        return Ok(());
    }
    // One Flick at a time: the first holds this file open, unshared.
    let _lock = match data_dir().map(|d| {
        let _ = std::fs::create_dir_all(&d);
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .share_mode(0)
            .open(d.join("app.lock"))
    }) {
        Some(Err(_)) if args.demo.is_none() => {
            log("already running");
            return Ok(());
        }
        other => other,
    };
    log(&format!("Flick {} starting", updates::running()));
    // The Start menu entry and desktop shortcut of the installed copy, made
    // or repaired off the UI thread (shortcut.rs has the rules).
    std::thread::spawn(|| match flick_windows::win::shortcut::ensure() {
        Ok(done) => log(&format!("shortcuts: {done}")),
        Err(e) => log(&format!("shortcuts: {e}")),
    });
    let queue = comp::ui_thread().map_err(|e| e.to_string())?;
    let g = Gfx::new().map_err(|e| e.to_string())?;
    wnd::register()?;
    let settings = Settings::load().unwrap_or_default();
    let real = args.demo.is_none() && args.task.is_none();
    let handover = if real { updates::handover() } else { None };
    let failed = handover.as_ref().and_then(|h| h.failed(updates::running()));
    let blocked = handover.as_ref().is_some_and(|h| h.blocked);
    if let Some(v) = failed {
        let why = if blocked { "could not replace Flick's files" } else { "did not start" };
        log(&format!("the update to {v} {why}; this is {} again", updates::running()));
    }
    if let Some(rgb) = args.backdrop {
        let m = wnd::primary();
        wnd::backdrop(m.full, rgb)?;
    }
    let mut island = Island::new(&g, args.capturable)?;
    island.side = settings.side;
    island.layout();
    if !wnd::watch_lock(island.hwnd) {
        log("Windows will not say when the PC is locked");
    }
    let pointer = Pointer::new(&g, args.capturable)?;
    let answer_block = super::answer::Block::new(&g, args.capturable)?;
    let capsule = Capsule::new(&g, args.capturable)?;
    let tray = Tray::new()?;
    let mut app = App {
        g,
        _queue: queue,
        island,
        answer_block,
        pointer,
        capsule,
        tray,
        prefs: None,
        speech: Speech::new(),
        link: Link::new(),
        model_used: None,
        brain_stt: false,
        updates: if real {
            Updates::start(settings.auto_update, failed, blocked)
        } else {
            Updates::fixed(State::NotChecked, None)
        },
        onboard: None,
        hotkey_on: [None; 4],
        view: View {
            full_access: settings.full_access,
            ..View::default()
        },
        settings,
        brain: None,
        session: None,
        ending: false,
        waiting_text: None,
        fresh_brain: false,
        mic_wanted: false,
        locked: false,
        asleep: false,
        awake_at: None,
        heard_until: None,
        mode: args.mode.unwrap_or(Mode::Drive),
        args: args.clone(),
        front: None,
        after_share: None,
        last_step: String::new(),
        linger: None,
        level: None,
        last_tick: Instant::now(),
        quit_at: args.quit_after.map(|s| Instant::now() + Duration::from_secs_f32(s)),
        used_at: Instant::now(),
        noise: (Instant::now(), Instant::now()),
        release_notice: Default::default(),
        waits: None,
        restarting: false,
        proven_at: None,
    };
    if let Some(scene) = &args.demo {
        app.demo(scene);
    } else {
        app.register_hotkey();
        let first_run = args.task.is_none() && !app.settings.onboarded;
        if first_run || args.setup {
            app.open_setup();
        } else {
            app.start_brain();
            if let Some(h) = handover {
                app.go_on(h);
            }
        }
        if let Some(task) = args.task.clone() {
            app.front = args.private.clone();
            app.submit(task);
        }
    }
    if args.settings || args.demo.as_deref() == Some("settings-mode") {
        app.open_settings();
        if args.demo.as_deref() == Some("settings-mode")
            && let Some(p) = &mut app.prefs
        {
            p.page.scroll = 420.;
        }
    }
    app.run_loop();
    app.shutdown();
    Ok(())
}

fn tag_for(label: &str, last_step: &str) -> (String, bool) {
    let verb = matches!(
        label,
        "click"
            | "double"
            | "drag"
            | "scroll"
            | "press"
            | "key"
            | "type"
            | "write"
            | "focus"
            | "open"
            | "hold"
            | "release"
    );
    let typing = last_step.starts_with("Typing");
    if typing && matches!(label, "type" | "write" | "Here") {
        let quoted = last_step
            .split('\u{201C}')
            .nth(1)
            .and_then(|s| s.split('\u{201D}').next());
        return (quoted.unwrap_or(last_step).to_string(), true);
    }
    if verb || label == "Here" {
        let s = if last_step.is_empty() { "Here" } else { last_step };
        (s.to_string(), false)
    } else {
        (label.to_string(), false)
    }
}

impl App {
    fn notice(&mut self, s: &str) {
        log(&format!("notice: {s}"));
        self.view.notice = Some(s.to_string());
        self.linger = Some(Instant::now() + Duration::from_secs_f32(style::LINGER * 2.));
    }

    fn reserve(id: i32, key: Hotkey) -> Result<(), String> {
        let mods = HOT_KEY_MODIFIERS(key.mods) | MOD_NOREPEAT;
        unsafe { RegisterHotKey(None, id, mods, key.vk) }
            .map_err(|_| format!("{} is already in use. Choose another shortcut.", key.label()))
    }

    fn register_hotkey(&mut self) {
        for (i, k) in self.settings.keys().into_iter().take(4).enumerate() {
            if self.hotkey_on[i].is_none() && k != OFF {
                let id = i as i32 + 1;
                match Self::reserve(id, k) {
                    Ok(()) => self.hotkey_on[i] = Some((id, k)),
                    Err(e) => self.notice(&e),
                }
            }
        }
        self.sync_shortcuts();
    }

    fn sync_shortcuts(&self) {
        let mut active = self.settings.clone();
        for (i, binding) in self.hotkey_on.iter().enumerate() {
            if binding.is_none() {
                let _ = active.bind(i, OFF);
            }
        }
        flick_windows::win::monitor::set_own_shortcuts(active.own_keys());
    }

    fn change_key(&mut self, i: usize, key: Hotkey) -> Result<(), String> {
        let mut next = self.settings.clone();
        let old = next.keys()[i];
        next.bind(i, key)?;
        if key == old && (i == LAUNCH || self.hotkey_on[i].is_some()) {
            return Ok(());
        }
        // Reserve before giving up the old registration, including on save failure.
        let base = 1 + i as i32;
        let id = if i != LAUNCH && self.hotkey_on[i].is_some_and(|(id, _)| id == base) {
            base + 10
        } else {
            base
        };
        if key != OFF {
            Self::reserve(id, key)?;
        }
        if i == LAUNCH {
            if key != OFF {
                unsafe {
                    let _ = UnregisterHotKey(None, id);
                }
            }
            flick_windows::win::shortcut::start_key(old.shell(), key.shell())?;
        }
        if let Err(e) = next.save() {
            if i == LAUNCH {
                flick_windows::win::shortcut::start_key(key.shell(), old.shell())?;
            } else if key != OFF {
                unsafe {
                    let _ = UnregisterHotKey(None, id);
                }
            }
            return Err(e.into());
        }
        if i != LAUNCH {
            if let Some((old_id, _)) = self.hotkey_on[i] {
                unsafe {
                    let _ = UnregisterHotKey(None, old_id);
                }
            }
            self.hotkey_on[i] = (key != OFF).then_some((id, key));
        }
        self.settings = next;
        self.sync_shortcuts();
        Ok(())
    }

    fn finish_key(&mut self, i: usize, key: Hotkey) {
        let result = self.change_key(i, key);
        if let Some(p) = &mut self.prefs {
            match result {
                Ok(()) => {
                    let _ = p.page.d.s.bind(i, key);
                    p.page.d.message = None;
                }
                Err(e) => p.page.d.message = Some(e),
            }
            p.redraw_keys();
        }
    }

    fn shortcut(&mut self, i: usize) {
        match i {
            0 => self.hotkey_down(),
            1 => self.on_island(Hit::Island, 0.),
            2 if self.view.phase == Phase::Paused => self.submit("go on".into()),
            2 if self.view.phase == Phase::Working => {
                if let Some(s) = &self.session {
                    s.send(Cmd::Pause);
                }
            }
            3 => self.stop(),
            _ => (),
        }
    }

    fn voice(&self) -> bool {
        !self.args.no_voice && self.settings.voice
    }

    fn open_setup(&mut self) {
        if let Some(o) = &self.onboard {
            wnd::activate(o.hwnd);
            return;
        }
        match Onboard::open(&self.g, &self.settings, self.args.capturable) {
            Ok(o) => self.onboard = Some(o),
            Err(e) => {
                self.notice(&e);
                self.start_brain();
            }
        }
    }

    /// New settings from Settings or setup: the hotkey, the island and the
    /// brain follow them.
    fn apply(&mut self, mut s: Settings) {
        if s.sharing_accepted < self.settings.sharing_accepted {
            // Settings was open while the sharing text was accepted.
            s.sharing_accepted = self.settings.sharing_accepted;
            s.voice_accepted = self.settings.voice_accepted.clone();
            let _ = s.save();
        }
        // What the brain runs with: only a change there restarts it.
        let brain = |x: &Settings| {
            (
                x.provider,
                x.plan_model.clone(),
                x.endpoint.clone(),
                x.model.clone(),
                x.encrypted_key.clone(),
                x.voice_accepted.clone(),
                x.fast_replies,
            )
        };
        let restart = brain(&self.settings) != brain(&s) || self.brain.is_none();
        self.updates.set_auto(s.auto_update);
        let session = |x: &Settings| (x.full_access, x.private_app, x.hotkey);
        let renew = session(&self.settings) != session(&s);
        self.settings = s;
        self.view.full_access = self.settings.full_access;
        self.register_hotkey();
        if self.island.side != self.settings.side {
            self.island.side = self.settings.side;
            self.island.layout();
        }
        if !self.settings.voice {
            self.set_mic(false);
        }
        if restart {
            self.restart_brain();
        } else if renew {
            self.renew();
        }
    }

    /// Start the brain again, after the session that uses it has ended.
    fn restart_brain(&mut self) {
        if self.session.is_some() {
            self.fresh_brain = true;
            self.stop();
        } else {
            self.start_brain();
        }
    }

    /// A setting the brain reads as a session starts has changed: the next
    /// request is in a new one.
    fn renew(&mut self) {
        if let Some(s) = &self.session {
            s.send(Cmd::Renew);
        }
    }

    fn start_brain(&mut self) {
        self.brain = None;
        self.model_used(None);
        self.brain_stt = speech::installed();
        match Brain::launch(&self.settings) {
            Ok(b) => {
                log(&format!("brain started, pid {}", b.pid()));
                self.brain = Some(b);
            }
            Err(e) => self.notice(&e),
        }
    }

    fn model_used(&mut self, model: Option<String>) {
        if let Some(p) = &mut self.prefs {
            p.model_used(model.clone());
        }
        self.model_used = model;
    }

    /// The text on what Flick sends, in a window of its own: before the
    /// first whole-screen session of someone who finished setup without it.
    fn open_share(&mut self, first: Option<String>) {
        self.after_share = first;
        if let Some(o) = &self.onboard {
            wnd::activate(o.hwnd);
            return;
        }
        log("asking to accept what Flick sends");
        match Onboard::open_share(&self.g, &self.settings, self.args.capturable) {
            Ok(o) => self.onboard = Some(o),
            Err(e) => self.notice(&e),
        }
    }

    /// The current notice covers both the audio and the transcript.
    fn voice_agreed(&self) -> bool {
        self.settings.may_use_voice(self.brain_stt)
    }

    fn away(&self) -> bool {
        self.locked || self.asleep
    }

    /// The PC was locked or unlocked, sleeps or is awake again.
    fn on_away(&mut self, a: Away) {
        let was = self.away();
        self.used_at = Instant::now();
        match a {
            Away::Locked => self.locked = true,
            Away::Unlocked => self.locked = false,
            Away::Asleep => (self.asleep, self.awake_at) = (true, None),
            // A moment later: the sound devices come back first.
            Away::Awake => self.awake_at = Some(Instant::now() + Duration::from_secs(3)),
        }
        self.away_changed(was);
    }

    /// Started by the updater: on as the Flick before this one was.
    fn go_on(&mut self, h: Handover) {
        if h.fresh(updates::unix_now()) {
            log(&format!(
                "going on after the update: microphone {}, {}",
                if h.mic { "on" } else { "off" },
                if h.guide { "guide" } else { "drive" }
            ));
            if h.guide {
                self.mode = Mode::Guide;
            }
            self.front = h.front.clone();
            if let Some(page) = h.settings {
                self.open_settings();
                if let Some(p) = &mut self.prefs {
                    p.page.go_to(page);
                }
            }
            // Never resume under an older sharing notice after an update.
            if h.mic && self.voice() && !self.voice_agreed() {
                self.notice("Microphone off. Turn it on to review what Flick sends.");
            } else if h.mic && self.voice() {
                self.mic_wanted = true;
                self.locked = wnd::locked();
                if self.away() {
                    log("microphone paused: the PC is locked or asleep");
                } else {
                    self.listen(true);
                }
            }
        }
        self.proven_at = Some(Instant::now() + Duration::from_secs(15));
    }

    /// This version runs (or the old one is back for good): nothing of the
    /// restart is used again. Only a version that failed is remembered.
    fn forget_handover(&mut self) {
        self.proven_at = None;
        match self.updates.failed() {
            Some(v) => updates::keep_handover(Some(&Handover {
                to: v.to_string(),
                blocked: self.updates.blocked(),
                ..Handover::default()
            })),
            None => updates::keep_handover(None),
        }
    }

    /// What an update has to wait for.
    fn busy(&self) -> Option<(Busy, Duration)> {
        let task = matches!(self.view.phase, Phase::Working | Phase::Waiting | Phase::Paused)
            || self.view.queue.is_some()
            || self.view.sheet.is_some()
            || self.waiting_text.is_some()
            || self.ending;
        let why = if task {
            Busy::Task("a task is running or queued")
        } else if self.onboard.is_some() {
            Busy::Task("setup is open")
        } else if !self.island.field.is_empty() || self.prefs.as_ref().is_some_and(|p| p.page.typing()) {
            Busy::Task("something is being typed")
        } else if matches!(self.speech.state(), speech::State::Downloading(_)) {
            Busy::Task("the speech model is downloading")
        } else if self.link.busy() {
            Busy::Task("a device is being paired")
        } else if self.asleep {
            Busy::Task("the PC is asleep")
        } else if self.view.hearing || self.mic_wanted && self.noise.1.elapsed() < HEARD_JUST_NOW {
            // What was just said may still be on its way to becoming a task.
            Busy::Passing("the microphone hears something")
        } else {
            return None;
        };
        Some((why, self.noise.0.elapsed()))
    }

    /// A downloaded update: start it after a click, or once nothing runs and
    /// nobody is here.
    fn update_if_free(&mut self) {
        if self.restarting {
            return;
        }
        let Some((v, clicked)) = self.updates.ready() else {
            self.waits = None;
            return;
        };
        // A task may have started while a requested download was running.
        if clicked && !self.view.can_restart_now(self.busy().is_some()) {
            return;
        }
        let why = if clicked {
            None
        } else {
            update::waits_for(self.busy(), self.used_at.elapsed().min(wnd::input_idle()))
        };
        if let Some(why) = why {
            if self.waits != Some(why) {
                log(&format!("update: {v} is ready and waits: {why}"));
                self.waits = Some(why);
            }
            return;
        }
        log(&format!("update: {}", if clicked { "the user clicked" } else { "nothing runs and nobody is here" }));
        updates::keep_handover(Some(&Handover {
            to: v.to_string(),
            at: updates::unix_now(),
            mic: self.mic_wanted,
            guide: self.mode == Mode::Guide,
            front: self.front.clone(),
            settings: self.prefs.as_ref().map(|p| p.page.page),
            blocked: false,
        }));
        self.restarting = self.updates.restart(v);
        if self.restarting {
            // SAFETY: ends this thread's loop.
            unsafe { PostQuitMessage(0) };
        } else {
            self.forget_handover();
        }
    }

    /// The microphone closes while the PC is locked or asleep, and what was
    /// half heard is forgotten. After it, it is as the user left it.
    fn away_changed(&mut self, was: bool) {
        if was == self.away() || !self.mic_wanted {
            return;
        }
        log(if was { "microphone on again" } else { "microphone paused: the PC is locked or asleep" });
        // Unlocking while the sharing notice is open must not start capture.
        if !was || self.voice_agreed() {
            self.listen(was);
        }
    }

    /// The one microphone control: always listening, or off.
    fn set_mic(&mut self, on: bool) {
        if on == self.mic_wanted {
            return;
        }
        log(&format!("microphone {}", if on { "on" } else { "off" }));
        if on && !self.voice() {
            self.notice("The microphone is off. Turn on Talk to Flick in Settings > Voice.");
            return;
        }
        self.mic_wanted = on;
        // Whoever turns it on is here.
        (self.locked, self.asleep, self.awake_at) = (false, false, None);
        if on && !self.voice_agreed() {
            self.open_share(None);
            return;
        }
        self.listen(on);
    }

    /// Open or close the microphone, in this session or a new one.
    fn listen(&mut self, on: bool) {
        self.view.mic = if on { Mic::Opening } else { Mic::Off };
        self.view.heard = None;
        self.view.hearing = false;
        if self.ending {
            return; // the next session starts as it is wanted then
        }
        match &self.session {
            Some(s) => s.send(Cmd::Mic(on)),
            None if on => {
                if self.start_session(None) {
                    self.view.notice = None;
                } else if self.onboard.is_none() {
                    self.mic_off(); // a notice says why
                }
            }
            None => {}
        }
    }

    fn mic_off(&mut self) {
        self.mic_wanted = false;
        self.view.mic = Mic::Off;
        self.view.hearing = false;
        self.view.heard = None;
    }

    fn start_session(&mut self, first: Option<String>) -> bool {
        let voice = self.mic_wanted && !self.away() && self.voice_agreed();
        let Some(brain) = self.brain.as_mut() else {
            self.notice("The brain is not running. Open Settings and save to start it.");
            return false;
        };
        let addr = match brain.address() {
            Ok(a) => a,
            Err(e) => {
                self.notice(&e);
                return false;
            }
        };
        let private = match (&self.args.private, self.settings.private_app) {
            (Some(name), _) => Some(name.clone()),
            (None, false) => None,
            (None, true) => {
                let Some(name) = self.front.clone() else {
                    self.notice("Private mode needs an app. Click its window first, then ask.");
                    return false;
                };
                Some(name)
            }
        };
        if private.is_none() && !self.settings.may_share_screen() {
            self.open_share(first);
            return false;
        }
        let plan = Plan {
            mode: self.mode,
            private,
            settings: self.settings.clone(),
            addr,
            token: brain.token().to_string(),
            voice,
            first,
            screen_elements: !self.args.no_screen_elements,
        };
        log(&format!(
            "session: mode {:?}, private {:?}, voice {voice}, full access {}",
            plan.mode, plan.private, plan.settings.full_access
        ));
        if voice {
            self.view.mic = Mic::Opening;
        }
        self.session = Some(Running::start(plan));
        true
    }

    /// A typed (or `--task`) request: a new session, or an interruption.
    fn submit(&mut self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        log(&format!("ask: {text}"));
        self.view.asking = false;
        self.island.focused = false;
        self.island.field.set("");
        self.linger = None;
        self.give_back();
        self.view.begin_task(Some(&text));
        match &self.session {
            Some(_) if self.ending => self.waiting_text = Some(text),
            Some(s) => s.send(Cmd::Text(text)),
            None => self.ask_in_new_session(text),
        }
    }

    fn ask_in_new_session(&mut self, text: String) {
        if !self.start_session(Some(text)) {
            self.view.phase = Phase::Stopped;
            self.linger.get_or_insert(Instant::now());
        }
    }

    /// Stop everything, as Esc twice does. The microphone, if it is on, is
    /// on again in the session after this one.
    fn stop(&mut self) {
        if let Some(s) = &self.session {
            log("stop");
            s.halt();
            self.ending = true;
        }
    }

    fn open_settings(&mut self) {
        if let Some(p) = &self.prefs {
            wnd::activate(p.hwnd);
            return;
        }
        match Prefs::open(
            &self.g,
            &self.settings,
            &self.updates,
            &self.speech,
            &self.link,
            self.args.capturable,
        ) {
            Ok(mut p) => {
                p.model_used(self.model_used.clone());
                // Stills: above the plain backdrop, so nothing else shows.
                if self.args.demo.is_some() {
                    wnd::place(p.hwnd, wnd::window_rect(p.hwnd), true);
                }
                self.prefs = Some(p);
            }
            Err(e) => self.notice(&e),
        }
    }

    fn set_full_access(&mut self, on: bool) {
        self.settings.full_access = on;
        self.view.full_access = on;
        let _ = self.settings.save();
        log(&format!("full access {on}"));
        self.renew();
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        log(&format!("mode {mode:?}"));
        self.renew();
    }

    /// The app that was in front before the strip took the keyboard, unless
    /// the user has clicked somewhere else since.
    fn remember_front(&mut self) {
        // SAFETY: a plain query.
        let h = unsafe { GetForegroundWindow() };
        if flick_windows::win::probe::pid_of(h) != std::process::id() {
            self.front = wnd::front_app();
            flick_windows::win::front::remember(h.0 as isize);
        }
    }

    fn give_back(&mut self) {
        // SAFETY: plain queries; a stale handle only fails.
        if unsafe { GetForegroundWindow() } == self.island.hwnd {
            flick_windows::win::front::restore();
        }
    }

    /// A click on the strip's microphone, or Ctrl+D while typing.
    fn mic_click(&mut self) {
        let on = !self.mic_wanted;
        self.view.asking = false;
        self.island.focused = false;
        self.give_back();
        self.set_mic(on);
    }

    fn hotkey_down(&mut self) {
        self.remember_front();
        self.mic_click();
    }

    fn on_update(&mut self, u: Update) {
        match &u {
            Update::Say(..) | Update::Started(_) | Update::TaskDone(_) | Update::Ended(_) => self.used_at = Instant::now(),
            Update::Hearing(on) => {
                let now = Instant::now();
                if *on && now - self.noise.1 >= HEARD_JUST_NOW {
                    self.noise.0 = now;
                }
                self.noise.1 = now;
            }
            _ => {}
        }
        match u {
            Update::Label(l) => self.view.label(&l),
            Update::Model(m) => {
                if self.model_used.as_ref() != Some(&m) {
                    log(&format!("model in use: {m}"));
                }
                self.model_used(Some(m));
            }
            Update::Say(s, ack) => {
                log(&format!("say: {s}{}", if ack { " (ack)" } else { "" }));
                if ack {
                    self.view.ack(&s);
                } else if self.view.answer(&s) {
                    self.heard_until = Some(Instant::now() + Duration::from_secs_f32(self.view.reading_time(view::ANSWER_STAY)));
                } else {
                    self.view.say(Who::Flick, &s);
                }
                self.pointer.note(&s);
            }
            Update::Started(title) => {
                log(&format!("task: {title}"));
                self.linger = None;
                self.view.begin_task(Some(&title));
            }
            Update::Queue(line) => {
                log(&format!("queue: {}", line.as_deref().unwrap_or("empty")));
                self.view.queue = line;
            }
            Update::Words(text, decision, hint) => {
                if let Some(d) = decision {
                    let hint = hint.as_ref().map_or(String::new(), |h| format!(", hint: {h}"));
                    log(&format!("heard: {text} ({d:?}{hint})"));
                }
                if let Some(stay) = self.view.words(&text, decision, hint.as_deref()) {
                    self.heard_until = Some(Instant::now() + Duration::from_secs_f32(stay));
                }
            }
            Update::Step(s) => {
                log(&format!("step: {s}"));
                if !matches!(self.view.phase, Phase::Working | Phase::Waiting) {
                    self.view.phase = Phase::Working;
                }
                // The point came first with a stand-in tag: show what it types.
                if s.starts_with("Typing") && self.pointer.busy() {
                    let (tag, typing) = tag_for("type", &s);
                    self.pointer.retag(&tag, typing);
                }
                self.last_step = s.clone();
                self.view.step(s);
            }
            Update::Confirm(summary, seconds) => {
                log(&format!("confirm: {summary}"));
                let at = self.pointer.at().unwrap_or_else(|| self.below_island());
                self.pointer.clear_tag();
                self.capsule.show(&self.g, &summary, at, seconds);
                self.view.sheet = Some(Sheet::Confirm { summary, seconds });
                self.view.phase = Phase::Waiting;
            }
            Update::Answered => {
                self.capsule.hide();
                self.view.sheet = None;
                if self.view.phase == Phase::Waiting {
                    self.view.phase = Phase::Working;
                }
            }
            Update::Point(x, y, label) => {
                let (tag, typing) = tag_for(&label, &self.last_step);
                log(&format!("point: {x},{y} {label:?} -> {tag:?}"));
                self.pointer.go(&self.g, self.island.home(), x, y, &tag, typing);
            }
            Update::Mic(on) => {
                log(&format!("microphone {}", if on { "open" } else { "closed" }));
                if !on {
                    self.mic_off();
                } else if self.mic_wanted && !self.away() {
                    self.view.mic = Mic::On;
                } else if let Some(s) = &self.session {
                    s.send(Cmd::Mic(false)); // turned off meanwhile
                }
            }
            Update::Hearing(on) => {
                log(if on { "hearing: start" } else { "hearing: end" });
                self.view.hear(on);
                self.heard_until = Some(Instant::now() + Duration::from_secs_f32(view::WORDS_WAIT));
            }
            Update::Level(db) => self.level = Some(((db + 55.) / 45.).clamp(0., 1.)),
            Update::Failed(e) => log(&format!("step failed: {e}")),
            Update::Notice(n) => self.notice(&n),
            Update::TaskDone(r) => {
                log(&format!("task done: {r:?}"));
                let stay = if r.is_ok() { style::LINGER } else { style::LINGER_ERROR };
                self.view.finish(r);
                let stay = self.view.reading_time(stay);
                self.capsule.hide();
                self.pointer.go_home(self.island.home());
                self.linger = Some(Instant::now() + Duration::from_secs_f32(stay));
            }
            Update::Ended(r) => {
                log(&format!("session ended: {r:?}"));
                self.session = None;
                self.ending = false;
                self.view.hearing = false;
                self.view.queue = None;
                match r {
                    Err(e) => {
                        self.mic_off();
                        let said = errors::ended(&e);
                        self.view.finish(Err(said.clone()));
                        self.notice(&said);
                    }
                    Ok(()) => {
                        if matches!(self.view.phase, Phase::Working | Phase::Waiting | Phase::Paused) {
                            self.view.finish(Err("Stopped".into()));
                        }
                        self.linger
                            .get_or_insert(Instant::now() + Duration::from_secs_f32(style::LINGER));
                    }
                }
                self.view.sheet = None;
                self.capsule.hide();
                self.pointer.go_home(self.island.home());
                if self.args.exit_when_done {
                    self.quit_at = Some(Instant::now() + Duration::from_secs(2));
                    return;
                }
                if std::mem::take(&mut self.fresh_brain) {
                    self.start_brain();
                }
                if let Some(text) = self.waiting_text.take() {
                    self.view.begin_task(Some(&text));
                    self.ask_in_new_session(text);
                } else if self.mic_wanted && !self.away() && !self.start_session(None) {
                    self.mic_off();
                }
            }
        }
    }

    /// Where the capsule goes when Flick's cursor is not out: under the island.
    fn below_island(&self) -> (i32, i32) {
        let (x, y) = self.island.home();
        (x, y + 40)
    }

    fn answer(&mut self, yes: bool) {
        if matches!(self.view.sheet, Some(Sheet::Confirm { .. })) {
            log(&format!("answer: {}", if yes { "do it" } else { "cancel" }));
            self.view.sheet = None;
            self.capsule.hide();
            if let Some(s) = &self.session {
                s.send(Cmd::Answer(yes));
            }
        }
    }

    fn on_island(&mut self, hit: Hit, x: f32) {
        match hit {
            Hit::Island | Hit::Field => {
                if !self.island.focused {
                    self.remember_front();
                }
                self.view.asking = true;
                self.island.focused = true;
                wnd::activate(self.island.hwnd);
                if hit == Hit::Field {
                    self.island.click_field(&self.g, x);
                }
            }
            Hit::UpdateNow | Hit::Later => {
                self.give_back();
                if self.view.release.is_some() && self.busy().is_none() {
                    if hit == Hit::Later {
                        self.release_notice.later(updates::local_day());
                    } else {
                        self.release_notice.reopen();
                        self.updates.install();
                    }
                }
            }
            Hit::Access => self.set_full_access(!self.settings.full_access),
            Hit::Stop => self.stop(),
            Hit::Gear => self.open_settings(),
            Hit::Mic => self.mic_click(),
            Hit::Cancel | Hit::DoIt => {
                if matches!(self.view.sheet, Some(Sheet::Confirm { .. })) {
                    self.answer(hit == Hit::DoIt);
                }
            }
        }
    }

    fn on_tray(&mut self, event: u32) {
        if event == WM_CONTEXTMENU || event == WM_RBUTTONUP || event == 0x400 /* NIN_SELECT */ || event == WM_LBUTTONUP
        {
            let choice = self
                .tray
                .menu(self.mode, self.settings.full_access, self.mic_wanted, &self.settings);
            match choice {
                tray::ASK => self.on_island(Hit::Island, 0.),
                tray::PAUSE => self.shortcut(2),
                tray::STOP => self.stop(),
                tray::MIC => self.mic_click(),
                tray::GUIDE => self.set_mode(Mode::Guide),
                tray::DRIVE => self.set_mode(Mode::Drive),
                tray::FULL_ACCESS => self.set_full_access(!self.settings.full_access),
                tray::SETTINGS => self.open_settings(),
                tray::QUIT => unsafe { PostQuitMessage(0) },
                _ => {}
            }
        }
    }

    /// Returns false when the message should still be dispatched.
    fn on_message(&mut self, msg: &MSG) -> bool {
        match msg.message {
            WM_HOTKEY => {
                if let Some(i) = self
                    .hotkey_on
                    .iter()
                    .position(|h| h.is_some_and(|(id, _)| id == msg.wParam.0 as i32))
                {
                    if let Some(row) = self
                        .prefs
                        .as_mut()
                        .filter(|p| unsafe { GetForegroundWindow() } == p.hwnd)
                        .and_then(|p| p.page.recording.take())
                    {
                        self.finish_key(row, self.settings.keys()[i]);
                    } else {
                        self.shortcut(i);
                    }
                }
                return true;
            }
            WM_APP_TRAY_POSTED if msg.hwnd == self.tray.hwnd() => {
                self.on_tray(tray::Tray::event(msg.lParam));
                return true;
            }
            wnd::WM_APP_AWAY if msg.hwnd == self.island.hwnd => {
                if let Some(a) = Away::of(msg.wParam) {
                    self.on_away(a);
                }
                return true;
            }
            WM_APP_LAYOUT => {
                self.island.layout();
                self.pointer.layout();
                if let Some(p) = &mut self.prefs {
                    p.layout();
                }
                if let Some(o) = &mut self.onboard {
                    o.layout();
                }
                return true;
            }
            _ => {}
        }
        if let Some(p) = &mut self.prefs
            && p.owns(msg.hwnd)
            && (msg.hwnd == p.hwnd || msg.message != WM_LBUTTONDOWN || p.is_field(msg.hwnd))
            && matches!(
                msg.message,
                WM_LBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | wnd::WM_APP_BIND
                    | wnd::WM_APP_LINK
                    | WM_KEYDOWN
                    | WM_SYSKEYDOWN
                    | WM_CHAR
                    | WM_APP_CLOSE
                    | WM_APP_LAYOUT
            )
        {
            let outcome = p.handle(&self.g, msg);
            if let Some((i, key)) = p.page.pending.take() {
                self.finish_key(i, key);
            }
            match outcome {
                Outcome::Saved(s) => self.apply(s),
                Outcome::Closed => self.prefs = None,
                Outcome::Nothing => {}
            }
            return true;
        }
        if let Some(o) = &mut self.onboard
            && msg.hwnd == o.hwnd
            && matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_KEYDOWN | WM_CHAR | WM_APP_CLOSE | WM_APP_LAYOUT
            )
        {
            match o.handle(&self.g, msg) {
                Outcome::Saved(s) => {
                    if o.steps.share_only {
                        log(&format!("sharing accepted, one app only: {}", s.private_app));
                        // Only the answer: the rest may have changed meanwhile.
                        self.onboard = None;
                        let now = Settings {
                            sharing_accepted: s.sharing_accepted,
                            voice_accepted: s.voice_accepted,
                            private_app: s.private_app,
                            ..self.settings.clone()
                        };
                        if let Err(e) = now.save() {
                            self.notice(e);
                        }
                        self.apply(now);
                    } else {
                        log("setup finished");
                        self.onboard = None;
                        self.apply(s);
                    }
                    if let Some(text) = self.after_share.take() {
                        self.submit(text);
                    } else if self.mic_wanted && self.voice_agreed() && !self.away() {
                        self.listen(true);
                    }
                }
                Outcome::Closed if self.settings.onboarded => {
                    // The sharing text was closed, not accepted: asked again
                    // before the next session.
                    self.onboard = None;
                    self.after_share = None;
                    self.mic_off();
                    if self.brain.is_none() {
                        self.start_brain();
                    }
                }
                Outcome::Closed => {
                    // Not finished: it comes back next launch; the brain
                    // starts with what is saved so far.
                    self.onboard = None;
                    self.start_brain();
                }
                Outcome::Nothing => {}
            }
            return true;
        }
        if self.answer_block.handle(msg, &mut self.view) { return true; }
        if let Some(answer) = self.capsule.hit(msg) {
            self.answer(answer == Answer::DoIt);
            return true;
        }
        if msg.hwnd == self.island.hwnd {
            match msg.message {
                WM_LBUTTONDOWN => {
                    if let Some((hit, x)) = self.island.hit(msg) {
                        if hit == Hit::Island && self.view.release.as_ref().is_some_and(|r| r.2) {
                            self.release_notice.reopen();
                        } else {
                            self.on_island(hit, x);
                        }
                    }
                    return true;
                }
                WM_RBUTTONUP => {
                    self.on_tray(WM_CONTEXTMENU);
                    return true;
                }
                WM_KEYDOWN | WM_CHAR if self.island.focused => {
                    self.island.typed();
                    // Ctrl+D: the microphone.
                    if msg.message == WM_KEYDOWN && msg.wParam.0 == b'D' as usize && wnd::ctrl_down() {
                        self.mic_click();
                        return true;
                    }
                    match wnd::edit(&mut self.island.field, msg) {
                        Edit::Submit => {
                            let text = self.island.field.text().to_string();
                            self.submit(text);
                        }
                        Edit::Cancel => {
                            self.give_back();
                            self.view.asking = false;
                            self.island.focused = false;
                        }
                        _ => {}
                    }
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// One frame. Returns whether anything is moving.
    fn tick(&mut self) -> bool {
        if let Some(p) = &mut self.prefs
            && p.page.recording.is_some()
            && unsafe { GetForegroundWindow() } != p.hwnd
        {
            p.page.recording = None;
            p.redraw_keys();
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        let updates: Vec<Update> = self
            .session
            .as_ref()
            .map(|s| s.rx.try_iter().collect())
            .unwrap_or_default();
        for u in updates {
            self.on_update(u);
        }
        if self.awake_at.is_some_and(|t| now >= t) {
            let was = self.away();
            (self.asleep, self.awake_at) = (false, None);
            self.updates.woke();
            self.away_changed(was);
        }
        // Typing ends when the island loses the keyboard and holds nothing.
        // SAFETY: plain query.
        if self.island.focused && unsafe { GetForegroundWindow() } != self.island.hwnd {
            self.island.focused = false;
            if self.island.field.is_empty() {
                self.view.asking = false;
            }
        }
        self.island.poll_through();
        let reading = self.view.reading().is_some();
        let hover = reading && self.answer_block.hover();
        self.view.answer_hover = hover;
        if reading {
            // Read only dismissal keys. Never consume the other app's click or Esc.
            let down = |vk| unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) < 0 };
            if down(27) || (!hover && (down(1) || down(2) || down(4))) {
                self.view.dismiss_answer();
            }
        }
        if let Some(t) = self.linger
            && !hover
            && now >= t
            && !matches!(self.view.phase, Phase::Working | Phase::Waiting)
            && self.view.sheet.is_none()
        {
            self.linger = None;
            self.view.rest();
        }
        if !hover && !self.view.hearing && self.heard_until.is_some_and(|t| now >= t) {
            self.heard_until = None;
            self.view.heard = None;
        }
        // The speech model just finished downloading: the brain starts again
        // with it, between tasks.
        if !self.brain_stt
            && self.brain.is_some()
            && !self.fresh_brain
            && !matches!(self.view.phase, Phase::Working | Phase::Waiting | Phase::Paused)
            && self.speech.state() == speech::State::Ready
        {
            log("speech model ready; restarting the brain with it");
            self.restart_brain();
        }
        if self.proven_at.is_some_and(|t| now >= t) {
            self.forget_handover();
        }
        self.update_if_free();
        if self.quit_at.is_some_and(|t| now >= t) && !self.pointer.busy() {
            // SAFETY: ends this thread's loop.
            unsafe { PostQuitMessage(0) };
        }
        let offer = self.updates.offer();
        self.view.release = if offer.is_some() {
            let idle = self.view.phase == Phase::Ready && !self.view.asking && !self.view.listening()
                && self.view.notice.is_none() && !self.away() && self.busy().is_none()
                && !self.pointer.busy() && self.prefs.is_none();
            self.release_notice.display(offer, idle, self.island.hovered(), updates::local_day(), now)
        } else { None };
        let level = self.level.take();
        self.pointer.speed = self.settings.cursor_speed.factor();
        let mut moving = self.pointer.frame(&self.g);
        self.view.cursor_out = self.pointer.busy();
        let mut strip;
        let state = if self.view.reading().is_some() {
            strip = self.view.clone();
            strip.heard = None;
            if strip.phase == Phase::Done { strip.rest(); }
            &strip
        } else { &self.view };
        moving |= self.island.frame(&self.g, state, dt, level);
        moving |= self.answer_block.frame(&self.g, &self.view, self.island.bottom(), dt);
        moving |= self.capsule.frame(&self.g);
        if let Some(p) = &mut self.prefs {
            moving |= p.frame(&self.g);
        }
        if let Some(o) = &mut self.onboard {
            o.frame(&self.g);
        }
        moving || self.session.is_some() || self.view.asking
    }

    fn run_loop(&mut self) {
        let mut msg = MSG::default();
        loop {
            // SAFETY: the standard message loop of this thread.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    // Before on_message, which keeps the key downs of Flick's
                    // fields: the characters they type come from this call.
                    let _ = TranslateMessage(&msg);
                    if !self.on_message(&msg) {
                        DispatchMessageW(&msg);
                    }
                }
                let moving = self.tick();
                let wait = if moving { 8 } else { 33 };
                let _ = MsgWaitForMultipleObjects(None, false, if wait == 0 { INFINITE } else { wait }, QS_ALLINPUT);
            }
        }
    }

    fn shutdown(&mut self) {
        // The user quit: the next Flick starts as it always does.
        if self.proven_at.is_some() && !self.restarting {
            self.forget_handover();
        }
        if let Some(s) = self.session.take() {
            s.halt();
            // A session mid-connect may take its timeout; don't wait for it.
            let _ = s.join.is_finished();
        }
        self.prefs = None;
        self.onboard = None;
        // Dropping the brain kills it and everything it started.
        if let Some(b) = self.brain.take() {
            log(&format!("brain stopped, pid {}", b.pid()));
        }
    }

    /// A still of one island state, with no brain (for screenshots).
    fn demo(&mut self, scene: &str) {
        let v = &mut self.view;
        match scene {
            "idle" => {}
            "ask" => {
                v.asking = true;
                self.island.field.set("Show me where the File menu is");
            }
            "ask-full" => {
                v.asking = true;
                v.full_access = true;
                self.island.field.set("Clean up my downloads folder");
            }
            "listen" => {
                v.mic = Mic::On;
                v.hear(true);
                v.words("open notepad and type hello", None, None);
            }
            "work" => {
                v.begin_task(Some("open notepad and type hello"));
                v.step("Typing \u{201C}hello from flick\u{201D}".into());
            }
            "work-full" => {
                v.full_access = true;
                v.begin_task(Some("tidy my desktop"));
                v.step("Opening \u{201C}File Explorer\u{201D}".into());
            }
            "confirm" => {
                v.begin_task(Some("send the draft to Sam"));
                v.sheet = Some(Sheet::Confirm {
                    summary: "Send the email to Sam Lee?".into(),
                    seconds: 6.,
                });
                v.phase = Phase::Waiting;
                let m = wnd::primary();
                let at = ((m.work.left + m.work.right) / 2, (m.work.top + m.work.bottom) / 2);
                self.pointer.go(&self.g, self.island.home(), at.0, at.1, "", false);
                self.capsule.show(&self.g, "Send the email to Sam Lee?", at, 6.);
            }
            "done" => {
                v.begin_task(Some("show me where the File menu is"));
                v.say(Who::Flick, "The File menu is at the top left of Notepad.");
                v.finish(Ok(()));
            }
            "pointer" => {
                let m = wnd::primary();
                let (x, y) = ((m.work.left + m.work.right) / 2, (m.work.top + m.work.bottom) / 2);
                v.begin_task(Some("show me where the File menu is"));
                v.step("Pointing to File menu".into());
                self.pointer.go(&self.g, self.island.home(), x, y, "File menu", false);
            }
            _ => {}
        }
        if scene == "listen" {
            self.island.demo_wave();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_parse_and_unknown_ones_are_refused() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let a = parse(&s(&[
            "--task",
            "type hi",
            "--mode",
            "drive",
            "--private",
            "notepad",
            "--no-voice",
        ]))
        .unwrap();
        assert_eq!(a.task.as_deref(), Some("type hi"));
        assert_eq!(a.mode, Some(Mode::Drive));
        assert_eq!(parse(&s(&["--mode", "guide"])).unwrap().mode, Some(Mode::Guide));
        // There is no background mode: Flick acts in the foreground.
        assert!(parse(&s(&["--mode", "background"])).is_err());
        assert!(parse(&s(&["--mode", "dry-run"])).is_err());
        assert_eq!(a.private.as_deref(), Some("notepad"));
        assert!(a.no_voice);
        assert!(!a.no_screen_elements);
        assert!(parse(&s(&["--screen-elements", "off"])).unwrap().no_screen_elements);
        assert!(!parse(&s(&["--screen-elements", "on"])).unwrap().no_screen_elements);
        assert!(parse(&s(&["--screen-elements", "maybe"])).is_err());
        assert!(parse(&s(&["--nope"])).is_err());
        assert!(parse(&s(&["--task"])).is_err());
    }

    #[test]
    fn the_cursor_tag_names_the_target_or_the_typing() {
        assert_eq!(
            tag_for("File menu", "Pointing to File menu"),
            ("File menu".into(), false)
        );
        assert_eq!(
            tag_for("type", "Typing \u{201C}hello from flick\u{201D}"),
            ("hello from flick".into(), true)
        );
        assert_eq!(tag_for("click", "Clicking"), ("Clicking".into(), false));
        assert_eq!(tag_for("Here", ""), ("Here".into(), false));
    }
}
