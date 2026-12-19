//! Updates (Settings > Updates): Flick asks GitHub for the latest release a
//! few seconds after launch, every hour and after the PC wakes, when the
//! page opens, and at once on "Check now".
//! A newer one is downloaded, its SHA-256 checked, and unpacked beside the
//! app, all off the UI thread: by itself when Settings says so, else on
//! "Install". Then it is ready, and the app's loop restarts Flick into it: at
//! once after a click, else when nothing runs and nobody is at the PC.
//! `flick-updater` swaps it in after Flick quits and starts it. The page
//! reads the state. The rules are in `flick_windows::update`, the Windows
//! half in `flick_windows::win::update`.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flick_windows::update::{self, CHECK_EVERY, CHECK_SPREAD, Found, Handover, Version};
use flick_windows::win::update as wu;

use super::app::log;
use super::worker::data_dir;

/// The first check, this long after launch (the brain starts first).
const FIRST_CHECK: Duration = Duration::from_secs(5);
/// After the PC wakes, its network needs a moment.
const AFTER_WAKE: Duration = Duration::from_secs(20);
/// An answer this new is good enough when the PC wakes or the page opens (as
/// on the Mac): GitHub answers 60 questions an hour from one address.
const FRESH_FOR: Duration = Duration::from_secs(5 * 60);
const CHECK_FAILED: &str = "Could not check for updates";
/// Why a click could not be acted on.
const STOPPED: &str = "Flick's updater is not running. Quit Flick and open it again.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NotChecked,
    Checking,
    UpToDate,
    /// Newer, but there is no Windows build of it.
    NotForWindows(Version),
    Available(Version),
    /// By itself.
    Downloading(Version),
    /// Downloaded and checked: Flick restarts into it once nobody needs it.
    Ready(Version),
    /// After a click, until Flick has quit.
    Installing(Version),
    /// What failed, and why.
    Failed(String, String),
}

struct Shared {
    notes: String,
    state: State,
    /// Local time of the last answer, "14:05".
    checked_at: Option<String>,
    found: Option<Found>,
    /// Bumped on every change, so the page redraws.
    seq: u64,
    /// Settings: install without a click.
    auto: bool,
    /// The user asked for it: restart at once.
    now: bool,
    /// This version did not start the last time: only a click installs it.
    failed: Option<Version>,
    /// It was never tried: another program held Flick's folder. The next
    /// hourly check may install it again.
    blocked: bool,
    /// It was not downloaded because the network is metered.
    metered: bool,
}

enum Ask {
    Check,
    /// The page was opened.
    Opened,
    /// The PC woke up.
    Woke,
    Install,
    /// Updates were just set to install by themselves.
    Auto,
}

#[derive(Clone)]
pub struct Updates {
    shared: Arc<Mutex<Shared>>,
    tx: Option<Sender<Ask>>,
}

impl Updates {
    /// The checker, on its own thread. `failed`: the version that was not
    /// installed the last time; `blocked`: because Flick's folder was in use.
    pub fn start(auto: bool, failed: Option<Version>, blocked: bool) -> Self {
        if let Some(feed) = update::TEST_FEED {
            log(&format!("test build: updates come from {feed}"));
        }
        let me = Self::fixed(State::NotChecked, None);
        {
            let mut s = me.lock();
            (s.auto, s.failed, s.blocked) = (auto, failed, blocked && failed.is_some());
        }
        let (tx, rx) = channel();
        let shared = me.shared.clone();
        std::thread::spawn(move || {
            wu::clean_up();
            worker(&shared, &rx);
        });
        Self { tx: Some(tx), ..me }
    }

    /// A state with no checker behind it (stills, and Settings opened
    /// before anything was checked).
    pub fn fixed(state: State, checked_at: Option<&str>) -> Self {
        let shared = Shared {
            state,
            checked_at: checked_at.map(str::to_string),
            found: None,
            seq: 0,
            auto: false,
            now: false,
            failed: None,
            blocked: false,
            notes: String::new(),
            metered: false,
        };
        Self {
            shared: Arc::new(Mutex::new(shared)),
            tx: None,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> (State, Option<String>) {
        let s = self.lock();
        (s.state.clone(), s.checked_at.clone())
    }

    pub fn seq(&self) -> u64 {
        self.lock().seq
    }

    pub fn check_now(&self) {
        self.ask(Ask::Check, CHECK_FAILED);
    }

    /// The Updates page opened: what it shows should be fresh.
    pub fn opened(&self) {
        self.tell(Ask::Opened);
    }

    /// The PC is awake again.
    pub fn woke(&self) {
        self.tell(Ask::Woke);
    }

    /// Not a click: with nobody to take it, nothing is said.
    fn tell(&self, what: Ask) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(what);
        }
    }

    pub fn install(&self) {
        self.ask(Ask::Install, "Could not install the update");
    }

    /// A click always does something: with nobody to take it, it says so.
    fn ask(&self, what: Ask, failed: &str) {
        if !self.tx.as_ref().is_some_and(|tx| tx.send(what).is_ok()) {
            log(&format!("{failed}: no updater thread"));
            set(&self.shared, State::Failed(failed.into(), STOPPED.into()));
        }
    }

    /// The switch in Settings.
    pub fn set_auto(&self, on: bool) {
        if std::mem::replace(&mut self.lock().auto, on) != on {
            log(&format!("updates install by themselves: {on}"));
            if on {
                self.tell(Ask::Auto);
            }
        }
    }

    /// A version that did not start the last time.
    pub fn failed(&self) -> Option<Version> {
        self.lock().failed
    }

    /// That version was not tried: Flick's folder was in use.
    pub fn blocked(&self) -> bool {
        self.lock().blocked
    }

    /// An update waits because the network is metered.
    pub fn metered(&self) -> bool {
        let s = self.lock();
        s.auto && s.metered
    }

    /// A version waits to be started: which, and whether the user asked for
    /// it. By itself only while Settings says so.
    pub fn offer(&self) -> Option<(Version, String, bool)> {
        let s = self.lock();
        let Some(Found::Available { version, .. }) = &s.found else { return None };
        match s.state {
            State::Available(v) if s.blocked && s.failed == Some(v) => Some((v, IN_USE.into(), true)),
            State::Available(_) | State::Downloading(_) | State::Ready(_) => Some((*version, s.notes.clone(), false)),
            State::Failed(ref step, _) => Some((*version, step.clone(), true)),
            _ => None,
        }
    }

    pub fn ready(&self) -> Option<(Version, bool)> {
        let s = self.lock();
        match s.state {
            State::Installing(v) if s.now => Some((v, true)),
            State::Ready(v) if s.auto => Some((v, false)),
            _ => None,
        }
    }

    /// Start the updater, which waits for Flick to quit. Returns whether
    /// Flick should quit now. Called by the app's loop, so nothing the user
    /// asks can come in between.
    pub fn restart(&self, v: Version) -> bool {
        {
            let mut s = self.lock();
            if !matches!(s.state, State::Ready(w) | State::Installing(w) if w == v) {
                return false; // a newer one was found just now
            }
            (s.state, s.now) = (State::Installing(v), false);
            s.seq += 1;
        }
        let done = wu::install_root()
            .ok_or(NO_ROOT.to_string())
            .and_then(|root| wu::hand_off(&update::folders(&root)));
        match done {
            Ok(()) => {
                log(&format!("update: restarting into {v}"));
                true
            }
            Err(why) => {
                could_not(&self.shared, v, "Flick couldn't start the update. Try again.", why);
                false
            }
        }
    }
}

const IN_USE: &str = "Another program was using Flick's files. Try again.";
const NO_ROOT: &str = "This copy of Flick runs from a folder it cannot update. Run it from your user folder.";

fn handover_file() -> Option<std::path::PathBuf> {
    data_dir().map(|d| d.join("update.json"))
}

/// What Flick did when it last quit for an update.
pub fn handover() -> Option<Handover> {
    serde_json::from_slice(&std::fs::read(handover_file()?).ok()?).ok()
}

/// Keep it, or forget it (None).
pub fn keep_handover(h: Option<&Handover>) {
    let Some(file) = handover_file() else { return };
    match h.and_then(|h| serde_json::to_vec(h).ok()) {
        Some(bytes) => {
            if let Err(e) = std::fs::write(file, bytes) {
                log(&format!("update: could not keep what Flick was doing: {e}"));
            }
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn running() -> Version {
    wu::running_version()
}

fn set(shared: &Mutex<Shared>, state: State) {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    s.state = state;
    s.seq += 1;
}

fn get(shared: &Mutex<Shared>) -> State {
    shared.lock().unwrap_or_else(|e| e.into_inner()).state.clone()
}

/// Run one step; if it crashes, the page says so and offers Check now again
/// instead of staying at "Checking" or "Installing" for good.
fn guarded(shared: &Mutex<Shared>, step: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)).is_err() {
        log("update: a step crashed");
        set(shared, State::Failed("The update did not finish".into(), "Something went wrong in Flick. Check for updates again.".into()));
    }
}

pub fn local_day() -> (u16, u16, u16) {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    (t.wYear, t.wMonth, t.wDay)
}

fn local_time() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: fills a plain struct.
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// `clicked`: the user asked, so the page says that it checks and what went
/// wrong. Otherwise an answer it already shows stays until a new one is here.
fn check(shared: &Mutex<Shared>, clicked: bool, seen: &mut Option<wu::Seen>) {
    let shown = get(shared);
    if matches!(shown, State::Installing(_)) {
        return; // Flick is about to quit
    }
    let keep = matches!(shown, State::Ready(_)) || !clicked && matches!(shown, State::UpToDate | State::NotForWindows(_) | State::Available(_));
    if !keep {
        set(shared, State::Checking);
    }
    let mut notes = String::new();
    let result = wu::check_with_notes(running(), seen, &mut notes);
    if let Ok(Found::Available { version, .. }) = &result {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(s.state, State::Ready(v) if v > *version) {
            s.notes = super::release_notice::summary(&notes);
        }
    }
    checked(shared, keep, result);
}

fn checked(shared: &Mutex<Shared>, keep: bool, result: Result<Found, String>) {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    let state = match &result {
        Ok(Found::UpToDate) => State::UpToDate,
        Ok(Found::NotForWindows(version)) => State::NotForWindows(*version),
        Ok(Found::Available { version, .. }) => State::Available(*version),
        Err(e) => State::Failed(CHECK_FAILED.into(), e.clone()),
    };
    log(&format!("update check: {state:?}"));
    if result.is_err() && keep {
        return;
    }
    if result.is_ok() {
        s.checked_at = Some(local_time());
    }
    // A version that waits to be started stays, unless a newer one is out.
    if let State::Ready(waiting) = s.state
        && !matches!(state, State::Available(v) if v > waiting)
    {
        s.seq += 1;
        return;
    }
    s.state = state;
    s.found = result.ok();
    s.seq += 1;
}

/// Opening the page asks GitHub, unless it did a moment ago, or the page
/// says why an update could not be installed.
fn ask_on_open(state: &State, since_last: Option<Duration>) -> bool {
    !matches!(state, State::Failed(what, _) if what != CHECK_FAILED) && stale(since_last)
}

fn stale(since_last: Option<Duration>) -> bool {
    since_last.is_none_or(|t| t >= FRESH_FOR)
}

/// The next check: an hour on, and up to ten minutes more.
fn later() -> Instant {
    let dice = u64::from_str_radix(&super::worker::random_hex(4), 16).unwrap_or(0);
    Instant::now() + CHECK_EVERY + Duration::from_secs(dice % CHECK_SPREAD.as_secs())
}

fn could_not(shared: &Mutex<Shared>, v: Version, step: &str, why: String) {
    log(&format!("update to {v} failed: {why}"));
    set(shared, State::Failed(step.into(), why));
}

/// Download, check and unpack the version that was found, unless it is there
/// already.
fn fetch(shared: &Mutex<Shared>, found: &Found, v: Version, gently: bool) -> bool {
    let Some(root) = wu::install_root() else {
        could_not(shared, v, "Flick can't update from this folder.", NO_ROOT.into());
        return false;
    };
    let f = update::folders(&root);
    if matches!(get(shared), State::Ready(w) if w == v) && wu::is_staged(&f) {
        return true;
    }
    set(shared, if gently { State::Downloading(v) } else { State::Installing(v) });
    log(&format!("update: downloading {v} for {}", root.display()));
    let mut step = wu::DOWNLOAD_FAILED;
    match wu::stage_with_step(found, &f, gently, &mut step) {
        Ok(_) => {
            log(&format!("update: {v} checked and unpacked"));
            true
        }
        Err(e) => {
            could_not(shared, v, step, e);
            false
        }
    }
}

/// With automatic updates, a version that was found is downloaded at once,
/// except over a metered network: the next check looks again.
fn fetch_by_itself(shared: &Mutex<Shared>, metered: impl Fn() -> bool) {
    let (found, v) = {
        let s = shared.lock().unwrap_or_else(|e| e.into_inner());
        match (&s.state, &s.found) {
            (State::Available(v), Some(found)) if s.auto && s.failed != Some(*v) => (found.clone(), *v),
            _ => return,
        }
    };
    let metered = metered();
    {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.metered = metered;
        s.seq += 1;
    }
    if metered {
        return log(&format!("update: {v} waits: the network is metered"));
    }
    // A copy that cannot update itself only says what is available.
    if wu::install_root().is_some() && fetch(shared, &found, v, true) {
        set(shared, State::Ready(v));
    }
}

/// A version that was only blocked may be installed again, an hour on.
fn try_again(shared: &Mutex<Shared>) {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    if std::mem::take(&mut s.blocked) {
        s.failed = None;
    }
}

/// The user's click.
fn install(shared: &Mutex<Shared>) {
    if matches!(get(shared), State::Installing(_)) {
        return; // a second click: Flick is about to quit
    }
    let found = shared.lock().unwrap_or_else(|e| e.into_inner()).found.clone();
    let Some(found @ Found::Available { version, .. }) = found else {
        // A check that ran since the click found nothing to install; its own
        // answer is on the page, unless there was none.
        if !matches!(get(shared), State::UpToDate | State::NotForWindows(_) | State::Failed(..)) {
            set(shared, State::Failed("There is no update to install".into(), "Check for updates again.".into()));
        }
        return;
    };
    if fetch(shared, &found, version, false) {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        (s.state, s.now) = (State::Installing(version), true);
        s.seq += 1;
    }
}

fn worker(shared: &Mutex<Shared>, rx: &Receiver<Ask>) {
    let mut next = Instant::now() + FIRST_CHECK;
    let mut last: Option<Instant> = None;
    let mut seen = None;
    loop {
        let (mut clicked, mut timed) = (true, false);
        let ask = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => {
                (clicked, timed) = (false, true);
                Ask::Check
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match ask {
            Ask::Woke if stale(last.map(|t| t.elapsed())) => next = next.min(Instant::now() + AFTER_WAKE),
            Ask::Woke => {}
            Ask::Opened if !ask_on_open(&get(shared), last.map(|t| t.elapsed())) => {}
            Ask::Check | Ask::Opened => {
                let clicked = clicked && matches!(ask, Ask::Check);
                if timed && last.is_some() {
                    try_again(shared);
                }
                guarded(shared, || {
                    check(shared, clicked, &mut seen);
                    fetch_by_itself(shared, wu::metered);
                });
                last = Some(Instant::now());
                next = later();
            }
            Ask::Install => guarded(shared, || install(shared)),
            Ask::Auto => guarded(shared, || fetch_by_itself(shared, wu::metered)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> State {
        State::Available(Version(9, 9, 9))
    }

    /// On the Mac a click on Restart did nothing and said nothing.
    #[test]
    fn a_click_acts_or_says_why_not() {
        // The updater thread never ran, or has ended.
        let (tx, rx) = channel();
        drop(rx);
        for tx in [None, Some(tx)] {
            let u = Updates { tx, ..Updates::fixed(available(), None) };
            let before = u.seq();
            u.install();
            assert!(matches!(u.state().0, State::Failed(_, why) if why == STOPPED));
            assert!(u.seq() > before, "the page redraws");
            u.check_now();
            assert!(matches!(u.state().0, State::Failed(_, why) if why == STOPPED));
        }
        // It runs: the click reaches it, whatever the page showed before.
        for state in [available(), State::Checking, State::Installing(Version(9, 9, 9))] {
            let (tx, rx) = channel();
            let u = Updates { tx: Some(tx), ..Updates::fixed(state, None) };
            u.install();
            assert!(matches!(rx.try_recv(), Ok(Ask::Install)));
        }
    }

    #[test]
    fn an_install_with_nothing_to_install_says_so() {
        let u = Updates::fixed(available(), None);
        install(&u.shared);
        assert!(matches!(u.state().0, State::Failed(..)));
        // The answer of a check made since the click stays.
        let u = Updates::fixed(State::UpToDate, None);
        install(&u.shared);
        assert_eq!(u.state().0, State::UpToDate);
    }

    #[test]
    fn a_check_nobody_asked_for_keeps_the_answer_when_it_fails() {
        for shown in [State::UpToDate, available()] {
            let u = Updates::fixed(shown.clone(), Some("14:05"));
            checked(&u.shared, true, Err("no network".into()));
            assert_eq!(u.state(), (shown, Some("14:05".into())));
            checked(&u.shared, false, Err("no network".into()));
            assert!(matches!(u.state().0, State::Failed(..)), "a click says so");
        }
    }

    #[test]
    fn opening_the_page_asks_every_five_minutes_and_leaves_a_failed_install() {
        assert!(ask_on_open(&State::NotChecked, None));
        assert!(ask_on_open(&available(), Some(FRESH_FOR)));
        assert!(!ask_on_open(&State::UpToDate, Some(Duration::from_secs(5))));
        assert!(ask_on_open(&State::Failed(CHECK_FAILED.into(), String::new()), None));
        assert!(!ask_on_open(&State::Failed("Could not install version 9.9.9".into(), String::new()), None));
    }

    #[test]
    fn the_next_check_is_an_hour_on_and_never_at_one_fixed_moment() {
        let wait = |t: Instant| t.saturating_duration_since(Instant::now());
        let all: Vec<u64> = (0..20).map(|_| wait(later()).as_secs()).collect();
        assert!(all.iter().all(|s| (3599..3600 + 600).contains(s)), "{all:?}");
        assert!(all.iter().any(|s| s.abs_diff(all[0]) > 1), "{all:?}");
    }

    #[test]
    fn a_crashed_step_never_leaves_the_page_stuck() {
        let u = Updates::fixed(State::Checking, None);
        guarded(&u.shared, || panic!("test"));
        assert!(matches!(u.state().0, State::Failed(..)), "Check now is offered again");
    }

    #[test]
    fn a_version_that_is_ready_waits_for_the_user_or_a_newer_one() {
        let found = |v| {
            let asset = |name: &str| update::Asset { name: name.into(), url: "https://x".into(), size: 1 };
            Found::Available { version: v, zip: asset("zip"), sums: asset("sums") }
        };
        let (v, newer) = (Version(9, 9, 9), Version(9, 9, 10));
        let u = Updates::fixed(State::Ready(v), None);
        assert_eq!(u.ready(), None, "only while Settings says so");
        u.set_auto(true);
        for answer in [Ok(Found::UpToDate), Err("no network".into()), Ok(found(v))] {
            checked(&u.shared, true, answer);
            assert_eq!(u.ready(), Some((v, false)));
        }
        checked(&u.shared, true, Ok(found(newer)));
        assert_eq!(u.state().0, State::Available(newer));
        assert_eq!(u.ready(), None, "the newer one is not downloaded yet");
    }

    #[test]
    fn a_blocked_version_says_so_and_is_tried_again_later() {
        let v = Version(9, 9, 9);
        let asset = |name: &str| update::Asset { name: name.into(), url: "https://x".into(), size: 1 };
        let u = Updates::fixed(available(), None);
        {
            let mut s = u.lock();
            s.found = Some(Found::Available { version: v, zip: asset("zip"), sums: asset("sums") });
            (s.auto, s.failed, s.blocked) = (true, Some(v), true);
        }
        assert_eq!(u.offer(), Some((v, IN_USE.into(), true)));
        try_again(&u.shared);
        assert_eq!((u.failed(), u.blocked()), (None, false));
        assert!(matches!(u.offer(), Some((_, _, false))));
        // One that did not start is not.
        u.lock().failed = Some(v);
        try_again(&u.shared);
        assert_eq!(u.failed(), Some(v));
    }

    #[test]
    fn a_release_without_a_windows_build_is_not_up_to_date() {
        let u = Updates::fixed(State::Checking, None);
        checked(&u.shared, false, Ok(Found::NotForWindows(Version(9, 9, 9))));
        assert_eq!(u.state().0, State::NotForWindows(Version(9, 9, 9)));
        assert_eq!(u.offer(), None);
    }

    /// One that did not start would otherwise be tried again and again.
    #[test]
    fn a_version_that_did_not_start_is_left_to_a_click() {
        let u = Updates::fixed(available(), None);
        u.lock().found = Some(Found::UpToDate);
        {
            let mut s = u.lock();
            (s.auto, s.failed) = (true, Some(Version(9, 9, 9)));
        }
        fetch_by_itself(&u.shared, || false);
        assert_eq!(u.state().0, available());
        // A test build's folder is not one Flick updates itself in.
        u.lock().failed = None;
        fetch_by_itself(&u.shared, || false);
        assert_eq!(u.state().0, available());
        assert!(!u.metered());
        // Over a metered network it waits, and the page says why.
        fetch_by_itself(&u.shared, || true);
        assert_eq!(u.state().0, available());
        assert!(u.metered());
        u.set_auto(false);
        assert!(!u.metered(), "nothing waits: the user installs");
    }
}
