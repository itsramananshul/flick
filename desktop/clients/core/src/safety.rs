//! Client-side safety: Esc twice stops everything, user input interrupts the
//! agent, the session mode gates every command, and confirmations default to
//! deny. Mirrors `KillSwitch` and `InputArbiter` in the Swift client.

use crate::protocol::Mode;

/// Tag put on every input event the agent posts, so the monitor can tell agent
/// input from the user's. Same value as the Python core and the Swift client.
pub const EVENT_TAG: i64 = 0x05C7_D1FE;

#[derive(Debug, Clone, Default)]
pub struct KillSwitch {
    window_s: f64,
    last_escape: Option<f64>,
    reason: Option<String>,
}

impl KillSwitch {
    pub fn new() -> Self {
        KillSwitch {
            window_s: 1.0,
            last_escape: None,
            reason: None,
        }
    }
    pub fn stopped(&self) -> bool {
        self.reason.is_some()
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
    /// Returns true when this Esc is the second within the window.
    pub fn on_escape(&mut self, t: f64) -> bool {
        if let Some(last) = self.last_escape
            && t - last >= 0.0
            && t - last <= self.window_s
        {
            self.trigger("Esc pressed twice");
            self.last_escape = None;
            return true;
        }
        self.last_escape = Some(t);
        false
    }
    pub fn trigger(&mut self, why: &str) {
        if self.reason.is_none() {
            self.reason = Some(why.to_string());
        }
    }
    pub fn reset(&mut self) {
        self.reason = None;
        self.last_escape = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserEventKind {
    KeyDown {
        escape: bool,
    },
    KeyUp,
    MouseDown,
    MouseUp,
    MouseMove,
    Scroll,
    /// A modifier key alone (Shift, Ctrl, Alt, Win), pressed or released.
    /// Never a takeover: letting go of the talk keys is not the user taking
    /// over (live, it stopped "open Safari" on the Mac).
    Modifier,
    /// A key of one of the client's own shortcuts (the talk key with its
    /// modifiers, and its auto-repeat while held), or a key, click or scroll
    /// in one of its own windows: the user talking to Flick.
    OwnShortcut,
    /// Pointer motion with where it went (physical pixels). Counts only when
    /// it travels `MIN_TRAVEL`, so a resting hand's jitter never stops a task.
    MouseMoveTo {
        x: i32,
        y: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserEvent {
    pub kind: UserEventKind,
    /// The tag the OS reports for the event (`EVENT_TAG` for agent input).
    pub tag: i64,
    pub t: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Ignore,
    /// The user took over: NACK pending commands, release held input.
    Interrupt,
    /// Esc twice: stop everything, end Live, release everything.
    KillAll,
}

/// How long after the user stops speaking to Flick a moving pointer still
/// counts as talking to Flick, in seconds.
pub const AFTER_SPEECH: f64 = 0.5;
/// Straight-line travel (physical pixels) motion needs inside the window
/// before it is the user taking over (`MouseMoveTo`).
pub const MIN_TRAVEL: f64 = 8.0;
const MOVE_WINDOW: f64 = 0.25;
const MOVE_COUNT: usize = 3;

#[derive(Debug, Clone)]
pub struct InputArbiter {
    pub kill: KillSwitch,
    moves: Vec<(f64, Option<(i32, i32)>)>,
    /// Where the pointer was last, moved by the user or by the agent.
    pointer: Option<(i32, i32)>,
    /// Pointer motion before this time (the events' clock) is the user
    /// talking to Flick.
    quiet_until: f64,
}

impl Default for InputArbiter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputArbiter {
    pub fn new() -> Self {
        InputArbiter {
            kill: KillSwitch::new(),
            moves: Vec::new(),
            pointer: None,
            quiet_until: f64::NEG_INFINITY,
        }
    }

    /// The user started (`true`) or stopped speaking to Flick at `t` (the
    /// events' clock). From the start until `AFTER_SPEECH` after the end a
    /// hand moving the mouse is part of talking to Flick. A key, a click or a
    /// scroll still takes over: the microphone stays on, so speech (or a
    /// television) can go on for as long as the task does.
    pub fn speaking(&mut self, on: bool, t: f64) {
        self.quiet_until = if on { f64::INFINITY } else { t + AFTER_SPEECH };
        self.moves.clear();
    }

    pub fn observe(&mut self, e: UserEvent, agent_busy: bool) -> Decision {
        if let UserEventKind::MouseMoveTo { x, y } = e.kind {
            let before = self.pointer.replace((x, y));
            if e.tag == EVENT_TAG
                && let Some((x0, y0)) = before
            {
                // The agent took the pointer to a button. That way is not the
                // user's: without this a hand resting on the mouse, seen on
                // both sides of it, travelled as far as the agent did.
                for (_, at) in &mut self.moves {
                    *at = at.map(|(ax, ay)| (ax + x - x0, ay + y - y0));
                }
            }
        }
        if e.tag == EVENT_TAG {
            return Decision::Ignore;
        }
        if let UserEventKind::KeyDown { escape: true } = e.kind {
            if self.kill.on_escape(e.t) {
                return Decision::KillAll;
            }
            return if agent_busy {
                Decision::Interrupt
            } else {
                Decision::Ignore
            };
        }
        if matches!(e.kind, UserEventKind::Modifier | UserEventKind::OwnShortcut) {
            return Decision::Ignore;
        }
        if e.t < self.quiet_until && matches!(e.kind, UserEventKind::MouseMove | UserEventKind::MouseMoveTo { .. }) {
            self.moves.clear();
            return Decision::Ignore;
        }
        if !agent_busy {
            return Decision::Ignore;
        }
        match e.kind {
            UserEventKind::KeyDown { .. } | UserEventKind::MouseDown | UserEventKind::Scroll => Decision::Interrupt,
            UserEventKind::MouseMove => self.moved(e.t, None),
            UserEventKind::MouseMoveTo { x, y } => self.moved(e.t, Some((x, y))),
            UserEventKind::KeyUp | UserEventKind::MouseUp | UserEventKind::Modifier | UserEventKind::OwnShortcut => {
                Decision::Ignore
            }
        }
    }

    /// Motion takes over at `MOVE_COUNT` events inside `MOVE_WINDOW`; with
    /// positions, only when the oldest to the newest also travel `MIN_TRAVEL`.
    fn moved(&mut self, t: f64, at: Option<(i32, i32)>) -> Decision {
        self.moves.retain(|(m, _)| t - m <= MOVE_WINDOW);
        self.moves.push((t, at));
        if self.moves.len() < MOVE_COUNT {
            return Decision::Ignore;
        }
        let travelled = match (self.moves.first().and_then(|m| m.1), at) {
            (Some((x0, y0)), Some((x1, y1))) => (f64::from(x1 - x0)).hypot(f64::from(y1 - y0)) >= MIN_TRAVEL,
            _ => true,
        };
        if travelled {
            Decision::Interrupt
        } else {
            Decision::Ignore
        }
    }
}

/// What a client without UI answers to `confirm.request`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfirmPolicy {
    #[default]
    Deny,
    Approve,
}

/// May a command with `cmd_mode` run in a session in `session_mode`?
/// Err is the `bad_command` reason sent back.
pub fn check_mode(session_mode: Mode, cmd_mode: Option<Mode>, bound: bool) -> Result<(), String> {
    if let Some(m) = cmd_mode
        && m != session_mode
    {
        return Err(format!(
            "bad_command: mode {} in a {} session",
            m.as_str(),
            session_mode.as_str()
        ));
    }
    match session_mode {
        Mode::DryRun => Ok(()),
        // Defense in depth: the brain never sends acting lines in guide, and
        // the client refuses them anyway (like the Swift Executor).
        Mode::Guide => Err("bad_command: guide mode never acts".into()),
        Mode::Background if !bound => Err("no_target_app".into()),
        Mode::Background => Ok(()),
        Mode::Drive => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(escape: bool, t: f64) -> UserEvent {
        UserEvent {
            kind: UserEventKind::KeyDown { escape },
            tag: 0,
            t,
        }
    }

    #[test]
    fn escape_twice_within_a_second_kills() {
        let mut a = InputArbiter::new();
        assert_eq!(a.observe(key(true, 0.0), false), Decision::Ignore);
        assert_eq!(a.observe(key(true, 1.5), false), Decision::Ignore); // too slow: starts again
        assert_eq!(a.observe(key(true, 2.2), true), Decision::KillAll);
        assert!(a.kill.stopped());
    }

    #[test]
    fn agent_input_is_ignored_and_user_input_interrupts() {
        let mut a = InputArbiter::new();
        let ours = UserEvent {
            kind: UserEventKind::MouseDown,
            tag: EVENT_TAG,
            t: 0.0,
        };
        assert_eq!(a.observe(ours, true), Decision::Ignore);
        assert_eq!(
            a.observe(
                UserEvent {
                    kind: UserEventKind::MouseDown,
                    tag: 0,
                    t: 0.1
                },
                true
            ),
            Decision::Interrupt
        );
        assert_eq!(a.observe(key(false, 0.2), false), Decision::Ignore);
        let mv = |t| UserEvent {
            kind: UserEventKind::MouseMove,
            tag: 0,
            t,
        };
        assert_eq!(a.observe(mv(1.0), true), Decision::Ignore);
        assert_eq!(a.observe(mv(1.1), true), Decision::Ignore);
        assert_eq!(a.observe(mv(1.2), true), Decision::Interrupt);
    }

    fn ev(kind: UserEventKind, t: f64) -> UserEvent {
        UserEvent { kind, tag: 0, t }
    }

    #[test]
    fn the_talk_keys_and_modifiers_never_take_over() {
        let mut a = InputArbiter::new();
        // Ctrl and Alt down, Space held (auto-repeat), then all let go.
        for (i, k) in [
            UserEventKind::Modifier,
            UserEventKind::Modifier,
            UserEventKind::OwnShortcut,
            UserEventKind::OwnShortcut,
            UserEventKind::OwnShortcut,
            UserEventKind::Modifier,
            UserEventKind::Modifier,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(a.observe(ev(k, i as f64 * 0.05), true), Decision::Ignore);
        }
        // A typed key still takes over.
        assert_eq!(a.observe(key(false, 1.0), true), Decision::Interrupt);
    }

    #[test]
    fn a_moving_pointer_while_speaking_is_talking_to_flick_and_the_rest_takes_over() {
        let mut a = InputArbiter::new();
        let sweep = |a: &mut InputArbiter, t: f64| {
            (0..5)
                .map(|i| a.observe(ev(UserEventKind::MouseMoveTo { x: i * 40, y: 0 }, t + f64::from(i) * 0.02), true))
                .any(|d| d == Decision::Interrupt)
        };
        a.speaking(true, 10.0);
        assert!(!sweep(&mut a, 10.5));
        assert_eq!(a.observe(ev(UserEventKind::MouseDown, 11.0), true), Decision::Interrupt);
        assert_eq!(a.observe(ev(UserEventKind::Scroll, 11.1), true), Decision::Interrupt);
        assert_eq!(a.observe(key(false, 11.2), true), Decision::Interrupt);
        a.speaking(false, 12.0);
        assert!(!sweep(&mut a, 12.1), "inside the 0.5 s after");
        assert!(sweep(&mut a, 12.6));
        // Esc twice works while speaking.
        let mut a = InputArbiter::new();
        a.speaking(true, 0.0);
        assert_eq!(a.observe(key(true, 1.0), true), Decision::Interrupt);
        assert_eq!(a.observe(key(true, 1.2), true), Decision::KillAll);
    }

    #[test]
    fn pointer_motion_must_travel_to_take_over() {
        let mut a = InputArbiter::new();
        let at = |x, t| ev(UserEventKind::MouseMoveTo { x, y: 300 }, t);
        // A resting hand: three events, 3 px.
        assert_eq!(a.observe(at(100, 1.0), true), Decision::Ignore);
        assert_eq!(a.observe(at(102, 1.05), true), Decision::Ignore);
        assert_eq!(a.observe(at(103, 1.1), true), Decision::Ignore);
        // A real move: 40 px within the window.
        let mut a = InputArbiter::new();
        assert_eq!(a.observe(at(100, 2.0), true), Decision::Ignore);
        assert_eq!(a.observe(at(120, 2.05), true), Decision::Ignore);
        assert_eq!(a.observe(at(140, 2.1), true), Decision::Interrupt);
    }

    #[test]
    fn modes_gate_commands() {
        assert!(check_mode(Mode::DryRun, Some(Mode::DryRun), false).is_ok());
        assert!(check_mode(Mode::DryRun, Some(Mode::Drive), true).is_err());
        assert_eq!(check_mode(Mode::Background, None, false), Err("no_target_app".into()));
        // Drive (the foreground) needs no separate consent step.
        assert!(check_mode(Mode::Drive, None, true).is_ok());
        assert!(check_mode(Mode::Drive, None, false).is_ok());
        assert!(
            check_mode(Mode::Guide, None, true).is_err(),
            "guide never acts, even bound"
        );
        assert!(check_mode(Mode::Guide, Some(Mode::Guide), true).is_err());
        assert_eq!(ConfirmPolicy::default(), ConfirmPolicy::Deny);
    }
}
