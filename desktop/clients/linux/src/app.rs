//! One typed task per owner-authenticated session. Only a pause keeps it
//! alive, so "go on" resumes the same task without capturing during idle.
//! The brain stays between tasks, so an answer still reaches its question.
use crate::voice::Mic;
use crate::{CLIENT_NAME, display, launch, monitor, real_backends, require_monitor, x11};
use flick_client_core::vad;
use flick_client_core::{
    Client, ClientConfig,
    owner::Owner,
    privacy::FrontApp,
    protocol::{BrainEvent, Mode, Point},
    transport::WsTransport,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

fn random() -> Result<String, String> {
    let mut bytes = [0; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
/// A running brain and what it was started with.
struct Kept {
    brain: Brain,
    port: SocketAddr,
    token: String,
    provider: [Value; 3],
    hears: bool,
}

impl Kept {
    fn serves(&mut self, provider: &[Value; 3], listen: bool) -> bool {
        self.provider == *provider && (self.hears || !listen) && matches!(self.brain.0.try_wait(), Ok(None))
    }
    fn connect(&self) -> Result<(WsTransport, Owner), String> {
        let owner = Owner {
            token: self.token.clone(),
            nonce: random()?,
        };
        let ws = WsTransport::connect(&format!("ws://{}/v1/session", self.port), Duration::from_secs(5))?;
        Ok((ws, owner))
    }
}

struct Brain(Child);
impl Drop for Brain {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn start(options: &Value, halt: &AtomicBool, kept: &mut Option<Kept>) -> Result<(WsTransport, Owner), String> {
    let provider = options["provider"].as_str().ok_or("Choose an agent in Settings.")?;
    let chosen = ["provider", "endpoint", "key"].map(|k| options[k].clone());
    let listen = options["listen"] == true;
    if kept.as_mut().is_some_and(|k| k.serves(&chosen, listen))
        && let Some(Ok(session)) = kept.as_ref().map(Kept::connect)
    {
        return Ok(session);
    }
    *kept = None;
    let mut command = Command::new(std::env::var_os("FLICK_PYTHON").unwrap_or_else(|| "python3".into()));
    if std::env::var_os("FLICK_APPDIR").is_some() {
        command.env_remove("LD_LIBRARY_PATH");
    }
    command.env("PATH", crate::app::agent_path());
    if provider.starts_with("openai-compatible:") {
        command
            .env(
                "FLICK_OPENAI_COMPATIBLE_BASE_URL",
                options["endpoint"].as_str().unwrap_or(""),
            )
            .env("OPENAI_COMPATIBLE_API_KEY", options["key"].as_str().unwrap_or(""));
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map_err(|e| e.to_string())?;
    let token = random()?;
    let mut brain = Brain(
        command
            .args([
                "-I",
                "-B",
                "-m",
                "flick.cli",
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                &port.port().to_string(),
                "--provider",
                provider,
                "--decider",
                "local",
                "--stt",
                if listen { "parakeet:v3" } else { "off" },
            ])
            .env("FLICK_EXIT_WITH_APP", "1")
            .env("FLICK_OWNER_TOKEN", &token)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let since = Instant::now();
    while TcpStream::connect(port).is_err() {
        if halt.load(Ordering::Acquire) {
            return Err("Stopped".into());
        }
        if since.elapsed().as_secs() > 20 || brain.0.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("Cannot start Flick. Check FLICK_PYTHON and the installed brain.".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let new = Kept {
        brain,
        port,
        token,
        provider: chosen,
        hears: listen,
    };
    let session = new.connect()?;
    *kept = Some(new);
    Ok(session)
}

fn send(out: &mut ChildStdin, msg: Value) -> Result<(), String> {
    writeln!(out, "{msg}").map_err(|_| "Strip closed".into())
}

fn agent_path() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let extras = [
        ".local/bin",
        ".bun/bin",
        ".cargo/bin",
        ".opencode/bin",
        ".npm-global/bin",
        ".local/share/pnpm",
    ];
    std::env::join_paths(std::env::split_paths(&path).chain(extras.map(|p| home.join(p)))).unwrap_or(path)
}
pub(crate) fn gtk() -> Command {
    Command::new(std::env::var_os("FLICK_GTK").unwrap_or_else(|| "/usr/bin/python3".into()))
}
pub fn run() -> Result<(), String> {
    let server = display::detect(&|k| std::env::var(k).ok());
    if server == display::DisplayServer::None {
        return Err("Start Flick inside a graphical desktop.".into());
    }
    let mut ui = gtk()
        .args([
            "-I",
            "-u",
            "-c",
            concat!(
                include_str!("updates.py"),
                "\n",
                include_str!("settings.py"),
                "\n",
                include_str!("strip.py")
            ),
            include_str!("../../../../VERSION").trim(),
        ])
        .env_remove("FLICK_OWNER_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = ui.stdin.take().unwrap();
    let input = ui.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let hot = tx.clone();
    let flag = stop.clone();
    thread::spawn(move || {
        for line in BufReader::new(input).lines().map_while(Result::ok) {
            let Ok(cmd) = serde_json::from_str::<Value>(&line) else {
                break;
            };
            if cmd[0] == "stop" {
                flag.store(true, Ordering::Release)
            }
            if tx.send(cmd).is_err() {
                break;
            }
        }
        flag.store(true, Ordering::Release);
        let _ = tx.send(json!(["quit"]));
    });
    let mut kept = None;
    while let Ok(cmd) = rx.recv() {
        if cmd[0] == "quit" {
            break;
        }
        if cmd[0] == "shortcut" && server == display::DisplayServer::X11 {
            let key = cmd[1].as_str().unwrap_or("space");
            let notify = hot.clone();
            if key != "off"
                && x11::mic_shortcut(key, move || {
                    let _ = notify.send(json!(["toggle"]));
                })
                .is_err()
            {
                send(&mut out, json!(["shortcut-unavailable"]))?;
            }
            continue;
        }
        if cmd[0] == "toggle" {
            send(&mut out, cmd)?;
            continue;
        }
        if cmd[0] != "ask" {
            continue;
        }
        let result = task(&cmd, &mut out, &rx, stop.clone(), &mut kept);
        stop.store(false, Ordering::Release);
        send(
            &mut out,
            match result {
                Ok(s) => json!(["done", s]),
                Err(e) => json!(["error", e]),
            },
        )?;
    }
    if ui.wait().map_err(|e| e.to_string())?.success() {
        Ok(())
    } else {
        Err("The GTK strip could not start.".into())
    }
}

fn task(
    cmd: &Value,
    out: &mut ChildStdin,
    rx: &Receiver<Value>,
    stop: Arc<AtomicBool>,
    kept: &mut Option<Kept>,
) -> Result<String, String> {
    let text = cmd[1].as_str().ok_or("Missing request")?;
    let wayland = display::detect(&|k| std::env::var(k).ok()) == display::DisplayServer::Wayland;
    let x = (!wayland).then(x11::X11::connect).transpose()?;
    let options = &cmd[3];
    let mode = if options["mode"] == "guide" {
        Mode::Guide
    } else {
        Mode::Drive
    };
    let mut real = real_backends(mode, None).map_err(|err| {
        if !wayland {
            return err;
        }
        eprintln!("Wayland: {err}");
        if mode == Mode::Drive {
            "Allow screen, mouse and keyboard access or try Guide.".to_owned()
        } else {
            "Screen sharing failed. Check your desktop portal.".to_owned()
        }
    })?;
    if wayland && mode == Mode::Drive && real.monitor.is_none() {
        return Err("No stop shortcut available. Switch to Guide.".into());
    }
    let mut monitor = require_monitor(mode, real.monitor)?;
    real.backends.launcher = Box::new(launch::Desktop);
    let (ws, owner) = start(options, &stop, kept)?;
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = mode;
    cfg.screen_elements = options["controls"] != false;
    if !cfg.screen_elements {
        real.backends.ax = Box::new(crate::linux::NoAccessibility);
    }
    cfg.talk = true;
    cfg.owner = Some(owner);
    cfg.confirmations = cmd[2] != true;
    let mut c = Client::new(cfg, ws, real.backends);
    c.state_every = Some(Duration::from_millis(350));
    let halt = stop.clone();
    c.set_user_monitor(Box::new(move || {
        let mut events = monitor.drain();
        if halt.load(Ordering::Acquire) {
            events.extend(monitor::stop_events(0.))
        }
        events
    }));
    let (points, positions) = mpsc::channel();
    c.set_pointer_observer(move |x, y, _| {
        let _ = points.send(json!(["point", x, y]));
    });
    c.enable_interactive_confirmations();
    c.start(Duration::from_secs(5))?;
    let mut paused = false;
    let mut pending: Option<(String, Instant, Instant)> = None;
    let mut last = None;
    let mut say = String::new();
    // Results of this request only: a kept brain still has the earlier ones.
    let earlier = c.results.len();
    let mut ending: Option<Instant> = None;
    let voice = options["listen"] == true;
    let mut mic = if voice {
        Some(Mic::open(options["mic"].as_str().unwrap_or(""))?)
    } else {
        None
    };
    let mut previous_front = None;
    let mut first = !text.is_empty();
    let mut busy = first;
    let mut levels = std::collections::VecDeque::from([0.0f32; 14]);
    let mut words = String::new();
    let mut level_at = Instant::now();
    let mut listening_since = None;
    if voice {
        send(out, json!(["mic", true]))?;
    }
    loop {
        c.poll_user()?;
        if c.stopped() {
            return Err("Stopped".into());
        }
        if let Some(m) = &mic {
            c.sound_playing = Some(m.playing());
        }
        let front = x.as_ref().and_then(|x| x.front()).and_then(|binding| {
            Some(FrontApp {
                binding,
                name: crate::proc::names(binding.pid).into_iter().next()?,
                browser: None,
            })
        });
        let (px, py) = x.as_ref().map(|x| x.pointer()).transpose()?.unwrap_or_default();
        let current = front.as_ref().map(|f| f.binding);
        if current != previous_front {
            previous_front = current;
            last = None;
            c.invalidate_screen_table();
        }
        c.report_front(
            front.clone(),
            Point {
                x: px.into(),
                y: py.into(),
            },
        )?;
        for msg in rx.try_iter() {
            match msg[0].as_str() {
                Some("toggle") => send(out, json!(["toggle"]))?,
                Some("ask") if voice && !busy && !paused => {
                    c.capture_once()?;
                    c.send_text(msg[1].as_str().unwrap_or(""))?;
                    busy = true;
                }
                Some("resume") if paused => {
                    paused = false;
                    c.capture_once()?;
                    c.send_text("go on")?;
                }
                Some("answer") if pending.as_ref().is_some_and(|p| msg[1] == p.0) => {
                    let (id, shown, until) = pending.take().unwrap();
                    let stamp = msg[2].as_u64().unwrap_or(0) as u32;
                    let yes = stamp != 0
                        && shown.elapsed() >= Duration::from_millis(500)
                        && Instant::now() < until
                        // On Wayland the compositor delivers the GTK button event.
                        // No portal input is posted while a question is pending.
                        && (wayland || x11::LEFT_PRESS.swap(0, Ordering::AcqRel) == stamp);
                    c.answer_confirmation(&id, yes)?;
                    if !yes {
                        return Err("Cancelled".into());
                    }
                    send(out, json!(["working", text]))?;
                }
                _ => {}
            }
        }
        if pending.as_ref().is_some_and(|p| Instant::now() >= p.2) {
            c.answer_confirmation(&pending.take().unwrap().0, false)?;
            return Err("Confirmation timed out".into());
        }
        if let Some(m) = &mut mic {
            for pcm in m.chunks()? {
                for event in m.vad.push(&pcm) {
                    match event {
                        vad::Event::Start(pre) => {
                            words.clear();
                            c.speaking(true, c.now());
                            for chunk in pre {
                                c.send_audio(&chunk)?
                            }
                        }
                        vad::Event::Speech(chunk) => c.send_audio(&chunk)?,
                        vad::Event::End => {
                            c.speaking(false, c.now());
                            c.send_state(
                                Vec::new(),
                                Point {
                                    x: px.into(),
                                    y: py.into(),
                                },
                                front.as_ref(),
                            )?;
                            c.end_audio(Some((px.into(), py.into())))?;
                            listening_since = Some(Instant::now());
                        }
                    }
                }
                if m.vad.speaking()
                    && !busy
                    && !paused
                    && pending.is_none()
                    && level_at.elapsed() >= Duration::from_millis(65)
                {
                    levels.pop_front();
                    levels.push_back(((vad::level_db(&pcm) + 55.) / 45.).clamp(0., 1.));
                    send(out, json!(["listening", words, levels]))?;
                    level_at = Instant::now();
                }
            }
            if listening_since.is_some_and(|t| t.elapsed() > Duration::from_secs(15)) && !busy && !paused {
                listening_since = None;
                send(out, json!(["idle"]))?;
            }
        }
        if (busy || mic.as_ref().is_some_and(|m| m.vad.speaking()) || listening_since.is_some())
            && !paused
            && pending.is_none()
            && last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(400))
        {
            c.capture_once()?;
            last = Some(Instant::now());
        }
        if first {
            c.poll_user()?;
            if c.stopped() {
                return Err("Stopped".into());
            }
            c.send_state(
                Vec::new(),
                Point {
                    x: px.into(),
                    y: py.into(),
                },
                front.as_ref(),
            )?;
            c.send_text(text)?;
            first = false;
        }
        if ending.is_some_and(|t| Instant::now() >= t) {
            return Ok(say);
        }
        let before = c.results.len();
        let event = c.pump(Duration::from_millis(16))?;
        // Opening another window in the same process keeps the pid. Fetch
        // a whole table even if the old and new windows look identical.
        if c.results[before..].iter().any(|r| {
            r.ok && r
                .observed
                .as_ref()
                .is_some_and(|v| v["via"] == "launch" || v["via"] == "already-open")
        }) {
            last = None;
            c.invalidate_screen_table();
        }
        for pos in positions.try_iter() {
            send(out, pos)?
        }
        if c.stopped() {
            return Err("Stopped".into());
        }
        match event {
            Some(BrainEvent::ConfirmRequest(r)) => {
                let secs = r.countdown_s.clamp(0., 59.);
                let now = Instant::now();
                x11::LEFT_PRESS.store(0, Ordering::Release);
                send(out, json!(["confirm", r.confirm_id, r.summary, secs]))?;
                pending = Some((r.confirm_id, now, now + Duration::from_secs_f64(secs)));
            }
            Some(BrainEvent::Commands(_)) if pending.take().is_some() => {
                // The brain can accept a spoken response before the strip is clicked.
                send(out, json!(["working", text]))?;
            }
            Some(BrainEvent::Label(l)) if l.label == "Paused" => {
                paused = true;
                pending = None;
                send(out, json!(["paused"]))?;
            }
            Some(BrainEvent::Transcript(t))
                if t.role == flick_client_core::protocol::brain::Speaker::User
                    && t.is_final == Some(false)
                    && pending.is_none()
                    && !paused =>
            {
                words = t.text;
                if !busy {
                    send(out, json!(["listening", words, levels]))?;
                }
            }
            Some(BrainEvent::Transcript(t))
                if t.is_final == Some(true) && t.role == flick_client_core::protocol::brain::Speaker::User =>
            {
                listening_since = None;
                if matches!(t.decision.as_deref(), Some("resume" | "start" | "command")) {
                    paused = false;
                    busy = true;
                    send(out, json!(["working", t.text]))?;
                } else if !busy && !paused {
                    send(out, json!(["idle"]))?;
                }
            }
            Some(BrainEvent::Say(s)) if !s.ack => say = s.text,
            Some(BrainEvent::Error(e)) => return Err(e.message),
            Some(BrainEvent::TaskUpdated(t)) if !paused => match t.state.as_str() {
                "active" => {
                    busy = true;
                    ending = None;
                    if pending.is_none() {
                        send(out, json!(["working", t.title]))?
                    }
                }
                "queued" => {}
                "done" if voice => {
                    busy = false;
                    listening_since = None;
                    send(out, json!(["done", std::mem::take(&mut say)]))?;
                }
                // Nothing done and nothing said: the request is on its way
                // to the model, which starts as the next task.
                "done" if handed_over(&say, &c.results[earlier..]) => {
                    ending = Some(Instant::now() + HAND_OVER);
                }
                "done" => return Ok(say),
                _ => return Err(if say.is_empty() { t.state } else { say }),
            },
            _ => {}
        }
    }
}

/// How long a request that did nothing may take to start again as a model task.
const HAND_OVER: Duration = Duration::from_secs(2);

fn handed_over(say: &str, results: &[flick_client_core::protocol::CommandResult]) -> bool {
    say.is_empty() && !results.iter().any(|r| r.ok)
}

#[test]
fn only_a_request_that_did_nothing_waits_for_the_model() {
    let result = |ok| flick_client_core::protocol::CommandResult {
        cmd_id: "c_1".into(),
        ok,
        at: 0.,
        error: None,
        observed: None,
    };
    assert!(handed_over("", &[]));
    assert!(handed_over("", &[result(false)]));
    assert!(!handed_over("", &[result(true)]));
    assert!(!handed_over("Where should I type it?", &[]));
}
