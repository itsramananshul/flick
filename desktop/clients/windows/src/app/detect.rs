//! Which agent CLIs are on this PC and whether they are signed in.
//!
//! Each CLI is asked with its own status command, all at once, each with
//! its own deadline. Flick never opens another tool's credential files; the
//! command's output is reduced to a category here and dropped (it can hold
//! an email address). The command runs with no window, an empty working
//! folder and an environment without keys or tokens, in a job that is killed
//! with everything it started if it runs past its deadline.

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

fn exit(code: i32, _: &str) -> Status {
    if code == 0 { Status::SignedIn } else { Status::SignedOut }
}

/// No sign-in status command: found is all there is to say.
fn version(_: i32, _: &str) -> Status {
    Status::Installed
}

const fn only_version(id: &'static str, name: &'static str, binary: &'static str) -> Cli {
    Cli { id, name, binary, args: &["--version"], classify: version, dirs: &[], drives: None }
}

const fn agent(id: &'static str, name: &'static str, binary: &'static str, agent: Agent) -> Cli {
    Cli { drives: Some(Provider::Agent(agent)), ..only_version(id, name, binary) }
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
    only_version("aider", "Aider", "aider"),
    Cli {
        id: "antigravity",
        name: "Antigravity",
        binary: "agy",
        args: &["login", "--status"],
        classify: exit,
        dirs: &["AppData/Local/agy/bin"],
        drives: None,
    },
    only_version("copilot", "GitHub Copilot CLI", "copilot"),
    only_version("goose", "Goose", "goose"),
    only_version("amp", "Amp", "amp"),
    only_version("crush", "Crush", "crush"),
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

/// Find the CLI, then ask its status command and its version, at once.
#[cfg(windows)]
pub fn scan(cli: &Cli) -> Found {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let Some(exe) = find(cli, std::env::var_os("PATH").as_deref(), home.as_deref()) else {
        return Found { status: Status::Missing, version: None };
    };
    let only_version = cli.args == ["--version"];
    let asked = std::thread::scope(|s| {
        let v = (!only_version).then(|| s.spawn(|| run(&exe, cli, &["--version"])));
        let status = run(&exe, cli, cli.args);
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

#[cfg(windows)]
fn run(exe: &Path, cli: &Cli, args: &[&str]) -> Option<(i32, String)> {
    use std::{io::Read, os::windows::process::CommandExt, process::Stdio};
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
        .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    if cli.id == "claude" {
        cmd.env("CLAUDE_CODE_SAFE_MODE", "1");
    }
    let result = (|| {
        let mut child = cmd.spawn().ok()?;
        let job = super::worker::Job::new().ok();
        if let Some(j) = &job {
            j.adopt(&child);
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
                let text = String::from_utf8_lossy(&reader.join().ok()?).into_owned();
                return Some((status.code().unwrap_or(-1), text));
            }
            if started.elapsed() > TIMEOUT {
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
        assert_eq!(exit(3, ""), Status::SignedOut);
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
