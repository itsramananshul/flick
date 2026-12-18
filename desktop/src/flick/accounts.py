"""Agent CLIs signed in on this computer ("Signed in on this Mac").

Runs each CLI's own status command, all at once, each with its own
deadline: `codex login status`, `claude auth status`, `opencode auth list`,
`pi auth check` and `cursor-agent status`. Gemini CLI and Qwen Code have no
status command: they are only looked for, never run (a bare run could start a
model turn), and report "sign-in state unknown". Antigravity, which Flick
cannot plan with, is never run either, only shown as installed: on Windows its
status command updated the CLI and opened a Terminal window.
Same boundary as the ChatGPT plan provider (providers/chatgpt.py):

- The CLI is found in the usual install folders, then absolute PATH folders
  (never empty, relative or current-folder entries), and run only if
  `trusted_executable` passes, with a trimmed environment (no API keys) and an
  empty working folder.
- Flick never reads, copies or opens another tool's credential files or
  tokens; the CLI keeps its own state. The output is reduced to a category and
  dropped (it can hold an email address or a masked key).

ChatGPT and Claude plans, and every other CLI here except Antigravity, can be
selected as planners (providers/agent_cli.py). OpenCode can list configured
integrations, which is not proof of an active sign-in.
"""

from __future__ import annotations

import json
import os
import signal
import subprocess
import tempfile
import threading
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

from .providers import chatgpt

TIMEOUT = 5.0  # seconds per status command
LIMIT = 64 * 1024  # bytes of output read, at most

SIGNED_IN, API_KEY_ONLY, SIGNED_OUT, UNKNOWN, TIMED_OUT, MISSING = (
    "signed-in",
    "api-key-only",
    "signed-out",
    "unknown",
    "timed-out",
    "missing",
)


def _classify_codex(code: int, text: str) -> str:
    t = text.lower()
    if code != 0 or "not logged in" in t:
        return SIGNED_OUT
    if "chatgpt" in t:
        return SIGNED_IN
    if "api key" in t:
        return API_KEY_ONLY
    return UNKNOWN


def _classify_claude(code: int, text: str) -> str:
    if code != 0:
        return SIGNED_OUT
    start, end = text.find("{"), text.rfind("}")
    try:
        data = json.loads(text[start : end + 1]) if start >= 0 < end else None
    except ValueError:
        return UNKNOWN
    logged_in = data.get("loggedIn") if isinstance(data, dict) else None
    if not isinstance(logged_in, bool):
        return UNKNOWN
    if not logged_in:
        return SIGNED_OUT
    if data.get("authMethod") == "claude.ai":
        return SIGNED_IN
    return API_KEY_ONLY if data.get("authMethod") == "api_key" else UNKNOWN


CONFIGURED = "configured"
INSTALLED = "installed"  # found and never run


def _classify_opencode(code: int, text: str) -> str:
    if code:
        return UNKNOWN
    try:
        entries = json.loads(text)
    except ValueError:
        return UNKNOWN
    if not isinstance(entries, list):
        return UNKNOWN
    return CONFIGURED if entries else SIGNED_OUT


def _classify_pi(code: int, text: str) -> str:
    if code == 0 and text.strip() == "ready":
        return SIGNED_IN
    return SIGNED_OUT if text.strip() == "not_ready" else UNKNOWN


def _classify_cursor(code: int, text: str) -> str:
    if "not logged in" in text.lower():
        return SIGNED_OUT
    return SIGNED_IN if not code and "logged in" in text.lower() else UNKNOWN


def _classify_exit(code: int, text: str) -> str:
    return SIGNED_IN if code == 0 else SIGNED_OUT


@dataclass(frozen=True)
class AgentCLI:
    id: str
    binary: str
    args: tuple[str, ...]
    account: str  # what the account is called
    route: str  # what using it means in Flick
    classify: Callable[[int, str], str]


CLIS = (
    AgentCLI("codex", "codex", ("login", "status"), "ChatGPT", "provider chatgpt: (no API key)", _classify_codex),
    AgentCLI(
        "claude",
        "claude",
        ("auth", "status"),
        "Claude",
        "provider claude-code: (no API key)",
        _classify_claude,
    ),
    AgentCLI(
        "antigravity",
        "agy",
        (),
        "Antigravity",
        "a Gemini API key (no Antigravity route yet)",
        lambda *_: INSTALLED,
    ),
    AgentCLI(
        "opencode",
        "opencode",
        ("auth", "list", "--standalone", "--format", "json"),
        "OpenCode",
        "provider opencode:",
        _classify_opencode,
    ),
    AgentCLI("pi", "pi", ("auth", "check", "--no-refresh"), "Pi", "provider pi:", _classify_pi),
    # No non-interactive status command. Do not accidentally submit a prompt.
    AgentCLI("gemini-cli", "gemini", (), "Gemini CLI", "provider gemini-cli:", lambda *_: UNKNOWN),
    AgentCLI("qwen-code", "qwen", (), "Qwen Code", "provider qwen-code:", lambda *_: UNKNOWN),
    AgentCLI("cursor-agent", "cursor-agent", ("status",), "Cursor Agent", "provider cursor-agent:", _classify_cursor),
)

CLAUDE = next(c for c in CLIS if c.id == "claude")


def child_env(cli: AgentCLI, exe: str, env: dict[str, str], home: Path) -> dict[str, str]:
    child = chatgpt.child_env(exe, env, home)
    if cli.id != "codex":
        child.pop("CODEX_HOME", None)
    if cli.id == "claude":
        child["CLAUDE_CODE_SAFE_MODE"] = "1"
        if env.get("CLAUDE_CONFIG_DIR"):
            child["CLAUDE_CONFIG_DIR"] = env["CLAUDE_CONFIG_DIR"]
    return child


def find(cli: AgentCLI, env: dict[str, str] | None = None, home: Path | None = None) -> str | None:
    """Absolute path to a trusted `cli.binary`, or None. Looks only; never installs."""
    if chatgpt.ownership_issue():
        return None
    env = os.environ if env is None else env
    if cli.id == "codex":
        return chatgpt.find_codex(None, env=env, home=home)
    seen: set[str] = set()
    dirs = chatgpt._candidate_dirs(home or Path.home())
    if cli.id == "opencode":
        dirs.insert(0, str((home or Path.home()) / ".opencode/bin"))
    for folder in [*dirs, *chatgpt._path_dirs(env)]:
        if folder in seen or not chatgpt._safe_owner(Path(folder)):
            continue
        seen.add(folder)
        found = chatgpt.trusted_executable(os.path.join(folder, cli.binary + (".exe" if os.name == "nt" else "")))
        if found:
            return found
    return None


def launcher(cli_id: str, env: dict[str, str] | None = None, home: Path | None = None) -> list[str] | None:
    """The command that starts a trusted agent CLI: [exe], or on Windows also
    [node.exe, script] for a CLI npm installed as a Node script. None when not found.
    `cli_id` is an id in CLIS, or "varlock"."""
    env = os.environ if env is None else env
    home = home or Path.home()
    cli = next((c for c in CLIS if c.id == cli_id), None)
    binary = cli.binary if cli else cli_id
    exe = find(cli, env, home) if cli else find(AgentCLI(cli_id, binary, (), "", "", _classify_exit), env, home)
    if exe:
        return [exe]
    if os.name != "nt" or chatgpt.ownership_issue():
        return None
    from .providers import windows_cli

    if cli_id == "cursor-agent":
        return windows_cli.cursor_launcher(home, dict(env))
    return windows_cli.npm_launcher(cli_id, home, dict(env))


def run_status(argv: list[str], env: dict[str, str], cwd: str, timeout: float = TIMEOUT) -> tuple[int, str] | None:
    """(exit code, output) or None when it could not start or ran past `timeout`.
    The CLI runs in its own process group, so a child it left behind is stopped too."""
    try:
        p = subprocess.Popen(
            argv,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            env=env,
            cwd=cwd,
            start_new_session=os.name != "nt",
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
    except OSError:
        return None
    try:
        out, _ = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            # Windows has neither killpg nor SIGKILL: stop the CLI itself.
            if hasattr(os, "killpg") and hasattr(signal, "SIGKILL"):
                os.killpg(p.pid, signal.SIGKILL)
            else:
                p.kill()
        except OSError:
            p.kill()
        try:
            p.communicate(timeout=1)
        except subprocess.TimeoutExpired:
            pass
        return None
    return p.returncode, out[:LIMIT].decode("utf-8", "replace")


def check(cli: AgentCLI, env: dict[str, str] | None = None, home: Path | None = None, timeout: float = TIMEOUT) -> str:
    """One CLI's category: signed-in, api-key-only, signed-out, unknown, timed-out or missing."""
    env = dict(os.environ if env is None else env)
    home = home or Path.home()
    argv = launcher(cli.id, env, home)
    if not argv:
        return MISSING
    if not cli.args:
        return cli.classify(0, "")
    child = child_env(cli, argv[0], env, home)
    with tempfile.TemporaryDirectory(prefix="flick-status-") as cwd:
        r = run_status([*argv, *cli.args], child, cwd, timeout)
    if r is None:
        return TIMED_OUT
    return cli.classify(*r)


def detect(
    clis: tuple[AgentCLI, ...] = CLIS,
    env: dict[str, str] | None = None,
    home: Path | None = None,
    timeout: float = TIMEOUT,
) -> dict[str, str]:
    """Every CLI at once; returns when all answered or ran out of time."""
    out: dict[str, str] = {}
    threads = [
        threading.Thread(target=lambda c=c: out.__setitem__(c.id, check(c, env, home, timeout)), daemon=True)
        for c in clis
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout + 3)
    return {c.id: out.get(c.id, TIMED_OUT) for c in clis}


def summary(found: dict[str, str]) -> list[str]:
    """Plain lines for `flick doctor`: what is signed in and what Flick does with it."""
    words = {
        SIGNED_IN: "signed in",
        API_KEY_ONLY: "signed in with an API key",
        SIGNED_OUT: "not signed in",
        UNKNOWN: "sign-in state unknown",
        TIMED_OUT: f"no answer within {TIMEOUT:g} s",
        MISSING: "not found",
        CONFIGURED: "integrations configured (sign-in unverified)",
        INSTALLED: "installed; Flick can't use it yet",
    }
    lines = []
    for c in CLIS:
        state = found.get(c.id, MISSING)
        line = f"{c.account} ({c.binary}): {words[state]}"
        if state in (SIGNED_IN, CONFIGURED):
            line += f"; use {c.route}"
        lines.append(line)
    return lines
