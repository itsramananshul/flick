//! Settings > Link (docs/link.md): pairs this PC with your other computers
//! and phones on the same Wi-Fi. The brain owns the state; this page runs
//! its `python -m flick.link --json ...` commands, which never print a token.
//! Words and behaviour are the Mac's (LinkSettings.swift).
//!
//! Commands run on threads of their own, never on the UI thread. Nothing
//! here is logged: a pairing code is only ever on the page.

use super::{
    field::Field,
    gfx::{Canvas, Gfx, Rect},
    setup::{Hit, Hits},
    style,
    widgets::{self, ON_INK},
};
use flick_windows::brain;
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::Read,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// After a search that found nothing.
pub const NONE_FOUND: &str = "No computers found. Check that Link is on there, or type its address.";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_ANSWER: u64 = 256 * 1024;
/// The link server's usual port (`flick.link.PORT`).
const PORT: u16 = 8767;
/// How often the page looks for a new device while an invitation is open.
const POLL: Duration = Duration::from_secs(2);
/// A used invitation closes a moment before the new device is stored: this
/// many looks without either before it counts as closed.
const MISSING: u8 = 3;

const NO_ANSWER: &str = "Flick Link did not answer. Try again.";

pub const ABOUT: &str = "Say \u{201C}on my iPhone, \u{2026}\u{201D} or \u{201C}on Windows, \u{2026}\u{201D} to run a request there, and let paired devices run requests here. Only devices you pair, only on your own network, always encrypted.";
pub const PAIR: &str = "Shows a one-time code. On the iPhone or Android phone: Flick Settings \u{2192} Link \u{2192} Pair with a computer, then scan the QR code or type the code. On another computer: Settings \u{2192} Link \u{2192} Join another computer.";

/// A node id: 32 hex digits.
pub type Id = u128;

fn id(v: &Value) -> Option<Id> {
    let s = v
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Id::from_str_radix(s, 16).ok()
}

/// Text from a command, for the page: one line, at most `max` characters.
fn words(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn name(v: &Value, or: &str) -> String {
    let s = words(v, 64);
    if s.is_empty() { or.to_string() } else { s }
}

fn list(v: &Value) -> Vec<String> {
    let rows = v.as_array().map(Vec::as_slice).unwrap_or_default();
    rows.iter()
        .map(|a| words(a, 64))
        .filter(|a| !a.is_empty())
        .take(16)
        .collect()
}

fn port(v: &Value) -> u16 {
    v.as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0)
        .unwrap_or(PORT)
}

pub fn kind_name(kind: &str) -> &str {
    match kind {
        "mac" => "Mac",
        "windows" => "Windows PC",
        "linux" => "Linux computer",
        "iphone" => "iPhone",
        "android" => "Android phone",
        other => other,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub id: Id,
    pub name: String,
    pub kind: String,
    paired_at: i64,
}

/// Another computer found on this Wi-Fi.
#[derive(Clone, Debug, PartialEq)]
pub struct Nearby {
    pub id: Id,
    pub name: String,
    pub kind: String,
    pub host: String,
    port: u16,
}

/// The invitation this page opened. No Debug: it holds the code.
#[derive(Clone, PartialEq)]
pub struct Invite {
    pub code: String,
    pub addresses: Vec<String>,
    pub port: u16,
    /// Seconds since 1970.
    expires: u64,
    qr: Option<QrCode>,
    /// Who was paired when it opened, and when.
    known: Vec<(Id, i64)>,
    missing: u8,
}

impl Invite {
    /// Seconds left; 0 once it has expired.
    pub fn left(&self, now: u64) -> u64 {
        self.expires.saturating_sub(now)
    }

    fn time(&self, now: u64) -> String {
        match self.left(now) {
            0 => "This code has expired.".into(),
            s => format!("Works once, for {}:{:02} more.", s / 60, s % 60),
        }
    }

    fn address(&self) -> String {
        if self.addresses.is_empty() {
            "No network address found. Join Wi-Fi first.".into()
        } else {
            format!("Address: {}\nPort: {}", self.addresses.join(", "), self.port)
        }
    }
}

/// The part of the page a sentence belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Top,
    Devices,
    Pair,
    Join,
}

/// What the page shows.
#[derive(Clone, Default, PartialEq)]
pub struct State {
    pub loaded: bool,
    /// The first look failed (nothing is known yet).
    pub failed: bool,
    pub enabled: bool,
    pub addresses: Vec<String>,
    pub peers: Vec<Peer>,
    /// The default device; None: this PC.
    pub default: Option<Id>,
    pub invite: Option<Invite>,
    pub opening: bool,
    pub nearby: Vec<Nearby>,
    pub searching: bool,
    /// A search ended (so "none found" can be said).
    pub searched: bool,
    pub joining: bool,
    /// Computers joined so far: a new one clears the fields.
    joined: u32,
    pub removing: Vec<Id>,
    pub note: Option<(Place, String)>,
}

/// One `flick.link` command. No Debug: a join holds the code.
#[derive(Clone, PartialEq)]
pub enum Cmd {
    Status,
    On(bool),
    Invite,
    Cancel,
    Nearby,
    Join { host: String, port: u16, code: String },
    Remove(Id),
    Default(Option<Id>),
}

impl Cmd {
    fn args(&self) -> Vec<String> {
        let hex = |id: &Id| format!("{id:032x}");
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        match self {
            Cmd::Status => a(&["status"]),
            Cmd::On(on) => a(&[if *on { "on" } else { "off" }]),
            Cmd::Invite => a(&["invite"]),
            Cmd::Cancel => a(&["cancel"]),
            Cmd::Nearby => a(&["nearby"]),
            Cmd::Join { host, port, code } => a(&["join", host, code, "--port", &port.to_string()]),
            Cmd::Remove(id) => a(&["remove", &hex(id)]),
            Cmd::Default(id) => a(&["default", &id.as_ref().map_or("local".into(), hex)]),
        }
    }

    /// Longer than the command's own network limits, with room for a slow
    /// first start.
    fn limit(&self) -> Duration {
        Duration::from_secs(if matches!(self, Cmd::Join { .. }) { 50 } else { 30 })
    }
}

type Answer = Result<Value, String>;

/// "wrong pairing code" -> "Wrong pairing code."
fn sentence(s: &str) -> String {
    let s = words(&Value::from(s), 300);
    let mut c = s.chars();
    let Some(first) = c.next() else { return NO_ANSWER.into() };
    let end = if s.ends_with(['.', '!', '?']) { "" } else { "." };
    format!("{}{}{end}", first.to_uppercase(), c.as_str())
}

/// A command's output: its JSON object, or a sentence on why there is none.
fn parse(text: &str) -> Answer {
    let v: Value = serde_json::from_str(text.trim()).map_err(|_| NO_ANSWER.to_string())?;
    match v.get("error") {
        Some(e) => Err(sentence(e.as_str().unwrap_or_default())),
        None if v.is_object() => Ok(v),
        None => Err(NO_ANSWER.into()),
    }
}

/// The address as typed: trimmed, never a flag, with its port when one is
/// given ("192.168.1.20:8767"). The brain checks the rest.
pub fn address(typed: &str) -> Option<(String, Option<u16>)> {
    let t = typed.trim();
    let (host, port) = match t.split_once(':') {
        Some((h, p)) if !p.contains(':') => (h, Some(p.parse().ok().filter(|p| *p > 0)?)),
        _ => (t, None),
    };
    let ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && !host.contains(|c: char| c.is_whitespace() || c.is_control());
    ok.then(|| (host.to_string(), port))
}

/// The code as typed, without its dashes and spaces: exactly 16 letters or
/// digits.
pub fn code(typed: &str) -> Option<String> {
    let s: String = typed.chars().filter(|c| c.is_alphanumeric()).collect();
    (s.len() == 16 && s.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(s)
}

impl State {
    /// A command starts: what the page shows at once.
    fn begin(&mut self, cmd: &Cmd) {
        if *cmd != Cmd::Status {
            self.note = None;
        }
        match cmd {
            Cmd::Status => self.failed = false,
            Cmd::On(on) => {
                self.enabled = *on;
                if !on {
                    self.invite = None; // the brain closes it too
                }
            }
            Cmd::Invite => self.opening = true,
            Cmd::Cancel => self.invite = None,
            Cmd::Nearby => self.searching = true,
            Cmd::Join { .. } => self.joining = true,
            Cmd::Remove(id) => self.removing.push(*id),
            Cmd::Default(id) => self.default = *id,
        }
    }

    /// A command ended, at `now` (seconds since 1970).
    fn finish(&mut self, cmd: &Cmd, answer: Answer, now: u64) {
        let place = match cmd {
            Cmd::Status | Cmd::On(_) => Place::Top,
            Cmd::Remove(_) | Cmd::Default(_) => Place::Devices,
            Cmd::Invite | Cmd::Cancel => Place::Pair,
            Cmd::Nearby | Cmd::Join { .. } => Place::Join,
        };
        match cmd {
            Cmd::Invite => self.opening = false,
            Cmd::Nearby => {
                self.searching = false;
                self.searched = answer.is_ok();
                self.nearby.clear();
            }
            Cmd::Join { .. } => self.joining = false,
            Cmd::Remove(id) => self.removing.retain(|r| r != id),
            _ => {}
        }
        let v = match answer {
            Ok(v) => v,
            Err(why) => {
                // Once something is shown, a look that fails is tried again.
                if *cmd != Cmd::Status || !self.loaded {
                    self.note = Some((place, why));
                }
                self.failed = *cmd == Cmd::Status && !self.loaded;
                return;
            }
        };
        match cmd {
            Cmd::Status => self.read(&v, now),
            Cmd::Invite => self.open(&v, now),
            Cmd::Nearby => {
                let rows = v["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
                self.nearby = rows
                    .iter()
                    .filter_map(|n| {
                        let host = list(&n["hosts"]).into_iter().find(|h| address(h).is_some())?;
                        Some(Nearby {
                            id: id(&n["id"])?,
                            name: name(&n["name"], "Computer"),
                            kind: words(&n["kind"], 16),
                            host,
                            port: port(&n["port"]),
                        })
                    })
                    .filter(|n| !self.peers.iter().any(|p| p.id == n.id))
                    .take(16)
                    .collect();
            }
            Cmd::Join { .. } => {
                self.joined += 1;
                self.note = Some((place, format!("Paired with {}.", name(&v["name"], "the computer"))));
            }
            _ => {}
        }
    }

    /// The answer of `status`.
    fn read(&mut self, v: &Value, now: u64) {
        (self.loaded, self.failed) = (true, false);
        self.enabled = v["enabled"] == true;
        self.addresses = list(&v["addresses"]);
        self.default = id(&v["default_target"]);
        let rows = v["peers"].as_array().map(Vec::as_slice).unwrap_or_default();
        self.peers = rows
            .iter()
            .filter_map(|p| {
                Some(Peer {
                    id: id(&p["id"])?,
                    name: name(&p["name"], "Device"),
                    kind: words(&p["kind"], 16),
                    paired_at: p["paired_at"].as_i64().unwrap_or(0),
                })
            })
            .collect();
        let Some(open) = self.invite.as_mut().filter(|_| v["invite"].is_null()) else {
            return;
        };
        if let Some(p) = self.peers.iter().find(|p| !open.known.contains(&(p.id, p.paired_at))) {
            self.note = Some((Place::Pair, format!("Paired with {}.", p.name)));
            self.invite = None;
        } else if open.left(now) > 0 {
            open.missing += 1;
            if open.missing >= MISSING {
                self.note = Some((
                    Place::Pair,
                    "This invitation is closed. Open a new one to pair a device.".into(),
                ));
                self.invite = None;
            }
        }
    }

    /// The answer of `invite`.
    fn open(&mut self, v: &Value, now: u64) {
        let code = words(&v["code"], 32);
        if code.is_empty() {
            self.note = Some((Place::Pair, NO_ANSWER.into()));
            return;
        }
        self.enabled = true;
        self.invite = Some(Invite {
            code,
            addresses: list(&v["addresses"]),
            port: port(&v["port"]),
            expires: v["expires"].as_u64().unwrap_or(now + 600),
            qr: v["link"]
                .as_str()
                .and_then(|l| QrCode::encode_text(l, QrCodeEcc::Medium).ok()),
            known: self.peers.iter().map(|p| (p.id, p.paired_at)).collect(),
            missing: 0,
        });
    }

    /// Keep looking for the new device: an invitation is open, or expired
    /// only just now.
    fn waits(&self, now: u64) -> bool {
        self.invite.as_ref().is_some_and(|i| now <= i.expires + 3)
    }

    pub fn note(&self, place: Place) -> Option<&str> {
        self.note.as_ref().filter(|(p, _)| *p == place).map(|(_, s)| s.as_str())
    }

    fn sample(status: &Value, invite: Option<&Value>, now: u64) -> State {
        let mut s = State::default();
        s.read(status, now);
        if let Some(v) = invite {
            s.open(v, now);
        }
        s
    }
}

/// Every state of the page, with made-up devices (stills and tests).
pub fn samples(now: u64) -> Vec<(&'static str, State)> {
    use serde_json::json;
    let hex = |c: &str| c.repeat(32);
    let status = |on: bool, peers: Value| {
        State::sample(
            &json!({"enabled": on, "addresses": ["192.168.1.20", "10.0.0.20", "172.16.40.20", "100.100.20.20"],
                    "peers": peers, "default_target": hex("a")}),
            None,
            now,
        )
    };
    let peers = json!([
        {"id": hex("a"), "name": "Robin's iPhone", "kind": "iphone", "paired_at": 1},
        {"id": hex("b"), "name": "Upstairs workshop computer, window", "kind": "windows", "paired_at": 2},
        {"id": hex("c"), "name": "W".repeat(40), "kind": "android", "paired_at": 3},
    ]);
    let invite = |left: u64| {
        let mut s = status(true, json!([]));
        let code = "ABCD-EFGH-JKMN-PQRS";
        let link = format!(
            "flick://link/pair?h=192.168.1.20&p=8767&c={code}&f={}&n=Studio%20PC",
            hex("ab")
        );
        s.open(
            &json!({"code": code, "addresses": s.addresses, "port": 8767, "expires": now + left, "link": link}),
            now,
        );
        s
    };
    let with = |mut s: State, f: &dyn Fn(&mut State)| {
        f(&mut s);
        s
    };
    let found = json!({"nodes": [
        {"id": hex("d"), "name": "Studio", "kind": "mac", "hosts": ["192.168.1.30"], "port": 8767},
        {"id": hex("e"), "name": "Downstairs reading room laptop, left", "kind": "linux", "hosts": ["192.168.1.31"], "port": 8767},
    ]});
    let join = Cmd::Join {
        host: "192.168.1.30".into(),
        port: PORT,
        code: "ABCDEFGHJKMNPQRS".into(),
    };
    let none = || status(true, json!([]));
    vec![
        ("loading", State::default()),
        (
            "no-answer",
            with(State::default(), &|s| {
                s.finish(&Cmd::Status, Err(NO_ANSWER.into()), now)
            }),
        ),
        ("off", status(false, json!([]))),
        ("on", none()),
        ("opening", with(none(), &|s| s.begin(&Cmd::Invite))),
        ("invitation", invite(575)),
        ("expired", invite(0)),
        (
            "devices",
            with(status(true, peers), &|s| {
                s.note = Some((Place::Pair, "Paired with Robin's iPhone.".into()))
            }),
        ),
        ("searching", with(none(), &|s| s.begin(&Cmd::Nearby))),
        (
            "none-found",
            with(none(), &|s| s.finish(&Cmd::Nearby, Ok(json!({"nodes": []})), now)),
        ),
        (
            "found",
            with(none(), &|s| s.finish(&Cmd::Nearby, Ok(found.clone()), now)),
        ),
        ("joining", with(none(), &|s| s.begin(&join))),
        (
            "error",
            with(none(), &|s| {
                s.finish(&join, parse(r#"{"error":"wrong pairing code"}"#), now)
            }),
        ),
    ]
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

type Run = dyn Fn(&Cmd) -> Answer + Send + Sync;

#[derive(Default)]
struct Shared {
    s: State,
    /// Bumped on every change (Settings redraws).
    seq: u64,
    /// Bumped when a change is asked for and when it is done: a look that
    /// began before shows the past and is dropped.
    epoch: u64,
    /// Changes run one after the other, in the order they were asked for.
    queue: VecDeque<Cmd>,
    changing: bool,
    /// The look that runs now, by its epoch.
    looking: Option<u64>,
    looked: Option<Instant>,
}

/// Link's state and its commands. Clones share both, so an open invitation
/// is still there when Settings is closed and opened again.
#[derive(Clone)]
pub struct Link {
    shared: Arc<Mutex<Shared>>,
    /// None: made-up data, no command runs.
    run: Option<Arc<Run>>,
}

impl Link {
    pub fn new() -> Self {
        Self {
            shared: Arc::default(),
            run: Some(Arc::new(ask)),
        }
    }

    pub fn fixed(s: State) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared { s, ..Shared::default() })),
            run: None,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().s.clone()
    }

    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    /// A device is being paired: an update must not restart Flick now.
    pub fn busy(&self) -> bool {
        let g = self.lock();
        g.changing || g.s.joining || g.s.invite.as_ref().is_some_and(|i| i.left(unix_now()) > 0)
    }

    /// Run `cmd`, off the UI thread.
    pub fn send(&self, cmd: Cmd) {
        let Some(run) = self.run.clone() else { return };
        let mut g = self.lock();
        match cmd {
            Cmd::Status => return self.look(g),
            Cmd::Nearby if g.s.searching => return,
            Cmd::Join { .. } if g.s.joining => return,
            _ => {}
        }
        g.s.begin(&cmd);
        g.seq += 1;
        let me = self.clone();
        match cmd {
            // These wait for the network: nothing else waits for them.
            Cmd::Nearby | Cmd::Join { .. } => {
                drop(g);
                std::thread::spawn(move || {
                    let answer = run(&cmd);
                    let mut g = me.lock();
                    g.s.finish(&cmd, answer, unix_now());
                    g.epoch += 1;
                    g.seq += 1;
                    me.look(g);
                });
            }
            _ => {
                g.epoch += 1;
                g.queue.push_back(cmd);
                if !std::mem::replace(&mut g.changing, true) {
                    drop(g);
                    std::thread::spawn(move || me.drain(&*run));
                }
            }
        }
    }

    fn drain(&self, run: &Run) {
        loop {
            let mut g = self.lock();
            let Some(cmd) = g.queue.pop_front() else {
                g.changing = false;
                return self.look(g);
            };
            drop(g);
            let answer = run(&cmd);
            let mut g = self.lock();
            g.s.finish(&cmd, answer, unix_now());
            g.epoch += 1;
            g.seq += 1;
        }
    }

    /// Ask for the status, unless a change is on its way (it asks when it is
    /// done) or the same question is out already.
    fn look(&self, mut g: MutexGuard<'_, Shared>) {
        let Some(run) = self.run.clone() else { return };
        let epoch = g.epoch;
        if g.changing || g.looking == Some(epoch) {
            return;
        }
        g.looking = Some(epoch);
        if g.s.failed {
            g.s.begin(&Cmd::Status);
            g.s.note = None;
            g.seq += 1;
        }
        drop(g);
        let me = self.clone();
        std::thread::spawn(move || {
            let answer = run(&Cmd::Status);
            let mut g = me.lock();
            if g.looking != Some(epoch) {
                return;
            }
            g.looking = None;
            g.looked = Some(Instant::now());
            if g.epoch == epoch {
                let mut next = g.s.clone();
                next.finish(&Cmd::Status, answer, unix_now());
                if next != g.s {
                    g.s = next;
                    g.seq += 1;
                }
            }
        });
    }

    /// The page is on screen: look for the new device every `POLL` while an
    /// invitation is open.
    pub fn tick(&self) {
        let g = self.lock();
        if g.s.waits(unix_now()) && g.looking.is_none() && g.looked.is_none_or(|t| t.elapsed() >= POLL) {
            self.look(g);
        }
    }
}

/// `python -I -B -m flick.link --json ...` of the bundled brain.
fn command(python: &Path, cmd: &Cmd) -> Command {
    let mut c = Command::new(python);
    c.args(["-I", "-B", "-m", "flick.link", "--json"])
        .args(cmd.args())
        .current_dir(python.parent().unwrap_or(python))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    c
}

/// Runs one command: stdout only and bounded, stopped after its limit.
fn ask(cmd: &Cmd) -> Answer {
    let python = std::env::current_exe()
        .ok()
        .and_then(|exe| brain::bundled_python(&exe))
        .ok_or("The bundled brain is missing. Run Flick from its install or build folder.")?;
    run(command(&python, cmd), cmd.limit())
}

fn run(mut command: Command, limit: Duration) -> Answer {
    let end = Instant::now() + limit;
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start Flick Link: {e}."))?;
    let out = child.stdout.take().ok_or(NO_ANSWER)?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.take(MAX_ANSWER).read_to_end(&mut bytes);
        bytes
    });
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Flick Link took too long. Try again.".into());
            }
        }
    }
    parse(&String::from_utf8_lossy(&reader.join().unwrap_or_default()))
}

// ---- The page ---------------------------------------------------------------

/// A control of the page, or a text a screen reader can stop at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Toggle,
    /// The first look failed: look again.
    Retry,
    Remove(Id),
    Default(Option<Id>),
    Pair,
    Cancel,
    Find,
    Pick(Id),
    Address,
    Code,
    Join,
    Say(Say),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Say {
    Note,
    Invite,
    Qr,
    Where,
    Left,
    AddressLabel,
    CodeLabel,
}

impl Act {
    pub fn is_field(self) -> bool {
        matches!(self, Act::Address | Act::Code)
    }
    /// Tab stops here.
    pub fn stops(self) -> bool {
        !matches!(self, Act::Say(_))
    }
}

pub const ADDRESS_LABEL: &str = "Address";
pub const CODE_LABEL: &str = "Pairing code from the other computer";

/// The page's own state: its fields and the control that has the keyboard.
pub struct Ui {
    pub link: Link,
    pub address: Field,
    pub code: Field,
    pub at: Option<Act>,
    /// The keyboard is in use: show where it is.
    pub ring: bool,
    /// Scroll so that these are on screen.
    pub show: Vec<Act>,
    joined: u32,
    noted: Option<(Place, String)>,
    peers: Vec<Peer>,
    invited: bool,
    seen: u64,
    second: u64,
}

impl Ui {
    pub fn new(link: Link) -> Self {
        let s = link.state();
        Self {
            address: Field::default(),
            code: Field::default(),
            at: None,
            ring: false,
            show: Vec::new(),
            joined: s.joined,
            noted: s.note,
            peers: s.peers,
            invited: s.invite.is_some(),
            seen: link.seq(),
            second: 0,
            link,
        }
    }

    pub fn field(&self, a: Act) -> &Field {
        if a == Act::Address { &self.address } else { &self.code }
    }

    pub fn field_mut(&mut self, a: Act) -> &mut Field {
        if a == Act::Address {
            &mut self.address
        } else {
            &mut self.code
        }
    }

    /// The field being typed in.
    pub fn typing(&self) -> Option<Act> {
        self.at.filter(|a| a.is_field())
    }

    /// Something changed since the last call, or the countdown moved: draw
    /// again. A new invitation and a new sentence are scrolled to.
    pub fn changed(&mut self) -> bool {
        let seq = self.link.seq();
        let mut changed = seq != self.seen;
        if changed {
            self.seen = seq;
            let s = self.link.state();
            // A device that joins the list moves the sentence about it.
            if s.note.is_some() && (s.note != self.noted || s.peers != self.peers) {
                self.show = vec![Act::Say(Say::Note)];
            }
            if s.invite.is_some() && !self.invited {
                self.show = vec![Act::Say(Say::Invite), Act::Say(Say::Qr), Act::Cancel];
            }
            if s.joined != self.joined {
                self.address.set("");
                self.code.set("");
            }
            (self.noted, self.invited, self.joined) = (s.note, s.invite.is_some(), s.joined);
            self.peers = s.peers;
        }
        if self.invited {
            let now = unix_now();
            changed |= now != self.second;
            self.second = now;
        }
        changed
    }

    /// The address and the code are complete.
    pub fn can_join(&self) -> bool {
        address(self.address.text()).is_some() && code(self.code.text()).is_some()
    }

    /// The control was clicked, or pressed with the keyboard.
    pub fn press(&mut self, act: Act) {
        self.at = Some(act);
        let s = self.link.state();
        match act {
            Act::Toggle => self.link.send(Cmd::On(!s.enabled)),
            Act::Retry => self.link.send(Cmd::Status),
            Act::Remove(id) if !s.removing.contains(&id) => self.link.send(Cmd::Remove(id)),
            Act::Default(id) if id != s.default => self.link.send(Cmd::Default(id)),
            Act::Pair if !s.opening => self.link.send(Cmd::Invite),
            Act::Cancel => self.link.send(Cmd::Cancel),
            Act::Find => self.link.send(Cmd::Nearby),
            Act::Pick(id) => {
                if let Some(n) = s.nearby.iter().find(|n| n.id == id) {
                    self.address.set(&n.host);
                }
            }
            Act::Join => self.join(&s),
            _ => {}
        }
    }

    fn join(&self, s: &State) {
        let why = match (address(self.address.text()), code(self.code.text())) {
            (Some((host, typed)), Some(code)) => {
                let found = s.nearby.iter().find(|n| n.host == host).map(|n| n.port);
                return self.link.send(Cmd::Join {
                    port: typed.or(found).unwrap_or(PORT),
                    host,
                    code,
                });
            }
            (None, _) => "Type the address of the other computer, or find it on this Wi-Fi.",
            _ => "The pairing code has 16 letters and digits.",
        };
        let mut g = self.link.lock();
        g.s.note = Some((Place::Join, why.into()));
        g.seq += 1;
    }

    /// What a screen reader says for `act`. The sentence that came of it
    /// goes with it, as on the Shortcuts page.
    pub fn name(&self, act: Act, s: &State, now: u64) -> String {
        let on = |on: bool| if on { ", selected" } else { "" };
        let peer = |id: Id| s.peers.iter().find(|p| p.id == id).map_or("", |p| p.name.as_str());
        let invite = s.invite.as_ref();
        let (name, place) = match act {
            Act::Toggle => (
                format!("Work with my other devices: {}", if s.enabled { "On" } else { "Off" }),
                Place::Top,
            ),
            Act::Retry => ("Try again".into(), Place::Top),
            Act::Remove(id) => (format!("Remove {}", peer(id)), Place::Devices),
            Act::Default(None) => (
                format!("Default device: This PC{}", on(s.default.is_none())),
                Place::Devices,
            ),
            Act::Default(Some(id)) => (
                format!("Default device: {}{}", peer(id), on(s.default == Some(id))),
                Place::Devices,
            ),
            Act::Pair => (pair_label(s).into(), Place::Pair),
            Act::Cancel => (cancel_label(invite.map_or(0, |i| i.left(now))).into(), Place::Pair),
            Act::Find => (find_label(s).into(), Place::Join),
            Act::Pick(id) => {
                let Some(n) = s.nearby.iter().find(|n| n.id == id) else {
                    return String::new();
                };
                let picked = address(self.address.text()).is_some_and(|(h, _)| h == n.host);
                (format!("{}, {}{}", n.name, kind_name(&n.kind), on(picked)), Place::Join)
            }
            Act::Join => (join_label(s).into(), Place::Join),
            Act::Address | Act::Code => return self.field(act).text().into(),
            Act::Say(say) => {
                return match say {
                    Say::Note => s.note.as_ref().map(|(_, n)| n.clone()),
                    Say::Invite => invite.map(|i| format!("Pairing code {}", i.code)),
                    Say::Qr => Some("Pairing QR code".into()),
                    Say::Where => invite.map(|i| i.address().replace('\n', ". ")),
                    Say::Left => invite.map(|i| i.time(now)),
                    Say::AddressLabel => Some(ADDRESS_LABEL.into()),
                    Say::CodeLabel => Some(CODE_LABEL.into()),
                }
                .unwrap_or_default();
            }
        };
        match s.note(place).filter(|_| self.at == Some(act)) {
            Some(note) => format!("{name}. {note}"),
            None => name,
        }
    }
}

pub fn pair_label(s: &State) -> &'static str {
    if s.opening {
        "Opening an invitation\u{2026}"
    } else {
        "Pair new device"
    }
}

pub fn find_label(s: &State) -> &'static str {
    if s.searching {
        "Looking\u{2026}"
    } else {
        "Find computers on this Wi-Fi"
    }
}

pub fn join_label(s: &State) -> &'static str {
    if s.joining { "Joining\u{2026}" } else { "Join" }
}

fn cancel_label(left: u64) -> &'static str {
    if left > 0 { "Cancel" } else { "Close" }
}

/// Light modules a QR code needs on each side to scan.
const QUIET: i32 = 4;
/// The QR code's white square is about this wide, in DIPs.
const QR_W: f32 = 180.;

/// Pixels a module of an `n` wide code is drawn with, at `scale`.
fn module_px(n: i32, scale: f32) -> f32 {
    (QR_W * scale / (n + 2 * QUIET) as f32).floor().max(2.)
}

/// The code at (`x`, `y`) on white, quiet zone included: black on white in
/// any theme. Whole pixels, so no module is blurred. Returns its width.
fn paint_qr(cv: &Canvas, qr: &QrCode, x: f32, y: f32) -> f32 {
    let s = cv.scale();
    let m = module_px(qr.size(), s) / s;
    let w = (qr.size() + 2 * QUIET) as f32 * m;
    let (x, y) = ((x * s).round() / s, (y * s).round() / s);
    cv.fill_round(Rect::new(x, y, w, w), 8., style::WHITE);
    for row in 0..qr.size() {
        let mut col = 0;
        while col < qr.size() {
            let run = (col..qr.size()).take_while(|c| qr.get_module(*c, row)).count() as i32;
            if run > 0 {
                let at = |k: i32| (k + QUIET) as f32 * m;
                cv.fill_round(Rect::new(x + at(col), y + at(row), run as f32 * m, m), 0., style::BLACK);
            }
            col += run.max(1);
        }
    }
    w
}

/// The open invitation inside `r` (its height is not used): the QR code,
/// then the code, where this PC is, the time left and Cancel. Returns its
/// height.
pub fn invite_card(cv: &Canvas, g: &Gfx, r: Rect, i: &Invite, now: u64, hits: &mut Hits) -> windows::core::Result<f32> {
    let p = &ON_INK;
    let Rect { x, y, w, .. } = r;
    let mut say = |r: Rect, s: Say| hits.push((r, Hit::Link(Act::Say(s))));
    let (mut tx, mut h) = (x, 0.);
    if let Some(qr) = &i.qr {
        let side = paint_qr(cv, qr, x, y);
        say(Rect::new(x, y, side, side), Say::Qr);
        (tx, h) = (tx + side + 18., side);
    }
    let tw = x + w - tx;
    let mut ty = y;
    for (text, font, color, what) in [
        (i.code.clone(), style::LINK_CODE, p.text, Say::Invite),
        (i.address(), style::NOTE, p.dim, Say::Where),
        (i.time(now), style::NOTE, p.dim, Say::Left),
    ] {
        let t = g.text(&text, font, tw, true)?;
        cv.text(&t, tx, ty, color);
        say(Rect::new(tx, ty, tw, t.h), what);
        ty += t.h + 10.;
    }
    let label = cancel_label(i.left(now));
    let br = Rect::new(tx, ty, widgets::pill_w_pad(g, label, style::ROW, 12.), 26.);
    widgets::button(cv, g, br, label, style::ROW, false, p, 7.)?;
    hits.push((br, Hit::Link(Act::Cancel)));
    Ok(h.max(br.bottom() - y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "ffeeddccbbaa99887766554433221100";
    const NOW: u64 = 1_800_000_000;

    fn peer(id: &str, name: &str, at: i64) -> Value {
        json!({"id": id, "name": name, "kind": "iphone", "role": "phone", "hosts": [], "port": null, "paired_at": at, "last_seen": null})
    }

    fn status(peers: &[Value], invite: Value) -> Value {
        json!({"node": {"id": B, "name": "Studio PC", "kind": "windows"}, "enabled": true, "port": 8767,
               "addresses": ["192.168.1.20", "100.80.0.2"], "default_target": null, "peers": peers, "invite": invite})
    }

    fn invitation() -> Value {
        json!({"code": "ABCD-EFGH-JKMN-PQRS", "port": 8767, "addresses": ["192.168.1.20"], "pin": "00", "name": "Studio PC",
               "expires": NOW + 600, "link": "flick://link/pair?h=192.168.1.20&p=8767&c=ABCD-EFGH-JKMN-PQRS&f=00&n=Studio%20PC"})
    }

    fn open() -> Value {
        json!({"expires": NOW as f64 + 600.4})
    }

    #[test]
    fn the_status_is_read_and_bad_rows_are_left_out() {
        let mut s = State::default();
        assert!(!s.loaded);
        let bad = json!({"id": "-x", "name": "Bad"});
        let mut v = status(&[peer(A, "Robin's\niPhone", 5), bad, peer(B, "", 6)], Value::Null);
        v["default_target"] = A.into();
        s.finish(&Cmd::Status, Ok(v), NOW);
        assert!(s.loaded && s.enabled && s.invite.is_none());
        assert_eq!(s.addresses, ["192.168.1.20", "100.80.0.2"]);
        assert_eq!(
            s.peers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["Robin'siPhone", "Device"]
        );
        assert_eq!(s.default, Some(s.peers[0].id));
        assert_eq!(format!("{:032x}", s.peers[0].id), A);
        assert_eq!(kind_name(&s.peers[0].kind), "iPhone");
        // Off, and nobody paired.
        s.finish(
            &Cmd::Status,
            Ok(json!({"enabled": false, "peers": [], "addresses": []})),
            NOW,
        );
        assert!(s.loaded && !s.enabled && s.peers.is_empty() && s.default.is_none());
    }

    #[test]
    fn an_error_is_a_plain_sentence_and_junk_is_no_answer() {
        assert_eq!(
            parse(r#"{"error":"wrong pairing code"}"#),
            Err("Wrong pairing code.".into())
        );
        assert_eq!(
            parse(r#"{"error":"Could not reach that device."}"#),
            Err("Could not reach that device.".into())
        );
        for junk in ["", "Traceback (most recent call last)", "[1]", "3", r#"{"error":null}"#] {
            assert_eq!(parse(junk), Err(NO_ANSWER.into()), "{junk}");
        }
        assert!(parse(r#"{"ok":true}"#).is_ok());
    }

    #[test]
    fn a_first_look_that_fails_says_so_and_a_later_one_keeps_the_page() {
        let mut s = State::default();
        s.finish(&Cmd::Status, Err(NO_ANSWER.into()), NOW);
        assert!(s.failed && !s.loaded);
        assert_eq!(s.note(Place::Top), Some(NO_ANSWER));
        s.begin(&Cmd::Status);
        s.note = None;
        s.finish(&Cmd::Status, Ok(status(&[], Value::Null)), NOW);
        assert!(s.loaded && !s.failed);
        s.finish(&Cmd::Status, Err(NO_ANSWER.into()), NOW);
        assert!(s.loaded && !s.failed && s.note.is_none());
    }

    #[test]
    fn addresses_are_trimmed_and_never_a_flag() {
        assert_eq!(address("  192.168.1.20 "), Some(("192.168.1.20".into(), None)));
        assert_eq!(address("192.168.1.20:9000"), Some(("192.168.1.20".into(), Some(9000))));
        assert_eq!(address("studio.local"), Some(("studio.local".into(), None)));
        assert_eq!(address("fe80::1"), Some(("fe80::1".into(), None)));
        for bad in [
            "",
            "   ",
            "-h",
            " --pin",
            "a b",
            "a\tb",
            "host:",
            "host:0",
            "host:70000",
            "host:x",
            ":8767",
        ] {
            assert_eq!(address(bad), None, "{bad}");
        }
        assert_eq!(address(&"a".repeat(254)), None);
    }

    #[test]
    fn a_code_is_exactly_sixteen_letters_or_digits() {
        assert_eq!(code("ABCD-EFGH-JKMN-PQRS").as_deref(), Some("ABCDEFGHJKMNPQRS"));
        assert_eq!(code(" abcd efgh jkmn pqrs ").as_deref(), Some("abcdefghjkmnpqrs"));
        for bad in [
            "",
            "ABCD-EFGH-JKMN-PQR",
            "ABCD-EFGH-JKMN-PQRST",
            "ABCD-EFGH-JKMN-PQR\u{e9}",
            "----------------",
        ] {
            assert_eq!(code(bad), None, "{bad}");
        }
    }

    #[test]
    fn each_command_is_a_list_of_arguments() {
        let id = id(&Value::from(A)).unwrap();
        let of = |c: Cmd| c.args().join("|");
        assert_eq!(of(Cmd::Status), "status");
        assert_eq!((of(Cmd::On(true)), of(Cmd::On(false))), ("on".into(), "off".into()));
        assert_eq!(of(Cmd::Remove(id)), format!("remove|{A}"));
        assert_eq!(
            (of(Cmd::Default(None)), of(Cmd::Default(Some(id)))),
            ("default|local".into(), format!("default|{A}"))
        );
        let join = Cmd::Join {
            host: "192.168.1.5".into(),
            port: 8767,
            code: "ABCDEFGHJKMNPQRS".into(),
        };
        assert_eq!(of(join.clone()), "join|192.168.1.5|ABCDEFGHJKMNPQRS|--port|8767");
        let c = command(Path::new(r"C:\x\python.exe"), &join);
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[..6], ["-I", "-B", "-m", "flick.link", "--json", "join"]);
        assert_eq!(c.get_program(), r"C:\x\python.exe");
    }

    #[test]
    fn the_countdown_runs_to_expired_and_the_card_stays_until_closed() {
        let mut s = State::sample(&status(&[], Value::Null), Some(&invitation()), NOW);
        let i = s.invite.clone().unwrap();
        assert_eq!(i.time(NOW), "Works once, for 10:00 more.");
        assert_eq!(i.time(NOW + 535), "Works once, for 1:05 more.");
        assert_eq!(i.time(NOW + 599), "Works once, for 0:01 more.");
        assert_eq!(i.time(NOW + 600), "This code has expired.");
        assert_eq!(
            (cancel_label(i.left(NOW)), cancel_label(i.left(NOW + 600))),
            ("Cancel", "Close")
        );
        assert!(
            s.waits(NOW) && s.waits(NOW + 602) && !s.waits(NOW + 604),
            "looks stop once it has expired"
        );
        for _ in 0..5 {
            s.finish(&Cmd::Status, Ok(status(&[], Value::Null)), NOW + 601);
        }
        assert!(s.invite.is_some() && s.note.is_none());
        s.begin(&Cmd::Cancel);
        assert!(s.invite.is_none() && !s.waits(NOW));
    }

    #[test]
    fn a_device_that_pairs_shows_up_and_closes_the_invitation() {
        let old = peer(A, "Robin's iPhone", 5);
        let mut s = State::sample(
            &status(std::slice::from_ref(&old), Value::Null),
            Some(&invitation()),
            NOW,
        );
        s.finish(&Cmd::Status, Ok(status(std::slice::from_ref(&old), open())), NOW + 2);
        assert!(s.invite.is_some());
        // The code was just used; the device is stored a moment later.
        s.finish(
            &Cmd::Status,
            Ok(status(std::slice::from_ref(&old), Value::Null)),
            NOW + 4,
        );
        assert!(s.invite.is_some() && s.note.is_none());
        s.finish(
            &Cmd::Status,
            Ok(status(&[old.clone(), peer(B, "Pixel", 9)], Value::Null)),
            NOW + 6,
        );
        assert!(s.invite.is_none());
        assert_eq!(s.note(Place::Pair), Some("Paired with Pixel."));
        assert_eq!(s.peers.len(), 2);
        // The same device again: only the time of pairing is new.
        let mut s = State::sample(&status(&[old], Value::Null), Some(&invitation()), NOW);
        s.finish(
            &Cmd::Status,
            Ok(status(&[peer(A, "Robin's iPhone", 7)], Value::Null)),
            NOW + 2,
        );
        assert_eq!(s.note(Place::Pair), Some("Paired with Robin's iPhone."));
    }

    #[test]
    fn an_invitation_closed_elsewhere_is_said() {
        let mut s = State::sample(&status(&[], Value::Null), Some(&invitation()), NOW);
        for _ in 0..MISSING {
            assert!(s.invite.is_some());
            s.finish(&Cmd::Status, Ok(status(&[], Value::Null)), NOW + 2);
        }
        assert!(s.invite.is_none() && s.note(Place::Pair).unwrap().contains("closed"));
    }

    #[test]
    fn searching_lists_computers_that_are_not_paired_yet() {
        let mut s = State::sample(&status(&[peer(A, "Known", 5)], Value::Null), None, NOW);
        s.begin(&Cmd::Nearby);
        assert!(s.searching);
        assert_eq!(find_label(&s), "Looking\u{2026}");
        let found = json!({"nodes": [
            {"id": A, "name": "Known", "kind": "mac", "hosts": ["192.168.1.4"], "port": 8767},
            {"id": B, "name": "Studio", "kind": "mac", "hosts": ["192.168.1.5", "10.0.0.5"], "port": 9000},
            {"id": "c".repeat(32), "name": "No address", "kind": "mac", "hosts": [], "port": 8767},
            {"id": "d".repeat(32), "name": "Flag", "kind": "mac", "hosts": ["--pin"], "port": 8767}]});
        s.finish(&Cmd::Nearby, Ok(found), NOW);
        assert!(!s.searching && s.searched);
        assert_eq!(
            s.nearby
                .iter()
                .map(|n| (n.name.as_str(), n.host.as_str(), n.port))
                .collect::<Vec<_>>(),
            [("Studio", "192.168.1.5", 9000)]
        );
        s.finish(&Cmd::Nearby, Err(NO_ANSWER.into()), NOW);
        assert!(!s.searched && s.nearby.is_empty() && s.note(Place::Join).is_some());
    }

    #[test]
    fn joining_says_who_it_paired_with_or_why_not() {
        let join = Cmd::Join {
            host: "192.168.1.5".into(),
            port: PORT,
            code: "ABCDEFGHJKMNPQRS".into(),
        };
        let mut s = State::default();
        s.begin(&join);
        assert!(s.joining);
        s.finish(&join, parse(r#"{"error":"wrong pairing code"}"#), NOW);
        assert_eq!(
            (s.joining, s.joined, s.note(Place::Join)),
            (false, 0, Some("Wrong pairing code."))
        );
        s.begin(&join);
        assert!(s.note.is_none());
        s.finish(
            &join,
            Ok(json!({"id": A, "name": "Studio", "kind": "mac", "enabled": true})),
            NOW,
        );
        assert_eq!((s.joined, s.note(Place::Join)), (1, Some("Paired with Studio.")));
    }

    /// Commands answered by `f`, with what was asked, in order.
    fn fake(f: impl Fn(&Cmd) -> Answer + Send + Sync + 'static) -> (Link, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let run = move |c: &Cmd| {
            log.lock().unwrap().push(c.args().join(" "));
            f(c)
        };
        (
            Link {
                shared: Arc::default(),
                run: Some(Arc::new(run)),
            },
            asked,
        )
    }

    fn wait(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn changes_run_in_order_and_are_followed_by_one_look() {
        let on = Arc::new(Mutex::new(false));
        let brain = on.clone();
        let (l, asked) = fake(move |c| {
            std::thread::sleep(Duration::from_millis(20));
            if let Cmd::On(to) = c {
                *brain.lock().unwrap() = *to;
            }
            Ok(json!({"enabled": *brain.lock().unwrap(), "peers": []}))
        });
        for to in [true, false, true] {
            l.send(Cmd::On(to));
            assert_eq!(l.state().enabled, to, "shown at once");
        }
        wait("the look after the changes", || l.state().loaded);
        assert!(l.state().enabled && *on.lock().unwrap());
        assert_eq!(*asked.lock().unwrap(), ["on", "off", "on", "status"]);
    }

    #[test]
    fn a_look_that_began_before_a_change_is_dropped() {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(Some(gate)));
        let first = gate.clone();
        let (l, _) = fake(move |c| match c {
            Cmd::Status => {
                // The first look answers only after the change was made.
                let first = gate.lock().unwrap().take();
                let old = first.is_some_and(|g| g.recv().is_ok());
                Ok(json!({"enabled": !old, "peers": []}))
            }
            _ => Ok(json!({})),
        });
        l.send(Cmd::Status);
        wait("the first look", || first.lock().unwrap().is_none());
        l.send(Cmd::On(true));
        wait("the look after the change", || l.state().loaded);
        go.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(l.state().enabled);
    }

    #[test]
    fn the_page_looks_by_itself_only_while_an_invitation_is_open() {
        let (l, asked) = fake(|c| {
            Ok(match c {
                Cmd::Invite => {
                    let mut v = invitation();
                    v["expires"] = (unix_now() + 600).into();
                    v
                }
                _ => status(&[], json!({"expires": unix_now() + 600})),
            })
        });
        l.send(Cmd::Status);
        wait("the first look", || l.state().loaded);
        l.lock().looked = None;
        l.tick();
        assert_eq!(*asked.lock().unwrap(), ["status"], "no invitation, no looks");
        assert!(!l.busy());
        l.send(Cmd::Invite);
        wait("the invitation", || {
            l.state().invite.is_some() && l.lock().looking.is_none() && !l.lock().changing
        });
        assert!(l.busy());
        let n = asked.lock().unwrap().len();
        l.tick();
        assert_eq!(
            asked.lock().unwrap().len(),
            n,
            "not sooner than every couple of seconds"
        );
        l.lock().looked = Instant::now().checked_sub(POLL);
        l.tick();
        wait("another look", || asked.lock().unwrap().len() == n + 1);
    }

    #[test]
    fn a_command_that_hangs_is_stopped_and_one_that_floods_is_cut() {
        let mut c = Command::new("ping");
        c.args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let t = Instant::now();
        assert!(run(c, Duration::from_millis(300)).unwrap_err().contains("too long"));
        assert!(t.elapsed() < Duration::from_secs(10));
        let mut c = Command::new("cmd");
        c.args(["/d", "/c", "for /l %i in (1,1,60000) do @echo 0123456789"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        assert_eq!(run(c, Duration::from_secs(60)), Err(NO_ANSWER.into()));
    }

    #[test]
    fn join_takes_only_a_good_address_and_code_and_the_port_found_with_it() {
        let (link, asked) = fake(|c| match c {
            Cmd::Join { .. } => Ok(json!({"id": A, "name": "Studio"})),
            _ => Ok(status(&[], Value::Null)),
        });
        let mut ui = Ui::new(link);
        ui.press(Act::Join);
        assert!(
            ui.link
                .state()
                .note(Place::Join)
                .unwrap()
                .starts_with("Type the address")
        );
        ui.address.set(" 192.168.1.5 ");
        ui.code.set("ABCD");
        assert!(!ui.can_join());
        ui.press(Act::Join);
        assert!(
            ui.link
                .state()
                .note(Place::Join)
                .unwrap()
                .contains("16 letters and digits")
        );
        assert!(asked.lock().unwrap().is_empty());
        ui.code.set("ABCD-EFGH-JKMN-PQRS");
        assert!(ui.can_join());
        let found =
            json!({"nodes": [{"id": B, "name": "Studio", "kind": "mac", "hosts": ["192.168.1.5"], "port": 9000}]});
        ui.link.lock().s.finish(&Cmd::Nearby, Ok(found), NOW);
        ui.press(Act::Join);
        wait("the join", || ui.link.state().joined == 1);
        assert_eq!(
            asked.lock().unwrap()[0],
            "join 192.168.1.5 ABCDEFGHJKMNPQRS --port 9000"
        );
        assert!(
            ui.changed() && ui.address.is_empty() && ui.code.is_empty(),
            "joined: the fields are cleared"
        );
        assert_eq!(ui.show, [Act::Say(Say::Note)]);
    }

    #[test]
    fn the_sentence_stays_on_screen_when_the_new_device_is_listed() {
        let mut ui = Ui::new(Link::fixed(State::default()));
        let tell = |ui: &Ui, v: Value| {
            let mut g = ui.link.lock();
            g.s.read(&v, NOW);
            g.seq += 1;
        };
        tell(&ui, status(&[], Value::Null));
        ui.link.lock().s.note = Some((Place::Join, "Paired with Studio.".into()));
        assert!(ui.changed());
        ui.show.clear();
        tell(&ui, status(&[], Value::Null));
        assert!(ui.changed() && ui.show.is_empty(), "nothing moved");
        tell(&ui, status(&[peer(A, "Studio", 5)], Value::Null));
        assert!(ui.changed());
        assert_eq!(ui.show, [Act::Say(Say::Note)]);
    }

    #[test]
    fn screen_readers_hear_names_states_and_the_sentence_that_came_of_it() {
        let mut v = status(&[peer(A, "Robin's iPhone", 5)], Value::Null);
        v["default_target"] = A.into();
        let s = State::sample(&v, Some(&invitation()), NOW);
        let robin = s.peers[0].id;
        let mut ui = Ui::new(Link::fixed(s.clone()));
        let name = |a| ui.name(a, &s, NOW);
        assert_eq!(name(Act::Toggle), "Work with my other devices: On");
        assert_eq!(name(Act::Remove(robin)), "Remove Robin's iPhone");
        assert_eq!(
            name(Act::Default(Some(robin))),
            "Default device: Robin's iPhone, selected"
        );
        assert_eq!(name(Act::Default(None)), "Default device: This PC");
        // The code is said as on the Mac, and nowhere else.
        assert_eq!(name(Act::Say(Say::Invite)), "Pairing code ABCD-EFGH-JKMN-PQRS");
        for a in [
            Act::Say(Say::Qr),
            Act::Say(Say::Where),
            Act::Say(Say::Left),
            Act::Cancel,
            Act::Pair,
        ] {
            assert!(!name(a).contains("ABCD"), "{a:?}");
        }
        let mut s = s;
        s.note = Some((Place::Join, "Wrong pairing code.".into()));
        assert_eq!(ui.name(Act::Join, &s, NOW), "Join");
        ui.at = Some(Act::Join);
        assert_eq!(ui.name(Act::Join, &s, NOW), "Join. Wrong pairing code.");
    }

    #[test]
    fn the_qr_code_has_whole_pixels_and_room_around_it() {
        let s = State::sample(&status(&[], Value::Null), Some(&invitation()), NOW);
        let qr = s.invite.unwrap().qr.unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            let m = module_px(qr.size(), scale);
            assert!(m.fract() == 0. && m >= 2.);
            assert!((qr.size() + 2 * QUIET) as f32 * m <= QR_W * scale);
        }
        // No address, no link: no QR code, and the page says why.
        let mut v = invitation();
        (v["link"], v["addresses"]) = (Value::Null, json!([]));
        let i = State::sample(&status(&[], Value::Null), Some(&v), NOW).invite.unwrap();
        assert!(i.qr.is_none() && i.address().contains("Join Wi-Fi first"));
    }
}
