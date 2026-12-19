//! The models a plan offers, for the model choice of setup and Settings.
//! They come from the brain (`flick models --provider <vendor> --json`,
//! src/flick/model_list.py), which asks the real source of each provider;
//! this file only runs that command and reads its answer. A failed or empty
//! answer is an error to show, never an empty list that looks complete.

use super::settings::{Agent, Provider};
use flick_windows::brain;
use serde_json::Value;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc::{Receiver, channel},
    time::{Duration, Instant},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const TIMEOUT: Duration = Duration::from_secs(75);
/// More models than this: a search field above the list.
pub const SEARCH_ABOVE: usize = 12;
/// Rows drawn at once; the search narrows the rest.
pub const SHOWN: usize = 12;
const MAX_ANSWER: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    pub default: bool,
    /// None: the source does not say.
    pub images: Option<bool>,
}

impl ModelOption {
    /// Flick looks at the screen: a model known not to take images is marked.
    pub fn no_images(&self) -> bool {
        self.images == Some(false)
    }
}

/// The brain's vendor name for a provider that has a list; None for an
/// endpoint of the user's own (its Model field stays a text field).
pub fn vendor(p: Provider) -> Option<&'static str> {
    match p {
        Provider::ChatGpt => Some("chatgpt"),
        Provider::Claude => Some("claude-code"),
        Provider::Agent(a) => Some(Agent::vendor(a)),
        Provider::Compatible => None,
    }
}

/// The brain's JSON. An `error`, an empty list or anything else that is not
/// the list is an Err with words to show.
pub fn parse(text: &str) -> Result<Vec<ModelOption>, String> {
    let v: Value = serde_json::from_str(text.trim()).map_err(|_| "The answer was not a list of models.".to_string())?;
    if let Some(why) = v.get("error").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Err(why.to_string());
    }
    let rows = v.get("models").and_then(Value::as_array).ok_or("The answer was not a list of models.")?;
    let list: Vec<ModelOption> = rows
        .iter()
        .filter_map(|r| {
            let id = r.get("id")?.as_str().filter(|s| !s.is_empty())?.to_string();
            let name = r.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(&id).to_string();
            Some(ModelOption {
                id,
                name,
                default: r.get("default").and_then(Value::as_bool).unwrap_or(false),
                images: r.get("images").and_then(Value::as_bool),
            })
        })
        .collect();
    if list.is_empty() { Err("The list was empty.".into()) } else { Ok(list) }
}

pub fn needs_search(n: usize) -> bool {
    n > SEARCH_ABOVE
}

/// Name or id contains the words typed, any case; blank keeps everything.
pub fn filter<'a>(list: &'a [ModelOption], query: &str) -> Vec<&'a ModelOption> {
    let q = query.trim().to_lowercase();
    list.iter().filter(|m| q.is_empty() || m.name.to_lowercase().contains(&q) || m.id.to_lowercase().contains(&q)).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Loading,
    Loaded(Vec<ModelOption>),
    Failed(String),
}

/// The list for one provider, asked on a thread.
pub struct List {
    pub state: State,
    vendor: Option<&'static str>,
    rx: Option<Receiver<Result<Vec<ModelOption>, String>>>,
}

impl Default for List {
    fn default() -> Self {
        Self { state: State::Idle, vendor: None, rx: None }
    }
}

impl List {
    /// Start asking when `p` has a list and this is not already its list
    /// (or it failed and the user did not ask again yet: see `retry`).
    pub fn ensure(&mut self, p: Provider) {
        let want = vendor(p);
        if want == self.vendor && !matches!(self.state, State::Idle) {
            return;
        }
        self.vendor = want;
        self.rx = None;
        self.state = State::Idle;
        if let Some(v) = want {
            self.begin(v, false);
        }
    }

    /// "Try again": ask again, past the brain's own cache.
    pub fn retry(&mut self) {
        if let Some(v) = self.vendor {
            self.begin(v, true);
        }
    }

    fn begin(&mut self, vendor: &'static str, refresh: bool) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.state = State::Loading;
        std::thread::spawn(move || {
            let _ = tx.send(ask(vendor, refresh));
        });
    }

    /// Take the answer when it is in; true when something changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(r) => {
                self.finish(r);
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(_) => {
                self.finish(Err("The list stopped before it arrived.".into()));
                true
            }
        }
    }

    pub fn finish(&mut self, r: Result<Vec<ModelOption>, String>) {
        self.rx = None;
        self.state = match r {
            Ok(list) => State::Loaded(list),
            Err(why) => State::Failed(why),
        };
    }

    pub fn loaded(&self) -> Option<&[ModelOption]> {
        match &self.state {
            State::Loaded(l) => Some(l),
            _ => None,
        }
    }

    /// Stills: a list of made-up data, no process.
    pub fn with(state: State, p: Provider) -> Self {
        Self { state, vendor: vendor(p), rx: None }
    }
}

/// Runs `python -I -B -m flick.cli models ...` of the bundled brain: stdout
/// only, no key, no prompt, no screen; stopped after TIMEOUT.
fn ask(vendor: &str, refresh: bool) -> Result<Vec<ModelOption>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let python = brain::bundled_python(&exe).ok_or("The bundled brain is missing.")?;
    let mut cmd = Command::new(&python);
    cmd.args(["-I", "-B", "-m", "flick.cli", "models", "--provider", vendor, "--json"]);
    if refresh {
        cmd.arg("--refresh");
    }
    let mut child = cmd
        .current_dir(python.parent().unwrap_or(&python))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Could not start the brain to ask for the list: {e}"))?;
    let out = child.stdout.take().ok_or("The brain gave no answer.")?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.take(MAX_ANSWER).read_to_string(&mut s);
        s
    });
    let end = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The list did not arrive in time.".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    parse(&reader.join().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"vendor":"chatgpt","source":"the CLI","models":[
        {"id":"a","name":"A","default":true,"images":true},
        {"id":"b","name":"B","default":false,"images":false},
        {"id":"c","name":"","default":false,"images":null},{"name":"no id"}]}"#;

    #[test]
    fn the_brains_list_is_read() {
        let l = parse(GOOD).unwrap();
        assert_eq!(l.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(l[0].default && l[0].images == Some(true));
        assert!(l[1].no_images() && !l[0].no_images());
        assert_eq!(l[2].name, "c");
        assert!(!l[2].no_images(), "unknown is not 'no images'");
    }

    #[test]
    fn an_error_or_an_empty_answer_is_never_an_empty_list() {
        assert_eq!(parse(r#"{"error":"Pi is not installed on this computer"}"#), Err("Pi is not installed on this computer".into()));
        assert_eq!(parse(r#"{"models":[]}"#), Err("The list was empty.".into()));
        assert_eq!(parse("Traceback"), Err("The answer was not a list of models.".into()));
        assert_eq!(parse(r#"{"models":[{"name":"x"}]}"#), Err("The list was empty.".into()));
    }

    #[test]
    fn search_shows_above_twelve_and_matches_name_and_id() {
        assert!(!needs_search(12) && needs_search(13));
        let l = parse(r#"{"models":[{"id":"openai/gpt-x","name":"GPT X"},{"id":"anthropic/claude-y","name":"Claude Y"}]}"#).unwrap();
        assert_eq!(filter(&l, " CLAUDE ").len(), 1);
        assert_eq!(filter(&l, "openai")[0].id, "openai/gpt-x");
        assert_eq!(filter(&l, "").len(), 2);
    }

    #[test]
    fn each_plan_has_its_brain_vendor_and_an_endpoint_has_none() {
        assert_eq!(vendor(Provider::ChatGpt), Some("chatgpt"));
        assert_eq!(vendor(Provider::Claude), Some("claude-code"));
        assert_eq!(vendor(Provider::Agent(Agent::OpenCode)), Some("opencode"));
        assert_eq!(vendor(Provider::Compatible), None);
    }

    #[test]
    fn a_failed_answer_is_kept_as_an_error_until_asked_again() {
        let mut l = List::with(State::Loading, Provider::Claude);
        l.finish(Err("Claude did not answer in time".into()));
        assert_eq!(l.state, State::Failed("Claude did not answer in time".into()));
        assert!(l.loaded().is_none());
        l.finish(Ok(parse(GOOD).unwrap()));
        assert_eq!(l.loaded().unwrap().len(), 3);
    }
}
