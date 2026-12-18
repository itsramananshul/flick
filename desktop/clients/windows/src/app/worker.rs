//! The brain process and the voice/typing session, off the UI thread.

use super::{
    audio::Mic,
    errors,
    settings::{Provider, Settings},
    vad::{self, Vad},
    view,
};
use flick_client_core::{
    Client, ClientConfig,
    owner::Owner,
    privacy::{CaptureScope, private_display},
    protocol::{BrainEvent, Mode, Point},
    transport::WsTransport,
};
use flick_windows::{CLIENT_NAME, brain, hooks, win};
use std::{
    fs::File,
    net::{SocketAddr, TcpListener},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Stdio},
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{JobObjects::*, Threading::CREATE_NO_WINDOW},
};

pub enum Update {
    /// The brain's state label (Thinking, Working, Waiting for you).
    Label(String),
    /// Flick's words, and whether they only acknowledge a task as it
    /// starts (dropped once the task is over).
    Say(String, bool),
    /// What the brain took the request to be (the task title).
    Heard(String),
    Step(String),
    /// A risky step waits for Cancel / Do it: the summary and the seconds
    /// before it is cancelled on its own.
    Confirm(String, f32),
    Answered,
    Point(i32, i32, String),
    /// The user is speaking (the endpointer heard speech) or stopped.
    Listening(bool),
    /// Microphone level in dBFS, about 30 times a second.
    Level(f32),
    /// A step failed, as the client reports it (for the log).
    Failed(String),
    /// Something to show for a moment that does not end the session.
    Notice(String),
    /// One request finished; the session stays open for the next.
    TaskDone(Result<(), String>),
    /// The session is over: Ok when it ended or was stopped by the user.
    Ended(Result<(), String>),
}

/// A job object that kills every process in it when dropped, so a brain or
/// a status command never outlives Flick, nor does anything it started.
pub struct Job(HANDLE);

impl Job {
    pub fn new() -> Result<Self, String> {
        // SAFETY: plain object creation; the handle is closed on drop.
        unsafe {
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err("Could not create a job object.".into());
            }
            let job = Job(job);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err("Could not set up the job object.".into());
            }
            Ok(job)
        }
    }

    pub fn adopt(&self, child: &Child) -> bool {
        // SAFETY: both handles are live.
        unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle()) != 0 }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: our own handle; closing it kills the job's processes.
        unsafe { CloseHandle(self.0) };
    }
}

/// `%LOCALAPPDATA%\Flick`, for the brain's log.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Flick"))
}

/// `n` random bytes as hex, from the system RNG.
pub fn random_hex(n: usize) -> String {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut bytes = vec![0u8; n];
    // SAFETY: a valid buffer of the given length.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            n as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    assert!(status >= 0, "the system random number generator failed");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bundled brain, on a free loopback port, in a job of its own. It gets
/// a fresh owner token, so it serves this app only and only this app can
/// turn its confirmations off (Full access).
pub struct Brain {
    child: Child,
    addr: SocketAddr,
    token: String,
    _job: Job,
}

impl Drop for Brain {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Brain {
    pub fn launch(settings: &Settings) -> Result<Self, String> {
        let python = brain::bundled_python(&std::env::current_exe().map_err(|e| e.to_string())?)
            .ok_or("The bundled brain is missing. Run Flick from its install or build folder.")?;
        let socket = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let addr = socket.local_addr().map_err(|e| e.to_string())?;
        let mut cmd = brain::command(&python, addr);
        cmd.args(["--provider", &settings.spec()?, "--decider", "local"]);
        // Speech on this PC (Parakeet v3) once its model is downloaded.
        if super::speech::installed() {
            cmd.args(["--stt", super::speech::MODEL]);
        }
        cmd.current_dir(python.parent().unwrap_or(&python))
            .env_remove("OPENAI_COMPATIBLE_API_KEY")
            .env_remove("FLICK_OPENAI_COMPATIBLE_BASE_URL")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped());
        // The brain's own log, for "why did that fail" (local only).
        let log = data_dir().and_then(|d| {
            std::fs::create_dir_all(&d).ok()?;
            File::create(d.join("brain.log")).ok()
        });
        match log
            .as_ref()
            .and_then(|f| Some((f.try_clone().ok()?, f.try_clone().ok()?)))
        {
            Some((out, err)) => cmd.stdout(out).stderr(err),
            None => cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        };
        if settings.provider == Provider::Compatible {
            cmd.env("FLICK_OPENAI_COMPATIBLE_BASE_URL", &settings.endpoint)
                .env("OPENAI_COMPATIBLE_API_KEY", settings.key()?);
        }
        let token = random_hex(32);
        cmd.env("FLICK_OWNER_TOKEN", &token);
        let job = Job::new()?;
        drop(socket);
        let child = cmd.spawn().map_err(|e| format!("Cannot start the brain: {e}"))?;
        let brain = Self {
            child,
            addr,
            token,
            _job: job,
        };
        if !brain._job.adopt(&brain.child) {
            return Err("Could not manage the brain process.".into());
        }
        Ok(brain)
    }

    pub fn address(&mut self) -> Result<SocketAddr, String> {
        if self.child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("The brain stopped. Save Settings to start it again.".into());
        }
        Ok(self.addr)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn token(&self) -> &str {
        &self.token
    }
}

/// What the UI tells a running session.
pub enum Cmd {
    /// Typed text: a new request, or an interruption mid-task.
    Text(String),
    /// The talk key went down or up: while held, everything is speech; its
    /// release ends the utterance at once.
    Talk(bool),
    /// The strip's microphone while it listens: send what was said now.
    Send,
    /// The strip's microphone in a session that is open: listen again.
    Listen,
    Answer(bool),
    Stop,
}

pub struct Plan {
    pub mode: Mode,
    pub private: Option<String>,
    pub settings: Settings,
    pub addr: SocketAddr,
    /// The started brain's owner token (proved, never sent).
    pub token: String,
    /// Open the microphone for the whole session.
    pub voice: bool,
    /// Started by a click on the strip's microphone: it takes one request,
    /// and listens again only after another click or the talk key.
    pub one_request: bool,
    pub first: Option<String>,
    /// false: no whole-screen element table (`--screen-elements off`).
    pub screen_elements: bool,
}

/// A session ends on its own this long after the last task finished with
/// nothing said or typed since.
pub const IDLE_END: Duration = Duration::from_secs(20);
/// Or this long after it began with no request at all (no microphone).
pub const NOTHING_END: Duration = Duration::from_secs(30);
/// A microphone that opened and heard no speech for this long gives up.
pub const SILENCE_END: Duration = Duration::from_secs(8);
/// What the microphone still hears right after a click sent the request is
/// its tail, not the next request.
const SENT_QUIET: Duration = Duration::from_secs(1);
const LEVEL_EVERY: Duration = Duration::from_millis(33);
/// Frames as the Mac streams them: up to 4 a second, so the brain sees an
/// action's result within a quarter second. A frame that shows nothing new
/// keeps the last element table (core `read_table`).
pub const FRAME_EVERY: Duration = Duration::from_millis(250);

/// When the microphone's words count, and when its silence ends the wait.
struct Ear {
    /// Hands-free speech opens a request.
    open: bool,
    /// Only one request per click.
    once: bool,
    /// Waiting for the first word since then.
    waiting: Option<Instant>,
    /// Sent by a click: deaf until then.
    deaf: Option<Instant>,
}

impl Ear {
    fn new(mic: bool, once: bool, typed: bool, now: Instant) -> Self {
        Ear { open: mic, once, waiting: (mic && !typed).then_some(now), deaf: None }
    }

    fn hears(&self, held: bool, now: Instant) -> bool {
        held || (self.open && self.deaf.is_none_or(|t| now >= t))
    }

    /// Speech began, or a request was typed.
    fn heard(&mut self) {
        self.waiting = None;
    }

    /// The request is complete: after one taken by a click, stop listening.
    fn sent(&mut self, by_click: bool, now: Instant) {
        self.waiting = None;
        self.open &= !self.once;
        self.deaf = by_click.then(|| now + SENT_QUIET);
    }

    fn listen(&mut self, now: Instant) {
        (self.open, self.waiting, self.deaf) = (true, Some(now), None);
    }

    fn gave_up(&self, now: Instant) -> bool {
        self.waiting.is_some_and(|t| now.duration_since(t) >= SILENCE_END)
    }
}

fn audio_error(code: &str) -> bool {
    code == "audio" || code.starts_with("audio_")
}

impl Plan {
    pub fn run(self, stop: Arc<AtomicBool>, cmds: Receiver<Cmd>, tx: Sender<Update>) -> Result<(), String> {
        let send = |u: Update| {
            let _ = tx.send(u);
        };
        win::init()?;
        let monitor = win::monitor::Monitor::start()?;
        // The talk key (Space with the hotkey's modifiers) is the user
        // talking to Flick, never taking over.
        win::monitor::set_own_shortcuts(vec![hooks::Shortcut {
            modifiers: self.settings.hotkey.modifiers(),
            vk: 0x20,
        }]);
        let started = Instant::now();
        while !brain::listening(self.addr) {
            if started.elapsed() > brain::START_WAIT {
                return Err("The brain did not start.".into());
            }
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let target = self.private.as_deref().map(win::find_target).transpose()?;
        let backends = win::backends(target)?;
        let mut cfg = ClientConfig::new(CLIENT_NAME);
        cfg.mode = self.mode;
        cfg.confirmations = !self.settings.full_access;
        cfg.screen_elements = self.screen_elements;
        cfg.owner = Some(Owner {
            token: self.token.clone(),
            nonce: random_hex(24),
        });
        if let (Some(name), Some(binding)) = (self.private.clone(), target) {
            let displays = backends.capture.displays();
            let display = match displays.as_slice() {
                [only] => only.id,
                _ => private_display(binding, &displays, &backends.capture.windows())
                    .ok_or("No visible window of that app.")?,
            };
            cfg.scope = CaptureScope::Private { display, binding, name };
        }
        let url = format!("ws://{}/v1/session", self.addr);
        let timeout = Duration::from_secs(5);
        let mut c = Client::new(cfg, WsTransport::connect(&url, timeout)?, backends);
        let halt = stop.clone();
        c.set_user_monitor(Box::new(move || {
            let mut events = monitor.drain();
            if halt.load(Ordering::Acquire) {
                events.extend(hooks::hooks_lost(started.elapsed().as_secs_f64()));
            }
            events
        }));
        let points = tx.clone();
        c.set_pointer_observer(move |x, y, label| {
            let _ = points.send(Update::Point(x, y, label));
        });
        c.enable_interactive_confirmations();
        c.start(timeout)?;
        c.poll_user()?;
        if c.stopped() {
            return Ok(());
        }
        if !c.capture_once()? {
            return Err("Could not capture the screen or the chosen app.".into());
        }

        let (audio_tx, audio) = std::sync::mpsc::channel();
        let mic = if self.voice {
            match Mic::open(audio_tx) {
                Ok(m) => Some(m),
                Err(e) => {
                    send(Update::Notice(e));
                    None
                }
            }
        } else {
            None
        };
        let mut vad = Vad::default();
        let mut ear = Ear::new(mic.is_some(), self.one_request, self.first.is_some(), Instant::now());
        let mut front = win::front::FrontWatch::default();
        // Why the last step of this request failed, and what the brain said
        // about it: shown if the request ends badly, not while it recovers.
        let mut failed: Option<String> = None;
        let mut held = false;
        let mut busy = false;
        let mut quiet_since = Some(Instant::now());
        let mut asked = false;
        c.report_front(front.now(), pointer_now())?;
        if let Some(text) = self.first {
            c.send_text(&text)?;
            busy = true;
            asked = true;
        }
        let mut pending: Option<(String, Instant)> = None;
        let mut heard = false;
        let (mut last_frame, mut last_level) = (Instant::now(), Instant::now());
        loop {
            c.poll_user()?;
            if c.stopped() {
                return Ok(());
            }
            c.report_front(front.now(), pointer_now())?;
            // The user: typed text, the talk key, answers, stop.
            for cmd in cmds.try_iter() {
                match cmd {
                    // Through the monitor, as Esc twice: the brain is told
                    // and anything held is released before the loop ends.
                    Cmd::Stop => stop.store(true, Ordering::Release),
                    Cmd::Text(t) => {
                        c.send_text(&t)?;
                        (busy, asked, heard, quiet_since) = (true, true, false, None);
                        ear.heard();
                        failed = None;
                    }
                    Cmd::Talk(down) => {
                        held = down;
                        c.speaking(down, win::monitor::clock());
                        if !down && let Some(vad::Event::End) = vad.cut() {
                            c.end_audio(win_pointer())?;
                            send(Update::Listening(false));
                            (busy, asked, heard) = (true, true, false);
                            ear.sent(false, Instant::now());
                            failed = None;
                        }
                    }
                    Cmd::Send => {
                        if let Some(vad::Event::End) = vad.cut() {
                            c.speaking(false, win::monitor::clock());
                            c.end_audio(win_pointer())?;
                            send(Update::Listening(false));
                            (busy, asked, heard) = (true, true, false);
                            ear.sent(true, Instant::now());
                            failed = None;
                        } else if ear.waiting.is_some() && !busy {
                            // Nothing was said: the click closes the microphone.
                            stop.store(true, Ordering::Release);
                        }
                    }
                    Cmd::Listen => {
                        if mic.is_some() {
                            ear.listen(Instant::now());
                        }
                    }
                    Cmd::Answer(yes) => {
                        if let Some((id, _)) = pending.take() {
                            // A request the brain already replaced is just gone.
                            let _ = c.answer_confirmation(&id, yes);
                            send(Update::Answered);
                        }
                    }
                }
            }
            if let Some((id, until)) = &pending
                && Instant::now() >= *until
            {
                let _ = c.answer_confirmation(id, false);
                pending = None;
                send(Update::Answered);
            }
            // The microphone, through the endpointer.
            for chunk in audio.try_iter() {
                if last_level.elapsed() >= LEVEL_EVERY {
                    last_level = Instant::now();
                    send(Update::Level(vad::level_db(&chunk)));
                }
                if !ear.hears(held, Instant::now()) {
                    continue;
                }
                for e in vad.push(&chunk, held) {
                    match e {
                        vad::Event::Start(pre) => {
                            c.speaking(true, win::monitor::clock());
                            send(Update::Listening(true));
                            ear.heard();
                            quiet_since = None;
                            for p in pre {
                                c.send_audio(&p)?;
                            }
                        }
                        vad::Event::Speech(p) => c.send_audio(&p)?,
                        vad::Event::End => {
                            if !held {
                                c.speaking(false, win::monitor::clock());
                            }
                            c.end_audio(win_pointer())?;
                            send(Update::Listening(false));
                            (busy, asked, heard) = (true, true, false);
                            ear.sent(false, Instant::now());
                            failed = None;
                        }
                    }
                }
            }
            if ear.gave_up(Instant::now()) && !vad.speaking() {
                if !busy {
                    return Err(errors::NOTHING_HEARD.into());
                }
                send(Update::Notice(errors::NOTHING_HEARD.into()));
                ear.sent(false, Instant::now());
            }
            let event = c.pump(Duration::from_millis(15))?;
            if c.stopped() {
                return Ok(());
            }
            for r in c.results.drain(..) {
                if let Some(error) = r.error {
                    send(Update::Failed(error.clone()));
                    failed = Some(errors::plain(&error));
                }
            }
            match event {
                Some(BrainEvent::Say(s)) => send(Update::Say(s.text, s.ack)),
                Some(BrainEvent::Label(l)) => send(Update::Label(l.label)),
                Some(BrainEvent::Error(e)) if audio_error(&e.code) => {
                    send(Update::Notice(errors::from_brain(&e.message)));
                    if !busy {
                        quiet_since.get_or_insert_with(Instant::now);
                    }
                }
                // Brain errors are about one request, not the session; a
                // closed brain ends it through pump's Err.
                Some(BrainEvent::Error(e)) => {
                    let said = errors::from_brain(&e.message);
                    failed.get_or_insert_with(|| said.clone());
                    send(Update::Notice(said));
                }
                Some(BrainEvent::ConfirmRequest(r)) => {
                    let seconds = r.countdown_s.clamp(0., 59.) as f32;
                    pending = Some((r.confirm_id, Instant::now() + Duration::from_secs_f32(seconds)));
                    send(Update::Confirm(r.summary, seconds));
                }
                Some(BrainEvent::Commands(batch)) => {
                    for cmd in batch.cmds {
                        if let Some(step) = view::describe(&cmd.line) {
                            send(Update::Step(step));
                        }
                    }
                }
                Some(BrainEvent::TaskUpdated(t)) => {
                    if !heard && !t.title.trim().is_empty() {
                        heard = true;
                        send(Update::Heard(t.title.clone()));
                    }
                    let ended = match t.state.as_str() {
                        "done" | "unverified" => Some(Ok(())),
                        "stopped" | "failed" | "error" | "timeout" | "stuck" | "dismissed" => {
                            Some(Err(failed.take().unwrap_or_else(|| errors::task(&t.state).into())))
                        }
                        _ => None,
                    };
                    if let Some(result) = ended {
                        busy = false;
                        failed = None;
                        quiet_since = Some(Instant::now());
                        send(Update::TaskDone(result));
                    }
                }
                _ => {}
            }
            if !vad.speaking() && last_frame.elapsed() >= FRAME_EVERY {
                c.capture_once()?;
                last_frame = Instant::now();
            }
            if !busy
                && !vad.speaking()
                && pending.is_none()
                && let Some(q) = quiet_since
                && q.elapsed() >= if asked { IDLE_END } else { NOTHING_END }
            {
                return Ok(());
            }
        }
    }
}

fn pointer_now() -> Point {
    let (x, y) = win_pointer().unwrap_or_default();
    Point { x: x as f64, y: y as f64 }
}

fn win_pointer() -> Option<(i32, i32)> {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut p = POINT::default();
    // SAFETY: valid out pointer.
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
}

/// A session on its own thread.
pub struct Running {
    pub stop: Arc<AtomicBool>,
    pub cmds: Sender<Cmd>,
    pub rx: Receiver<Update>,
    pub join: std::thread::JoinHandle<()>,
}

impl Running {
    pub fn start(plan: Plan) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (cmds, cmd_rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let join = std::thread::spawn(move || {
            let result = plan.run(halt, cmd_rx, tx.clone());
            let _ = tx.send(Update::Ended(result));
        });
        Self { stop, cmds, rx, join }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.cmds.send(c);
    }

    /// Stop now: the session ends at its next turn (Esc twice does the same
    /// through the hooks).
    pub fn halt(&self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.cmds.send(Cmd::Stop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn a_microphone_click_takes_one_request() {
        let t = Instant::now();
        let mut ear = Ear::new(true, true, false, t);
        assert!(ear.hears(false, t));
        assert!(!ear.gave_up(t + 7 * S) && ear.gave_up(t + 8 * S), "8 s of silence");
        ear.heard();
        assert!(!ear.gave_up(t + 60 * S), "speech began");
        ear.sent(false, t + 5 * S);
        assert!(!ear.hears(false, t + 10 * S), "one request, then it stops listening");
        assert!(ear.hears(true, t + 10 * S), "the talk key still works");
        ear.listen(t + 20 * S);
        assert!(ear.hears(false, t + 20 * S) && ear.gave_up(t + 28 * S), "another click listens again");
    }

    #[test]
    fn the_hotkey_stays_open_and_a_click_cuts_the_tail() {
        let t = Instant::now();
        let mut ear = Ear::new(true, false, false, t);
        ear.heard();
        ear.sent(true, t);
        assert!(!ear.hears(false, t + S / 2), "the tail of what was said");
        assert!(ear.hears(false, t + S), "then the next request");
        assert!(!ear.gave_up(t + 60 * S), "no word about silence after a request");
        let typed = Ear::new(true, false, true, t);
        assert!(!typed.gave_up(t + 60 * S));
        assert!(!Ear::new(false, false, false, t).hears(false, t), "no microphone");
    }
}
