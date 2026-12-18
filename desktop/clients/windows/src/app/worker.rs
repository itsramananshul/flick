//! The brain process and the voice/typing session, off the UI thread.

use super::{
    audio::Mic,
    errors,
    settings::{Provider, Settings},
    vad::{self, Vad},
    view::{self, Decision},
};
use flick_client_core::{
    Client, ClientConfig,
    owner::Owner,
    privacy::{CaptureScope, private_display},
    protocol::{BrainEvent, Mode, Point, brain::Speaker},
    session::HOLD_REPORTED,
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
    /// The model that plans, as the brain says it (for Settings).
    Model(String),
    /// Flick's words, and whether they only acknowledge a task as it
    /// starts (dropped once the task is over).
    Say(String, bool),
    /// The user's words: as they are said (None), or with what the brain
    /// made of them, and its hint for the user (docs/talk.md).
    Words(String, Option<Decision>, Option<String>),
    /// A task started: its title, as the brain took the request.
    Started(String),
    /// What waits for the running task ("Next: open Notes"), or nothing.
    Queue(Option<String>),
    Step(String),
    /// A risky step waits for Cancel / Do it: the summary and the seconds
    /// before it is cancelled on its own.
    Confirm(String, f32),
    Answered,
    Point(i32, i32, String),
    /// The microphone is open, or could not be opened or kept open.
    Mic(bool),
    /// An utterance began (the endpointer heard speech) or ended.
    Hearing(bool),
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
        // Always said: the brain's own choice would be a service.
        cmd.args(["--stt", super::speech::spec(super::speech::installed(), &settings.voice_accepted)]);
        // The plan's faster tier is the brain's own default.
        if settings.provider == Provider::ChatGpt && !settings.fast_replies {
            cmd.args(["--codex-fast-tier", "off"]);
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
    /// The microphone on, always listening, or off.
    Mic(bool),
    /// A setting the brain reads only as a session starts has changed: end
    /// this one once nothing runs.
    Renew,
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
    /// The microphone is on from the start.
    pub voice: bool,
    pub first: Option<String>,
    /// false: no whole-screen element table (`--screen-elements off`).
    pub screen_elements: bool,
}

/// With the microphone off, a session ends on its own this long after the
/// last task finished with nothing typed since.
pub const IDLE_END: Duration = Duration::from_secs(20);
/// Or this long after it began with no request at all.
pub const NOTHING_END: Duration = Duration::from_secs(30);
/// The words of an utterance come at the latest this long after it ended (a
/// noise has none), and frames go on until then.
const WORDS_WAIT: Duration = Duration::from_secs(8);
/// A microphone sends silence too: nothing at all for this long and it is
/// gone (unplugged, the PC slept).
const MIC_LOST: Duration = Duration::from_secs(3);
const LEVEL_EVERY: Duration = Duration::from_millis(33);
/// Frames as the Mac streams them: up to 4 a second, so the brain sees an
/// action's result within a quarter second. A frame that shows nothing new
/// keeps the last element table (core `read_table`).
pub const FRAME_EVERY: Duration = Duration::from_millis(250);

/// Only the microphone is on and no picture was wanted for this long: the
/// capture closes, and Windows' border around the screen goes.
const CAPTURE_REST: Duration = Duration::from_secs(4);

/// While the microphone is on the brain hears this often whether the PC
/// plays sound (docs/talk.md: at least twice a second).
const STATE_EVERY: Duration = Duration::from_millis(400);

/// A picture held back for a password field is tried again this soon.
const HELD_EVERY: Duration = Duration::from_millis(60);

/// What the strip says while pictures are held back (the Mac's words).
fn paused_text(why: &str) -> &'static str {
    if why == win::secure::NO_BOUNDS {
        "Screen paused: a password field is focused."
    } else if why == win::secure::ADMINISTRATOR {
        "Windows asks for your permission. Answer it, then Flick goes on."
    } else {
        "Flick can't check the focused field for a password. Click into the app to continue."
    }
}

/// How often the screen is sent. With only the microphone on (or just turned
/// off), nothing is: the first frame goes as the user starts to speak, for what they ask for.
fn frame_every(busy: bool, speaking: bool, words_due: bool, listened: bool) -> Option<Duration> {
    match (speaking, busy) {
        // Reading the screen must not hold up the microphone.
        (true, true) => Some(2 * FRAME_EVERY),
        (true, false) => Some(4 * FRAME_EVERY),
        (false, _) => (busy || words_due || !listened).then_some(FRAME_EVERY),
    }
}

/// The session's tasks as `task.updated` tells them: the one that runs, and
/// those that wait for it ("after that ...").
#[derive(Default)]
struct Jobs {
    current: Option<serde_json::Value>,
    /// With their titles, the one that runs next first.
    queued: Vec<(serde_json::Value, String)>,
}

impl Jobs {
    /// Whether this update starts a task, and whether it ends the one shown.
    fn update(&mut self, id: &serde_json::Value, state: &str, title: &str) -> (bool, bool) {
        let place = self.queued.iter().position(|(q, _)| q == id);
        let waited = place.is_some();
        if state != "queued" {
            self.queued.retain(|(q, _)| q != id);
        }
        let current = self.current.as_ref() == Some(id);
        match state {
            "active" => {
                self.current = Some(id.clone());
                (!current, false)
            }
            "queued" => {
                match place {
                    Some(i) => self.queued[i].1 = title.to_string(),
                    None => self.queued.push((id.clone(), title.to_string())),
                }
                (false, false)
            }
            _ if current => {
                self.current = None;
                (false, true)
            }
            // Over before it was ever told (an instant command).
            _ => {
                let new = self.current.is_none() && !waited;
                (new, new)
            }
        }
    }

    /// "Next: open Notes": what was said for afterwards and still waits (the
    /// Mac's words, AppState.queuedLine).
    fn line(&self) -> Option<String> {
        let (_, next) = self.queued.first()?;
        Some(match self.queued.len() {
            1 => format!("Next: {next}"),
            n => format!("Next: {next}, and {} more", n - 1),
        })
    }
}

type Heard = (Mic, Receiver<Vec<i16>>);

/// The session's microphone. The device opens on a thread of its own, so a
/// slow one never holds up the task or Esc.
#[derive(Default)]
struct Ear {
    on: Option<Heard>,
    opening: Option<std::thread::JoinHandle<Result<Heard, String>>>,
    opened: Option<Instant>,
    last: Option<Instant>,
}

impl Ear {
    fn turn(&mut self, on: bool) {
        if !on {
            *self = Self::default();
        } else if !self.wanted() {
            self.opening = Some(std::thread::spawn(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                Mic::open(tx).map(|m| (m, rx))
            }));
        }
    }

    fn wanted(&self) -> bool {
        self.on.is_some() || self.opening.is_some()
    }

    /// The device just opened, or would not.
    fn opened(&mut self) -> Option<Result<(), String>> {
        let result = self.opening.take_if(|t| t.is_finished())?.join();
        Some(match result.unwrap_or_else(|_| Err("The microphone did not start.".into())) {
            Ok(heard) => {
                self.on = Some(heard);
                (self.opened, self.last) = (Some(Instant::now()), Some(Instant::now()));
                Ok(())
            }
            Err(e) => Err(e),
        })
    }

    fn chunks(&mut self) -> Vec<Vec<i16>> {
        let chunks: Vec<_> = self.on.iter().flat_map(|(_, rx)| rx.try_iter()).collect();
        if !chunks.is_empty() {
            self.last = Some(Instant::now());
        }
        chunks
    }

    /// The device is gone. The one Windows uses now is opened in its place,
    /// unless that went at once too.
    fn lost(&mut self) -> Option<Result<(), String>> {
        let quiet = self.last.is_some_and(|t| t.elapsed() > MIC_LOST);
        if !self.on.as_ref().is_some_and(|(m, _)| quiet || m.ended()) {
            return None;
        }
        let again = self.opened.is_some_and(|t| t.elapsed() > 2 * MIC_LOST);
        self.turn(false);
        if !again {
            return Some(Err("The microphone stopped. Check that it is connected, then turn it on again.".into()));
        }
        self.turn(true);
        Some(Ok(()))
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
        cfg.talk = true;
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
            cfg.target_browser = Some(win::launch::browser_of(binding.pid).is_some());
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
        if !c.capture_once()? && c.frames_held().is_none() {
            return Err("Could not capture the screen or the chosen app.".into());
        }

        let mut ear = Ear::default();
        ear.turn(self.voice);
        let mut vad = Vad::default();
        let mut front = win::front::FrontWatch::default();
        let sound = win::sound::SoundWatch::start();
        // Why the last step of this request failed, and what the brain said
        // about it: shown if the request ends badly, not while it recovers.
        let mut failed: Option<String> = None;
        let mut jobs = Jobs::default();
        // Typed, and its task has not started yet.
        let mut sent = false;
        // An utterance ended then, and its words are still to come.
        let mut words_due: Option<Instant> = None;
        let mut quiet_since = Instant::now();
        let mut asked = false;
        let mut renew = false;
        let mut blind = false;
        // Why pictures are held back, once the strip says so.
        let mut paused: Option<&'static str> = None;
        // The microphone was on in this session: between requests the screen
        // is not sent, also once it is off again.
        let mut listened = self.voice;
        c.report_front(front.now(), pointer_now())?;
        if let Some(text) = self.first {
            c.send_text(&text)?;
            (sent, asked) = (true, true);
        }
        let mut pending: Option<(String, Instant)> = None;
        let (mut last_frame, mut last_level) = (Instant::now(), Instant::now());
        loop {
            c.poll_user()?;
            if c.stopped() {
                return Ok(());
            }
            sound.listen(ear.wanted());
            c.sound_playing = sound.playing();
            c.state_every = ear.wanted().then_some(STATE_EVERY);
            c.report_front(front.now(), pointer_now())?;
            // The user: typed text, the microphone, answers, stop.
            for cmd in cmds.try_iter() {
                match cmd {
                    // Through the monitor, as Esc twice: the brain is told
                    // and anything held is released before the loop ends.
                    Cmd::Stop => stop.store(true, Ordering::Release),
                    Cmd::Text(t) => {
                        // The screen as it is now, when none was sent for a while.
                        if last_frame.elapsed() > 2 * FRAME_EVERY {
                            let _ = c.capture_once();
                            last_frame = Instant::now();
                        }
                        c.send_text(&t)?;
                        sent = jobs.current.is_none();
                        asked = true;
                        failed = None;
                    }
                    Cmd::Mic(on) => {
                        ear.turn(on);
                        listened |= on;
                        if !on {
                            if vad.reset() {
                                c.speaking(false, win::monitor::clock());
                                c.cancel_audio()?;
                                send(Update::Hearing(false));
                            }
                            quiet_since = Instant::now();
                        }
                    }
                    Cmd::Renew => renew = true,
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
            // The microphone, through the endpointer. It goes on through
            // tasks, model calls and questions (docs/talk.md).
            match ear.opened() {
                Some(Ok(())) => send(Update::Mic(true)),
                Some(Err(e)) => {
                    send(Update::Notice(e));
                    send(Update::Mic(false));
                }
                None => {}
            }
            for chunk in ear.chunks() {
                if last_level.elapsed() >= LEVEL_EVERY {
                    last_level = Instant::now();
                    send(Update::Level(vad::level_db(&chunk)));
                }
                for e in vad.push(&chunk) {
                    match e {
                        vad::Event::Start(pre) => {
                            c.speaking(true, win::monitor::clock());
                            send(Update::Hearing(true));
                            for p in pre {
                                c.send_audio(&p)?;
                            }
                        }
                        vad::Event::Speech(p) => c.send_audio(&p)?,
                        vad::Event::End => {
                            c.speaking(false, win::monitor::clock());
                            c.end_audio(win_pointer())?;
                            send(Update::Hearing(false));
                            words_due = Some(Instant::now());
                        }
                    }
                }
            }
            if let Some(lost) = ear.lost() {
                if vad.reset() {
                    c.speaking(false, win::monitor::clock());
                    c.cancel_audio()?;
                    send(Update::Hearing(false));
                }
                if let Err(e) = lost {
                    send(Update::Notice(e));
                    send(Update::Mic(false));
                }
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
                Some(BrainEvent::Label(l)) => {
                    if let Some(m) = l.model {
                        send(Update::Model(m));
                    }
                    send(Update::Label(l.label));
                }
                Some(BrainEvent::Transcript(t)) if t.role == Speaker::User => {
                    let made = t.is_final.unwrap_or(false).then(|| {
                        words_due = None;
                        // A brain from before the decisions: only what it takes on is final.
                        t.decision.as_deref().map_or(Decision::Start, Decision::of)
                    });
                    send(Update::Words(t.text, made, t.hint));
                }
                Some(BrainEvent::Error(e)) if audio_error(&e.code) => {
                    words_due = None;
                    send(Update::Notice(errors::from_brain(&e.message)));
                }
                // Brain errors are about one request, not the session; a
                // closed brain ends it through pump's Err.
                Some(BrainEvent::Error(e)) => {
                    let said = errors::from_brain(&e.message);
                    failed.get_or_insert_with(|| said.clone());
                    if std::mem::take(&mut sent) {
                        // The typed request never became a task.
                        failed = None;
                        quiet_since = Instant::now();
                        send(Update::TaskDone(Err(said)));
                    } else {
                        send(Update::Notice(said));
                    }
                }
                Some(BrainEvent::ConfirmRequest(r)) => {
                    let seconds = r.countdown_s.clamp(0., 59.) as f32;
                    pending = Some((r.confirm_id, Instant::now() + Duration::from_secs_f32(seconds)));
                    send(Update::Confirm(r.summary, seconds));
                }
                Some(BrainEvent::Commands(batch)) => {
                    // The question was answered aloud: the brain goes on.
                    if pending.take().is_some() {
                        send(Update::Answered);
                    }
                    for cmd in batch.cmds {
                        if let Some(step) = view::describe(&cmd.line) {
                            send(Update::Step(step));
                        }
                    }
                }
                Some(BrainEvent::TaskUpdated(t)) => {
                    let before = jobs.line();
                    let (started, ended) = jobs.update(&t.task_id, &t.state, &t.title);
                    if jobs.line() != before {
                        send(Update::Queue(jobs.line()));
                    }
                    if started {
                        (sent, asked) = (false, true);
                        if !ended {
                            failed = None;
                        }
                        send(Update::Started(t.title.clone()));
                    }
                    if ended {
                        sent = false;
                        quiet_since = Instant::now();
                        if pending.take().is_some() {
                            send(Update::Answered);
                        }
                        send(Update::TaskDone(match t.state.as_str() {
                            "done" | "unverified" => Ok(()),
                            state => Err(failed.take().unwrap_or_else(|| errors::task(state).into())),
                        }));
                        failed = None;
                    }
                }
                _ => {}
            }
            let busy = sent || jobs.current.is_some();
            if words_due.is_some_and(|t| t.elapsed() >= WORDS_WAIT) {
                words_due = None;
            }
            if frame_every(busy, vad.speaking(), words_due.is_some(), listened)
                .map(|every| if c.frames_held().is_some() { HELD_EVERY } else { every })
                .is_some_and(|every| last_frame.elapsed() >= every)
            {
                match c.capture_once() {
                    Ok(_) => {
                        blind = false;
                        let long = c.frames_held().filter(|(_, s)| *s >= HOLD_REPORTED).map(|(why, _)| why);
                        if let Some(why) = long
                            && paused != long
                        {
                            send(Update::Notice(paused_text(why).into()));
                        }
                        paused = long;
                    }
                    Err(e) if busy => return Err(e),
                    // Only listening: a locked screen does not end that.
                    Err(e) => {
                        if !blind {
                            send(Update::Failed(e));
                        }
                        blind = true;
                    }
                }
                last_frame = Instant::now();
            }
            if frame_every(busy, vad.speaking(), words_due.is_some(), listened).is_none()
                && last_frame.elapsed() >= CAPTURE_REST
            {
                c.rest_capture();
            }
            let idle = !busy && jobs.queued.is_empty() && !vad.speaking() && words_due.is_none() && pending.is_none();
            let over = !ear.wanted() && quiet_since.elapsed() >= if asked { IDLE_END } else { NOTHING_END };
            if idle && (renew || over) {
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

    use serde_json::json;

    #[test]
    fn a_task_starts_and_ends_once_whatever_else_waits() {
        let mut j = Jobs::default();
        assert_eq!(j.update(&json!(1), "active", "open Notes"), (true, false));
        assert_eq!(j.update(&json!(1), "active", "open Notes"), (false, false), "a note on it");
        // "after that, open mail": it waits, then starts by itself.
        assert_eq!(j.update(&json!(2), "queued", "open Notes"), (false, false));
        assert_eq!(j.update(&json!(1), "done", "open Notes"), (false, true));
        assert_eq!(j.line().as_deref(), Some("Next: open Notes"));
        assert_eq!(j.update(&json!(2), "active", "open Notes"), (true, false));
        assert!(j.queued.is_empty());
        // Replaced: the old one's end may come after the new one's start.
        assert_eq!(j.update(&json!(3), "active", "open Notes"), (true, false));
        assert_eq!(j.update(&json!(2), "stopped", "open Notes"), (false, false));
        assert_eq!(j.update(&json!(3), "done", "open Notes"), (false, true));
    }

    #[test]
    fn a_task_told_only_when_it_is_over_counts_and_a_dropped_one_does_not() {
        let mut j = Jobs::default();
        assert_eq!(j.update(&json!("a"), "done", "open Notes"), (true, true), "an instant command");
        j.update(&json!("b"), "queued", "open Notes");
        assert_eq!(j.update(&json!("b"), "stopped", "open Notes"), (false, false), "never ran");
    }

    #[test]
    fn what_waits_is_told_in_order_with_the_macs_words() {
        let mut j = Jobs::default();
        j.update(&json!(1), "active", "open Calculator");
        assert_eq!(j.line(), None);
        j.update(&json!(2), "queued", "open Notes");
        assert_eq!(j.line().as_deref(), Some("Next: open Notes"));
        j.update(&json!(3), "queued", "save it");
        j.update(&json!(4), "queued", "close it");
        // Told again (its words completed): it keeps its place.
        j.update(&json!(2), "queued", "open Notes");
        assert_eq!(j.line().as_deref(), Some("Next: open Notes, and 2 more"));
        j.update(&json!(1), "done", "open Calculator");
        j.update(&json!(2), "active", "open Notes");
        assert_eq!(j.line().as_deref(), Some("Next: save it, and 1 more"));
        j.update(&json!(3), "stopped", "save it");
        j.update(&json!(4), "stopped", "close it");
        assert_eq!(j.line(), None);
    }

    #[test]
    fn the_screen_is_not_sent_while_only_the_microphone_is_on() {
        assert_eq!(frame_every(false, false, false, true), None);
        assert!(frame_every(false, true, false, true).is_some(), "the user speaks");
        assert!(frame_every(false, false, true, true).is_some(), "what they said is being understood");
        assert_eq!(frame_every(true, false, false, true), Some(FRAME_EVERY));
        assert!(frame_every(true, true, false, true).is_some(), "a task goes on while they speak");
        assert_eq!(frame_every(false, false, false, false), Some(FRAME_EVERY), "typing, as before");
    }
}
