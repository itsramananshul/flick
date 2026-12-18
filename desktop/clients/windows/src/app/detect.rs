//! Which agent CLIs are on this PC and whether they are signed in.
//!
//! The rule: Flick runs a command only of a CLI it can run tasks through.
//! Any other is only looked for, never run: what a CLI does besides its
//! answer is its own affair (`agy login --status` starts a server and, now
//! and then, a Terminal window).
//!
//! Each of those CLIs is asked with its own status command, all at once, each
//! with its own deadline. Flick never opens another tool's credential files; the
//! command's output is reduced to a category here and dropped (it can hold
//! an email address). The command runs with no window, an empty working
//! folder and an environment without keys or tokens, in a job from before its
//! first instruction: everything it started ends with its answer, or at its
//! deadline.

use super::settings::{Agent, Provider};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Signed in with the plan (ChatGPT, Claude) or an account.
    SignedIn,
    /// Signed in with an API key, not a plan.
    ApiKeyOnly,
    SignedOut,
    /// Found; this CLI has no sign-in status command, so only that.
    Installed,
    /// OpenCode lists configured integrations: not proof of a sign-in.
    Configured,
    Unknown,
    TimedOut,
    Missing,
}

impl Status {
    pub fn words(self) -> &'static str {
        match self {
            Status::SignedIn => "Signed in",
            Status::ApiKeyOnly => "Signed in with an API key",
            Status::SignedOut => "Not signed in",
            Status::Installed => "Installed",
            Status::Configured => "Integrations set up",
            Status::Unknown => "Sign-in unknown",
            Status::TimedOut => "No answer",
            Status::Missing => "Not found",
        }
    }
    pub fn found(self) -> bool {
        self != Status::Missing
    }
}

pub struct Cli {
    pub id: &'static str,
    pub name: &'static str,
    pub binary: &'static str,
    /// The CLI's own sign-in status command; `--version` when it has none.
    /// Empty when Flick cannot run tasks through it: it is never run.
    pub args: &'static [&'static str],
    classify: fn(i32, &str) -> Status,
    /// Extra folders its installer uses, relative to the user profile.
    dirs: &'static [&'static str],
    /// How Flick's brain runs tasks through this CLI, if it can.
    pub drives: Option<Provider>,
}

fn codex(code: i32, text: &str) -> Status {
    let t = text.to_lowercase();
    if code != 0 || t.contains("not logged in") {
        Status::SignedOut
    } else if t.contains("chatgpt") {
        Status::SignedIn
    } else if t.contains("api key") {
        Status::ApiKeyOnly
    } else {
        Status::Unknown
    }
}

fn claude(code: i32, text: &str) -> Status {
    if code != 0 {
        return Status::SignedOut;
    }
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(a), Some(b)) if a < b => serde_json::from_str::<serde_json::Value>(&text[a..=b]).ok(),
        _ => None,
    };
    let Some(v) = json else { return Status::Unknown };
    match (v["loggedIn"].as_bool(), v["authMethod"].as_str()) {
        (Some(false), _) => Status::SignedOut,
        (Some(true), Some("claude.ai")) => Status::SignedIn,
        (Some(true), Some("api_key")) => Status::ApiKeyOnly,
        _ => Status::Unknown,
    }
}

fn opencode(code: i32, text: &str) -> Status {
    if code != 0 {
        return Status::Unknown;
    }
    match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(serde_json::Value::Array(a)) if a.is_empty() => Status::SignedOut,
        Ok(serde_json::Value::Array(_)) => Status::Configured,
        _ => Status::Unknown,
    }
}

fn cursor(code: i32, text: &str) -> Status {
    let t = text.to_lowercase();
    if t.contains("not logged in") || t.contains("not authenticated") {
        Status::SignedOut
    } else if code == 0 && (t.contains("logged in") || t.contains("authenticated")) {
        Status::SignedIn
    } else if code != 0 {
        Status::SignedOut
    } else {
        Status::Unknown
    }
}

/// No sign-in status command: found is all there is to say.
fn version(_: i32, _: &str) -> Status {
    Status::Installed
}

/// Only shown: Flick cannot run tasks through it, so it is never run.
const fn shown(id: &'static str, name: &'static str, binary: &'static str, dirs: &'static [&'static str]) -> Cli {
    Cli { id, name, binary, args: &[], classify: version, dirs, drives: None }
}

const fn agent(id: &'static str, name: &'static str, binary: &'static str, agent: Agent) -> Cli {
    Cli { args: &["--version"], drives: Some(Provider::Agent(agent)), ..shown(id, name, binary, &[]) }
}

/// The plans Flick runs tasks through first, then every other agent CLI it
/// knows: the brain plans through OpenCode, Gemini CLI, Cursor Agent, Qwen
/// Code and Pi too (as on the Mac); the rest are only shown.
pub const CLIS: [Cli; 13] = [
    Cli {
        id: "codex",
        name: "Codex CLI",
        binary: "codex",
        args: &["login", "status"],
        classify: codex,
        dirs: &["AppData/Local/Programs/OpenAI/Codex/bin"],
        drives: Some(Provider::ChatGpt),
    },
    Cli {
        id: "claude",
        name: "Claude Code",
        binary: "claude",
        args: &["auth", "status"],
        classify: claude,
        dirs: &["AppData/Roaming/npm/node_modules/@anthropic-ai/claude-code/bin"],
        drives: Some(Provider::Claude),
    },
    Cli {
        id: "opencode",
        name: "OpenCode",
        binary: "opencode",
        args: &["auth", "list", "--standalone", "--format", "json"],
        classify: opencode,
        dirs: &[".opencode/bin"],
        drives: Some(Provider::Agent(Agent::OpenCode)),
    },
    agent("gemini", "Gemini CLI", "gemini", Agent::Gemini),
    Cli {
        id: "cursor",
        name: "Cursor Agent",
        binary: "cursor-agent",
        args: &["status"],
        classify: cursor,
        dirs: &["AppData/Local/cursor-agent"],
        drives: Some(Provider::Agent(Agent::Cursor)),
    },
    agent("qwen", "Qwen Code", "qwen", Agent::Qwen),
    agent("pi", "Pi", "pi", Agent::Pi),
    shown("aider", "Aider", "aider", &[]),
    shown("antigravity", "Antigravity", "agy", &["AppData/Local/agy/bin"]),
    shown("copilot", "GitHub Copilot CLI", "copilot", &[]),
    shown("goose", "Goose", "goose", &[]),
    shown("amp", "Amp", "amp", &[]),
    shown("crush", "Crush", "crush", &[]),
];

/// Folders per-user installers put CLIs in, relative to the user profile:
/// npm, pnpm, Bun, Scoop, WinGet, cargo, pipx and uv, ~/.local/bin.
const COMMON_DIRS: [&str; 8] = [
    "AppData/Roaming/npm",
    "AppData/Local/pnpm",
    ".bun/bin",
    "scoop/shims",
    "AppData/Local/Microsoft/WinGet/Links",
    ".cargo/bin",
    ".local/bin",
    "AppData/Local/Programs/Python/Scripts",
];

/// What a scan found for one CLI.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub status: Status,
    pub version: Option<String>,
}

/// The first version-like word in a `--version` answer ("1.2.3", "v0.40.1-beta").
pub fn version_in(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | '/' | '@'))
        .map(|w| w.trim_start_matches(['v', 'V']))
        .find(|w| {
            let mut parts = w.split('.');
            let first = parts.next().unwrap_or_default();
            !first.is_empty() && first.chars().all(|c| c.is_ascii_digit()) && w.contains('.')
                && w.split('.').nth(1).is_some_and(|p| p.starts_with(|c: char| c.is_ascii_digit()))
        })
        .map(|w| w.chars().take(24).collect())
}

pub const TIMEOUT: Duration = Duration::from_secs(10);
const LIMIT: usize = 64 * 1024;

/// Install folders first, then absolute PATH folders; `.exe` before the
/// `.cmd` launcher npm writes. Never the current folder.
pub fn find(cli: &Cli, path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = home
        .into_iter()
        .flat_map(|h| cli.dirs.iter().chain(COMMON_DIRS.iter()).map(|d| h.join(d)))
        .collect();
    dirs.extend(std::env::split_paths(path.unwrap_or_default()).filter(|p| p.is_absolute()));
    for ext in ["exe", "cmd"] {
        for d in &dirs {
            let f = d.join(format!("{}.{ext}", cli.binary));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// Environment names that may carry a secret: dropped for status commands,
/// so a key in the environment does not stand in for a plan sign-in.
pub fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"].iter().any(|s| n.contains(s))
}

/// Find the CLI, then ask its status command and its version, at once, when
/// Flick can run tasks through it.
#[cfg(windows)]
pub fn scan(cli: &Cli) -> Found {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let Some(exe) = find(cli, std::env::var_os("PATH").as_deref(), home.as_deref()) else {
        return Found { status: Status::Missing, version: None };
    };
    if cli.drives.is_none() {
        return Found { status: Status::Installed, version: None };
    }
    let only_version = cli.args == ["--version"];
    let asked = std::thread::scope(|s| {
        let v = (!only_version).then(|| s.spawn(|| run(&exe, cli, &["--version"], TIMEOUT)));
        let status = run(&exe, cli, cli.args, TIMEOUT);
        (status, v.and_then(|v| v.join().ok().flatten()))
    });
    let (status, version) = match asked {
        (Some((code, out)), v) => {
            let v = if only_version { Some((code, out.clone())) } else { v };
            ((cli.classify)(code, &out), v.and_then(|(_, t)| version_in(&t)))
        }
        (None, v) => (Status::TimedOut, v.and_then(|(_, t)| version_in(&t))),
    };
    Found { status, version }
}

/// Run one command and everything it starts, with no window, until it ends or
/// `timeout` is over; then nothing of it runs any more.
#[cfg(windows)]
fn run(exe: &Path, cli: &Cli, args: &[&str], timeout: Duration) -> Option<(i32, String)> {
    use std::{
        io::Read,
        os::windows::{io::AsRawHandle, process::CommandExt},
        process::Stdio,
    };
    use windows_sys::Win32::{
        Foundation::HANDLE,
        System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED},
    };
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process: HANDLE) -> i32;
    }
    static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let cwd = std::env::temp_dir().join(format!("flick-status-{}-{}-{n}", std::process::id(), cli.id));
    let _ = std::fs::create_dir_all(&cwd);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .current_dir(&cwd)
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| !secret_name(&k.to_string_lossy())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    if cli.id == "claude" {
        cmd.env("CLAUDE_CODE_SAFE_MODE", "1");
    }
    let result = (|| {
        let job = super::worker::Job::new().ok()?;
        let mut child = cmd.spawn().ok()?;
        // In the job before it runs, so nothing it starts is left out.
        // SAFETY: our own live child.
        if !job.adopt(&child) || unsafe { NtResumeProcess(child.as_raw_handle()) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let mut out = child.stdout.take()?;
        let mut err = child.stderr.take()?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut out).take(LIMIT as u64).read_to_end(&mut buf);
            let mut e = Vec::new();
            let _ = (&mut err).take(LIMIT as u64).read_to_end(&mut e);
            buf.extend(e);
            buf
        });
        let started = std::time::Instant::now();
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                // What it left running goes too: it may hold the pipe open.
                drop(job);
                let text = String::from_utf8_lossy(&reader.join().ok()?).into_owned();
                return Some((status.code().unwrap_or(-1), text));
            }
            if started.elapsed() > timeout {
                drop(job); // kills the CLI and anything it started
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    })();
    let _ = std::fs::remove_dir_all(&cwd);
    result
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_outputs_become_categories() {
        assert_eq!(codex(0, "Logged in using ChatGPT"), Status::SignedIn);
        assert_eq!(codex(0, "Logged in using an API key - sk-***"), Status::ApiKeyOnly);
        assert_eq!(codex(1, "Not logged in"), Status::SignedOut);
        assert_eq!(claude(0, r#"{"loggedIn": true, "authMethod": "claude.ai", "email": "x"}"#), Status::SignedIn);
        assert_eq!(claude(0, r#"note {"loggedIn": true, "authMethod": "api_key"}"#), Status::ApiKeyOnly);
        assert_eq!(claude(0, r#"{"loggedIn": false}"#), Status::SignedOut);
        assert_eq!(claude(0, "Signed in"), Status::Unknown);
        assert_eq!(claude(1, ""), Status::SignedOut);
        assert_eq!(opencode(0, "[]"), Status::SignedOut);
        assert_eq!(opencode(0, r#"[{"provider":"x"}]"#), Status::Configured);
        assert_eq!(opencode(0, "oops"), Status::Unknown);
        assert_eq!(cursor(0, "Logged in as someone"), Status::SignedIn);
        assert_eq!(cursor(1, "Not logged in"), Status::SignedOut);
        assert_eq!(version(0, "0.1.0"), Status::Installed);
        assert_eq!(version(1, "unknown flag"), Status::Installed);
    }

    #[test]
    fn only_a_cli_flick_can_use_is_ever_run() {
        for c in &CLIS {
            assert_eq!(c.drives.is_some(), !c.args.is_empty(), "{}", c.id);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_command_ends_with_everything_it_started() {
        let dir = std::env::temp_dir().join(format!("flick-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ticks = dir.join("ticks.txt");
        // A child that goes on writing to the same pipe and to a file.
        let child = dir.join("child.cmd");
        std::fs::write(&child, format!("@echo off\r\n:again\r\necho x>>\"{}\"\r\nping -n 2 127.0.0.1 >nul\r\ngoto again\r\n", ticks.display())).unwrap();
        let leaves = dir.join("leaves.cmd");
        std::fs::write(&leaves, "@echo off\r\nstart /b cmd /c \"%~dp0child.cmd\"\r\nping -n 2 127.0.0.1 >nul\r\necho Logged in\r\nexit 3\r\n").unwrap();
        let hangs = dir.join("hangs.cmd");
        std::fs::write(&hangs, "@call \"%~dp0child.cmd\"\r\n").unwrap();
        let written = || std::fs::metadata(&ticks).map_or(0, |m| m.len());
        let still = || {
            std::thread::sleep(Duration::from_millis(300));
            let at = written();
            std::thread::sleep(Duration::from_millis(2500));
            at > 0 && at == written()
        };
        let started = std::time::Instant::now();
        let (code, text) = run(&leaves, &CLIS[0], &[], TIMEOUT).expect("an answer");
        assert!(started.elapsed() < Duration::from_secs(8), "the child held the answer up");
        assert_eq!((code, text.trim()), (3, "Logged in"));
        assert!(still(), "its child went on");
        std::fs::remove_file(&ticks).unwrap();
        assert_eq!(run(&hangs, &CLIS[0], &[], Duration::from_secs(2)), None);
        assert!(still(), "what ran past its deadline went on");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_cli_the_brief_names_is_listed_plans_first() {
        let ids: Vec<_> = CLIS.iter().map(|c| c.id).collect();
        assert_eq!(&ids[..2], ["codex", "claude"]);
        for id in ["opencode", "pi", "gemini", "qwen", "cursor", "aider", "antigravity"] {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn the_plans_and_the_agent_clis_the_brain_supports_run_tasks() {
        let driven: Vec<_> = CLIS.iter().filter(|c| c.drives.is_some()).map(|c| c.id).collect();
        assert_eq!(driven, ["codex", "claude", "opencode", "gemini", "cursor", "qwen", "pi"]);
        let vendors: Vec<_> = CLIS
            .iter()
            .filter_map(|c| match c.drives {
                Some(Provider::Agent(a)) => Some(a.vendor()),
                _ => None,
            })
            .collect();
        // The brain's names (desktop/src/flick/providers/__init__.py).
        assert_eq!(vendors, ["opencode", "gemini-cli", "cursor-agent", "qwen-code", "pi"]);
    }

    #[test]
    fn versions_are_read_from_version_answers() {
        assert_eq!(version_in("codex-cli 0.63.0").as_deref(), Some("0.63.0"));
        assert_eq!(version_in("2.0.31 (Claude Code)").as_deref(), Some("2.0.31"));
        assert_eq!(version_in("aider v0.86.1").as_deref(), Some("0.86.1"));
        assert_eq!(version_in("opencode@1.0.4-beta").as_deref(), Some("1.0.4-beta"));
        assert_eq!(version_in("no version here").as_deref(), None);
        assert_eq!(version_in("Python 3").as_deref(), None);
    }

    #[test]
    fn keys_and_tokens_stay_out_of_status_commands() {
        for name in ["OPENAI_API_KEY", "anthropic_api_key", "GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "DB_PASSWORD"] {
            assert!(secret_name(name), "{name}");
        }
        for name in ["PATH", "USERPROFILE", "APPDATA", "SYSTEMROOT"] {
            assert!(!secret_name(name), "{name}");
        }
    }

    #[test]
    fn finds_an_exe_before_an_npm_launcher_and_ignores_relative_path_entries() {
        let root = std::env::temp_dir().join(format!("flick-find-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("gemini.cmd"), "").unwrap();
        let gemini = &CLIS.iter().find(|c| c.id == "gemini").unwrap();
        let path = std::env::join_paths([PathBuf::from("relative"), a.clone(), b.clone()]).unwrap();
        assert_eq!(find(gemini, Some(&path), None), Some(a.join("gemini.cmd")));
        std::fs::write(b.join("gemini.exe"), "").unwrap();
        assert_eq!(find(gemini, Some(&path), None), Some(b.join("gemini.exe")));
        assert_eq!(find(gemini, None, None), None);
        let _ = std::fs::remove_dir_all(root);
    }
}
