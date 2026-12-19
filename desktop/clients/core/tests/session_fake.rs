//! A whole client session against a scripted brain in memory, with the fake
//! OS backends. Nothing on this machine is captured or touched.

use std::time::{Duration, Instant};

use flick_client_core::backend::{AxAction, Hit};
use flick_client_core::fakes::{self, FakeHandles};
use flick_client_core::media;
use flick_client_core::privacy::{AxNode, CaptureScope, FrontApp, ScreenPart, TargetBinding};
use flick_client_core::protocol::*;
use flick_client_core::safety::{ConfirmPolicy, Decision, EVENT_TAG, UserEvent, UserEventKind};
use flick_client_core::transport::{Incoming, MemTransport, Transport, mem_pair};
use flick_client_core::{Client, ClientConfig};
use serde_json::{Value, json};

const APP: TargetBinding = TargetBinding {
    pid: 4242,
    start_time: 1,
};
const T: Duration = Duration::from_millis(200);

struct Brain(MemTransport);

impl Brain {
    fn say(&mut self, kind: &str, data: Value) {
        let env = json!({"type": kind, "id": "evt_b", "session": "s_1", "ts": 1.0, "data": data});
        self.0.send_text(env.to_string()).unwrap();
    }
    /// The next text event from the client (binary frames are returned as `media`).
    fn next(&mut self) -> (String, Value) {
        match self.0.recv(T).unwrap().expect("client sent nothing") {
            Incoming::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap();
                (v["type"].as_str().unwrap().to_string(), v["data"].clone())
            }
            Incoming::Binary(b) => {
                let (kind, ts, seq, _) = media::decode(&b).unwrap();
                ("media".into(), json!({"kind": kind as u8, "ts": ts, "seq": seq}))
            }
            Incoming::Closed => panic!("closed"),
        }
    }
    fn expect(&mut self, kind: &str) -> Value {
        let (k, d) = self.next();
        assert_eq!(k, kind, "{d}");
        d
    }
    fn idle(&mut self) -> bool {
        self.0.recv(Duration::from_millis(20)).unwrap().is_none()
    }
}

fn session(mode: Mode, private: bool) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, handles) = fakes::backends(private.then_some(APP));
    let mut cfg = ClientConfig::new("flick-test/0.1");
    cfg.mode = mode;
    if private {
        cfg.scope = CaptureScope::Private {
            display: 1,
            binding: APP,
            name: "FixtureApp".into(),
        };
    }
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let create = brain.expect("session.create");
    assert_eq!(create["mode"], json!(mode.as_str()));
    (c, brain, handles)
}

fn command(brain: &mut Brain, c: &mut Client<MemTransport>, cmds: Value) -> Vec<Value> {
    brain.say("computer.commands", json!({ "cmds": cmds }));
    c.pump(T).unwrap();
    brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone()
}

fn button(title: &str, rect: [i64; 4], enabled: bool) -> AxNode {
    AxNode {
        role: "button".into(),
        title: Some(title.into()),
        enabled,
        owner: Some(APP),
        rect,
        ..Default::default()
    }
}

#[test]
fn frames_say_they_were_captured_after_the_inputs_before_them() {
    // The brain's settle counts a frame captured after a command's `at` as
    // showing that command, even when the frame beats the acknowledgement.
    let (mut c, mut brain, _h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let first = brain.expect("media.frame.meta")["captured"].as_f64().unwrap();
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"}]),
    );
    let at = r[0]["at"].as_f64().unwrap();
    assert!(first <= at);
    std::thread::sleep(Duration::from_millis(2));
    assert!(c.capture_once().unwrap());
    let ts = brain.expect("media")["ts"].as_f64().unwrap();
    let captured = brain.expect("media.frame.meta")["captured"].as_f64().unwrap();
    assert!(at < captured && captured <= ts, "{at} < {captured} <= {ts}");
}

#[test]
fn commands_inherit_the_batch_frame_unless_they_name_their_own() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    assert_eq!(brain.expect("media")["seq"], 1);
    brain.expect(ev::FRAME_META);
    let mut send = |batch| {
        brain.say(ev::COMMANDS, batch);
        c.pump(T).unwrap();
        brain.expect(ev::COMMAND_RESULTS)["results"].take()
    };

    let results = send(json!({"frame_seq": 1, "cmds": [
        {"cmd_id": "batch", "line": "click 10 20"},
        {"cmd_id": "legacy", "line": "click 10 20", "seq": 99},
        {"cmd_id": "own", "line": "click 10 20", "frame_seq": 0, "seq": 1}
    ]}));
    assert_eq!(results[0]["ok"], true, "{results}");
    assert_eq!(results[0]["observed"]["planned"][0], "mouse_move 10.5 20.5");
    assert_eq!(results[1]["ok"], true);
    assert_eq!(results[2]["error"], "no_frame_mapping");

    let results = send(json!({"frame_seq": 99, "cmds": [
        {"cmd_id": "override", "line": "click 10 20", "frame_seq": 1},
        {"cmd_id": "unavailable", "line": "click 10 20", "seq": 1}
    ]}));
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["error"], "no_frame_mapping");

    let results = send(json!({"cmds": [
        {"cmd_id": "legacy", "line": "click 10 20", "seq": 1},
        {"cmd_id": "missing", "line": "click 10 20"}
    ]}));
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["error"], "no_frame_mapping");
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn full_screen_dry_run_plans_and_posts_nothing() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert!(c.capture_once().unwrap());
    assert_eq!(brain.expect("media")["seq"], json!(1));
    let meta = brain.expect("media.frame.meta");
    assert_eq!((meta["width"].clone(), meta.get("region")), (json!(1280), None));
    assert!(brain.idle(), "no element table without a bound target");
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c2", "line": "type \"hello\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c3", "line": "say \"hi\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c4", "line": "click 640 360", "frame_seq": 99, "mode": "dry-run"},
            {"cmd_id": "c5", "line": "click 640 360", "frame_seq": 1, "mode": "drive"},
            {"cmd_id": "c6", "line": "press #1", "frame_seq": 1, "mode": "dry-run", "element": {"table": "t1", "n": 1}},
        ]),
    );
    assert_eq!(r[0]["observed"]["via"], json!("dry-run"));
    assert_eq!(
        r[0]["observed"]["planned"],
        json!(["mouse_move 640.5 360.5", "mouse_down left", "mouse_up left"])
    );
    assert_eq!(r[1]["observed"]["planned"], json!(["unicode 5 chars"]));
    assert_eq!(r[2]["observed"]["via"], json!("noop"));
    assert_eq!(r[3]["error"], json!("no_frame_mapping"));
    assert!(r[4]["error"].as_str().unwrap().starts_with("bad_command: mode drive"));
    assert_eq!(r[5]["error"], json!("no_target_app"));
    assert!(h.posted.borrow().is_empty(), "dry-run never posts");
    assert!(h.ax_reads.borrow().is_empty(), "no app is read without a target");
}

#[test]
fn confirmations_are_denied_and_queries_never_read_other_apps() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    assert_eq!(c.cfg.confirm, ConfirmPolicy::Deny);
    brain.say(
        "confirm.request",
        json!({"confirm_id": "k1", "cmd_id": "c1", "summary": "press return (send)", "countdown_s": 60}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("confirm.reply"),
        json!({"confirm_id": "k1", "approved": false})
    );
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("ax.result"),
        json!({"query_id": "q1", "app": null, "elements": []})
    );
    assert!(h.ax_reads.borrow().is_empty());
}

#[test]
fn private_background_session_acts_on_the_target_without_the_pointer() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    h.tree.borrow_mut().extend([
        button("Search", [600, 300, 80, 30], true),
        button("Later", [100, 100, 80, 30], false),
    ]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let meta = brain.expect("media.frame.meta");
    assert_eq!(meta["region"], json!([92.0, 92.0, 816.0, 516.0]));
    assert_eq!(meta["windows"], json!(1));
    let table = brain.expect("ax.elements");
    assert_eq!(table["table"], json!("t1"));
    assert_eq!(table["elements"][0]["title"], json!("Search"));
    assert_eq!(table["elements"][1]["enabled"], json!(false));
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    assert_eq!(brain.expect("ax.elements")["unchanged"], json!(true));

    let el = |n| json!({"table": "t1", "n": n});
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "press #1", "frame_seq": 2, "mode": "background", "element": el(1)},
            {"cmd_id": "c2", "line": "type #1 \"Jev\"", "frame_seq": 2, "mode": "background", "element": el(1)},
            {"cmd_id": "c3", "line": "press #2", "frame_seq": 2, "mode": "background", "element": el(2)},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 2, "mode": "background", "element": {"table": "t9", "n": 1}},
            {"cmd_id": "c5", "line": "click 10 10", "frame_seq": 2, "mode": "background"},
        ]),
    );
    assert_eq!(r[0]["observed"]["via"], json!("ax-press"));
    assert_eq!(r[1]["observed"]["via"], json!("ax-insert"));
    assert_eq!(r[2]["error"], json!("element_disabled"));
    assert_eq!(r[3]["error"], json!("stale_target"));
    assert_eq!(r[4]["observed"]["via"], json!("pid-events"));
    assert_eq!(h.acted.borrow().len(), 2);
    assert!(h.posted.borrow().iter().all(|(m, _)| *m == Mode::Background));

    // The element moved: the old table no longer holds.
    h.tree.borrow_mut()[0].rect = [10, 10, 80, 30];
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c6", "line": "press #1", "frame_seq": 2, "mode": "background", "element": el(1)}]),
    );
    assert_eq!(r[0]["error"], json!("stale_target"));
    // Queries answer with the target's elements only.
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    let res = brain.expect("ax.result");
    assert_eq!(res["app"], json!("FixtureApp"));
    assert_eq!(res["elements"].as_array().unwrap().len(), 2);
    assert!(h.ax_reads.borrow().iter().all(|b| *b == APP));
}

#[test]
fn typed_text_comes_back_with_the_field_value() {
    // Background keys are posted, not waited for; a frame taken right after
    // can still show the field without them. The read-back says what it holds.
    let (mut c, mut brain, h) = session(Mode::Background, true);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    brain.expect("ax.elements");
    *h.field.borrow_mut() = Some(format!("{}Hello from Flick", "x".repeat(300)));
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "type \"Hello from Flick\"", "frame_seq": 1, "mode": "background"},
            {"cmd_id": "c2", "line": "click 10 10", "frame_seq": 1, "mode": "background"},
        ]),
    );
    let value = r[0]["observed"]["field_value"].as_str().unwrap();
    assert!(value.ends_with("Hello from Flick"), "{value}");
    assert_eq!(value.chars().count(), 200 + "Hello from Flick".len());
    assert!(r[1]["observed"].get("field_value").is_none());
    // No field to read: nothing is added.
    *h.field.borrow_mut() = None;
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c3", "line": "type \"x\"", "frame_seq": 1, "mode": "background"}]),
    );
    assert!(r[0]["observed"].get("field_value").is_none());
}

#[test]
fn background_refuses_focus_stealing_element_lines_and_says_why() {
    // #747: in Background mode a focus line, or a press on a text field (which
    // focuses it), would pull the target to the front. The client refuses it
    // before the backend is called, and the refusal goes back to the brain as
    // a failed result with a reason, never dropped.
    let (mut c, mut brain, h) = session(Mode::Background, true);
    let field = AxNode {
        role: "field".into(),
        title: Some("Name".into()),
        enabled: true,
        owner: Some(APP),
        rect: [300, 400, 200, 30],
        ..Default::default()
    };
    h.tree
        .borrow_mut()
        .extend([button("Search", [600, 300, 80, 30], true), field]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    let table = brain.expect("ax.elements");
    assert_eq!(table["elements"][0]["title"], json!("Search"));
    assert_eq!(table["elements"][1]["role"], json!("field"));

    let el = |n| json!({"table": "t1", "n": n});
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "focus #1", "frame_seq": 1, "mode": "background", "element": el(1)},
            {"cmd_id": "c2", "line": "press #2", "frame_seq": 1, "mode": "background", "element": el(2)},
            {"cmd_id": "c3", "line": "focus #2", "frame_seq": 1, "mode": "background", "element": el(2)},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 1, "mode": "background", "element": el(1)},
            {"cmd_id": "c5", "line": "type #2 \"Ada\"", "frame_seq": 1, "mode": "background", "element": el(2)},
        ]),
    );
    assert_eq!(r.len(), 5, "every line gets a result: {r:?}");
    for (i, id) in ["c1", "c2", "c3"].iter().enumerate() {
        assert_eq!(r[i]["cmd_id"], json!(id));
        assert_eq!(r[i]["ok"], json!(false), "{id} is refused: {}", r[i]);
        let why = r[i]["error"].as_str().expect("a refusal carries its reason");
        assert!(why.starts_with("background_focus: "), "{why}");
        assert!(why.contains("Drive mode"), "the reason says what to do instead: {why}");
    }
    // Pressing a button and typing into a field still run in Background.
    assert_eq!(r[3]["observed"]["via"], json!("ax-press"));
    assert_eq!(r[4]["observed"]["via"], json!("ax-insert"));
    let acted = h.acted.borrow();
    assert_eq!(acted.len(), 2, "the refused lines never reached the backend: {acted:?}");
    assert!(acted.iter().all(|(_, a)| *a != AxAction::Focus));
}

#[test]
fn private_capture_stops_for_good_when_the_pid_is_reused() {
    let (mut c, mut brain, h) = session(Mode::DryRun, true);
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    h.alive.borrow_mut().insert(APP.pid, 999); // same pid, another process
    assert!(!c.capture_once().unwrap());
    h.alive.borrow_mut().insert(APP.pid, APP.start_time);
    assert!(!c.capture_once().unwrap(), "latched");
    assert!(brain.idle(), "nothing sent after the guard tripped");
    assert_eq!(*h.grabs.borrow(), 2);
    assert!(c.log.iter().any(|l| l.contains("pid was reused")));
}

#[test]
fn escape_twice_nacks_and_stops_every_later_command() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    let esc = |t| UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    assert_eq!(c.on_user_event(esc(1.0)).unwrap(), Decision::Ignore);
    assert_eq!(c.on_user_event(esc(1.4)).unwrap(), Decision::KillAll);
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "escape", "cmd_ids": [], "released": []})
    );
    assert!(c.stopped());
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1, "mode": "background"}]),
    );
    assert_eq!(r[0]["ok"], json!(false));
    assert!(h.posted.borrow().is_empty());
    assert!(!c.capture_once().unwrap());
}

#[test]
fn guide_mode_refuses_every_acting_command_and_posts_nothing() {
    let (mut c, mut brain, h) = session(Mode::Guide, true);
    h.tree.borrow_mut().push(button("Search", [600, 300, 80, 30], true));
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    let el = json!({"table": "t1", "n": 1});
    // A brain (buggy or compromised) sending acting lines in guide: every one refused here.
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "click 10 10", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c2", "line": "press return", "frame_seq": 1},
            {"cmd_id": "c3", "line": "type \"hi\"", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c4", "line": "press #1", "frame_seq": 1, "mode": "guide", "element": el},
            {"cmd_id": "c5", "line": "focus #1", "frame_seq": 1, "mode": "guide", "element": el},
            {"cmd_id": "c6", "line": "scroll 10 10 0 3", "frame_seq": 1, "mode": "guide"},
            {"cmd_id": "c7", "line": "say \"It is the blue button\"", "frame_seq": 1, "mode": "guide"},
        ]),
    );
    for res in &r[..6] {
        assert_eq!(res["ok"], json!(false), "{res}");
        assert_eq!(res["error"], json!("bad_command: guide mode never acts"), "{res}");
    }
    assert_eq!(r[6]["observed"]["via"], json!("noop"), "say is not input");
    assert!(h.posted.borrow().is_empty(), "nothing posted in guide");
    assert!(h.acted.borrow().is_empty(), "no accessibility action in guide");
}

#[test]
fn windows_private_session_announces_the_selected_display_before_the_first_frame() {
    use flick_client_core::backend::{Capture, Frame};
    use flick_client_core::privacy::{CapturePlan, WindowInfo};

    struct Screens(fakes::FakeCapture);

    impl Capture for Screens {
        fn displays(&self) -> Vec<DisplayInfo> {
            let screen = |id, origin| DisplayInfo {
                id,
                origin,
                ..self.0.display.clone()
            };
            vec![
                screen(1, [0.0, 0.0]),
                screen(3, [1280.0, 0.0]),
                screen(7, [-1280.0, -200.0]),
            ]
        }
        fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
            let d = self.displays().into_iter().find(|d| d.id == display)?;
            Some([d.origin[0], d.origin[1], d.width_pt, d.height_pt])
        }
        fn windows(&self) -> Vec<WindowInfo> {
            vec![WindowInfo {
                owner: APP,
                rect: [-1280.0, -200.0, 1280.0, 800.0],
                on_screen: true,
            }]
        }
        fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
            self.0.grab(display, plan)
        }
    }

    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "test"}));
    let (mut backends, h) = fakes::backends(Some(APP));
    backends.capture = Box::new(Screens(fakes::FakeCapture {
        owner: Some(APP),
        ..Default::default()
    }));
    let mut cfg = ClientConfig::new("flick-windows/0.1");
    cfg.scope = CaptureScope::Private {
        display: 7,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut c = Client::new(cfg, client_end, backends);
    c.start(T).unwrap();
    let create: SessionCreate = serde_json::from_value(brain.expect("session.create")).unwrap();
    assert_eq!(create.displays.iter().map(|d| d.id).collect::<Vec<_>>(), [7, 1, 3]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    let meta = brain.expect("media.frame.meta");
    assert_eq!(meta["display"], 7);
    assert_eq!(meta["region"], json!([-1280.0, -200.0, 1280.0, 800.0]));
    brain.expect("ax.elements");
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "p", "line": "click 10 10", "frame_seq": 1, "mode": "dry-run"}]),
    );
    assert_eq!(r[0]["observed"]["planned"][0], "mouse_move -1269.5 -189.5");
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn each_capture_cycle_reads_the_live_display_layout() {
    // Public #748: a monitor moved after startup. The session refreshes the
    // layout before it reads bounds, so the frame's region follows the
    // monitor instead of the startup coordinates (Private mode found no
    // target window there before).
    use flick_client_core::backend::{Capture, Frame};
    use flick_client_core::privacy::{CapturePlan, WindowInfo};
    use std::cell::Cell;
    use std::rc::Rc;

    struct Moving {
        inner: fakes::FakeCapture,
        /// Where the OS has the monitor now; `live` catches up on refresh.
        os: Rc<Cell<[f64; 2]>>,
        live: [f64; 2],
    }

    impl Capture for Moving {
        fn refresh(&mut self) {
            self.live = self.os.get();
        }
        fn displays(&self) -> Vec<DisplayInfo> {
            vec![DisplayInfo {
                origin: self.live,
                ..self.inner.display.clone()
            }]
        }
        fn display_bounds(&self, _display: u32) -> Option<[f64; 4]> {
            let d = &self.inner.display;
            Some([self.live[0], self.live[1], d.width_pt, d.height_pt])
        }
        fn windows(&self) -> Vec<WindowInfo> {
            // Windows are always read live, as on Windows.
            let o = self.os.get();
            vec![WindowInfo {
                owner: APP,
                rect: [o[0] + 10.0, o[1] + 10.0, 400.0, 300.0],
                on_screen: true,
            }]
        }
        fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
            self.inner.grab(display, plan)
        }
    }

    let os = Rc::new(Cell::new([0.0, 0.0]));
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "test"}));
    let (mut backends, _h) = fakes::backends(Some(APP));
    backends.capture = Box::new(Moving {
        inner: fakes::FakeCapture {
            owner: Some(APP),
            ..Default::default()
        },
        os: os.clone(),
        live: [0.0, 0.0],
    });
    let mut cfg = ClientConfig::new("flick-windows/0.1");
    cfg.scope = CaptureScope::Private {
        display: 1,
        binding: APP,
        name: "FixtureApp".into(),
    };
    let mut c = Client::new(cfg, client_end, backends);
    c.start(T).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    assert_eq!(
        brain.expect("media.frame.meta")["region"],
        json!([2.0, 2.0, 416.0, 316.0])
    );
    brain.expect("ax.elements");

    // The user moves the monitor 1280 points right and 200 down. The
    // window keeps its place on it; the region (8 points of padding)
    // follows.
    os.set([1280.0, 200.0]);
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    assert_eq!(
        brain.expect("media.frame.meta")["region"],
        json!([1282.0, 202.0, 416.0, 316.0])
    );
}

#[test]
fn session_create_carries_the_platform() {
    let (client_end, brain_end) = mem_pair();
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
    let mut c = Client::new(
        ClientConfig::new("flick-windows/0.1"),
        client_end,
        fakes::backends(None).0,
    );
    c.start(Duration::from_secs(1)).unwrap();
    assert_eq!(brain.expect("session.create")["platform"], json!("windows"));
    let (_, mut brain2) = {
        let (client_end, brain_end) = mem_pair();
        let mut b = Brain(brain_end);
        b.say("session.created", json!({"session": "s_2", "brain": "flick/0.2"}));
        let mut c = Client::new(ClientConfig::new("flick-test/0.1"), client_end, fakes::backends(None).0);
        c.start(Duration::from_secs(1)).unwrap();
        (c, b)
    };
    assert_eq!(
        brain2.expect("session.create").get("platform"),
        None,
        "absent means macos"
    );
}

fn drive_session() -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, handles) = fakes::backends(None);
    let mut cfg = ClientConfig::new("flick-test/0.1");
    cfg.mode = Mode::Drive;
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    (c, brain, handles)
}

fn cmd(id: &str, line: &str) -> Value {
    json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "drive"})
}

/// A monitor that hands out one batch of user events per poll, in order.
fn monitor(polls: Vec<Vec<UserEvent>>) -> Box<dyn FnMut() -> Vec<UserEvent>> {
    let mut polls = polls.into_iter();
    Box::new(move || polls.next().unwrap_or_default())
}

const CLICK: UserEvent = UserEvent {
    kind: UserEventKind::MouseDown,
    tag: 0,
    t: 1.0,
};

fn esc(t: f64) -> UserEvent {
    UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    }
}

#[test]
fn escape_twice_releases_what_the_agent_holds() {
    let (mut c, mut brain, h) = drive_session();
    let r = command(
        &mut brain,
        &mut c,
        json!([cmd("c1", "hold control"), cmd("c2", "hold mouse")]),
    );
    assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
    assert_eq!(h.held.borrow().names(), ["control", "mouse_left"]);
    c.on_user_event(esc(1.0)).unwrap();
    // The first Esc while the agent holds keys is already a takeover: it lets go.
    let first = brain.expect("computer.input.nack");
    assert_eq!(first["scope"], json!("user-input"));
    assert_eq!(first["released"], json!(["control", "mouse_left"]));
    assert_eq!(c.on_user_event(esc(1.3)).unwrap(), Decision::KillAll);
    assert_eq!(brain.expect("computer.input.nack")["scope"], json!("escape"));
    assert!(h.held.borrow().is_empty());
    let posted = h.posted.borrow();
    let tail: Vec<String> = posted.iter().rev().take(2).map(|(_, e)| e.to_string()).collect();
    assert_eq!(
        tail,
        ["key_up control", "mouse_up left"],
        "button up, then the key, actually posted"
    );
}

#[test]
fn a_stop_mid_drag_lets_go_where_the_button_went_down() {
    // Esc twice, a takeover or exit while the agent drags: letting go over
    // whatever the pointer was dragged onto would fire it.
    let lines = ["move 10 72", "hold mouse", "move 640 360"];
    for stop in ["esc", "exit"] {
        let (mut c, mut brain, h) = drive_session();
        let batch: Vec<Value> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| cmd(&format!("c{i}"), l))
            .collect();
        let r = command(&mut brain, &mut c, json!(batch));
        assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
        let down = h.posted.borrow()[0].1.to_string(); // the move before the button went down
        if stop == "esc" {
            c.on_user_event(esc(1.0)).unwrap();
        } else {
            drop(c);
        }
        let posted = h.posted.borrow();
        let tail: Vec<String> = posted.iter().rev().take(2).rev().map(|(_, e)| e.to_string()).collect();
        assert_eq!(tail, [down.as_str(), "mouse_up left"], "{stop}");
        assert!(h.held.borrow().is_empty());
    }
    // The brain's own `release all` ends the drag where the pointer is.
    let (mut c, mut brain, h) = drive_session();
    let mut batch: Vec<Value> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| cmd(&format!("c{i}"), l))
        .collect();
    batch.push(cmd("c9", "release all"));
    command(&mut brain, &mut c, json!(batch));
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert_eq!(posted.len(), 4, "{posted:?}"); // no move back
    assert_eq!(posted[3], "mouse_up left");
}

#[test]
fn takeover_fires_while_a_batch_runs_and_the_rest_never_runs() {
    let (mut c, mut brain, h) = drive_session();
    // Nothing before c1; the user clicks before c2.
    c.set_user_monitor(monitor(vec![vec![], vec![CLICK]]));
    brain.say(
        "computer.commands",
        json!({"cmds": [cmd("c1", "hold shift"), cmd("c2", "press a"), cmd("c3", "press b")]}),
    );
    c.pump(T).unwrap();
    let nack = brain.expect("computer.input.nack");
    assert_eq!(
        nack,
        json!({"scope": "user-input", "cmd_ids": ["c2", "c3"], "released": ["shift"]})
    );
    let results = brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(results[0]["ok"], json!(true));
    for r in &results[1..] {
        assert_eq!(r["error"], json!("bad_command: interrupted by the user"));
    }
    let keys: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert_eq!(
        keys,
        ["key_down shift", "key_up shift"],
        "c2 and c3 never posted, shift let go"
    );
}

#[test]
fn escape_twice_mid_batch_stops_before_the_next_command_in_any_mode() {
    // Background: takeover is off, Esc twice still stops the batch at once.
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    c.set_user_monitor(monitor(vec![vec![], vec![esc(1.0), esc(1.2)]]));
    let bg = |id: &str, n: u32| json!({"cmd_id": id, "line": format!("click {n} {n}"), "frame_seq": 1, "mode": "background"});
    brain.say(
        "computer.commands",
        json!({"cmds": [bg("c1", 10), bg("c2", 20), bg("c3", 30)]}),
    );
    c.pump(T).unwrap();
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "escape", "cmd_ids": ["c2", "c3"], "released": []})
    );
    let results = brain.expect("computer.command.results")["results"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        results.iter().map(|r| r["ok"].as_bool().unwrap()).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert!(c.stopped());
    assert_eq!(h.posted.borrow().len(), 3, "only c1's move, down and up");
    // Every later batch is refused.
    let r = command(&mut brain, &mut c, json!([bg("c4", 40)]));
    assert_eq!(r[0]["error"], json!("bad_command: stopped by the user"));
    assert_eq!(h.posted.borrow().len(), 3);
}

#[test]
fn the_runner_loop_sees_takeover_while_the_agent_holds_a_key() {
    // Between brain messages nothing is in flight; a held key still makes the agent busy.
    let (mut c, mut brain, h) = drive_session();
    command(&mut brain, &mut c, json!([cmd("c1", "hold control")]));
    c.set_user_monitor(monitor(vec![vec![CLICK]]));
    assert_eq!(c.poll_user().unwrap(), Decision::Interrupt);
    assert_eq!(brain.expect("computer.input.nack")["released"], json!(["control"]));
    assert!(h.held.borrow().is_empty());
    // Nothing held, nothing in flight: a click is the user's own business.
    c.set_user_monitor(monitor(vec![vec![CLICK]]));
    assert_eq!(c.poll_user().unwrap(), Decision::Ignore);
}

fn label(brain: &mut Brain, c: &mut Client<MemTransport>, text: &str) {
    brain.say("computer.label.updated", json!({ "label": text }));
    c.pump(T).unwrap();
}

fn moved(x: i32, t: f64) -> UserEvent {
    UserEvent {
        kind: UserEventKind::MouseMoveTo { x, y: 500 },
        tag: 0,
        t,
    }
}

#[test]
fn the_user_takes_over_while_the_brain_plans_or_waits() {
    // Nothing queued, nothing held: the brain thinks, or waits for a page.
    let key = UserEvent {
        kind: UserEventKind::KeyDown { escape: false },
        ..CLICK
    };
    for (during, input) in [
        ("Thinking", vec![moved(100, 1.0), moved(106, 1.05), moved(112, 1.1)]),
        ("Working", vec![moved(100, 1.0), moved(106, 1.05), moved(112, 1.1)]),
        ("Thinking", vec![key]),
        ("Working", vec![CLICK]),
        ("Thinking", vec![esc(1.0)]),
    ] {
        let (mut c, mut brain, h) = drive_session();
        label(&mut brain, &mut c, during);
        c.set_user_monitor(monitor(vec![input.clone(), vec![CLICK]]));
        assert_eq!(c.poll_user().unwrap(), Decision::Interrupt, "{during} {input:?}");
        assert_eq!(
            brain.expect("computer.input.nack"),
            json!({"scope": "user-input", "cmd_ids": [], "released": []})
        );
        // Once per task: the hand goes on moving and nothing more is sent.
        assert_eq!(c.poll_user().unwrap(), Decision::Ignore);
        // Planned before the brain heard of it: never runs, also when a late
        // label says the task still works.
        label(&mut brain, &mut c, "Working");
        brain.say("computer.commands", json!({"cmds": [cmd("late", "press a")]}));
        c.pump(T).unwrap();
        c.pump(Duration::ZERO).unwrap();
        assert!(h.posted.borrow().is_empty());
        assert!(brain.idle());
        // "Go on": the same task acts again, and the user can take over again.
        label(&mut brain, &mut c, "Paused");
        label(&mut brain, &mut c, "Thinking");
        assert!(command(&mut brain, &mut c, json!([cmd("c1", "press a")]))[0]["ok"] == json!(true));
        assert_eq!(c.on_user_event(CLICK).unwrap(), Decision::Interrupt);
        brain.expect("computer.input.nack");
        // An instant command is tried once more after a bump: the brain says
        // Listening, not Paused, and sends it again.
        label(&mut brain, &mut c, "Listening");
        assert!(command(&mut brain, &mut c, json!([cmd("c2", "press a")]))[0]["ok"] == json!(true));
    }
}

#[test]
fn takeover_hides_late_questions_and_accepts_an_instant_retry_after_listening() {
    let (mut c, mut brain, h) = drive_session();
    c.enable_interactive_confirmations();
    label(&mut brain, &mut c, "Thinking");
    assert_eq!(c.on_user_event(CLICK).unwrap(), Decision::Interrupt);
    brain.expect("computer.input.nack");
    brain.say(
        "confirm.request",
        json!({"confirm_id":"late","summary":"Close tab","countdown_s":60}),
    );
    assert!(c.pump(T).unwrap().is_none());
    assert!(c.answer_confirmation("late", true).is_err());
    let batch = json!({"cmds":[cmd("retry", "press a")]});
    brain.say("computer.commands", batch.clone());
    assert!(c.pump(T).unwrap().is_none());
    assert!(h.posted.borrow().is_empty());
    assert!(brain.idle());
    label(&mut brain, &mut c, "Listening");
    brain.say("computer.commands", batch);
    c.pump(T).unwrap();
    assert!(!h.posted.borrow().is_empty());
}

#[test]
fn approval_click_is_drained_before_resuming_but_next_click_pauses() {
    let (mut c, mut brain, _) = drive_session();
    c.cfg.platform = Some("linux".into());
    c.enable_interactive_confirmations();
    label(&mut brain, &mut c, "Thinking");
    brain.say(
        "confirm.request",
        json!({"confirm_id":"yes","summary":"Continue?","countdown_s":60}),
    );
    c.pump(Duration::from_secs(1)).unwrap();
    c.set_user_monitor(monitor(vec![
        vec![moved(1, 0.1), moved(21, 0.12), moved(45, 0.14), CLICK],
        vec![CLICK],
    ]));
    c.answer_confirmation("yes", true).unwrap();
    assert_eq!(brain.expect("confirm.reply")["approved"], true);
    assert_eq!(c.poll_user().unwrap(), Decision::Interrupt);
}

#[test]
fn small_bumps_and_flicks_own_input_never_pause_a_planning_task() {
    let (mut c, mut brain, _h) = drive_session();
    label(&mut brain, &mut c, "Thinking");
    let ours = |kind| UserEvent {
        kind,
        tag: EVENT_TAG,
        t: 3.0,
    };
    c.set_user_monitor(monitor(vec![
        // A resting hand: many events, hardly any way.
        (0..12).map(|i| moved(100 + i % 3, 1.0 + 0.02 * f64::from(i))).collect(),
        // Two events are a bump, however far.
        vec![moved(100, 2.0), moved(160, 2.02)],
        vec![
            ours(UserEventKind::MouseDown),
            ours(UserEventKind::KeyDown { escape: false }),
            ours(UserEventKind::MouseMoveTo { x: 900, y: 0 }),
        ],
        // The talk key, a follow-up typed in Flick's own field, a modifier.
        [UserEventKind::OwnShortcut, UserEventKind::Modifier, UserEventKind::KeyUp, UserEventKind::MouseUp]
            .map(|kind| UserEvent { kind, ..CLICK })
            .to_vec(),
    ]));
    for _ in 0..4 {
        assert_eq!(c.poll_user().unwrap(), Decision::Ignore);
    }
    assert!(brain.idle());
    // A resting hand while Flick takes the pointer to a button and back.
    let flick = |x, t| UserEvent {
        tag: EVENT_TAG,
        ..moved(x, t)
    };
    for e in [
        moved(100, 4.0),
        moved(102, 4.02),
        flick(1500, 4.03),
        moved(1502, 4.04),
        moved(1500, 4.06),
        flick(100, 4.07),
        moved(102, 4.08),
    ] {
        assert_eq!(c.on_user_event(e).unwrap(), Decision::Ignore, "{e:?}");
    }
    // The hand really moves meanwhile: that still counts.
    let d: Vec<Decision> = [moved(105, 4.1), flick(1500, 4.11), moved(1504, 4.12), moved(1509, 4.14)]
        .map(|e| c.on_user_event(e).unwrap())
        .to_vec();
    assert!(d.contains(&Decision::Interrupt), "{d:?}");
}

#[test]
fn no_task_a_question_or_guide_mode_is_no_takeover() {
    let sweep = || vec![moved(100, 1.0), moved(140, 1.05), moved(180, 1.1), CLICK];
    let (mut c, mut brain, _h) = drive_session();
    // Before a task, while Allow is asked (the hand goes there), and after it.
    for text in ["Listening", "Waiting for you", "Paused", "Listening"] {
        label(&mut brain, &mut c, text);
        c.set_user_monitor(monitor(vec![sweep()]));
        assert_eq!(c.poll_user().unwrap(), Decision::Ignore, "{text}");
    }
    for mode in [Mode::Guide, Mode::Background] {
        let (mut c, mut brain, _h) = session(mode, true);
        c.capture_once().unwrap();
        while !brain.idle() {}
        label(&mut brain, &mut c, "Thinking");
        c.set_user_monitor(monitor(vec![sweep(), vec![esc(2.0), esc(2.2)]]));
        assert_eq!(c.poll_user().unwrap(), Decision::Ignore, "{mode:?}");
        assert_eq!(c.poll_user().unwrap(), Decision::KillAll, "Esc twice in every mode");
    }
}

#[test]
fn background_mode_never_takes_over_but_esc_twice_still_stops() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    c.capture_once().unwrap();
    while !brain.idle() {}
    c.set_user_monitor(monitor(vec![vec![], vec![CLICK], vec![CLICK]]));
    let bg = |id: &str, line: &str| json!({"cmd_id": id, "line": line, "frame_seq": 1, "mode": "background"});
    let r = command(
        &mut brain,
        &mut c,
        json!([bg("c1", "click 10 10"), bg("c2", "click 20 20")]),
    );
    assert!(
        r.iter().all(|r| r["ok"] == json!(true)),
        "the user keeps working elsewhere: {r:?}"
    );
    assert_eq!(h.posted.borrow().len(), 6);
    c.set_user_monitor(monitor(vec![vec![esc(2.0), esc(2.2)]]));
    assert_eq!(c.poll_user().unwrap(), Decision::KillAll);
    assert!(c.stopped());
}

#[test]
fn a_failed_post_releases_and_so_do_release_all_and_exit() {
    let (mut c, mut brain, h) = drive_session();
    // Windows cuts the post short after the first event of `press control+c`.
    *h.fail_after.borrow_mut() = Some(1);
    let r = command(&mut brain, &mut c, json!([cmd("c1", "press control+c")]));
    assert_eq!(r[0]["ok"], json!(false));
    assert!(h.held.borrow().is_empty(), "control was let go");
    assert!(
        h.released.borrow().contains(&vec!["control".to_string()]),
        "{:?}",
        h.released.borrow()
    );
    assert_eq!(h.posted.borrow().last().unwrap().1.to_string(), "key_up control");
    // `release all` lets go of everything.
    command(&mut brain, &mut c, json!([cmd("c2", "hold shift")]));
    let r = command(&mut brain, &mut c, json!([cmd("c3", "release all")]));
    assert_eq!(r[0]["observed"]["released"], json!(["shift"]));
    // Exit (or an error unwinding the client) lets go too.
    command(&mut brain, &mut c, json!([cmd("c4", "hold option")]));
    drop(c);
    assert_eq!(h.released.borrow().last().unwrap(), &vec!["option".to_string()]);
    assert!(h.held.borrow().is_empty());
}

#[test]
fn open_is_planned_in_dry_run_and_never_leaves_the_target() {
    let open = |name: &str, mode: &str| json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": mode}]);
    let (mut c, mut brain, _) = session(Mode::DryRun, false);
    let r = command(&mut brain, &mut c, open("Notepad", "dry-run"));
    assert_eq!(r[0]["observed"], json!({"via": "dry-run", "planned": ["open"]}));
    let (mut c, mut brain, h) = session(Mode::Background, true);
    let r = command(&mut brain, &mut c, open("Notepad", "background"));
    assert_eq!(r[0]["error"], json!("off_target_app"));
    assert!(h.opened.borrow().is_empty(), "another app is never started");
    // The target itself: found open (the session shares the running app).
    let r = command(&mut brain, &mut c, open("fixtureapp.exe", "background"));
    assert_eq!(
        r[0]["observed"],
        json!({"via": "already-open", "opened_app": "fixtureapp.exe"})
    );
    // A name the launcher knows is the target's (Calculator for CalculatorApp.exe).
    h.aliases.borrow_mut().push("Fixture App".into());
    let r = command(&mut brain, &mut c, open("Fixture App", "background"));
    assert_eq!(r[0]["observed"]["via"], json!("already-open"));
    assert_eq!(
        *h.opened.borrow(),
        vec![
            ("fixtureapp.exe".to_string(), Some(APP)),
            ("Fixture App".to_string(), Some(APP))
        ]
    );
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn open_starts_an_app_by_name_through_the_launcher() {
    // The live Windows run answered every open with "cannot open apps yet".
    // Full screen (Drive): the launcher starts the app by its name.
    let open = |name: &str, mode: &str| json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": mode}]);
    let (mut c, mut brain, h) = session(Mode::Drive, false);
    h.apps.borrow_mut().insert("notepad".into(), "Notepad".into());
    let r = command(&mut brain, &mut c, open("notepad", "drive"));
    assert_eq!(r[0]["ok"], json!(true), "{r:?}");
    assert_eq!(r[0]["observed"], json!({"via": "launch", "opened_app": "Notepad"}));
    let r = command(&mut brain, &mut c, open("Nothing Like It", "drive"));
    assert!(r[0]["error"].as_str().unwrap().starts_with("open_not_found"), "{r:?}");
    assert_eq!(
        *h.opened.borrow(),
        vec![("notepad".to_string(), None), ("Nothing Like It".to_string(), None)]
    );
    // Background without a bound app still acts on nothing, open included.
    let (mut c, mut brain, h2) = session(Mode::Background, false);
    let r = command(&mut brain, &mut c, open("Notepad", "background"));
    assert_eq!(r[0]["error"], json!("no_target_app"));
    assert!(h2.opened.borrow().is_empty());
    assert!(h.posted.borrow().is_empty() && h2.posted.borrow().is_empty());
}

#[test]
fn open_sends_a_web_address_to_the_browser() {
    // "open wikipedia.org" failed on Windows: the launcher took names only.
    let open = |name: &str, mode: &str| json!([{"cmd_id": "c1", "line": format!("open \"{name}\""), "frame_seq": 1, "mode": mode}]);
    // In a whole-screen session, and in a Private one that shares a browser.
    for private in [false, true] {
        let (mut c, mut brain, h) = session(Mode::Drive, private);
        *h.target_browses.borrow_mut() = private;
        for name in ["https://wikipedia.org", "wikipedia.org"] {
            let r = command(&mut brain, &mut c, open(name, "drive"));
            assert_eq!(r[0]["observed"], json!({"via": "launch", "open": "url"}), "{r:?}");
        }
        assert_eq!(*h.links.borrow(), vec!["https://wikipedia.org"; 2]);
        for (name, error) in [
            ("file:///C:/Windows/System32/calc.exe", "open_scheme_refused"),
            ("ms-settings:privacy", "open_scheme_refused"),
            ("javascript:alert(1)", "open_scheme_refused"),
            ("https://example.org --app=x", "open_invalid_url"),
        ] {
            let r = command(&mut brain, &mut c, open(name, "drive"));
            assert!(r[0]["error"].as_str().unwrap().starts_with(error), "{r:?}");
        }
        assert_eq!(h.links.borrow().len(), 2, "a refused address opens nothing");
        assert!(h.posted.borrow().is_empty());
    }
    // A Private session that shares another app opens no browser at all.
    let (mut c, mut brain, h) = session(Mode::Drive, true);
    for name in ["https://wikipedia.org", "wikipedia.org"] {
        let r = command(&mut brain, &mut c, open(name, "drive"));
        assert_eq!(r[0]["error"], json!("off_target_app"));
    }
    assert!(h.links.borrow().is_empty());
    // An installed app whose name reads like a host is the app.
    let (mut c, mut brain, h) = session(Mode::Drive, false);
    h.apps.borrow_mut().insert("paint.net".into(), "Paint.NET".into());
    let r = command(&mut brain, &mut c, open("paint.net", "drive"));
    assert_eq!(r[0]["observed"]["opened_app"], json!("Paint.NET"));
    assert!(h.links.borrow().is_empty());
    // Dry-run only plans it, and an app's name stays an app's name.
    let (mut c, mut brain, h) = session(Mode::DryRun, true);
    let r = command(&mut brain, &mut c, open("https://wikipedia.org", "dry-run"));
    assert_eq!(r[0]["observed"], json!({"via": "dry-run", "planned": ["open"]}));
    let r = command(&mut brain, &mut c, open("Notepad", "dry-run"));
    assert_eq!(r[0]["error"], json!("off_target_app"));
    assert!(h.links.borrow().is_empty());
}

#[test]
fn ctrl_l_fails_when_the_page_keeps_the_keyboard() {
    let press =
        |keys: &str| json!([{"cmd_id": "c1", "line": format!("press {keys}"), "frame_seq": 1, "mode": "drive"}]);
    for private in [false, true] {
        let (mut c, mut brain, h) = session(Mode::Drive, private);
        assert!(c.capture_once().unwrap());
        while !brain.idle() {} // the frame's messages
        let r = command(&mut brain, &mut c, press("ctrl+l"));
        assert_eq!(r[0]["ok"], json!(true), "{r:?}");
        *h.address_missed.borrow_mut() = true;
        for keys in ["control+l", "ctrl+l", "Ctrl+L"] {
            let r = command(&mut brain, &mut c, press(keys));
            let error = r[0]["error"].as_str().unwrap_or_default();
            assert!(error.starts_with("address_bar_missed"), "{keys}: {r:?}");
        }
        // Only that chord asks.
        let r = command(&mut brain, &mut c, press("ctrl+t"));
        assert_eq!(r[0]["ok"], json!(true), "{r:?}");
    }
}

#[test]
fn private_focus_is_scoped_and_names_the_last_command() {
    let (mut c, mut brain, h) = session(Mode::Drive, true);
    *h.focus.borrow_mut() = Some(flick_client_core::protocol::AxFocus {
        role: "menuitem".into(),
        title: "Playlist".into(),
        context: None,
        after_cmd: None,
    });
    c.report_front(front(TargetBinding { pid: 7, start_time: 7 }, "Other"), AT).unwrap();
    assert!(brain.expect("client.state").get("ax_focus").is_none());
    let r = command(&mut brain, &mut c, json!([{
        "cmd_id":"c_1", "line":"press return", "frame_seq":1, "typed_focus":"New Task"
    }]));
    assert_eq!(r[0]["error"], "stale_target");
    assert!(h.posted.borrow().is_empty());
    c.report_front(front(APP, "fixture"), AT).unwrap();
    assert_eq!(brain.expect("client.state")["ax_focus"],
        json!({"role":"menuitem", "title":"Playlist", "after_cmd":"c_1"}));
}

#[test]
fn client_state_never_names_another_app() {
    let (mut c, mut brain, _) = session(Mode::DryRun, true);
    let other = TargetBinding { pid: 7, start_time: 7 };
    c.report_front(front(other, "Bank in Chrome"), AT).unwrap();
    let state = brain.expect("client.state");
    assert_eq!(state["frontmost_app"], Value::Null);
    assert_eq!(state.get("front_is_browser"), None, "nothing about another app");
    c.report_front(front(APP, "fixture"), AT).unwrap();
    assert_eq!(brain.expect("client.state")["frontmost_app"], json!("FixtureApp"));
}

const AT: Point = Point { x: 1.0, y: 2.0 };

fn front(binding: TargetBinding, name: &str) -> Option<FrontApp> {
    Some(FrontApp {
        binding,
        name: name.into(),
        browser: Some(name.contains("Chrome")),
    })
}

#[test]
fn a_whole_screen_session_names_the_app_in_front_when_it_changes() {
    let (mut c, mut brain, h) = session(Mode::Drive, false);
    h.apps.borrow_mut().insert("calculator".into(), "Calculator".into());
    let chrome = TargetBinding { pid: 7, start_time: 7 };
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    let state = brain.expect("client.state");
    assert_eq!(state["frontmost_app"], json!("Google Chrome"));
    assert_eq!(state["drive_consent"], json!(true), "Drive goes on");
    assert_eq!(state["front_is_browser"], json!(true));
    assert_eq!(state.get("sound_playing"), None, "unknown");
    // The same app again is no news; sound starting is.
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert!(brain.idle());
    c.sound_playing = Some(true);
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert_eq!(brain.expect("client.state")["sound_playing"], json!(true));
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert!(brain.idle());
    // While the microphone is on, the same news again and again.
    c.state_every = Some(Duration::from_millis(30));
    std::thread::sleep(Duration::from_millis(40));
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert_eq!(brain.expect("client.state")["sound_playing"], json!(true));
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert!(brain.idle());
    c.state_every = None;
    // `open` from any app; what it brings forward keeps the name it was opened by.
    let open = json!([{"cmd_id": "c1", "line": "open \"Calculator\"", "mode": "drive"}]);
    let r = command(&mut brain, &mut c, open);
    assert_eq!(r[0]["ok"], json!(true), "{r:?}");
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert!(brain.idle(), "not in front yet");
    *h.screen.borrow_mut() = Some(vec![]);
    c.report_front(front(APP, "calc-host"), AT).unwrap();
    let state = brain.expect("client.state");
    assert_eq!(state["frontmost_app"], json!("Calculator"));
    let frame = brain.expect("media");
    brain.expect("media.frame.meta");
    let table = brain.expect("ax.elements");
    assert_eq!(table["frame_seq"], frame["seq"]);
    assert!(table["elements"].is_array());
    assert_eq!(state["front_is_browser"], json!(false));
    c.report_front(None, AT).unwrap();
    let state = brain.expect("client.state");
    assert_eq!(state["frontmost_app"], Value::Null);
    assert_eq!(state.get("front_is_browser"), None, "nothing in front: unknown");
}

#[test]
fn a_wait_holds_back_later_commands_and_the_session_stays_responsive() {
    let (mut c, mut brain, _) = session(Mode::DryRun, false);
    let ids = |v: Value| -> Vec<Value> {
        let results = v["results"].as_array().unwrap();
        results.iter().map(|r| r["cmd_id"].clone()).collect()
    };
    let start = Instant::now();
    let line = |id: &str, line: &str| json!({"cmd_id": id, "line": line});
    brain.say(
        "computer.commands",
        json!({"cmds": [line("c1", "say \"a\""), line("c2", "wait 150"), line("c3", "say \"b\"")]}),
    );
    c.pump(T).unwrap();
    assert_eq!(ids(brain.expect("computer.command.results")), ["c1"]);
    // Frames, queries and more commands are handled while it waits.
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    brain.say("ax.query", json!({"query_id": "q1"}));
    c.pump(T).unwrap();
    brain.expect("ax.result");
    brain.say("computer.commands", json!({"cmds": [line("c4", "say \"c\"")]}));
    c.pump(T).unwrap();
    assert!(brain.idle(), "c4 keeps its place in the queue");
    while c.results.len() < 4 {
        c.pump(Duration::from_secs(5)).unwrap(); // returns when the wait is over, not after 5 s
    }
    let took = start.elapsed();
    assert!(
        took >= Duration::from_millis(150) && took < Duration::from_secs(3),
        "{took:?}"
    );
    assert_eq!(ids(brain.expect("computer.command.results")), ["c2", "c3", "c4"]);
}

#[test]
fn stop_cuts_a_wait_short_and_drops_what_follows() {
    let batch = json!({"cmds": [cmd("c1", "hold shift"), cmd("c2", "wait 60"), cmd("c3", "press a")]});
    let (mut c, mut brain, h) = drive_session();
    brain.say("computer.commands", batch.clone());
    c.pump(T).unwrap();
    brain.expect("computer.command.results");
    assert_eq!(c.on_user_event(CLICK).unwrap(), Decision::Interrupt);
    assert_eq!(
        brain.expect("computer.input.nack"),
        json!({"scope": "user-input", "cmd_ids": ["c2", "c3"], "released": ["shift"]})
    );
    let refused = brain.expect("computer.command.results")["results"].clone();
    assert_eq!(refused[1]["error"], json!("bad_command: interrupted by the user"));

    // The brain ends the task: nothing is sent back, and Shift comes up.
    brain.say("computer.label.updated", json!({"label": "Paused"}));
    c.pump(T).unwrap();
    brain.say("computer.commands", batch);
    c.pump(T).unwrap();
    brain.expect("computer.command.results");
    brain.say("computer.label.updated", json!({"label": "Paused"}));
    std::thread::sleep(Duration::from_millis(80)); // the wait is over too, but the task ended first
    c.pump(T).unwrap();
    c.pump(Duration::ZERO).unwrap();
    assert!(brain.idle());
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    let once = ["key_down shift", "key_up shift"];
    assert_eq!(posted, [once, once].concat(), "never `press a`");
}

#[test]
fn guide_feedback_uses_the_frame_and_table_without_acting() {
    let (mut c, mut brain, h) = session(Mode::Guide, true);
    h.tree.borrow_mut().push(button("Search", [600, 300, 80, 30], true));
    assert!(c.capture_once().unwrap());
    while !brain.idle() {}
    let (tx, rx) = std::sync::mpsc::channel();
    c.set_pointer_observer(move |x, y, text| tx.send((x, y, text)).unwrap());
    command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id":"1", "line":"point 640 315 \"Here\"", "frame_seq":1},
            {"cmd_id":"2", "line":"point #1 \"Search\"", "frame_seq":1, "element":{"n":1,"table":"t1"}},
            {"cmd_id":"3", "line":"point -1 0", "frame_seq":1},
            {"cmd_id":"4", "line":"click 640 315", "frame_seq":1, "mode":"guide"}
        ]),
    );
    let points = rx.try_iter().collect::<Vec<_>>();
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].2, "Here");
    assert_eq!(points[1], (points[0].0, points[0].1, "Search".into()));
}

#[test]
fn interactive_confirmation_is_bound_to_one_request_and_expires() {
    let (mut c, mut brain, _) = session(Mode::Background, true);
    c.enable_interactive_confirmations();
    for yes in [false, true] {
        brain.say(
            "confirm.request",
            json!({"confirm_id":"active","summary":"Close tab","countdown_s":60}),
        );
        c.pump(T).unwrap();
        assert!(brain.idle());
        assert!(c.answer_confirmation("stale", true).is_err());
        c.answer_confirmation("active", yes).unwrap();
        assert_eq!(brain.expect("confirm.reply")["approved"], yes);
        assert!(c.answer_confirmation("active", true).is_err());
    }
}

#[test]
fn an_utterance_streams_audio_then_ends_hands_free_with_the_pointer() {
    let (mut c, mut brain, _) = session(Mode::Guide, false);
    c.send_audio(&[1, 0, 2, 0]).unwrap();
    c.send_audio(&[]).unwrap();
    c.send_audio(&[3, 0]).unwrap();
    for seq in [1, 2] {
        let m = brain.expect("media");
        assert_eq!(
            (m["kind"].as_u64(), m["seq"].as_u64()),
            (Some(2), Some(seq)),
            "PCM16 frames in order"
        );
    }
    c.end_audio(Some((640, -12))).unwrap();
    assert_eq!(
        brain.expect("input.audio.end"),
        json!({"hands_free": true, "pointer": {"x": 640, "y": -12}})
    );
    c.end_audio(None).unwrap();
    assert_eq!(brain.expect("input.audio.end"), json!({"hands_free": true}));
    c.cancel_audio().unwrap();
    assert_eq!(brain.expect("input.audio.end"), json!({"cancel": true}));
    c.on_user_event(esc(0.0)).unwrap();
    c.on_user_event(esc(0.1)).unwrap();
    assert!(c.stopped());
    while !brain.idle() {}
    c.send_audio(&[4, 0]).unwrap();
    assert!(brain.idle(), "nothing is streamed after a stop");
}

/// docs/talk.md: only a client with a microphone names the capability, and it
/// gets the words with the brain's decision.
#[test]
fn a_client_that_talks_names_it_and_reads_the_words_and_the_decision() {
    for talk in [false, true] {
        let (client_end, brain_end) = mem_pair();
        let (backends, _h) = fakes::backends(None);
        let mut cfg = ClientConfig::new("flick-test/0.1");
        cfg.talk = talk;
        let mut brain = Brain(brain_end);
        brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
        let mut c = Client::new(cfg, client_end, backends);
        c.start(Duration::from_secs(1)).unwrap();
        let create = brain.expect("session.create");
        for cap in TALK_CAPABILITIES {
            assert_eq!(create["capabilities"].as_array().unwrap().contains(&json!(cap)), talk);
        }
        brain.say(
            "live.transcript",
            json!({"role": "user", "text": "open safari", "final": true, "decision": "start"}),
        );
        let Some(BrainEvent::Transcript(t)) = c.pump(T).unwrap() else {
            panic!("no transcript")
        };
        assert_eq!((t.text.as_str(), t.is_final), ("open safari", Some(true)));
        assert_eq!(t.decision.as_deref(), Some("start"));
    }
}

#[test]
fn full_access_is_asked_with_the_owner_proof_and_the_brain_must_prove_it_back() {
    use flick_client_core::owner::{self, Owner};
    let token = "t".repeat(64);
    let nonce = "N".repeat(32);
    let start = |reply: Option<String>, confirmations: bool| {
        let (client_end, brain_end) = mem_pair();
        let (backends, _h) = fakes::backends(None);
        let mut cfg = ClientConfig::new("flick-windows/0.2");
        cfg.confirmations = confirmations;
        cfg.owner = Some(Owner {
            token: token.clone(),
            nonce: nonce.clone(),
        });
        let mut brain = Brain(brain_end);
        let mut created = json!({"session": "s_1", "brain": "flick/0.2"});
        if let Some(p) = reply {
            created["owner_proof"] = json!(p);
        }
        brain.say("session.created", created);
        let mut c = Client::new(cfg, client_end, backends);
        let result = c.start(Duration::from_secs(1));
        (result, brain.expect("session.create"))
    };
    // Full access: confirmations off, proven without sending the token.
    let good = owner::proof(&token, owner::BRAIN_ROLE, &nonce);
    let (result, create) = start(Some(good), false);
    assert!(result.is_ok());
    assert_eq!(create["confirmations"], json!(false));
    assert_eq!(create["owner_nonce"], json!(nonce));
    assert_eq!(
        create["owner_proof"],
        json!(owner::proof(&token, owner::APP_ROLE, &nonce))
    );
    assert!(
        !create.to_string().contains(&token),
        "the token never crosses the socket"
    );
    // Auto: the brain's default, so nothing is said about confirmations.
    let (_, create) = start(Some(owner::proof(&token, owner::BRAIN_ROLE, &nonce)), true);
    assert!(create.get("confirmations").is_none());
    // A listener that cannot prove the token is not the brain this app started.
    for reply in [
        None,
        Some("0".repeat(64)),
        Some(owner::proof(&token, owner::APP_ROLE, &nonce)),
    ] {
        let (result, _) = start(reply, false);
        assert!(result.unwrap_err().contains("another program"));
    }
}
#[test]
fn the_element_table_is_read_when_the_screen_changed_and_paced_otherwise() {
    use flick_client_core::session::read_table;
    let s = Duration::from_millis;
    // No table yet: always read.
    assert!(read_table(true, false, None, None));
    // The same picture: the last table stands, unless a change went out unread.
    assert!(!read_table(true, false, Some(s(100)), Some(s(100))));
    assert!(read_table(true, true, None, Some(s(300))));
    // A changed picture right after a command: read every time.
    assert!(read_table(false, false, Some(s(1500)), Some(s(250))));
    // A changed picture with nothing done for a while (a video plays): at
    // most once a second.
    assert!(!read_table(false, false, Some(s(5000)), Some(s(250))));
    assert!(!read_table(false, false, None, Some(s(999))));
    assert!(read_table(false, false, None, Some(s(1000))));
}

#[test]
fn a_command_names_a_frame_from_ten_seconds_of_four_frames_a_second_ago() {
    // Live: with frames at 4 a second, the 16 kept mappings covered 4 s,
    // and a typed URL from an 11 s first turn failed with no_frame_mapping.
    let (mut c, mut brain, _h) = session(Mode::DryRun, false);
    for _ in 0..40 {
        assert!(c.capture_once().unwrap());
        brain.expect("media");
        brain.expect("media.frame.meta");
    }
    let r = command(
        &mut brain,
        &mut c,
        json!([{"cmd_id": "c1", "line": "click 640 360", "frame_seq": 1, "mode": "dry-run"}]),
    );
    assert_eq!(r[0]["ok"], json!(true), "{r:?}");
}

/// A whole-screen drive session whose fake reads a front window and the
/// taskbar; returns the first table's id and its elements by title.
fn screen_session() -> (Client<MemTransport>, Brain, FakeHandles, String, Vec<Value>) {
    let (c, mut brain, h) = screen_client(true);
    let table = brain.expect("ax.elements");
    while !brain.idle() {}
    let id = table["table"].as_str().unwrap().to_string();
    let elements = table["elements"].as_array().unwrap().clone();
    (c, brain, h, id, elements)
}

/// The whole-screen drive session of `screen_session`, after its first frame.
fn screen_client(screen_elements: bool) -> (Client<MemTransport>, Brain, FakeHandles) {
    let (client_end, brain_end) = mem_pair();
    let (backends, h) = fakes::backends(None);
    let field = AxNode {
        role: "field".into(),
        title: Some("Search".into()),
        enabled: true,
        rect: [300, 100, 200, 30],
        ..Default::default()
    };
    let front = AxNode {
        role: "window".into(),
        title: Some("Fixture".into()),
        enabled: true,
        rect: [0, 0, 1280, 760],
        children: vec![button("OK", [100, 100, 80, 30], true), field],
        ..Default::default()
    };
    let bar = AxNode {
        role: "group".into(),
        enabled: true,
        rect: [0, 760, 1280, 40],
        children: vec![button("Start", [0, 760, 48, 40], true)],
        ..Default::default()
    };
    *h.screen.borrow_mut() = Some(vec![
        ScreenPart {
            layer: None,
            roots: vec![front],
            ..Default::default()
        },
        ScreenPart {
            layer: Some("taskbar"),
            roots: vec![bar],
            ..Default::default()
        },
    ]);
    let mut cfg = ClientConfig::new("flick-test/0.1");
    cfg.mode = Mode::Drive;
    cfg.screen_elements = screen_elements;
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
    let mut c = Client::new(cfg, client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    brain.expect("session.create");
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    (c, brain, h)
}

#[test]
fn screen_elements_off_sends_no_whole_screen_table() {
    let (_c, mut brain, _h) = screen_client(false);
    assert!(brain.idle(), "a table was sent with screen elements off");
}

fn element(table: &str, elements: &[Value], id: &str, title: &str, line: &str) -> Value {
    let n = elements
        .iter()
        .find(|e| e["title"] == json!(title))
        .unwrap_or_else(|| panic!("{title} not in {elements:?}"))["n"]
        .clone();
    json!({"cmd_id": id, "line": line.replace("#N", &format!("#{n}")), "frame_seq": 1, "mode": "drive",
           "element": {"table": table, "n": n}})
}

#[test]
fn whole_screen_element_lines_click_the_element_and_read_the_field_back() {
    let (mut c, mut brain, h, t, els) = screen_session();
    *h.field.borrow_mut() = Some("hello".into());
    let r = command(
        &mut brain,
        &mut c,
        json!([
            element(&t, &els, "c1", "OK", "press #N"),
            element(&t, &els, "c2", "Search", "type #N \"hello\""),
            element(&t, &els, "c3", "Start", "press #N"),
        ]),
    );
    assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
    assert_eq!(r[1]["observed"]["field_value"], json!("hello"));
    assert!(r[0]["observed"].get("field_value").is_none());
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert_eq!(
        posted,
        [
            "mouse_move 140.5 115.5",
            "mouse_down left",
            "mouse_up left",
            "mouse_move 400.5 115.5",
            "mouse_down left",
            "mouse_up left",
            "key_down ctrl",
            "key_down a",
            "key_up a",
            "key_up ctrl",
            "unicode 5 chars",
            "mouse_move 24.5 780.5",
            "mouse_down left",
            "mouse_up left",
        ]
    );
    // Each click asked what is at its point first, with the element's layer.
    assert_eq!(
        *h.hits.borrow(),
        [
            (None, (140.5, 115.5)),
            (None, (400.5, 115.5)),
            (Some("taskbar".to_string()), (24.5, 780.5))
        ]
    );
}

#[test]
fn a_covered_whole_screen_element_is_refused_and_nothing_is_posted() {
    let (mut c, mut brain, h, t, els) = screen_session();
    *h.hit.borrow_mut() = Hit::Other;
    let r = command(
        &mut brain,
        &mut c,
        json!([
            element(&t, &els, "c1", "OK", "press #N"),
            element(&t, &els, "c2", "Search", "type #N \"hello\""),
        ]),
    );
    assert_eq!(r[0]["error"], json!("covered_target"), "{r:?}");
    assert_eq!(r[1]["error"], json!("covered_target"), "{r:?}");
    assert!(h.posted.borrow().is_empty());
    assert!(h.acted.borrow().is_empty());
}

#[test]
fn flicks_own_window_over_an_element_is_no_cover_and_is_never_clicked() {
    let (mut c, mut brain, h, t, els) = screen_session();
    *h.hit.borrow_mut() = Hit::Own;
    let r = command(
        &mut brain,
        &mut c,
        json!([
            element(&t, &els, "c1", "OK", "press #N"),
            element(&t, &els, "c2", "Search", "type #N \"hello\""),
        ]),
    );
    assert!(r.iter().all(|r| r["ok"] == json!(true)), "{r:?}");
    assert_eq!(r[0]["observed"]["via"], json!("ax-press"));
    assert_eq!(
        *h.acted.borrow(),
        [
            ("OK".to_string(), AxAction::Press),
            ("Search".to_string(), AxAction::Focus)
        ]
    );
    // No pointer event at all: only the keys, once the field has the keyboard.
    let posted: Vec<String> = h.posted.borrow().iter().map(|(_, e)| e.to_string()).collect();
    assert!(posted.iter().all(|e| !e.starts_with("mouse")), "{posted:?}");
    assert_eq!(posted.last().map(String::as_str), Some("unicode 5 chars"));
}

#[test]
fn a_query_at_a_point_answers_the_element_a_click_there_would_press() {
    // The brain's gate asks before a pixel click on a Close button; it
    // needs to know what is under the point when no table names it.
    let (mut c, mut brain, h) = screen_client(false);
    let close = AxElement {
        role: "button".into(),
        title: Some("Close".into()),
        id: Some("Close".into()),
        x: 1240,
        y: 0,
        w: 40,
        h: 30,
        ..Default::default()
    };
    *h.at.borrow_mut() = Some(close);
    brain.say("ax.query", json!({"query_id": "h1", "at": [1259, 10]}));
    c.pump(T).unwrap();
    let res = brain.expect("ax.result");
    assert_eq!(res["query_id"], json!("h1"));
    assert_eq!(
        res["elements"],
        json!([{"role": "button", "title": "Close", "id": "Close", "x": 1240, "y": 0, "w": 40, "h": 30}])
    );
    let asked = h.asked_at.borrow().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1, None, "the whole screen is shared: any app");
    // Outside the frame: nothing, and nothing is read.
    brain.say("ax.query", json!({"query_id": "h2", "at": [99999, 10]}));
    c.pump(T).unwrap();
    assert_eq!(brain.expect("ax.result")["elements"], json!([]));
    assert_eq!(h.asked_at.borrow().len(), 1);
}

#[test]
fn a_private_query_at_a_point_reads_only_the_target() {
    let (mut c, mut brain, h) = session(Mode::Background, true);
    // No frame yet: no mapping, nothing is read.
    brain.say("ax.query", json!({"query_id": "h0", "at": [10, 10]}));
    c.pump(T).unwrap();
    assert_eq!(brain.expect("ax.result")["elements"], json!([]));
    assert!(h.asked_at.borrow().is_empty());
    assert!(c.capture_once().unwrap());
    brain.expect("media");
    brain.expect("media.frame.meta");
    brain.expect("ax.elements");
    brain.say("ax.query", json!({"query_id": "h1", "at": [10, 10]}));
    c.pump(T).unwrap();
    assert_eq!(brain.expect("ax.result")["elements"], json!([]));
    assert_eq!(h.asked_at.borrow()[0].1, Some(APP), "only the bound target is read");
    assert!(h.ax_reads.borrow().iter().all(|b| *b == APP));
}

#[test]
fn every_session_says_it_answers_queries_at_a_point() {
    let (client_end, brain_end) = mem_pair();
    let (backends, _) = fakes::backends(None);
    let mut brain = Brain(brain_end);
    brain.say("session.created", json!({"session": "s_1", "brain": "flick/0.2"}));
    let mut c = Client::new(ClientConfig::new("flick-test/0.1"), client_end, backends);
    c.start(Duration::from_secs(1)).unwrap();
    let caps = brain.expect("session.create")["capabilities"].clone();
    assert_eq!(caps, json!(["ax.query", "ax.hit"]));
}

#[test]
fn a_key_line_still_runs_after_its_frame_aged_out_but_a_point_does_not() {
    // Live (Windows, 2048): a cold Codex start made turn 1 take 25 s; its
    // frame was gone and even `press left` failed as no_frame_mapping.
    let (mut c, mut brain, _h) = session(Mode::DryRun, false);
    for _ in 0..70 {
        assert!(c.capture_once().unwrap());
        while !brain.idle() {}
    }
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id": "c1", "line": "press left", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c2", "line": "type \"2048\"", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c3", "line": "click 10 10", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c4", "line": "scroll 10 10 0 3", "frame_seq": 1, "mode": "dry-run"},
            {"cmd_id": "c5", "line": "click 10 10", "frame_seq": 70, "mode": "dry-run"},
        ]),
    );
    assert_eq!(r[0]["ok"], json!(true), "{}", r[0]);
    assert_eq!(r[1]["ok"], json!(true), "{}", r[1]);
    assert_eq!(r[2]["error"], json!("no_frame_mapping"), "{}", r[2]);
    assert_eq!(r[3]["error"], json!("no_frame_mapping"), "{}", r[3]);
    assert_eq!(r[4]["ok"], json!(true), "{}", r[4]);
}

#[test]
fn a_held_picture_is_not_sent_and_reported_once_it_lasts() {
    let (mut c, mut brain, h) = session(Mode::Drive, false);
    const WHY: &str = "frame held: focused password field has no bounds";
    *h.picture_held.borrow_mut() = Some(WHY);
    assert_eq!(c.capture_once(), Ok(false), "no error: the session goes on");
    assert!(brain.idle(), "nothing went out");
    assert_eq!(c.frames_held().map(|(why, _)| why), Some(WHY));
    let chrome = TargetBinding { pid: 7, start_time: 7 };
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert_eq!(brain.expect("client.state").get("frames_held"), None, "not yet");
    std::thread::sleep(Duration::from_millis(2050));
    assert_eq!(c.capture_once(), Ok(false));
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    let state = brain.expect("client.state");
    assert_eq!(state["frames_held"], json!(WHY));
    assert!(state["frames_held_since"].as_f64().unwrap() < 1.0, "since the first one");
    *h.picture_held.borrow_mut() = None;
    assert_eq!(c.capture_once(), Ok(true));
    assert_eq!(brain.next().0, "media");
    while !brain.idle() {}
    c.report_front(front(chrome, "Google Chrome"), AT).unwrap();
    assert_eq!(brain.expect("client.state").get("frames_held"), None, "they flow again");
}

#[test]
fn resize_rejects_old_input_but_allows_release_and_new_frame() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    for size in [[1200, 800], [900, 800]] {
        *h.size.borrow_mut() = size;
        assert!(c.capture_once().unwrap());
        brain.expect("media");
        brain.expect("media.frame.meta");
    }
    let r = command(
        &mut brain,
        &mut c,
        json!([
            {"cmd_id":"1","line":"click 10 10","frame_seq":1,"mode":"dry-run"},
            {"cmd_id":"2","line":"press left","frame_seq":1,"mode":"dry-run"},
            {"cmd_id":"3","line":"release all","frame_seq":1,"mode":"dry-run"},
            {"cmd_id":"4","line":"click 10 10","frame_seq":2,"mode":"dry-run"}
        ]),
    );
    assert_eq!(r[0]["error"], "no_frame_mapping");
    assert_eq!(r[1]["error"], "no_frame_mapping");
    assert_eq!(r[2]["ok"], true);
    assert_eq!(r[3]["ok"], true);
}

#[test]
fn menu_query_keeps_its_id_and_new_commands_respect_dry_run() {
    let (mut c, mut brain, h) = session(Mode::DryRun, false);
    brain.say("menus.query", json!({"query_id":"q", "path":["Home"]}));
    c.pump(T).unwrap();
    let answer = brain.expect("menus.result");
    assert_eq!(answer["query_id"], "q");
    assert_eq!(answer["complete"], false);
    let results = command(&mut brain, &mut c, json!([
        {"cmd_id":"m","line":"menu \"Tools > Mark\"","mode":"dry-run"},
        {"cmd_id":"p","line":"media play","mode":"dry-run"},
        {"cmd_id":"s","line":"media stop","mode":"dry-run"}
    ]));
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r["observed"]["via"] == "dry-run"));
    assert!(h.posted.borrow().is_empty());
}

#[test]
fn open_items_require_both_peers_and_pass_the_command_revision() {
    struct Windows(bool);
    impl flick_client_core::backend::Launcher for Windows {
        fn supports_open_items(&self) -> bool { true }
        fn open_items(&mut self, bound: Option<TargetBinding>, local: bool) -> Option<Value> {
            assert!(!local);
            assert_eq!(bound, Some(APP));
            std::mem::take(&mut self.0).then(||json!({"revision":7,"items":[]}))
        }
        fn focus_open(&mut self, revision:Option<u64>, n:u32, bound:Option<TargetBinding>) -> Result<(),String> {
            assert_eq!(bound,Some(APP));
            if revision==Some(7) && n==1 {Ok(())} else {Err("stale_target".into())}
        }
    }
    for enabled in [false,true] {
        let (t,b)=mem_pair();
        let (mut backends,_)=fakes::backends(Some(APP));
        backends.launcher=Box::new(Windows(true));
        let mut cfg=ClientConfig::new("flick-windows/0.3");
        cfg.mode=Mode::Drive;
        cfg.scope=CaptureScope::Private{display:1,binding:APP,name:"Fixture".into()};
        let mut brain=Brain(b);
        brain.say("session.created",json!({"session":"s_1","brain":"fixture","open_items":enabled}));
        let mut c=Client::new(cfg,t,backends);
        c.start(T).unwrap();
        let req=brain.expect("session.create");
        assert!(req["capabilities"].as_array().unwrap().contains(&json!("open.items.v1")));
        if enabled{assert_eq!(brain.expect("open.items")["revision"],7);}
        assert!(brain.idle());
        for rev in [json!(null),json!("7"),json!(6),json!(7)]{
            let results=command(&mut brain,&mut c,json!([{"cmd_id":"cmd","line":"focus_open 1","revision":rev}]));
            assert_eq!(results[0]["ok"], enabled && rev==json!(7));
        }
    }
}
