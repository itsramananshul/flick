//! Updates (Settings > Updates): Flick asks GitHub for the latest release a
//! few seconds after launch and every 6 hours, and at once on "Check now".
//! "Install" downloads it, checks its SHA-256, unpacks it beside the app
//! and hands over to `flick-updater`, which swaps it in after Flick quits
//! and starts it again. All of it off the UI thread; the page reads the
//! state. The rules are in `flick_windows::update`, the Windows half in
//! `flick_windows::win::update`.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flick_windows::update::{self, CHECK_EVERY, Found, Version};
use flick_windows::win::update as wu;

use super::app::log;

/// The first check, this long after launch (the brain starts first).
const FIRST_CHECK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NotChecked,
    Checking,
    UpToDate,
    Available(Version),
    Installing(Version),
    Restarting(Version),
    /// What failed, and why.
    Failed(String, String),
}

struct Shared {
    state: State,
    /// Local time of the last answer, "14:05".
    checked_at: Option<String>,
    found: Option<Found>,
    /// Bumped on every change, so the page redraws.
    seq: u64,
    quit: bool,
}

enum Ask {
    Check,
    Install,
}

#[derive(Clone)]
pub struct Updates {
    shared: Arc<Mutex<Shared>>,
    tx: Option<Sender<Ask>>,
}

impl Updates {
    /// The checker, on its own thread.
    pub fn start() -> Self {
        let me = Self::fixed(State::NotChecked, None);
        let (tx, rx) = channel();
        let shared = me.shared.clone();
        std::thread::spawn(move || worker(&shared, &rx));
        wu::clean_up();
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
            quit: false,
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
        if let Some(tx) = &self.tx {
            let _ = tx.send(Ask::Check);
        }
    }

    pub fn install(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Ask::Install);
        }
    }

    /// The update is handed over: Flick should quit now (once).
    pub fn take_quit(&self) -> bool {
        std::mem::take(&mut self.lock().quit)
    }
}

pub fn running() -> Version {
    wu::running_version()
}

fn set(shared: &Mutex<Shared>, state: State) {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    s.state = state;
    s.seq += 1;
}

fn local_time() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: fills a plain struct.
    unsafe { GetLocalTime(&mut t) };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

fn check(shared: &Mutex<Shared>) {
    set(shared, State::Checking);
    let result = wu::check(running());
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    s.state = match &result {
        Ok(Found::UpToDate) => State::UpToDate,
        Ok(Found::Available { version, .. }) => State::Available(*version),
        Err(e) => State::Failed("Could not check for updates".into(), e.clone()),
    };
    log(&format!("update check: {:?}", s.state));
    if result.is_ok() {
        s.checked_at = Some(local_time());
    }
    s.found = result.ok();
    s.seq += 1;
}

fn install(shared: &Mutex<Shared>) {
    let found = shared.lock().unwrap_or_else(|e| e.into_inner()).found.clone();
    let Some(found @ Found::Available { version, .. }) = found else {
        return;
    };
    let v = version;
    let failed = |why: String| {
        log(&format!("update to {v} failed: {why}"));
        set(shared, State::Failed(format!("Could not install version {v}"), why));
    };
    let Some(root) = wu::install_root() else {
        return failed("This copy of Flick runs from a folder it cannot update. Run it from your user folder.".into());
    };
    set(shared, State::Installing(v));
    log(&format!("update: installing {v} into {}", root.display()));
    let f = update::folders(&root);
    match wu::stage(&found, &f).and_then(|_| wu::hand_off(&f)) {
        Ok(()) => {
            log(&format!("update: {v} checked and unpacked; restarting"));
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.state = State::Restarting(v);
            s.quit = true;
            s.seq += 1;
        }
        Err(e) => failed(e),
    }
}

fn worker(shared: &Mutex<Shared>, rx: &Receiver<Ask>) {
    let mut next = Instant::now() + FIRST_CHECK;
    loop {
        let ask = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => Ask::Check,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match ask {
            Ask::Check => {
                check(shared);
                next = Instant::now() + CHECK_EVERY;
            }
            Ask::Install => install(shared),
        }
    }
}
