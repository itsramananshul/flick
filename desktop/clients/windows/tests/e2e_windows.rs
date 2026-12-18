//! End to end on a real Windows desktop (the windows-latest runner): the real
//! backends against the Win32 fixture app and the real brain with a scripted
//! fake model. Private mode, in the foreground (Drive, the only acting
//! mode on Windows): the client reads the fixture's UI Automation tree, the scripted planner types into the Name field and
//! presses the button by element number, and the fixture reports the press.
//! Also: a full-screen frame, and the hooks seeing Esc twice.
//!
//! These inject input and capture the screen, so they only run when
//! FLICK_WINDOWS_E2E=1 (CI sets it); elsewhere they return at once. With
//! it set, the Private-mode test needs FLICK_PYTHON pointing at a Python
//! with the brain installed, and fails without it rather than skipping.
#![cfg(windows)]

use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use flick_client_core::backend::{Accessibility, AxAction, Capture, Frame};
use flick_client_core::owner::Owner;
use flick_client_core::privacy::{self, AxNode, CapturePlan, CaptureScope, TargetBinding, WindowInfo};
use flick_client_core::protocol::{AxElement, BrainEvent, DisplayInfo, Mode};
use flick_client_core::safety::{Decision, InputArbiter};
use flick_client_core::transport::{Incoming, MemTransport, Transport, WsTransport, mem_pair};
use flick_client_core::{Client, ClientConfig};
use flick_windows::{CLIENT_NAME, win};

const SECRET: &str = "fixture-secret-7f3a";

fn enabled() -> bool {
    if std::env::var("FLICK_WINDOWS_E2E").as_deref() != Ok("1") {
        eprintln!("skipped: set FLICK_WINDOWS_E2E=1 on a Windows desktop you can give to the test");
        return false;
    }
    true
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn lines(child: &mut Child) -> Receiver<String> {
    let (tx, rx) = channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

/// The token the test brain takes as its owner's (the app that starts a
/// brain gives it one): its Drive sessions are the owner's.
const OWNER_TOKEN: &str = "e2e0owner0token0for0the0windows0fixture0run";

/// The real brain with the scripted fake model, reading its replies from `script`.
/// Only called once `enabled()`: with FLICK_WINDOWS_E2E=1 a missing
/// FLICK_PYTHON fails the test, so a CI step without it cannot pass by
/// skipping.
fn brain(script: &PathBuf) -> (Proc, String) {
    let python = std::env::var("FLICK_PYTHON")
        .expect("FLICK_WINDOWS_E2E=1 needs FLICK_PYTHON: a Python with the brain installed");
    let root = repo();
    let data = root.join(".scratch").join("fake-brain-windows");
    std::fs::create_dir_all(&data).unwrap();
    let mut child = Command::new(python)
        .arg(root.join("clients").join("scripts").join("fake_brain.py"))
        .args(["--provider", "fake:scripted", "--data-dir"])
        .arg(&data)
        .current_dir(&root)
        .env("FLICK_FAKE_SCRIPT_FILE", script)
        .env("FLICK_OWNER_TOKEN", OWNER_TOKEN)
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("OPENROUTER_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the fake brain");
    let rx = lines(&mut child);
    let line = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("fake brain printed no port");
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .unwrap_or_else(|| panic!("fake brain said {line:?}"))
        .to_string();
    (Proc(child), format!("ws://127.0.0.1:{port}/v1/session"))
}

struct Fixture {
    _proc: Proc,
    pid: u32,
    out: Receiver<String>,
}

fn fixture() -> Fixture {
    fixture_with(&[])
}

/// `cover` or `cover-flick`: the fixture's cover window instead; `titled`: with a title bar.
fn fixture_with(args: &[&str]) -> Fixture {
    fixture_at(env!("CARGO_BIN_EXE_flick-fixture").as_ref(), args)
}

/// The fixture, or a copy of it at another path.
fn fixture_at(exe: &Path, args: &[&str]) -> Fixture {
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the fixture");
    let out = lines(&mut child);
    let ready = out.recv_timeout(Duration::from_secs(10)).expect("fixture not ready");
    let pid = ready
        .strip_prefix("ready pid=")
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("{ready:?}"));
    Fixture {
        _proc: Proc(child),
        pid,
        out,
    }
}

/// Records every tree the real backend returns.
struct RecordingAx {
    inner: Box<dyn Accessibility>,
    trees: Rc<RefCell<Vec<Vec<AxNode>>>>,
    reads: Rc<RefCell<Vec<TargetBinding>>>,
}

impl Accessibility for RecordingAx {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.reads.borrow_mut().push(target);
        let t = self.inner.tree(target, region, frame)?;
        self.trees.borrow_mut().push(t.clone());
        Ok(t)
    }
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        self.inner.act(target, element, action)
    }
}

/// Owner, width and height of one captured frame.
type FrameRecord = (Option<TargetBinding>, u32, u32);

/// Records the owner and size of every frame.
struct RecordingCapture {
    inner: Box<dyn Capture>,
    frames: Rc<RefCell<Vec<FrameRecord>>>,
}

impl Capture for RecordingCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.inner.displays()
    }
    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.inner.display_bounds(display)
    }
    fn windows(&self) -> Vec<WindowInfo> {
        self.inner.windows()
    }
    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let f = self.inner.grab(display, plan)?;
        assert_eq!(&f.jpeg[..2], &[0xFF, 0xD8], "a JPEG");
        self.frames.borrow_mut().push((f.owner, f.width, f.height));
        Ok(f)
    }
}

fn values(nodes: &[AxNode], out: &mut Vec<String>) {
    for n in nodes {
        out.extend(n.value.clone());
        out.extend(n.title.clone());
        out.extend(n.label.clone());
        values(&n.children, out);
    }
}

#[test]
fn private_drive_session_types_and_presses_through_ui_automation() {
    if !enabled() {
        return;
    }
    let script = repo().join(".scratch").join("windows-e2e-script.txt");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "done \"nothing yet\"\n").unwrap();
    let (_brain, url) = brain(&script);
    win::init().unwrap();
    let fx = fixture();

    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);

    // A Drive session (the foreground): typing (SetValue) and pressing
    // (Invoke) by element number.
    let mut b = win::backends(Some(target)).unwrap();
    let trees = Rc::new(RefCell::new(Vec::new()));
    let reads = Rc::new(RefCell::new(Vec::new()));
    let frames = Rc::new(RefCell::new(Vec::new()));
    b.ax = Box::new(RecordingAx {
        inner: b.ax,
        trees: trees.clone(),
        reads: reads.clone(),
    });
    b.capture = Box::new(RecordingCapture {
        inner: b.capture,
        frames: frames.clone(),
    });

    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Drive;
    cfg.owner = Some(Owner {
        token: OWNER_TOKEN.into(),
        nonce: "e2e0nonce0".repeat(4),
    });
    cfg.scope = CaptureScope::Private {
        display: 1,
        binding: target,
        name: "flick-fixture".into(),
    };
    assert_eq!(cfg.platform.as_deref(), Some("windows"));
    let t = WsTransport::connect(&url, Duration::from_secs(5)).unwrap();
    let mut c = Client::new(cfg, t, b);
    c.start(Duration::from_secs(10)).unwrap();
    assert!(c.capture_once().unwrap(), "first Private-mode frame: {:?}", c.log);

    // Number the elements exactly as the client did, then script the planner.
    let (owner, w, h) = *frames.borrow().last().unwrap();
    assert_eq!(owner, Some(target), "Private-mode frames come from the target only");
    let tree = trees.borrow().last().unwrap().clone();
    let (table, _) = privacy::element_table(&tree, target, [w, h]);
    let field = table
        .iter()
        .find(|e| e.role == "field")
        .unwrap_or_else(|| panic!("no field in {table:?}"));
    let button = table
        .iter()
        .find(|e| e.title.as_deref() == Some("Press me"))
        .unwrap_or_else(|| panic!("no button in {table:?}"));
    assert_eq!(
        table.iter().filter(|e| e.role == "field").count(),
        1,
        "the password field is never listed: {table:?}"
    );
    std::fs::write(
        &script,
        format!(
            "type #{} \"hello from flick\"\npress #{}\ndone \"typed and pressed\"\n",
            field.n.unwrap(),
            button.n.unwrap()
        ),
    )
    .unwrap();

    c.send_text("fill in the name and press the button").unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut last = Instant::now();
    loop {
        assert!(
            Instant::now() < deadline,
            "task did not finish: {:?} {:?}",
            c.results,
            c.log
        );
        if let Some(BrainEvent::TaskUpdated(t)) = c.pump(Duration::from_millis(100)).unwrap()
            && t.state == "done"
        {
            break;
        }
        if last.elapsed() > Duration::from_millis(500) {
            c.capture_once().unwrap();
            last = Instant::now();
        }
    }
    let via: Vec<String> = c
        .results
        .iter()
        .map(|r| r.observed.as_ref().map(|o| o["via"].to_string()).unwrap_or_default())
        .collect();
    assert!(c.results.iter().all(|r| r.ok), "{:?}", c.results);
    assert!(via.iter().any(|v| v.contains("ax-type")), "{via:?}");
    assert!(via.iter().any(|v| v.contains("ax-press")), "{via:?}");
    let pressed = fx
        .out
        .recv_timeout(Duration::from_secs(5))
        .expect("the fixture saw no press");
    assert_eq!(pressed, "pressed name=hello from flick");

    // Privacy: the secret never left the client, nothing else was read.
    let mut seen = Vec::new();
    for t in trees.borrow().iter() {
        values(t, &mut seen);
    }
    assert!(
        !seen.iter().any(|v| v.contains(SECRET)),
        "the password field was read: {seen:?}"
    );
    assert!(reads.borrow().iter().all(|r| *r == target));
    assert!(frames.borrow().iter().all(|(o, _, _)| *o == Some(target)));
}

#[test]
fn full_screen_session_types_and_presses_by_element_number() {
    // Element first, whole screen: the client numbers what the screen shows
    // (the window in front, the taskbar), and `type #N` / `press #N` act with
    // real input at the element's centre. The brain is played in memory: a
    // scripted model may not drive a whole screen (scripted_ok).
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    win::front::bring(target).unwrap();

    let (client_end, mut brain) = mem_pair();
    let say = |brain: &mut MemTransport, kind: &str, data: serde_json::Value| {
        let env = serde_json::json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        brain.send_text(env.to_string()).unwrap();
    };
    let next = |brain: &mut MemTransport, kind: &str| loop {
        match brain
            .recv(Duration::from_secs(5))
            .unwrap()
            .expect("the client sent nothing")
        {
            Incoming::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                if v["type"] == kind {
                    break v["data"].clone();
                }
            }
            Incoming::Binary(_) => {}
            Incoming::Closed => panic!("closed"),
        }
    };
    say(
        &mut brain,
        "session.created",
        serde_json::json!({"session": "s_1", "brain": "flick/0.2"}),
    );
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Drive;
    let mut c = Client::new(cfg, client_end, win::backends(None).unwrap());
    c.start(Duration::from_secs(1)).unwrap();
    let read = Instant::now();
    assert!(c.capture_once().unwrap(), "first frame: {:?}", c.log);
    eprintln!("screen e2e: first frame and table in {:?}", read.elapsed());
    let table = next(&mut brain, "ax.elements");
    let elements = table["elements"].as_array().expect("a whole-screen table").clone();
    let find = |f: &dyn Fn(&serde_json::Value) -> bool| {
        elements
            .iter()
            .find(|e| f(e))
            .unwrap_or_else(|| panic!("not in {elements:?}"))["n"]
            .clone()
    };
    let field = find(&|e| e["role"] == "field");
    let button = find(&|e| e["title"] == "Press me");
    assert!(
        elements.iter().any(|e| e["layer"] == "taskbar"),
        "the taskbar is listed: {elements:?}"
    );
    assert!(!table.to_string().contains(SECRET), "the password field was read");
    // TogglePattern.ToggleState reaches the table: the checked checkbox is on.
    let check = elements
        .iter()
        .find(|e| e["title"] == "Remember me")
        .unwrap_or_else(|| panic!("no checkbox in {elements:?}"));
    assert_eq!(
        (&check["role"], &check["value"]),
        (&serde_json::json!("checkbox"), &serde_json::json!("on"))
    );
    let el = |n: &serde_json::Value| serde_json::json!({"table": table["table"], "n": n});
    say(
        &mut brain,
        "computer.commands",
        serde_json::json!({"cmds": [
            {"cmd_id": "c1", "line": format!("type #{field} \"hello from flick\""), "frame_seq": 1, "mode": "drive", "element": el(&field)},
            {"cmd_id": "c2", "line": format!("press #{button}"), "frame_seq": 1, "mode": "drive", "element": el(&button)},
        ]}),
    );
    let acted = Instant::now();
    c.pump(Duration::from_secs(5)).unwrap();
    let results = next(&mut brain, "computer.command.results")["results"].clone();
    eprintln!("screen e2e: type and press in {:?}: {results}", acted.elapsed());
    assert!(results.as_array().unwrap().iter().all(|r| r["ok"] == true), "{results}");
    // The field that has the keyboard is read back after a whole-screen `type #N`.
    assert_eq!(results[0]["observed"]["field_value"], "hello from flick", "{results}");
    let pressed = fx
        .out
        .recv_timeout(Duration::from_secs(5))
        .expect("the fixture saw no press");
    assert_eq!(pressed, "pressed name=hello from flick");
}

#[test]
fn full_screen_click_refuses_a_covered_element_and_never_clicks_flicks_own_window() {
    // Before a whole-screen click the client asks UI Automation what is at
    // the point. Another app's window there: covered_target, nothing posted.
    // A window of Flick's own class there: no cover, and no click on it
    // either; the button is pressed through its pattern.
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) if t.pid == fx.pid => break t,
            Ok(_) | Err(_) if Instant::now() > deadline => panic!("the fixture never showed"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    win::front::bring(target).unwrap();
    let (client_end, mut brain) = mem_pair();
    let say = |brain: &mut MemTransport, kind: &str, data: serde_json::Value| {
        let env = serde_json::json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        brain.send_text(env.to_string()).unwrap();
    };
    let next = |brain: &mut MemTransport, kind: &str| loop {
        match brain
            .recv(Duration::from_secs(5))
            .unwrap()
            .expect("the client sent nothing")
        {
            Incoming::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                if v["type"] == kind {
                    break v["data"].clone();
                }
            }
            Incoming::Binary(_) => {}
            Incoming::Closed => panic!("closed"),
        }
    };
    say(
        &mut brain,
        "session.created",
        serde_json::json!({"session": "s_1", "brain": "flick/0.2"}),
    );
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Drive;
    let mut c = Client::new(cfg, client_end, win::backends(None).unwrap());
    c.start(Duration::from_secs(1)).unwrap();
    assert!(c.capture_once().unwrap(), "first frame: {:?}", c.log);
    let table = next(&mut brain, "ax.elements");
    let elements = table["elements"].as_array().expect("a whole-screen table").clone();
    let button = elements
        .iter()
        .find(|e| e["title"] == "Press me")
        .unwrap_or_else(|| panic!("not in {elements:?}"))["n"]
        .clone();
    let press = |brain: &mut MemTransport, c: &mut Client<MemTransport>, id: &str| {
        say(
            brain,
            "computer.commands",
            serde_json::json!({"cmds": [{"cmd_id": id, "line": format!("press #{button}"), "frame_seq": 1,
                "mode": "drive", "element": {"table": table["table"], "n": button}}]}),
        );
        c.pump(Duration::from_secs(5)).unwrap();
        next(brain, "computer.command.results")["results"][0].clone()
    };

    let cover = fixture_with(&["cover"]);
    std::thread::sleep(Duration::from_millis(300));
    let r = press(&mut brain, &mut c, "c1");
    assert_eq!(r["error"], "covered_target", "{r}");
    assert!(
        fx.out.recv_timeout(Duration::from_millis(500)).is_err(),
        "the covered button was pressed"
    );
    drop(cover);

    let own = fixture_with(&["cover-flick"]);
    std::thread::sleep(Duration::from_millis(300));
    let r = press(&mut brain, &mut c, "c2");
    assert_eq!(r["ok"], true, "{r}");
    assert_ne!(
        r["observed"]["via"], "hid-events",
        "Flick's own window was clicked: {r}"
    );
    let pressed = fx
        .out
        .recv_timeout(Duration::from_secs(5))
        .expect("the button under Flick's window was not pressed");
    assert!(pressed.starts_with("pressed"), "{pressed}");
    assert!(
        own.out.recv_timeout(Duration::from_millis(200)).is_err(),
        "the cover saw input"
    );
    drop(own);
}

#[test]
fn a_query_at_a_point_names_the_title_bar_close_button_and_presses_nothing() {
    // The brain's safety gate asks before a pixel click on a Close button.
    // With no table entry for the point, it asks the client what is there.
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let fx = fixture_with(&["titled"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) if t.pid == fx.pid => break t,
            Ok(_) | Err(_) if Instant::now() > deadline => panic!("the fixture never showed"),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    win::front::bring(target).unwrap();
    let (client_end, mut brain) = mem_pair();
    let say = |brain: &mut MemTransport, kind: &str, data: serde_json::Value| {
        let env = serde_json::json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        brain.send_text(env.to_string()).unwrap();
    };
    let next = |brain: &mut MemTransport, kind: &str| loop {
        match brain
            .recv(Duration::from_secs(5))
            .unwrap()
            .expect("the client sent nothing")
        {
            Incoming::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                if v["type"] == kind {
                    break v["data"].clone();
                }
            }
            Incoming::Binary(_) => {}
            Incoming::Closed => panic!("closed"),
        }
    };
    say(
        &mut brain,
        "session.created",
        serde_json::json!({"session": "s_1", "brain": "flick/0.2"}),
    );
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Drive;
    let mut c = Client::new(cfg, client_end, win::backends(None).unwrap());
    c.start(Duration::from_secs(1)).unwrap();
    assert!(c.capture_once().unwrap(), "first frame: {:?}", c.log);
    let meta = next(&mut brain, "media.frame.meta");
    let table = next(&mut brain, "ax.elements");
    let elements = table["elements"].as_array().expect("a whole-screen table").clone();
    // The title bar's buttons are not in the table: the X from the window rect.
    let (_, window) = win::probe::windows()
        .into_iter()
        .find(|(_, w)| w.owner.pid == fx.pid && w.on_screen)
        .expect("the fixture's window");
    let display = meta["display"].as_u64().unwrap() as u32;
    let region = win::backends(None)
        .unwrap()
        .capture
        .display_bounds(display)
        .expect("display bounds");
    let size = [meta["width"].as_f64().unwrap(), meta["height"].as_f64().unwrap()];
    let [left, top, width, _] = window.rect;
    let x_button = serde_json::json!([
        ((left + width - 30.0 - region[0]) * size[0] / region[2]) as i64,
        ((top + 15.0 - region[1]) * size[1] / region[3]) as i64
    ]);
    let centre = |name: &str| {
        let e = elements
            .iter()
            .find(|e| e["title"] == name || e["id"] == name)
            .unwrap_or_else(|| panic!("{name} not in {elements:?}"));
        let at = |k: &str| e[k].as_i64().unwrap();
        serde_json::json!([at("x") + at("w") / 2, at("y") + at("h") / 2])
    };
    let mut ask = |at: serde_json::Value| {
        say(&mut brain, "ax.query", serde_json::json!({"query_id": "h", "at": at}));
        c.pump(Duration::from_secs(5)).unwrap();
        next(&mut brain, "ax.result")["elements"].clone()
    };
    let close = ask(x_button);
    assert_eq!(close.as_array().map(Vec::len), Some(1), "{close}");
    assert_eq!(close[0]["role"], "button", "{close}");
    assert!(close[0]["title"] == "Close" || close[0]["id"] == "Close", "{close}");
    assert!(close[0].get("dialog").is_none(), "{close}");
    let button = ask(centre("Press me"));
    assert_eq!(button[0]["title"], "Press me", "{button}");
    assert!(
        fx.out.recv_timeout(Duration::from_millis(300)).is_err(),
        "a query pressed something"
    );
    assert!(
        win::find_target("flick-fixture").is_ok_and(|t| t.pid == fx.pid),
        "the fixture closed"
    );
}

#[test]
fn prompts_of_windows_are_marked_by_their_program_and_folder() {
    // Never a real prompt: copies of the fixture in a folder that stands for
    // Windows' own.
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("windows");
    // SAFETY: the e2e tests run one at a time (--test-threads=1).
    unsafe { std::env::set_var("FLICK_TEST_SYSTEM", &root) };
    let cases = [
        // (folder, program, how the fixture looks, system, secret)
        ("System32", "smartscreen", "prompt", true, false),
        ("System32", "msiexec", "titled", true, true), // with a password field
        ("System32", "CredentialUIBroker", "prompt", true, true),
        ("Temp", "smartscreen", "prompt", false, false),
    ];
    for (folder, program, look, system, secret) in cases {
        let case = format!("{folder}/{program} {look}");
        let exe = root.join(folder).join(format!("{program}.exe"));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_flick-fixture"), &exe).unwrap();
        let fx = fixture_at(&exe, &[look]);
        let deadline = Instant::now() + Duration::from_secs(10);
        let target = loop {
            match win::find_target(program) {
                Ok(t) if t.pid == fx.pid => break t,
                _ if Instant::now() > deadline => panic!("{case}: the fixture never showed"),
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        win::front::bring(target).unwrap();
        let mut b = win::backends(None).unwrap();
        let region = b.capture.display_bounds(1).unwrap();
        let frame = [region[2] as u32, region[3] as u32];
        let parts = b.ax.screen(region, frame).unwrap().expect("the whole screen");
        let (table, _) = flick_client_core::privacy::screen_table(&parts, frame);
        let marks = |e: &AxElement| (e.system == Some(true), e.secret == Some(true));
        let (bar, rows): (Vec<_>, Vec<_>) = table.iter().partition(|e| e.layer.as_deref() == Some("taskbar"));
        assert!(bar.iter().all(|e| marks(e) == (false, false)), "{case}: the taskbar is no prompt");
        assert!(rows.iter().all(|e| marks(e) == (system, secret)), "{case}: every row: {rows:?}");
        let button = rows.iter().find(|e| e.title.as_deref() == Some("Press me")).expect("the button");
        let at = (
            region[0] + (button.x + button.w / 2) as f64,
            region[1] + (button.y + button.h / 2) as f64,
        );
        let hit = b.ax.element_at(at, region, frame, None).expect("the button under the point");
        assert_eq!(hit.title.as_deref(), Some("Press me"), "{case}");
        assert_eq!(marks(&hit), (system, secret), "{case}: under the point");
        assert_eq!(hit.dialog.as_deref(), system.then_some("Flick Fixture"), "{case}");
        assert!(fx.out.recv_timeout(Duration::from_millis(200)).is_err(), "{case}: something was pressed");
    }
    // SAFETY: as above.
    unsafe { std::env::remove_var("FLICK_TEST_SYSTEM") };
}

#[test]
fn full_screen_session_lists_an_open_classic_menu_first_and_picks_from_it() {
    // A classic Win32 popup menu (#32768) is a top-level window of the app
    // above the window in front: the table lists it first, as layer `menu`,
    // and `press #N` picks its item with a real click.
    if !enabled() {
        return;
    }
    win::init().unwrap();
    let mut fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    win::front::bring(target).unwrap();
    {
        use std::io::Write;
        let stdin = fx._proc.0.stdin.as_mut().unwrap();
        writeln!(stdin, "menu").unwrap();
        stdin.flush().unwrap();
    }
    assert_eq!(fx.out.recv_timeout(Duration::from_secs(5)).unwrap(), "menu open");
    std::thread::sleep(Duration::from_millis(300)); // the menu's fade-in

    let (client_end, mut brain) = mem_pair();
    let env = |kind: &str, data: serde_json::Value| {
        serde_json::json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data}).to_string()
    };
    brain
        .send_text(env(
            "session.created",
            serde_json::json!({"session": "s_1", "brain": "flick/0.2"}),
        ))
        .unwrap();
    let next = |brain: &mut MemTransport, kind: &str| loop {
        if let Incoming::Text(t) = brain
            .recv(Duration::from_secs(5))
            .unwrap()
            .expect("the client sent nothing")
        {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap();
            if v["type"] == kind {
                break v["data"].clone();
            }
        }
    };
    let mut cfg = ClientConfig::new(CLIENT_NAME);
    cfg.mode = Mode::Drive;
    let mut c = Client::new(cfg, client_end, win::backends(None).unwrap());
    c.start(Duration::from_secs(1)).unwrap();
    assert!(c.capture_once().unwrap(), "first frame: {:?}", c.log);
    let table = next(&mut brain, "ax.elements");
    let elements = table["elements"].as_array().expect("a whole-screen table").clone();
    let n_of = |title: &str| {
        elements
            .iter()
            .find(|e| e["title"] == title)
            .unwrap_or_else(|| panic!("{title} not in {elements:?}"))
    };
    let paste = n_of("Fixture paste");
    assert_eq!(paste["layer"], "menu", "{paste}");
    assert!(
        paste["n"].as_u64() < n_of("Press me")["n"].as_u64(),
        "the menu is listed before the window: {elements:?}"
    );
    brain
        .send_text(env(
            "computer.commands",
            serde_json::json!({"cmds": [{"cmd_id": "c1", "line": format!("press #{}", paste["n"]), "frame_seq": 1,
                "mode": "drive", "element": {"table": table["table"], "n": paste["n"]}}]}),
        ))
        .unwrap();
    c.pump(Duration::from_secs(5)).unwrap();
    let results = next(&mut brain, "computer.command.results")["results"].clone();
    assert!(results.as_array().unwrap().iter().all(|r| r["ok"] == true), "{results}");
    assert_eq!(
        fx.out.recv_timeout(Duration::from_secs(5)).unwrap(),
        "chose Fixture paste"
    );
}

#[test]
fn full_screen_capture_sends_the_primary_display() {
    if !enabled() {
        return;
    }
    // Each step is logged first, so a crash in native code names its call.
    eprintln!("capture e2e: backends");
    win::init().unwrap();
    let mut b = win::backends(None).unwrap();
    let bounds = b.capture.display_bounds(1).unwrap();
    eprintln!("capture e2e: display 1 is {bounds:?}, grabbing");
    let plan = privacy::plan_capture(&CaptureScope::FullScreen { display: 1 }, bounds, &[]).unwrap();
    let f = b.capture.grab(1, &plan).unwrap();
    eprintln!("capture e2e: frame {}x{}", f.width, f.height);
    assert_eq!(&f.jpeg[..2], &[0xFF, 0xD8]);
    assert_eq!(f.owner, None);
    assert!(f.width as f64 <= bounds[2] && f.width <= 1920 && f.height > 0);
}

#[test]
fn the_hooks_see_the_users_escape_twice_and_ignore_the_agents() {
    if !enabled() {
        return;
    }
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_ESCAPE,
    };
    let monitor = win::monitor::Monitor::start().unwrap();
    let esc = |extra: usize| {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_ESCAPE,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: extra,
                },
            },
        };
        let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
        // SAFETY: two initialized keyboard records.
        unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(50));
    };
    // The agent's own Esc (tagged) twice: ignored.
    esc(flick_windows::keys::EXTRA_INFO);
    esc(flick_windows::keys::EXTRA_INFO);
    std::thread::sleep(Duration::from_millis(200));
    let mut a = InputArbiter::new();
    let decisions: Vec<Decision> = monitor.drain().into_iter().map(|e| a.observe(e, true)).collect();
    assert!(!decisions.is_empty(), "the hooks saw nothing");
    assert!(decisions.iter().all(|d| *d == Decision::Ignore), "{decisions:?}");
    // The same keys untagged (as if the user pressed them): Esc twice stops everything.
    esc(0);
    esc(0);
    std::thread::sleep(Duration::from_millis(200));
    let decisions: Vec<Decision> = monitor.drain().into_iter().map(|e| a.observe(e, true)).collect();
    assert!(decisions.contains(&Decision::KillAll), "{decisions:?}");
}

/// The headless runner refuses Drive (runner.rs); this drives the real input backend directly on the runner's desktop.
#[test]
fn drive_holds_are_tracked_released_and_kept_on_the_target() {
    if !enabled() {
        return;
    }
    use flick_client_core::plan::PlannedEvent;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    assert_eq!(target.pid, fx.pid);
    let mut b = win::backends(Some(target)).unwrap();
    // SAFETY: reads key state only.
    let lshift_down = || unsafe { GetAsyncKeyState(0xA0) } < 0;

    // Full screen drive: hold shift, then a second post is not blocked by
    // the agent's own shift (the modifier guard leaves it out).
    let hold = [PlannedEvent::KeyDown { key: "shift".into() }];
    assert_eq!(b.input.post(&hold, Mode::Drive, None).unwrap(), "hid-events");
    assert!(lshift_down());
    assert_eq!(b.input.held(), ["shift"]);
    assert!(
        b.input
            .post(&[PlannedEvent::Sleep { ms: 1 }], Mode::Drive, None)
            .is_ok(),
        "own hold is not the user's"
    );
    // Esc twice, takeover and exit all go through release_all.
    assert_eq!(b.input.release_all().unwrap(), ["shift"]);
    assert!(!lshift_down(), "shift is up again");
    assert!(b.input.held().is_empty());

    // Private mode drive: a point far outside the fixture's window is refused
    // before anything is sent (the fixture sits at 120,120, 440x200).
    let away = [
        PlannedEvent::MouseMove { x: 5.0, y: 5.0 },
        PlannedEvent::MouseDown {
            button: flick_client_core::lines::Button::Left,
        },
    ];
    assert!(
        b.input
            .post(&away, Mode::Drive, Some(target))
            .unwrap_err()
            .contains("off_target_window")
    );
    assert!(b.input.held().is_empty(), "nothing went down");
}

/// A long typed line arrives whole (public #939): it goes in chunks, each
/// read back from the field's caret through UI Automation.
#[test]
fn a_long_typed_line_arrives_whole_and_is_read_back_as_it_goes() {
    if !enabled() {
        return;
    }
    use flick_client_core::lines::Button;
    use flick_client_core::plan::PlannedEvent;
    win::init().unwrap();
    let fx = fixture();
    let deadline = Instant::now() + Duration::from_secs(10);
    let target = loop {
        match win::find_target("flick-fixture") {
            Ok(t) => break t,
            Err(e) if Instant::now() > deadline => panic!("{e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let mut b = win::backends(Some(target)).unwrap();
    let click = |x: f64, y: f64| {
        [
            PlannedEvent::MouseMove { x, y },
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseUp { button: Button::Left },
        ]
    };
    // The Name field (the fixture sits at 120,120; the field at 100,12, 300x26).
    b.input.post(&click(371.0, 146.0), Mode::Drive, Some(target)).unwrap();
    let reader = win::caret::CaretReader::new(target).unwrap();
    let start = reader.read(8).expect("the Name field's caret can be read");
    assert_eq!((start.at, start.before.as_str()), (0, ""));
    let line: String = (0..6)
        .map(|i| format!("line {i}: the quick brown fox jumps over the lazy dog. "))
        .collect();
    let line = line.trim_end();
    b.input
        .post(
            &[PlannedEvent::Unicode { text: line.into() }],
            Mode::Drive,
            Some(target),
        )
        .unwrap();
    let end = reader.read(12).unwrap();
    assert_eq!(end.at, line.chars().count());
    // The button reports the field's text.
    b.input.post(&click(290.0, 247.0), Mode::Drive, Some(target)).unwrap();
    let pressed = fx.out.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(pressed, format!("pressed name={line}"));
}
