//! What the island shows. OS-neutral: the worker's updates and the user's
//! input change this; `island.rs` only draws it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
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
            Phase::Working => "Working",
            Phase::Waiting => "Your turn",
            Phase::Paused => "Paused",
            Phase::Done => "Done",
            Phase::Stopped => "Stopped",
        }
    }
}

/// The one microphone control (docs/talk.md): off, or always listening.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mic {
    #[default]
    Off,
    /// Turned on; the device or the session is not ready yet.
    Opening,
    On,
}

/// What the brain made of one utterance (docs/talk.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Start,
    Add,
    Change,
    Later,
    Replace,
    Answer,
    Stop,
    Ignore,
    Wait,
}

impl Decision {
    /// A value this client does not know is one to ignore.
    pub fn of(word: &str) -> Self {
        match word {
            "start" => Self::Start,
            "add" => Self::Add,
            "change" => Self::Change,
            "later" => Self::Later,
            "replace" => Self::Replace,
            "answer" => Self::Answer,
            "stop" => Self::Stop,
            "wait" => Self::Wait,
            _ => Self::Ignore,
        }
    }
}

/// Words on the strip for a moment: the user's as they are said, or Flick's
/// answer to a question about its task.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub text: String,
    /// Flick's own words: read from their start.
    pub flick: bool,
    /// What to say instead, beside them.
    pub hint: Option<&'static str>,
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
    pub answer_scroll: f32,
    pub answer_hover: bool,
    pub answer_hidden: bool,
    pub steps: Vec<String>,
    /// Whether the last step is still running.
    pub step_running: bool,
    pub sheet: Option<Sheet>,
    pub notice: Option<String>,
    pub release: Option<(String, String, bool, bool)>,
    pub mic: Mic,
    /// Sound that may be speech is coming in.
    pub hearing: bool,
    /// The words being said, or said just now.
    pub heard: Option<Heard>,
    /// What waits for the running task: "Next: open Notes".
    pub queue: Option<String>,
    /// The next thing Flick says answers a question (`Decision::Answer`).
    pub answering: bool,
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
            answer_scroll: 0.,
            answer_hover: false,
            answer_hidden: false,
            steps: Vec::new(),
            step_running: false,
            sheet: None,
            notice: None,
            release: None,
            mic: Mic::Off,
            hearing: false,
            heard: None,
            queue: None,
            answering: false,
            full_access: false,
            cursor_out: false,
        }
    }
}

/// How long words stay on the strip once they are complete, in seconds.
pub const WORDS_STAY: f32 = 2.5;
/// The words with a hint beside them.
const HINT_STAY: f32 = 5.;
const SAY_FLICK: &str = "Say \u{201C}Flick\u{201D} first";
/// While their transcript, or the rest of the sentence, is still to come.
pub const WORDS_WAIT: f32 = 8.;
/// An answer is there to be read.
pub const ANSWER_STAY: f32 = 6.;

impl View {
    pub fn can_restart_now(&self, busy: bool) -> bool {
        !busy && !self.asking && !self.listening()
            && !matches!(self.phase, Phase::Working | Phase::Waiting | Phase::Paused)
    }

    /// Back to rest: what the last task left goes, the microphone stays.
    pub fn rest(&mut self) {
        *self = Self {
            full_access: self.full_access,
            asking: self.asking,
            mic: self.mic,
            hearing: self.hearing,
            heard: self.heard.take(),
            queue: self.queue.take(),
            answering: self.answering,
            ..Self::default()
        };
    }

    /// The state word of the strip at rest.
    pub fn word(&self) -> &'static str {
        match (self.phase, self.mic) {
            (Phase::Ready, Mic::Opening) => "Starting mic",
            (Phase::Ready, Mic::On) => "Mic on",
            (p, _) => p.word(),
        }
    }

    /// An utterance began or ended.
    pub fn hear(&mut self, on: bool) {
        self.hearing = on;
        if on {
            self.heard = None;
        }
    }

    /// The strip shows what the microphone hears, not the last result.
    pub fn listening(&self) -> bool {
        self.heard.is_some() || (self.hearing && self.phase == Phase::Ready && self.notice.is_none())
    }

    /// The user's words: as they are said (None), or with what the brain made
    /// of them. Returns how long they stay, in seconds (None: nothing new).
    pub fn words(&mut self, text: &str, decision: Option<Decision>, hint: Option<&str>) -> Option<f32> {
        let text = text.trim();
        if text.is_empty() {
            return None; // sound, no words in it so far
        }
        if decision.is_some() {
            self.answering = decision == Some(Decision::Answer);
        }
        let (text, stay) = match decision {
            None | Some(Decision::Wait | Decision::Answer) => (text.to_string(), WORDS_WAIT),
            Some(Decision::Stop) => ("Stopped".to_string(), WORDS_STAY),
            Some(Decision::Later) => (format!("Next: {text}"), WORDS_STAY),
            Some(_) => (text.to_string(), WORDS_STAY),
        };
        // A request left alone only because the PC plays sound (docs/talk.md).
        let hint = (decision == Some(Decision::Ignore) && hint == Some("name")).then_some(SAY_FLICK);
        self.heard = Some(Heard { text, flick: false, hint });
        Some(if hint.is_some() { HINT_STAY } else { stay })
    }

    /// Flick's words as the answer to a question just asked, if they are one.
    pub fn answer(&mut self, text: &str) -> bool {
        if !std::mem::take(&mut self.answering) || text.trim().is_empty() {
            return false;
        }
        self.answer_hidden = false;
        self.answer_scroll = 0.;
        self.heard = Some(Heard { text: text.trim().to_string(), flick: true, hint: None });
        true
    }

    pub fn reading(&self) -> Option<&str> {
        if self.asking || self.sheet.is_some() || self.notice.is_some() || self.answer_hidden {
            return None;
        }
        if let Some(h) = &self.heard {
            return h.flick.then_some(h.text.as_str());
        }
        if self.phase == Phase::Done || (self.phase == Phase::Working && !self.step_running) {
            return self.transcript.last().filter(|l| l.who == Who::Flick && !l.ack).map(|l| l.text.as_str());
        }
        None
    }

    pub fn reading_time(&self, floor: f32) -> f32 {
        self.reading().map_or(floor, |s| floor.max(2. + s.split_whitespace().count() as f32 / 3.))
    }

    pub fn dismiss_answer(&mut self) {
        if self.reading().is_none() { return; }
        self.answer_scroll = 0.;
        self.answer_hidden = true;
        self.heard = None;
        if self.phase == Phase::Done { self.rest(); }
    }

    pub fn begin_task(&mut self, said: Option<&str>) {
        self.answer_scroll = 0.;
        self.answer_hidden = false;
        self.phase = Phase::Working;
        self.steps.clear();
        self.step_running = false;
        self.sheet = None;
        self.notice = None;
        self.transcript.clear();
        if !self.hearing {
            self.heard = None; // the title says it now
        }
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
        if who == Who::Flick && !ack {
            self.answer_hidden = false;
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
        match result {
            Ok(()) => {
                self.phase = Phase::Done;
                if !self.hearing {
                    self.heard = None; // "Yes.": the strip says Done now
                }
            }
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
    fn a_clicked_download_waits_for_work_and_speech() {
        let mut v = View { mic: Mic::On, ..View::default() };
        assert!(v.can_restart_now(false));
        assert!(!v.can_restart_now(true));
        v.hear(true);
        assert!(!v.can_restart_now(false));
        v.hear(false);
        v.begin_task(Some("a task started during the download"));
        assert!(!v.can_restart_now(false));
    }

    #[test]
    fn the_three_states_of_the_microphone_look_different() {
        let mut v = View::default();
        assert_eq!((v.word(), v.listening()), ("Ready", false));
        v.mic = Mic::Opening;
        assert_eq!(v.word(), "Starting mic");
        v.mic = Mic::On;
        assert_eq!((v.word(), v.listening()), ("Mic on", false), "on, and nothing heard");
        v.hear(true);
        assert!(v.listening(), "hearing");
        assert_eq!(v.words("", None, None), None, "sound without words so far");
        v.words("open saf", None, None);
        v.words("open safari", None, None);
        assert_eq!(v.heard.as_ref().unwrap().text, "open safari");
        // A first clause starts while the user still speaks: both show.
        v.begin_task(Some("open safari"));
        assert!(v.phase == Phase::Working && v.listening());
        v.hear(false);
        v.begin_task(Some("open safari"));
        assert!(!v.listening(), "the title says it now");
        // Sound alone does not cover what a task came to, words do.
        v.finish(Ok(()));
        v.hear(true);
        assert!(!v.listening());
        v.words("thanks", None, None);
        assert!(v.listening());
        v.rest();
        assert_eq!((v.phase, v.mic, v.hearing), (Phase::Ready, Mic::On, true), "a task's end leaves the microphone");
    }

    #[test]
    fn every_decision_shows_the_words_its_own_way() {
        let shown = |d: &str| {
            let mut v = View { mic: Mic::On, ..View::default() };
            v.begin_task(Some("add 47 and 38"));
            let stay = v.words("open mail", Some(Decision::of(d)), None).unwrap();
            assert_eq!(v.line(), "Add 47 and 38", "{d}: the task goes on");
            let h = v.heard.unwrap();
            (h.text, stay)
        };
        for d in ["start", "add", "change", "replace"] {
            assert_eq!(shown(d), ("open mail".into(), WORDS_STAY), "{d}");
        }
        assert_eq!(shown("later").0, "Next: open mail");
        assert_eq!(shown("stop").0, "Stopped");
        assert_eq!(shown("wait"), ("open mail".into(), WORDS_WAIT));
        assert_eq!(shown("ignore"), ("open mail".into(), WORDS_STAY));
        assert_eq!(shown("something new"), shown("ignore"), "an unknown value is ignored");
    }

    #[test]
    fn a_request_left_alone_for_the_sound_says_what_to_say_first() {
        let mut v = View { mic: Mic::On, ..View::default() };
        assert_eq!(v.words("open mail", Some(Decision::Ignore), Some("name")), Some(5.));
        let h = v.heard.clone().unwrap();
        assert_eq!((h.text.as_str(), h.hint), ("open mail", Some("Say \u{201C}Flick\u{201D} first")));
        assert!(v.listening(), "the strip opens for it");
        // Only with a request that was ignored, and only the hint it knows.
        assert_eq!(v.words("open mail", Some(Decision::Ignore), Some("louder")), Some(WORDS_STAY));
        assert_eq!(v.heard.clone().unwrap().hint, None);
        v.words("open mail", Some(Decision::Start), Some("name"));
        assert_eq!(v.heard.unwrap().hint, None);
    }

    #[test]
    fn an_answer_takes_the_place_of_the_question_and_the_task_goes_on() {
        let mut v = View::default();
        v.begin_task(Some("add 47 and 38"));
        assert!(!v.answer("Opening Calculator"), "nobody asked");
        v.words("what are you doing", Some(Decision::Answer), None);
        assert!(v.answer("Adding the numbers."));
        assert_eq!(v.heard.as_ref().unwrap().text, "Adding the numbers.");
        assert!(!v.answer("And this is the task's."), "one answer");
        assert_eq!(v.phase, Phase::Working);
        // "Yes." to a question gets no answer in words: Done takes its place.
        v.words("Yes.", Some(Decision::Answer), None);
        v.finish(Ok(()));
        assert_eq!((v.phase, v.heard), (Phase::Done, None));
    }

    #[test]
    fn answers_use_reading_time_and_steps_do_not_expand() {
        let mut v = View::default();
        v.begin_task(Some("Explain"));
        v.ack("Starting");
        assert_eq!(v.reading(), None);
        let text = "word ".repeat(90);
        v.say(Who::Flick, &text);
        assert_eq!(v.reading_time(6.), 32.);
        v.step("Click".into());
        assert_eq!(v.reading(), None);
        v.finish(Ok(()));
        assert_eq!(v.reading(), Some(text.trim()));
        v.answer_scroll = 80.;
        v.dismiss_answer();
        assert_eq!(v.phase, Phase::Ready);
        assert_eq!(v.reading(), None);
        v.begin_task(Some("Again"));
        assert_eq!(v.answer_scroll, 0.);
        v.say(Who::Flick, "Yes");
        assert_eq!(v.reading_time(6.), 6.);
    }

    #[test]
    fn spoken_answers_dismiss_without_turning_the_mic_off() {
        let mut v = View { mic: Mic::On, ..View::default() };
        v.words("Why?", Some(Decision::Answer), None);
        assert!(v.answer("Because"));
        assert_eq!(v.reading(), Some("Because"));
        v.dismiss_answer();
        assert_eq!(v.mic, Mic::On);
        assert!(v.reading().is_none());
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
