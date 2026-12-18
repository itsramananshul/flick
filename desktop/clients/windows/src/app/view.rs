//! What the island shows. OS-neutral: the worker's updates and the user's
//! input change this; `island.rs` only draws it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    /// The microphone is open (hold to talk, or hands-free heard speech).
    Listening,
    Working,
    /// The user's turn: a confirmation, a sign-in, or a question.
    Waiting,
    /// The user took the mouse or keyboard; Flick waits until they stop.
    Paused,
    Done,
    /// The last task stopped or failed; the notice says why.
    Stopped,
}

impl Phase {
    /// The one state word the island shows at rest.
    pub fn word(self) -> &'static str {
        match self {
            Phase::Ready => "Ready",
            Phase::Listening => "Listening",
            Phase::Working => "Working",
            Phase::Waiting => "Your turn",
            Phase::Paused => "Paused",
            Phase::Done => "Done",
            Phase::Stopped => "Stopped",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    You,
    Flick,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub who: Who,
    pub text: String,
    /// Flick's acknowledgement of a task as it starts ("Opening
    /// Calculator"): it says what is starting, not how it ended, so it is
    /// dropped once the task is over.
    pub ack: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {
    /// The brain asks before a risky action: Cancel (default) or Do it.
    Confirm { summary: String, seconds: f32 },
}

pub const MAX_LINES: usize = 4;
pub const MAX_STEPS: usize = 6;

#[derive(Clone, Debug)]
pub struct View {
    pub phase: Phase,
    /// The island holds a one-line text field (typed asks).
    pub asking: bool,
    pub transcript: Vec<Line>,
    pub steps: Vec<String>,
    /// Whether the last step is still running.
    pub step_running: bool,
    pub sheet: Option<Sheet>,
    pub notice: Option<String>,
    /// Microphone level, 0 to 1, while listening.
    pub level: f32,
    /// Full access: no Cancel / Do it before risky actions.
    pub full_access: bool,
    /// Flick's cursor is out on the work: the island's mark dims.
    pub cursor_out: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            phase: Phase::Ready,
            asking: false,
            transcript: Vec::new(),
            steps: Vec::new(),
            step_running: false,
            sheet: None,
            notice: None,
            level: 0.,
            full_access: false,
            cursor_out: false,
        }
    }
}

impl View {
    pub fn begin_task(&mut self, said: Option<&str>) {
        self.phase = Phase::Working;
        self.steps.clear();
        self.step_running = false;
        self.sheet = None;
        self.notice = None;
        self.transcript.clear();
        if let Some(s) = said.filter(|s| !s.trim().is_empty()) {
            self.say(Who::You, s);
        }
    }

    pub fn say(&mut self, who: Who, text: &str) {
        self.add(who, text, false);
    }

    /// Flick's acknowledgement of the task that is starting.
    pub fn ack(&mut self, text: &str) {
        self.add(Who::Flick, text, true);
    }

    fn add(&mut self, who: Who, text: &str, ack: bool) {
        let text = text.trim();
        if text.is_empty() || self.transcript.last().is_some_and(|l| l.who == who && l.text == text) {
            return;
        }
        self.transcript.push(Line {
            who,
            text: text.to_string(),
            ack,
        });
        let extra = self.transcript.len().saturating_sub(MAX_LINES);
        self.transcript.drain(..extra);
    }

    /// A new step; the previous one is then done. Repeats are dropped.
    pub fn step(&mut self, s: String) {
        if self.steps.last() == Some(&s) && self.step_running {
            return;
        }
        self.steps.push(s);
        self.step_running = true;
        let extra = self.steps.len().saturating_sub(MAX_STEPS);
        self.steps.drain(..extra);
    }

    /// The brain's label: the state while a task runs.
    pub fn label(&mut self, label: &str) {
        if !matches!(self.phase, Phase::Working | Phase::Waiting | Phase::Paused) {
            return;
        }
        self.phase = match label {
            _ if self.sheet.is_some() => Phase::Waiting,
            "Waiting for you" => Phase::Waiting,
            "Paused" => Phase::Paused,
            _ => Phase::Working,
        };
    }

    /// The one line the island shows: the question when it is the user's
    /// turn, otherwise the task's title, or the state word. Steps go next to
    /// the cursor, not here.
    pub fn line(&self) -> String {
        if let Some(Sheet::Confirm { summary, .. }) = &self.sheet {
            return summary.clone();
        }
        if let Some(n) = &self.notice {
            return n.clone();
        }
        match self.phase {
            Phase::Working => self.last(Who::You).map_or("Working".to_string(), title),
            Phase::Waiting => match self.last(Who::Flick) {
                Some(what) => {
                    let what = what
                        .trim_start_matches("Your turn")
                        .trim_start_matches([':', ',', '.', ' ']);
                    if what.is_empty() {
                        "Your turn".into()
                    } else {
                        format!("Your turn: {what}")
                    }
                }
                None => "Your turn".into(),
            },
            Phase::Paused => "Paused. Say or type go on to continue".to_string(),
            Phase::Done => match self.last(Who::Flick) {
                Some(r) => format!("Done: {r}"),
                None => "Done".to_string(),
            },
            Phase::Listening => self.last(Who::You).unwrap_or("Listening").to_string(),
            p => p.word().to_string(),
        }
    }

    fn last(&self, who: Who) -> Option<&str> {
        self.transcript
            .iter()
            .rev()
            .find(|l| l.who == who)
            .map(|l| l.text.as_str())
    }

    pub fn finish(&mut self, result: Result<(), String>) {
        self.transcript.retain(|l| !l.ack);
        self.step_running = false;
        self.sheet = None;
        self.level = 0.;
        match result {
            Ok(()) => self.phase = Phase::Done,
            Err(e) => {
                self.phase = Phase::Stopped;
                self.notice = Some(e);
            }
        }
    }
}

/// The task as a title: its first letter in capitals ("Add 47 and 38 in
/// Calculator").
fn title(s: &str) -> String {
    let mut c = s.trim().chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// A plain step for one command line, or None for lines that are not steps
/// (say, note, wait).
pub fn describe(line: &str) -> Option<String> {
    let line = line.trim();
    let (verb, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let quoted = rest.find('"').and_then(|a| {
        let tail = &rest[a + 1..];
        tail.rfind('"').map(|b| tail[..b].replace("\\\"", "\""))
    });
    let named = |what: &str| match quoted.as_deref().filter(|q| !q.trim().is_empty()) {
        Some(q) => format!("{what} \u{201C}{}\u{201D}", short(q)),
        None => what.to_string(),
    };
    Some(match verb.to_ascii_lowercase().as_str() {
        "point" => match quoted.as_deref().filter(|q| !q.trim().is_empty()) {
            Some(q) => format!("Pointing to {}", short(q)),
            None => "Pointing it out".into(),
        },
        "click" => "Clicking".into(),
        "double" => "Double-clicking".into(),
        "drag" => "Dragging".into(),
        "scroll" => "Scrolling".into(),
        "type" | "write" => named("Typing"),
        "press" if rest.trim_start().starts_with('#') => "Pressing the button".into(),
        "press" | "key" => format!("Pressing {}", keys(rest)),
        "focus" => "Going to the field".into(),
        "open" => named("Opening"),
        "hold" | "release" | "move" | "wait" | "sleep" | "say" | "note" | "task" | "done" | "finish" | "inspect" => {
            return None;
        }
        _ => return None,
    })
}

fn short(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() > 48 {
        format!("{}\u{2026}", s.chars().take(47).collect::<String>().trim_end())
    } else {
        s.to_string()
    }
}

fn keys(rest: &str) -> String {
    rest.split_whitespace()
        .next()
        .unwrap_or("")
        .split('+')
        .map(|k| {
            let mut c = k.chars();
            match c.next() {
                Some(f) if k.len() > 1 => f.to_uppercase().chain(c).collect(),
                Some(f) => f.to_uppercase().collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_read_like_plain_english() {
        assert_eq!(describe("point 120 40 \"File menu\"").unwrap(), "Pointing to File menu");
        assert_eq!(describe("point #3").unwrap(), "Pointing it out");
        assert_eq!(
            describe("type \"hello from flick\"").unwrap(),
            "Typing \u{201C}hello from flick\u{201D}"
        );
        assert_eq!(describe("type #2 \"hi\"").unwrap(), "Typing \u{201C}hi\u{201D}");
        assert_eq!(describe("press ctrl+s").unwrap(), "Pressing Ctrl+S");
        assert_eq!(describe("press #4").unwrap(), "Pressing the button");
        assert_eq!(describe("click 10 20").unwrap(), "Clicking");
        assert_eq!(describe("open \"notepad\"").unwrap(), "Opening \u{201C}notepad\u{201D}");
        for quiet in ["say \"hi\"", "wait 500", "note x", "done", "move 1 2", ""] {
            assert_eq!(describe(quiet), None, "{quiet}");
        }
        let long = describe(&format!("type \"{}\"", "a".repeat(80))).unwrap();
        assert!(long.chars().count() < 60 && long.contains('\u{2026}'));
    }

    #[test]
    fn a_task_from_start_to_finish() {
        let mut v = View::default();
        v.begin_task(Some("show me where the File menu is"));
        assert_eq!(v.phase, Phase::Working);
        assert_eq!(v.transcript[0].who, Who::You);
        v.step("Pointing to File menu".into());
        v.step("Pointing to File menu".into());
        assert_eq!(v.steps.len(), 1, "a repeat is not a new step");
        assert_eq!(
            v.line(),
            "Show me where the File menu is",
            "the island shows the task, not the step"
        );
        v.label("Waiting for you");
        assert_eq!(v.phase, Phase::Waiting);
        assert_eq!(v.line(), "Your turn");
        v.label("Paused");
        assert_eq!(
            (v.phase, v.line().as_str()),
            (Phase::Paused, "Paused. Say or type go on to continue")
        );
        v.label("Working");
        assert_eq!(v.phase, Phase::Working);
        v.sheet = Some(Sheet::Confirm {
            summary: "Send the email?".into(),
            seconds: 9.,
        });
        v.label("Working");
        assert_eq!((v.phase, v.line().as_str()), (Phase::Waiting, "Send the email?"));
        v.sheet = None;
        v.label("Working");
        v.say(Who::Flick, "The File menu is at the top left.");
        v.say(Who::Flick, "The File menu is at the top left.");
        assert_eq!(v.transcript.len(), 2);
        v.finish(Ok(()));
        assert_eq!(v.phase, Phase::Done);
        assert_eq!(v.line(), "Done: The File menu is at the top left.");
        assert!(!v.step_running);
        v.label("Working");
        assert_eq!(v.phase, Phase::Done, "labels after the task do not revive it");
        v.begin_task(None);
        v.finish(Err("Stopped".into()));
        assert_eq!(v.phase, Phase::Stopped);
        assert_eq!(v.notice.as_deref(), Some("Stopped"));
    }

    #[test]
    fn the_start_line_is_dropped_once_the_task_is_over() {
        let mut v = View::default();
        v.begin_task(Some("open calculator"));
        v.ack("Opening Calculator");
        assert!(
            v.transcript.iter().any(|l| l.text == "Opening Calculator"),
            "held while the task works"
        );
        v.finish(Ok(()));
        assert_eq!(v.line(), "Done", "not \"Done: Opening Calculator\"");
        assert!(v.transcript.iter().all(|l| !l.ack));

        v.begin_task(Some("what is 2 plus 2"));
        v.ack("Working it out");
        v.say(Who::Flick, "4");
        v.finish(Ok(()));
        assert_eq!(v.line(), "Done: 4", "an answer stays");

        v.begin_task(Some("open notes"));
        v.ack("Opening Notes");
        v.finish(Err("Stopped".into()));
        assert!(v.transcript.iter().all(|l| l.text != "Opening Notes"));
    }

    #[test]
    fn lists_stay_short() {
        let mut v = View::default();
        v.begin_task(None);
        for i in 0..20 {
            v.step(format!("step {i}"));
            v.say(Who::Flick, &format!("line {i}"));
        }
        assert_eq!(v.steps.len(), MAX_STEPS);
        assert_eq!(v.steps.last().unwrap(), "step 19");
        assert_eq!(v.transcript.len(), MAX_LINES);
    }
}
