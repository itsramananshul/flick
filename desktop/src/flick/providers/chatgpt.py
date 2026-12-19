"""ChatGPT plan provider: plans through the user's own Codex CLI.

`chatgpt:` runs the Codex CLI the user already installed and signed in with
(`codex login`), in app-server mode over stdio (JSON-RPC, one JSON object per
line). People with a ChatGPT plan can then run Flick without an API key.

What Flick does and does not do here:

- It finds `codex` in the usual install folders, then absolute PATH folders
  (never empty, relative or current-folder entries), or takes an absolute
  `codex_bin` / FLICK_CODEX_BIN. The file and its folder must be owned by
  root or the user and not writable by others. It never installs or downloads
  it, and every Codex command runs with that one path, a trimmed environment
  (no API keys) and the home or an empty folder as working folder.
- It never reads, copies or forwards the user's Codex credentials. It only
  runs the CLI, which signs in by itself; sign-in state comes from the
  protocol's `account/read` (account type and plan, no token) or from
  `codex login status`, whose output is classified and never printed.
- Codex runs locked down: the shell, apps, plugins, browser, computer use,
  image tools, sub-agents and web search are off, every configured MCP server
  is disabled for this process (the list must be read in full, and the running
  app-server must then report no MCP server on, or the provider stops), the sandbox is read-only, approvals are never
  granted (a question about how an app works may search the web, in a thread
  of its own: `look_up`), threads are ephemeral (not saved) and the working directory is an
  empty folder. The model gets exactly one tool, `flick_commands`, which
  hands Flick command lines back.
- Lines from that tool are yielded as plain text, so they go through the same
  LineParser, safety gate and mode (dry-run, drive) as every other
  provider. If Codex starts any other tool, the turn is interrupted and the
  step fails closed.

Each `stream()` call is one ephemeral thread with one turn: the brain sends a
fresh system prompt and context every turn, so no history is kept in Codex.
One app-server process is shared per event loop and binary.
"""

from __future__ import annotations

import asyncio
import atexit
import json
import os
import re
import subprocess
from collections import deque
from glob import glob
from pathlib import Path
from typing import Any, AsyncIterator, Callable, Sequence

from .. import __version__
from ..wording import MAX_ANSWER
from .base import Delta, Frame, Message, ProviderBusy, ProviderError, StreamTiming, ToolSpec

# The planner when the user left the model on "default": the fastest of the
# plan's models that plans as well (docs/chatgpt-plan.md has the runs). Used
# only when the plan's own model list offers it, else the plan's default.
PREFERRED_MODEL = "gpt-6.1-terra"
# The plan's faster service tier, asked for when the model lists it.
FAST_TIER = "priority"

TOOL_NAME = "flick_commands"
MAX_LINES_PER_CALL = 24
MAX_LINE_CHARS = 2000

TOOL_DESCRIPTION = (
    "Hand Flick the next command lines to run on the user's Mac. Each string is one command in the "
    'Flick grammar from your instructions (for example: press cmd+t, click 412 230, type "hello", '
    'done "summary"). Flick checks every line with its safety gate before anything happens.'
)
TOOL_SPEC: dict[str, Any] = {
    "type": "function",
    "name": TOOL_NAME,
    "description": TOOL_DESCRIPTION,
    "inputSchema": {
        "type": "object",
        "properties": {
            "lines": {
                "type": "array",
                "items": {"type": "string"},
                "minItems": 1,
                "maxItems": MAX_LINES_PER_CALL,
                "description": "Command lines, in order, one command per string.",
            }
        },
        "required": ["lines"],
        "additionalProperties": False,
    },
}

TOOL_PREAMBLE = (
    "You are running inside Flick through the Codex CLI. You have exactly one tool, "
    f"{TOOL_NAME}. Deliver this turn's command lines by calling {TOOL_NAME} once with all of them, "
    "then end your turn. Do not write the commands as chat text and do not use any other tool.\n\n"
)

# The same for a task that keeps one Codex turn open (`PlanTask`).
KEEP_PREAMBLE = (
    "You are running inside Flick through the Codex CLI. You have exactly one tool, "
    f"{TOOL_NAME}. Deliver the next command lines by calling {TOOL_NAME} once with all of them. Its answer is the "
    "screen after they ran (a new picture of it, when there is one, comes as a message beside it); then call it again "
    "with the next lines. Flick closes the task, not you: when another screen comes after a done, your done was not "
    "taken yet; do what is asked there, with another call. Only the newest screen counts: element numbers and "
    "coordinates from an earlier one are void. Do not write the commands as chat text and do not use any other "
    "tool.\n\n"
)
NEW_PICTURE = "The screen as it is now, for your next call."
# With several, the last one must not pass for the screen as it is now.
NEW_PICTURES = "The pictures for your next call, each named above it. Act on the screen as it is now, not on the others."
# The tool's answer when the screen comes with its picture.
NEXT_SCREEN = "The lines were taken. The next screen follows, with its picture."
# A kept thread starts over with the whole screen past these: what the model
# reads again every turn should not grow without end.
KEEP_TURNS = 40
KEEP_TOKENS = 60_000

# Codex features turned off for the Flick process, when this Codex version
# has them (an unknown `--disable` name makes Codex refuse to start).
DISABLE_FEATURES = (
    "shell_tool",
    "unified_exec",
    "apps",
    "plugins",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "in_app_browser",
    "image_generation",
    "view_image",
    "multi_agent",
    "multi_agent_v2",
    "memories",
    "hooks",
    "goals",
    "sleep_tool",
    "tool_suggest",
    "web_search_request",
    "web_search_cached",
    "standalone_web_search",
    "skill_mcp_dependency_install",
    "request_permissions_tool",
)
# Fail closed: refuse to run a Codex that cannot turn these off.
REQUIRED_DISABLED = ("shell_tool",)
# Thread items a Flick turn may contain. Anything else means Codex used a
# tool it should not have: the turn is interrupted and the step fails.
ALLOWED_ITEMS = {"userMessage", "agentMessage", "reasoning", "plan", "dynamicToolCall", "contextCompaction"}
# What a web search may contain (`look_up`), and no tool call of any kind.
SEARCH_ITEMS = {"userMessage", "agentMessage", "reasoning", "plan", "webSearch"}
_BARE_KEY = re.compile(r"^[A-Za-z0-9_-]+$")
_V1_APPROVALS = {"execCommandApproval", "applyPatchApproval"}
_V2_APPROVALS = {"item/commandExecution/requestApproval", "item/fileChange/requestApproval"}

SIGN_IN_HINT = "Run `codex login` in Terminal and choose Sign in with ChatGPT."
INSTALL_HINT = (
    "Flick could not find a trusted Codex CLI. Install it yourself (see developers.openai.com/codex), "
    "run `codex login`, or set codex_bin / FLICK_CODEX_BIN to its absolute path."
)


# ------------------------------------------------------------------ finding the CLI
# Groups whose members can already act as root (macOS): a folder they may write
# to is as trusted as a root-owned one. Homebrew's /opt/homebrew/bin is admin-writable.
_TRUSTED_GIDS = {0, 80}  # wheel, admin
_SYSTEM_PATH = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"]


def _candidate_dirs(home: Path) -> list[str]:
    """Where `codex` usually lives. Searched before PATH, so an earlier PATH
    folder cannot shadow a normal install."""
    if os.name == "nt":
        return [str(home / folder) for folder in (
            "AppData/Local/Programs/OpenAI/Codex/bin",
            ".local/bin",
            "AppData/Roaming/npm/node_modules/@anthropic-ai/claude-code/bin",
        )]
    dirs = [
        str(home / ".local/bin"),
        "/opt/homebrew/bin",
        "/usr/local/bin",
        str(home / ".npm-global/bin"),
        str(home / ".bun/bin"),
        str(home / ".volta/bin"),
        str(home / ".cargo/bin"),
    ]
    dirs += sorted(glob(str(home / ".nvm/versions/node/*/bin")), reverse=True)
    return dirs


_WINDOWS_ACLS = os.name == "nt"


def ownership_issue() -> str | None:
    """Windows needs a native ownership check before we can trust a CLI."""
    if not _WINDOWS_ACLS and not hasattr(os, "getuid"):
        return (
            "Flick could not find a trusted Codex CLI because file ownership checks "
            "are unavailable on this platform. Choose another provider."
        )
    return None


def _safe_owner(path: Path) -> bool:
    """Owned by root or this user, not writable by others (or by a group that is not wheel/admin)."""
    if ownership_issue():
        return False
    if os.name == "nt":
        from .windows_cli import trusted

        return trusted(path)
    try:
        st = path.stat()
    except OSError:
        return False
    if st.st_uid not in (0, os.getuid()) or st.st_mode & 0o002:
        return False
    return not (st.st_mode & 0o020) or st.st_gid in _TRUSTED_GIDS


def trusted_executable(path: str | Path) -> str | None:
    """`path` itself (absolute, unresolved) when it is an executable file that
    nobody but root, admins or this user can replace: the file, its folder,
    and the file and folder a symlink points to. Else None."""
    p = Path(path)
    if not p.is_absolute() or (os.name == "nt" and p.suffix.lower() != ".exe"):
        return None
    try:
        real = p.resolve(strict=True)
    except (OSError, RuntimeError):
        return None
    if not real.is_file() or not os.access(real, os.X_OK):
        return None
    if all(_safe_owner(x) for x in {p.parent, real, real.parent}):
        return str(p)
    return None


def _path_dirs(env: dict[str, str]) -> list[str]:
    """PATH folders that may be searched: absolute only, never empty, relative or the current folder."""
    try:
        cwd = os.path.realpath(os.getcwd())
    except OSError:
        cwd = None
    out = []
    for entry in env.get("PATH", "").split(os.pathsep):
        if not entry or not os.path.isabs(entry) or os.path.realpath(entry) == cwd:
            continue
        out.append(entry)
    return out


def find_codex(config: Any = None, env: dict[str, str] | None = None, home: Path | None = None) -> str | None:
    """Absolute path to the user's Codex CLI, or None. Looks only; never installs.

    An explicit `codex_bin` / FLICK_CODEX_BIN must be an absolute path to
    a trusted executable, and nothing else is tried. Otherwise the usual install
    folders come first, then absolute PATH folders (empty, relative and
    current-folder entries are skipped). Every candidate must pass
    `trusted_executable`. Callers keep the returned path and use it for every
    Codex command they run."""
    if ownership_issue():
        return None
    env = os.environ if env is None else env
    explicit = (getattr(config, "codex_bin", "") or env.get("FLICK_CODEX_BIN") or "").strip()
    if explicit:
        p = os.path.expanduser(explicit)
        return trusted_executable(p) if os.path.isabs(p) else None
    seen: set[str] = set()
    for folder in [*_candidate_dirs(home or Path.home()), *_path_dirs(env)]:
        if folder in seen or not _safe_owner(Path(folder)):
            continue
        seen.add(folder)
        found = trusted_executable(os.path.join(folder, "codex.exe" if os.name == "nt" else "codex"))
        if found:
            return found
    return None


# Environment the Codex CLI gets: what it needs to run and reach the network,
# never the brain's API keys (OPENAI_API_KEY and friends) or anything else.
_ENV_KEEP = {
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "LANG",
    "TERM",
    "CODEX_HOME",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
    "all_proxy",
    "__CF_USER_TEXT_ENCODING",
}


def child_env(codex: str, env: dict[str, str] | None = None, home: Path | None = None) -> dict[str, str]:
    """A trimmed environment for Codex. PATH holds only trusted folders: where
    `codex` was found, where it really lives (an npm install runs
    `#!/usr/bin/env node`), the usual install folders and the system ones."""
    env = os.environ if env is None else env
    out = {k: v for k, v in env.items() if k in _ENV_KEEP or k.startswith("LC_")}
    if os.name == "nt":
        for k in ("USERPROFILE", "SYSTEMROOT", "WINDIR", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "COMSPEC"):
            if k in env:
                out[k] = env[k]
        out["PATH"] = os.pathsep.join([str(Path(codex).parent), str(Path(out.get("SYSTEMROOT", r"C:\Windows")) / "System32")])
        return out
    folders = [
        os.path.dirname(codex),
        os.path.dirname(os.path.realpath(codex)),
        *_candidate_dirs(home or Path.home()),
        *_SYSTEM_PATH,
    ]
    path: list[str] = []
    for f in folders:
        if f not in path and os.path.isdir(f) and _safe_owner(Path(f)):
            path.append(f)
    out["PATH"] = os.pathsep.join(path)
    return out


def _run(argv: list[str], timeout: float = 15) -> subprocess.CompletedProcess | None:
    """Run a Codex CLI command: trimmed environment, home folder as the working
    folder (no project config from wherever the brain was started)."""
    try:
        return subprocess.run(
            argv,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            capture_output=True,
            text=True,
            timeout=timeout,
            stdin=subprocess.DEVNULL,
            env=child_env(argv[0]),
            cwd=str(Path.home()),
        )
    except (OSError, subprocess.SubprocessError):
        return None


def login_status(codex: str, run: Callable[..., Any] = _run) -> str:
    """ "chatgpt", "api-key", "signed-out" or "unknown". Runs `codex login status`
    and classifies its words; the output itself is never returned or printed."""
    r = run([codex, "login", "status"])
    if r is None:
        return "unknown"
    text = f"{r.stdout or ''}\n{r.stderr or ''}".lower()
    if r.returncode != 0 or "not logged in" in text:
        return "signed-out"
    if "chatgpt" in text:
        return "chatgpt"
    if "api key" in text:
        return "api-key"
    return "unknown"


def available_features(codex: str, run: Callable[..., Any] = _run) -> set[str]:
    r = run([codex, "features", "list"])
    if r is None or r.returncode != 0:
        return set()
    return {line.split()[0] for line in r.stdout.splitlines() if line.strip()}


# What this Codex can turn off, by its binary (path, time, size): the answer
# cannot change while the file does not, and every request makes a provider.
_FEATURES: dict[tuple, set[str]] = {}


def cached_features(codex: str, run: Callable[..., Any], cache: Path | None) -> set[str]:
    """`available_features`, asked once per Codex binary. Every request used to
    start a `codex features list` process of its own (0.1 s on a Mac, seconds
    on a Windows PC). Kept next to the MCP server list across restarts; when
    the app-server then refuses to start, both are asked again."""
    if cache is None:
        return available_features(codex, run)
    try:
        exe = os.stat(codex)
    except OSError:
        return available_features(codex, run)
    key = (str(codex), exe.st_mtime_ns, exe.st_size)
    where = cache.with_name("chatgpt-features.json")
    if (str(where), *key) in _FEATURES and where.exists():
        return _FEATURES[(str(where), *key)]
    found: set[str] = set()
    try:
        kept = json.loads(where.read_text(encoding="utf-8"))
        if isinstance(kept, dict) and kept.get("key") == list(key) and isinstance(kept.get("features"), list):
            found = {f for f in kept["features"] if isinstance(f, str)}
    except (OSError, ValueError):
        pass
    if not found:
        found = available_features(codex, run)
        _keep(where, {"key": list(key), "features": sorted(found)} if found else None)
    if found:
        _FEATURES[(str(where), *key)] = found
    return found


def _keep(path: Path | None, data: Any) -> None:
    """Write a small cache file; failing only makes the next start slower."""
    if path is None or data is None:
        return
    try:
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        path.write_text(json.dumps(data), encoding="utf-8")
    except OSError:
        pass


MCP_LIST_FAILED = "could not list Codex MCP servers, so Flick cannot turn them off"


def mcp_server_names(codex: str, run: Callable[..., Any] = _run, flags: Sequence[str] = ()) -> list[str] | None:
    """Names of every MCP server in the user's Codex config (only the names are
    kept), or None when the list cannot be read completely. `flags` are the
    app-server's `--disable` flags: with plugins off, plugin servers are gone,
    and an override for a server Codex does not have makes it refuse to start."""
    r = run([codex, *flags, "mcp", "list", "--json"])
    if r is None or r.returncode != 0:
        return None
    try:
        data = json.loads(r.stdout)
    except (TypeError, ValueError):
        return None
    if not isinstance(data, list):
        return None
    names = []
    for s in data:
        if not isinstance(s, dict) or not isinstance(s.get("name"), str) or not s["name"]:
            return None  # an entry we cannot name is a server we cannot turn off
        names.append(s["name"])
    return names


def _names_key(codex: str, flags: Sequence[str]) -> dict[str, Any] | None:
    """What a cached MCP server list depends on: this Codex binary and the
    user's Codex config file, as they are now. None: either cannot be read."""
    home = Path(os.environ["CODEX_HOME"]) if os.environ.get("CODEX_HOME") else Path.home() / ".codex"
    config = home / "config.toml"
    try:
        exe = os.stat(codex)
        conf = os.stat(config) if config.exists() else None
    except OSError:
        return None
    return {
        "codex": [str(codex), exe.st_mtime_ns, exe.st_size],
        "flags": list(flags),
        "config": [str(config), conf.st_mtime_ns, conf.st_size] if conf else None,
    }


def cached_mcp_server_names(
    codex: str, run: Callable[..., Any], flags: Sequence[str], cache: Path | None
) -> list[str] | None:
    """`mcp_server_names`, kept in `cache` (Flick's own Codex folder) while the
    Codex binary and the user's config file are unchanged. `codex mcp list`
    took 3.7 s on a Windows PC with 17 servers in its config, most of the
    first reply's wait (7 to 8 s against 2.6 to 3.8 s on the Mac). A cached
    list is still proven against the running app-server (`verify_no_mcp`),
    and the provider asks Codex again when that fails."""
    key = _names_key(codex, flags) if cache is not None else None
    if cache is not None and key is not None:
        try:
            kept = json.loads(cache.read_text(encoding="utf-8"))
            names = kept.get("names") if isinstance(kept, dict) and kept.get("key") == key else None
            if isinstance(names, list) and all(isinstance(n, str) and _BARE_KEY.match(n) for n in names):
                return names
        except (OSError, ValueError):
            pass
    names = mcp_server_names(codex, run, flags)
    if names is not None and cache is not None and key is not None:
        try:
            cache.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            cache.write_text(json.dumps({"key": key, "names": names}), encoding="utf-8")
        except OSError:
            pass  # only slower next time
    return names


def launch_argv(codex: str, run: Callable[..., Any] = _run, cache: Path | None = None) -> list[str]:
    """The locked-down `codex app-server` command line. Raises ProviderError when
    this Codex cannot be locked down (fail closed). `cache`: where the MCP
    server list may be kept (`cached_mcp_server_names`)."""
    features = cached_features(codex, run, cache)
    missing = [f for f in REQUIRED_DISABLED if f not in features]
    if missing:
        raise ProviderError(
            f"this Codex CLI cannot turn off {', '.join(missing)}, so Flick will not run it. "
            "Update Codex (`codex --version`) and try again."
        )
    flags = [x for f in DISABLE_FEATURES if f in features for x in ("--disable", f)]
    names = cached_mcp_server_names(codex, run, flags, cache)
    if names is None:
        raise ProviderError(MCP_LIST_FAILED)
    argv = [codex, "app-server", *flags, "-c", 'web_search="disabled"']
    for name in names:  # every server, also those already off: the override is what we can prove
        if not _BARE_KEY.match(name):
            raise ProviderError(
                f"cannot turn off the Codex MCP server {name!r} for Flick; rename or disable it in ~/.codex/config.toml"
            )
        argv += ["-c", f"mcp_servers.{name}.enabled=false"]
    return argv


def disabled_mcp_servers(argv: Sequence[str]) -> set[str]:
    """The MCP server names `launch_argv` turned off."""
    return {
        a[len("mcp_servers.") : -len(".enabled=false")]
        for a in argv
        if a.startswith("mcp_servers.") and a.endswith(".enabled=false")
    }


async def verify_no_mcp(client: "CodexClient", disabled: set[str]) -> None:
    """Ask the running app-server which MCP servers it has. Every one must be a
    server Flick turned off, with no tools. Anything else, or no answer,
    stops the provider before any thread starts (fail closed)."""
    cursor = None
    for _ in range(50):
        params: dict[str, Any] = {"detail": "toolsAndAuthOnly"}
        if cursor:
            params["cursor"] = cursor
        try:
            page = await client.request("mcpServerStatus/list", params, timeout=30)
        except ProviderError as exc:
            raise ProviderError(
                f"could not confirm that Codex MCP servers are off ({exc}), so Flick will not use this Codex"
            ) from exc
        data = page.get("data") if isinstance(page, dict) else None
        if not isinstance(data, list):
            raise ProviderError("could not confirm that Codex MCP servers are off (unexpected answer)")
        for server in data:
            name = server.get("name") if isinstance(server, dict) else None
            if name not in disabled or server.get("tools"):
                raise ProviderError(
                    f"the Codex MCP server {name!r} is still on, so Flick will not use this Codex. "
                    "Disable it in ~/.codex/config.toml"
                )
        cursor = page.get("nextCursor")
        if not cursor:
            return
    raise ProviderError("could not confirm that Codex MCP servers are off (too many pages)")


# ---------------------------------------------------------------------- transport
class Transport:
    """One JSON-RPC peer: newline-delimited JSON objects."""

    async def send(self, msg: dict) -> None:
        raise NotImplementedError

    async def recv(self) -> dict | None:
        """Next message, or None when the peer is gone."""
        raise NotImplementedError

    async def close(self) -> None:
        raise NotImplementedError

    def stderr_tail(self) -> str:
        return ""


_LIVE_PIDS: set[int] = set()


@atexit.register
def _kill_leftovers() -> None:
    for pid in list(_LIVE_PIDS):
        try:
            os.kill(pid, 15)
        except OSError:
            pass


class ProcessTransport(Transport):
    """Runs the Codex CLI as a child process and speaks JSON-RPC on its stdio."""

    def __init__(self, argv: list[str], cwd: str | None = None, env: dict[str, str] | None = None):
        self.argv, self.cwd = argv, cwd
        self.env = child_env(argv[0]) if env is None else env
        self.proc: asyncio.subprocess.Process | None = None
        self._err: deque[str] = deque(maxlen=20)
        self._err_task: asyncio.Task | None = None

    async def start(self) -> None:
        try:
            self.proc = await asyncio.create_subprocess_exec(
                *self.argv,
                cwd=self.cwd,
                env=self.env,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
                stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.PIPE,
                limit=32 * 1024 * 1024,
            )
        except OSError as exc:
            raise ProviderError(f"could not start the Codex CLI ({exc.strerror or exc})") from exc
        _LIVE_PIDS.add(self.proc.pid)
        self._err_task = asyncio.create_task(self._drain_stderr())

    async def _drain_stderr(self) -> None:
        assert self.proc and self.proc.stderr
        while line := await self.proc.stderr.readline():
            self._err.append(line.decode("utf-8", "replace").rstrip())

    def stderr_tail(self) -> str:
        return " | ".join(list(self._err)[-3:])[-400:]

    async def send(self, msg: dict) -> None:
        if not self.proc or not self.proc.stdin or self.proc.stdin.is_closing():
            raise ProviderError("the Codex CLI is not running")
        self.proc.stdin.write((json.dumps(msg, separators=(",", ":")) + "\n").encode())
        try:
            await self.proc.stdin.drain()
        except (BrokenPipeError, ConnectionResetError) as exc:
            raise ProviderError("the Codex CLI closed its input") from exc

    async def recv(self) -> dict | None:
        assert self.proc and self.proc.stdout
        while True:
            try:
                line = await self.proc.stdout.readline()
            except (ValueError, asyncio.LimitOverrunError):
                continue  # an oversized line: skip it rather than stall
            if not line:
                return None
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            if isinstance(msg, dict):
                return msg

    async def close(self) -> None:
        p = self.proc
        if p is None:
            return
        if p.returncode is None:
            try:
                if p.stdin and not p.stdin.is_closing():
                    p.stdin.close()
                async with asyncio.timeout(2):
                    await p.wait()
            except (TimeoutError, ProcessLookupError, OSError):
                try:
                    p.kill()
                    await p.wait()
                except ProcessLookupError:
                    pass
        _LIVE_PIDS.discard(p.pid)
        if self._err_task:
            self._err_task.cancel()


# ------------------------------------------------------------------ JSON-RPC client
# How long the very first step waits for the plan's model list, when no earlier
# list is kept.
MODELS_WAIT_S = 3.0


def _kept_models(path: Path | None) -> list[dict]:
    try:
        kept = json.loads(path.read_text(encoding="utf-8")) if path is not None else []
    except (OSError, ValueError):
        return []
    return [m for m in kept if isinstance(m, dict) and m.get("id")] if isinstance(kept, list) else []


class CodexClient:
    """JSON-RPC client for `codex app-server`. Routes server requests and
    notifications to the thread they belong to."""

    def __init__(self, transport: Transport):
        self.t = transport
        self._next = 0
        self._pending: dict[Any, asyncio.Future] = {}
        self._threads: dict[str, asyncio.Queue] = {}
        self._reader: asyncio.Task | None = None
        self.closed = False
        self.account: dict | None = None
        self._models: list[dict] | None = None
        self._asking_models: asyncio.Task | None = None
        self._models_waited = False
        # (the user's model, fast tier wanted) -> the (model, tier) to ask
        # for: every task has its own provider, so what Codex refused once is
        # remembered here.
        self.settled: dict[tuple[str, bool], tuple[str, str]] = {}
        self.loop = asyncio.get_running_loop()

    async def start(self) -> None:
        self._reader = asyncio.create_task(self._read_loop())
        await self.request(
            "initialize",
            {
                "clientInfo": {"name": "flick", "title": "Flick", "version": __version__},
                "capabilities": {"experimentalApi": True},  # needed for dynamicTools
            },
            timeout=30,
        )
        await self.t.send({"method": "initialized"})
        acct = await self.request("account/read", {}, timeout=30)
        self.account = acct.get("account") if isinstance(acct, dict) else None

    def stop_turn(self, thread_id: str, turn_id: str) -> None:
        """Tell Codex to stop this turn. Fire and forget, so cancellation is
        never held up."""
        if not turn_id or self.closed:
            return
        try:
            task = asyncio.ensure_future(
                self.request("turn/interrupt", {"threadId": thread_id, "turnId": turn_id}, timeout=5)
            )
            task.add_done_callback(lambda t: t.cancelled() or t.exception())
        except RuntimeError:
            pass  # the event loop is already shutting down

    async def models(self, last: Path | None = None) -> list[dict]:
        """The plan's models with their service tiers (`model/list`). The last
        list this computer got is kept in `last` and used at once, while
        Codex is asked again in the background. Without one, the first caller
        waits up to MODELS_WAIT_S; an answer that comes later counts from
        then on. Empty means not known yet, and is never kept."""
        if self._models is not None:
            return self._models
        if self._asking_models is None or self._asking_models.done():
            self._asking_models = asyncio.create_task(self._ask_models(last))
        if kept := _kept_models(last):
            return kept
        if not self._models_waited:
            self._models_waited = True
            await asyncio.wait({self._asking_models}, timeout=MODELS_WAIT_S)
        return self._models or []

    async def _ask_models(self, last: Path | None) -> None:
        found: list[dict] = []
        cursor = None
        try:
            for _ in range(5):  # pages
                page = await self.request("model/list", {"cursor": cursor} if cursor else {}, timeout=60)
                data = page.get("data") if isinstance(page, dict) else None
                found += [m for m in data or [] if isinstance(m, dict)]
                cursor = page.get("nextCursor") if isinstance(page, dict) else None
                if not cursor:
                    break
        except ProviderError:
            return  # asked again at the next step
        if not found:
            return
        found = [{k: m[k] for k in ("id", "model", "isDefault", "inputModalities", "serviceTiers") if k in m} for m in found]
        if self._models is None and _kept_models(last) not in ([], found):
            self.settled.clear()  # the plan's models changed: choose again
        self._models = found
        _keep(last, found)

    async def _read_loop(self) -> None:
        try:
            while (msg := await self.t.recv()) is not None:
                if "method" in msg:
                    tid = (msg.get("params") or {}).get("threadId") if isinstance(msg.get("params"), dict) else None
                    q = self._threads.get(tid) if tid else None
                    if q is not None:
                        q.put_nowait(msg)
                    elif "id" in msg:  # a server request for no thread we run: refuse it
                        await self._refuse(msg)
                elif "id" in msg:
                    fut = self._pending.pop(msg["id"], None)
                    if fut and not fut.done():
                        fut.set_result(msg)
        except ProviderError:
            pass
        finally:
            self.closed = True
            gone = ProviderError(
                "the Codex CLI stopped" + (f": {self.t.stderr_tail()}" if self.t.stderr_tail() else "")
            )
            for fut in self._pending.values():
                if not fut.done():
                    fut.set_exception(gone)
            self._pending.clear()
            for q in self._threads.values():
                q.put_nowait(None)

    async def _refuse(self, msg: dict) -> None:
        await self.reply(msg, error={"code": -32601, "message": "not supported by Flick"})

    async def request(self, method: str, params: dict, timeout: float = 60) -> Any:
        if self.closed:
            raise ProviderError("the Codex CLI is not running")
        self._next += 1
        rid = self._next
        fut = asyncio.get_running_loop().create_future()
        self._pending[rid] = fut
        await self.t.send({"method": method, "id": rid, "params": params})
        try:
            # asyncio.timeout, not wait_for: on Python 3.11 wait_for drops a
            # cancel that lands as the reply arrives (see stream()).
            async with asyncio.timeout(timeout):
                msg = await fut
        except TimeoutError as exc:
            self._pending.pop(rid, None)
            raise ProviderError(f"the Codex CLI did not answer {method} in {timeout:.0f} s") from exc
        if "error" in msg:
            err = msg["error"] if isinstance(msg["error"], dict) else {}
            raise ProviderError(f"Codex {method} failed: {str(err.get('message') or 'error')[:200]}")
        return msg.get("result")

    async def reply(self, request: dict, result: Any = None, error: dict | None = None) -> None:
        body: dict[str, Any] = {"id": request["id"]}
        body.update({"error": error} if error is not None else {"result": result})
        try:
            await self.t.send(body)
        except ProviderError:
            pass

    def subscribe(self, thread_id: str) -> asyncio.Queue:
        q: asyncio.Queue = asyncio.Queue()
        self._threads[thread_id] = q
        if self.closed:
            q.put_nowait(None)
        return q

    def unsubscribe(self, thread_id: str) -> None:
        self._threads.pop(thread_id, None)

    async def close(self) -> None:
        self.closed = True
        await self.t.close()
        if self._reader:
            self._reader.cancel()


# One app-server per command line, on the event loop that started it.
_CLIENTS: dict[tuple[str, ...], CodexClient] = {}
_LOCKS: dict[tuple[str, ...], tuple[asyncio.AbstractEventLoop, asyncio.Lock]] = {}


async def shared_client(
    argv: list[str], cwd: str | None, transport_factory: Callable[[list[str], str | None], Transport] | None = None
) -> CodexClient:
    loop = asyncio.get_running_loop()
    key = tuple(argv)
    if key not in _LOCKS or _LOCKS[key][0] is not loop:
        _LOCKS[key] = (loop, asyncio.Lock())
    async with _LOCKS[key][1]:
        client = _CLIENTS.get(key)
        if client is not None and not client.closed and client.loop is loop:
            return client
        if transport_factory is not None:
            transport = transport_factory(argv, cwd)
        else:
            transport = ProcessTransport(argv, cwd)
        if hasattr(transport, "start"):
            await transport.start()
        client = CodexClient(transport)
        try:
            await client.start()
            await verify_no_mcp(client, disabled_mcp_servers(argv))
        except BaseException:
            await client.close()
            raise
        _CLIENTS[key] = client
        return client


def running() -> bool:
    """Is an app-server of this process up, on this event loop?"""
    loop = asyncio.get_running_loop()
    return any(not c.closed and c.loop is loop for c in _CLIENTS.values())


async def close_all() -> None:
    """Stop every app-server this process started (tests, shutdown)."""
    for key, client in list(_CLIENTS.items()):
        _CLIENTS.pop(key, None)
        await client.close()
    _LOCKS.clear()


# ------------------------------------------------------------------------ provider
def split_lines(raw: Any) -> list[str]:
    """Tool arguments -> clean command lines (strings only, no blank lines, capped)."""
    items = raw.get("lines") if isinstance(raw, dict) else raw
    if isinstance(items, str):
        items = [items]
    if not isinstance(items, list):
        return []
    out: list[str] = []
    for item in items[:MAX_LINES_PER_CALL]:
        if not isinstance(item, str):
            continue
        # JSON may have decoded the line breaks inside one quoted answer.
        # Escape them before splitting command lines. Only a whole, delimited
        # display string gets this treatment, never an action.
        item = item.strip().replace("\r\n", "\n").replace("\r", "\n")
        if "\n" in item and re.fullmatch(r'(?:say|done|answer)\s+"(?:[^"\\]|\\.)*"', item, re.S):
            item = item.replace("\n", r"\n")
        for line in item.split("\n"):
            line = line.strip()
            if line:
                # The parser bounds the decoded text. Escaped characters can
                # take two bytes on the wire, plus the verb and quotes.
                limit = 2 * MAX_ANSWER + 16 if line.startswith(('say "', 'done "', 'answer "')) else MAX_LINE_CHARS
                out.append(line[:limit])
    return out[:MAX_LINES_PER_CALL]


def build_input(
    messages: Sequence[Message], images: Sequence[Frame], preamble: str = TOOL_PREAMBLE
) -> tuple[str, list[dict]]:
    """(instructions, turn input). Images go inline as data URLs, never to disk."""
    system = "\n\n".join(m.content for m in messages if m.role == "system" and m.content)
    convo = [m for m in messages if m.role != "system" and m.content]
    if len(convo) == 1:
        text = convo[0].content
    else:
        text = "\n\n".join(f"[{m.role}]\n{m.content}" for m in convo)
    items: list[dict] = []
    for n, f in enumerate(images, 1):
        if len(images) > 1 and f.label:
            items.append({"type": "text", "text": f"Image {n}, {f.label}:", "text_elements": []})
        items.append({"type": "image", "url": f.data_url()})
    items.append(
        {"type": "text", "text": text or "Look at the screen and choose the next commands.", "text_elements": []}
    )
    return preamble + system, items


# The element list in a turn's context (brain/prompt.py build_context).
_LIST = re.compile(r"(?ms)^Elements \(accessibility.*?(?=^Held modifiers:)")
_SAME_LIST = "Elements: the same list as in your last screen, with the same numbers.\n"


class PlanTask:
    """One task on one Codex turn that stays open. The model calls the tool
    with its next lines; the screen after they ran is the answer to that
    call, or is steered into the running turn together with its picture. The instructions
    and earlier screens are not sent again, and the model does not start from
    nothing each step: the next line comes about a third sooner
    (docs/chatgpt-plan.md).

    Anything out of the ordinary (a stop, a new request from the user, an
    error, other instructions, a long thread) drops the turn, and the next
    step starts a new thread with the whole screen, as without this."""

    def __init__(self, provider: "ChatGPTProvider"):
        self._provider = provider
        self.client: CodexClient | None = None
        self.strong = False  # the rest of this task is planned by the plan's own default model
        self.forget()

    def forget(self) -> None:
        self.thread_id = self.turn_id = self.instructions = self.listed = ""
        self.queue: asyncio.Queue | None = None
        self.pending: dict | None = None  # the tool call that waits for the next screen
        self.calls: set[str] = set()
        self.turns = self.tokens = 0

    def __getattr__(self, name: str) -> Any:
        return getattr(self._provider, name)

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        stream = self._provider.stream(messages, images=images, tools=tools, max_tokens=max_tokens, task=self)
        try:
            async for delta in stream:
                yield delta
        finally:
            await stream.aclose()

    def stronger(self) -> bool:
        """The fast model is stuck: plan the rest of this task with the
        plan's own default. False when that is what runs already, or when
        the user picked the model: their pick stays."""
        if self.strong or self._provider.model or not self._provider._ask_model:
            return False
        self.drop()
        self.strong = True
        return True

    def goes_on(self, client: "CodexClient", instructions: str) -> bool:
        """Can the next screen go to the open thread?"""
        return (
            bool(self.thread_id)
            and self.client is client
            and not client.closed
            and self.instructions == instructions
            and self.turns < KEEP_TURNS
            and self.tokens < KEEP_TOKENS
        )

    def news(self, items: list[dict]) -> list[dict]:
        """The turn input without an element list the model already has."""
        out = []
        for item in items:
            text = item.get("text") if item is items[-1] else None  # before it: the pictures' names
            if isinstance(text, str) and (m := _LIST.search(text)):
                if self.listed == m[0]:
                    item = {**item, "text": text.replace(m[0], _SAME_LIST, 1)}
                self.listed = m[0]
            elif isinstance(text, str):
                self.listed = ""
            out.append(item)
        return out

    def note_tokens(self, params: dict) -> None:
        self.tokens = int(((params.get("tokenUsage") or {}).get("last") or {}).get("inputTokens") or 0)

    def drop(self) -> None:
        """Stop the open Codex turn, if any. Fire and forget."""
        client, thread_id, turn_id = self.client, self.thread_id, self.turn_id
        self.forget()
        if client is not None and thread_id:
            client.unsubscribe(thread_id)
            client.stop_turn(thread_id, turn_id)

    close = drop


# codexErrorInfo values (app-server v2 TurnError) that mean the service is
# busy, not that this request or account is at fault: a fresh turn can work.
_BUSY_KINDS = {"serverOverloaded"}


# and the ones that mean Codex will not run the model or tier it was asked for.
_REFUSED_KINDS = {"modelNotFound", "badRequest", "flexUnavailable", "policyCapacityUnavailable"}


# When a new thread stays silent, the step is asked a second time after
# SECOND_AFTER_S (new threads on a Mac: median 2.0 s, 9 of 162 over 4 s, 3 over
# 8 s; the steps of an open turn: none of 687 over 5.2 s), and both get
# SECOND_WAIT_S more.
SECOND_AFTER_S = 4.0
SECOND_WAIT_S = 6.0

# What a turn can answer with, besides a tool call: its words, or its end.
_ANSWERS = {"item/agentMessage/delta", "turn/completed", "error"}


def _failed(msg: dict | None) -> bool:
    """The turn ended, or Codex stopped, without an answer."""
    return msg is None or ("id" not in msg and msg.get("method") in ("turn/completed", "error"))


class _NotAllowed(ProviderError):
    """Codex started something other than Flick's one tool: the task stops."""


class _Silent(ProviderError):
    """The open turn ended without a word about the new screen (the model had
    written done and took itself to be finished)."""


class _Refused(ProviderError):
    """Codex would not run this model or tier, before any line of the reply."""

    def __init__(self, message: str, kind: str):
        super().__init__(message)
        self.kind = kind


def _failure(prefix: str, err: dict, sent: bool) -> ProviderError:
    """The error to raise for a turn Codex failed."""
    text = f"{prefix}: {str(err.get('message') or 'unknown')[:200]}"
    kind = err.get("codexErrorInfo")
    if not sent and isinstance(kind, str) and kind in _REFUSED_KINDS:
        return _Refused(text, kind)
    return ProviderError(text)


def _busy(err: dict) -> bool:
    info = err.get("codexErrorInfo")
    return isinstance(info, str) and info in _BUSY_KINDS


class ChatGPTProvider:
    """Plans with the user's ChatGPT plan through their own Codex CLI."""

    supports_images = True
    supports_audio_in = False
    coordinate_space = "pixels"

    def __init__(
        self,
        model: str = "",
        *,
        codex_bin: str | None = None,
        workdir: str | None = None,
        effort: str = "low",
        argv: list[str] | None = None,
        transport_factory: Callable[[list[str], str | None], Transport] | None = None,
        turn_timeout_s: float = 45.0,
        first_line_s: float = 8.0,
        idle_gap_s: float = 15.0,
        second_after_s: float = 0.0,
        end_after_call: bool = False,
        fast_tier: bool = True,
        keep_turn: bool = False,
    ):
        # The tool call is the turn: its lines are all the model was asked
        # for ("call it once with all of them, then end your turn"). On: the
        # stream ends as soon as those lines are out and Codex is told to
        # stop, instead of waiting for the model to answer the tool result
        # and close the turn itself (0.9 to 1.3 s more per turn, measured
        # with scripts/profile_step.py). The next turn starts that much
        # sooner. create() turns it on.
        self.end_after_call = end_after_call
        # One Codex turn per task instead of a new thread per step (PlanTask).
        self.keep_turn = keep_turn
        self.model = "" if model in ("", "default") else model
        self.name = f"chatgpt:{self.model or 'default'}"
        # What to ask Codex for, settled from the plan's model list (`_settle`)
        # and stepped down when Codex refuses it (`_step_down`).
        self.fast_tier = fast_tier
        self._ask_model = self.model
        self._ask_tier = ""
        # The model and tier Codex says it runs (thread/start's answer), for
        # Settings and the run log; "" until known.
        self.model_used = ""
        self.tier_used = ""
        self.codex_bin = codex_bin
        self.workdir = workdir
        self.effort = effort
        self._argv = argv
        self._factory = transport_factory
        self.turn_timeout_s = turn_timeout_s
        # Voice is interactive: a turn that has written nothing at all after
        # this long (2 to 4 s is usual) is abandoned before any effect and
        # planned once more (ProviderBusy), instead of a silent wait.
        self.first_line_s = first_line_s
        # Set when a turn was abandoned for writing nothing: the next turn
        # (the brain plans the same one once more, its last try) waits up to
        # turn_timeout_s instead. Live (Windows, 2048): ChatGPT's first line
        # came 9 to 16 s and more after the turn started at times, with or
        # without the element list, and the second short window failed the
        # task like the first.
        self._silent_last = False
        self.idle_gap_s = idle_gap_s
        # Ask a silent first step a second time after this long (0: never).
        self.second_after_s = second_after_s
        self.second_requests = 0
        self.timing = StreamTiming()

    def _names_cache(self) -> Path | None:
        # Beside the work folder, never in it: that folder is the model's
        # working directory and holds nothing.
        return Path(self.workdir).with_name("chatgpt-mcp-servers.json") if self.workdir else None

    def _models_file(self) -> Path | None:
        return Path(self.workdir).with_name("chatgpt-models.json") if self.workdir else None

    def _launch(self) -> list[str]:
        if self._argv is None:
            if not self.codex_bin:
                raise ProviderError(ownership_issue() or INSTALL_HINT)
            self._argv = launch_argv(self.codex_bin, cache=self._names_cache())
        return self._argv

    async def _client(self) -> CodexClient:
        cache = self._names_cache()
        kept = self._argv is None and cache is not None and cache.exists()
        argv = await asyncio.to_thread(self._launch) if self._argv is None else self._argv
        if self.workdir:
            Path(self.workdir).mkdir(mode=0o700, parents=True, exist_ok=True)
            # An earlier build kept the list inside the work folder.
            (Path(self.workdir) / "mcp-servers.json").unlink(missing_ok=True)
        try:
            client = await shared_client(argv, self.workdir, self._factory)
        except ProviderError:
            if not kept or cache is None:
                raise
            # What was kept may no longer match this Codex: ask it again.
            cache.unlink(missing_ok=True)
            cache.with_name("chatgpt-features.json").unlink(missing_ok=True)
            self._argv = None
            argv = await asyncio.to_thread(self._launch)
            client = await shared_client(argv, self.workdir, self._factory)
        if not client.account:
            raise ProviderError(f"the Codex CLI is not signed in. {SIGN_IN_HINT}")
        return client

    async def warm(self) -> None:
        """Start the shared app-server now (no thread, no turn, nothing sent
        about the screen), so the first request does not wait for it. A
        failure here changes nothing: the first request reports it as before."""
        await self._settle(await self._client())

    async def _settle(self, client: CodexClient) -> None:
        """Pick the model and tier once, from the plan's own list."""
        key = (self.model, self.fast_tier)
        if key not in client.settled:
            models = {str(m.get("id") or m.get("model") or ""): m for m in await client.models(self._models_file())}
            ask = self.model
            if not ask and "image" in (models.get(PREFERRED_MODEL, {}).get("inputModalities") or ()):
                ask = PREFERRED_MODEL
            tiers = models.get(ask or self._plan_default(models), {}).get("serviceTiers") or ()
            fast = self.fast_tier and any(isinstance(t, dict) and t.get("id") == FAST_TIER for t in tiers)
            choice = (ask, FAST_TIER if fast else "")
            if models:  # not known yet: this step runs on the plan's default, the next one looks again
                client.settled[key] = choice
            if not self.model_used:
                self.model_used, self.tier_used = ask or self._plan_default(models), choice[1]
        else:
            choice = client.settled[key]
        self._ask_model, self._ask_tier = choice
        if not self.model_used:
            self.model_used = self._ask_model or self._plan_default(
                {str(m.get("id") or ""): m for m in await client.models(self._models_file())}
            )
            self.tier_used = self._ask_tier

    @staticmethod
    def _plan_default(models: dict[str, dict]) -> str:
        return next((name for name, m in models.items() if m.get("isDefault") is True), "")

    def _step_down(self, client: CodexClient, kind: str = "") -> bool:
        """Codex refused what was asked for. Ask for less from now on: first
        without the tier, then (only when Flick chose the model, never when
        the user did) the plan's own default. False when nothing is left to
        drop."""
        model, tier = self._ask_model, self._ask_tier
        chosen = bool(model) and not self.model
        if tier and not (chosen and kind == "modelNotFound"):
            tier = ""
        elif chosen:
            model = tier = ""
        else:
            return False
        client.settled[(self.model, self.fast_tier)] = (model, tier)
        return True

    async def _start_thread(self, client: CodexClient, instructions: str, strong: bool = False) -> str:
        """A thread for one turn; its id. A refused tier or model is dropped
        and asked again without it."""
        while True:
            await self._settle(client)
            try:
                started = await client.request("thread/start", self._thread_params(instructions, strong)) or {}
                break
            except ProviderError:
                if client.closed or strong or not self._step_down(client):
                    raise
        thread_id = str((started.get("thread") or {}).get("id") or "")
        if not thread_id:
            raise ProviderError("Codex thread/start returned no thread id")
        self.model_used = str(started.get("model") or ("" if strong else self._ask_model) or self.model_used)
        self.tier_used = str(started.get("serviceTier") or "") if "serviceTier" in started else self._ask_tier
        return thread_id

    def _thread_params(self, instructions: str, strong: bool = False) -> dict:
        p: dict[str, Any] = {
            "baseInstructions": instructions,
            "sandbox": "read-only",
            "approvalPolicy": "never",
            "ephemeral": True,
            "dynamicTools": [TOOL_SPEC],
            "config": {"web_search": "disabled"},
            "serviceName": "flick",
        }
        if self.workdir:
            p["cwd"] = self.workdir
        if strong:
            return p  # the plan's own default, at its normal speed and use
        if self._ask_model:
            p["model"] = self._ask_model
        if self._ask_tier:
            p["serviceTier"] = self._ask_tier
        return p

    def open_task(self) -> "PlanTask | None":
        """What plans the steps of one task (brain/loop.py closes it at the
        end), or None: every step stands alone."""
        return PlanTask(self) if self.keep_turn else None

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
        task: "PlanTask | None" = None,
    ) -> AsyncIterator[str]:
        self.timing = StreamTiming()
        while True:
            client = await self._client()
            turn = self._turn(client, messages, images, task)
            try:
                async for delta in turn:
                    yield delta
                return
            except _Silent:
                continue  # the thread is dropped: plan this step on a new one
            except _Refused as exc:
                if not self._step_down(client, exc.kind):
                    raise
            finally:
                await turn.aclose()

    async def _go_on(self, client: CodexClient, task: PlanTask, items: list[dict]) -> str:
        """Give the open thread the next screen; the id of its turn."""
        while task.queue is not None and not task.queue.empty():
            msg = task.queue.get_nowait()
            if msg is None or msg.get("method") in ("error", "turn/completed"):
                raise ProviderError("the Codex turn ended while its lines ran")
            if "id" in msg:
                await self._deny(client, msg)
                raise _NotAllowed(f"Codex asked for {msg.get('method')}, which Flick does not allow; the step was stopped")
            self._check_item(msg)
            if msg.get("method") == "thread/tokenUsage/updated":
                task.note_tokens(msg.get("params") or {})
        items = task.news(items)
        if task.pending is None:  # the model closed its turn itself
            turn = await client.request("turn/start", self._turn_params(task.thread_id, items))
            return str(((turn or {}).get("turn") or {}).get("id") or "")
        *pictures, screen = items  # the pictures with their names, then the text
        if pictures:
            # Codex takes a picture as the user's input, not in a tool answer
            # (there the model got it as text: 22,000 tokens and no picture).
            # Live: the screen from before the first change came last, under
            # "the screen as it is now", and the model did its work again.
            several = sum(i["type"] == "image" for i in pictures) > 1
            # The words come after the picture, with it. As the tool's answer they
            # came before it, and the model planned on the picture alone: what a
            # lookup had found was used 0 times of 6, like this 6 of 6.
            text = f"{NEW_PICTURES if several else NEW_PICTURE}\n\n{screen['text']}"
            said = {"type": "text", "text": text, "text_elements": []}
            screen = {**screen, "text": NEXT_SCREEN}
            await client.request(
                "turn/steer",
                {"threadId": task.thread_id, "expectedTurnId": task.turn_id, "input": [*pictures, said]},
                timeout=5,
            )
        msg, task.pending = task.pending, None
        await client.reply(msg, {"success": True, "contentItems": [{"type": "inputText", "text": screen["text"]}]})
        return task.turn_id

    @staticmethod
    def _check_item(msg: dict) -> None:
        """Raise when Codex started a step Flick does not allow."""
        if msg.get("method") != "item/started":
            return
        item = (msg.get("params") or {}).get("item") or {}
        kind = item.get("type")
        if kind not in ALLOWED_ITEMS or (kind == "dynamicToolCall" and item.get("tool") != TOOL_NAME):
            raise _NotAllowed(f"Codex started a {kind} step, which Flick does not allow; the step was stopped")

    def _turn_params(self, thread_id: str, items: list[dict]) -> dict:
        p: dict[str, Any] = {"threadId": thread_id, "input": items}
        if self.effort:
            p["effort"] = self.effort
        return p

    async def look_up(self, question: str, instructions: str) -> str:
        """The answer to a general question, from a web search: a thread of
        its own with Codex's search and nothing else. No picture, no screen
        text and no command tool go with it, and the threads that plan keep
        the search off."""
        client = await self._client()
        await self._settle(client)
        params = self._thread_params(instructions)
        del params["dynamicTools"]
        params["config"] = {"web_search": "live"}
        started = await client.request("thread/start", params) or {}
        thread_id = str((started.get("thread") or {}).get("id") or "")
        if not thread_id:
            raise ProviderError("Codex thread/start returned no thread id")
        queue = client.subscribe(thread_id)
        turn_id, over, said = "", False, ""
        try:
            turn = await client.request(
                "turn/start", self._turn_params(thread_id, [{"type": "text", "text": question, "text_elements": []}])
            )
            turn_id = str(((turn or {}).get("turn") or {}).get("id") or "")
            while not over:
                msg = await queue.get()
                if msg is None or (msg.get("method") == "error" and not (msg.get("params") or {}).get("willRetry")):
                    over = True
                    raise ProviderError("the web search ended without an answer")
                if "id" in msg:
                    await self._deny(client, msg)
                    raise _NotAllowed(f"Codex asked for {msg.get('method')}, which Flick does not allow; the search was stopped")
                item = (msg.get("params") or {}).get("item") or {}
                if msg.get("method") == "item/started" and item.get("type") not in SEARCH_ITEMS:
                    raise _NotAllowed(f"Codex started a {item.get('type')} step, which Flick does not allow; the search was stopped")
                if msg.get("method") == "item/completed" and item.get("type") == "agentMessage":
                    said = str(item.get("text") or said)
                over = msg.get("method") == "turn/completed"
            return said.strip()
        finally:
            client.unsubscribe(thread_id)
            if not over and turn_id:
                client.stop_turn(thread_id, turn_id)

    async def _turn(
        self, client: CodexClient, messages: list[Message], images: Sequence[Frame], task: PlanTask | None = None
    ) -> AsyncIterator[str]:
        """One step, on the model and tier asked for now: a thread with one
        turn, or the next screen for the turn `task` keeps open."""
        instructions, items = build_input(messages, images, KEEP_PREAMBLE if task else TOOL_PREAMBLE)
        turn_id = ""
        goes_on = task is not None and task.goes_on(client, instructions)
        if goes_on:
            try:
                turn_id = await self._go_on(client, task, items)
            except ProviderError as exc:
                if client.closed or isinstance(exc, _NotAllowed):
                    task.drop()
                    raise
                goes_on = False  # nothing of this step ran: plan it on a new thread
            except BaseException:
                task.drop()
                raise
        if goes_on:
            thread_id, queue = task.thread_id, task.queue
            self.timing.mark_headers()
        else:
            if task is not None:
                task.drop()
            thread_id = await self._start_thread(client, instructions, bool(task and task.strong))
            queue = client.subscribe(thread_id)
            if task is not None:
                task.client, task.thread_id, task.queue, task.instructions = client, thread_id, queue, instructions
                task.news(items)  # from here on it has this list
        heard: deque[dict | None] = deque()  # read while two requests raced, handled first below
        finished = False
        keep = False  # the thread stays open for the task's next step
        sent_lines = 0
        text: list[str] = []
        # Each tool call runs once: Codex can deliver a call again (the same
        # callId), also after a retry (an `error` with willRetry), which
        # continues the reply rather than writing it again. The lines go out
        # as Deltas at their offset in the reply, so the brain passes on only
        # what did not already run (brain/stream_guard.py).
        calls_seen: set[str] = set() if task is None else task.calls
        attempt = 0
        attempt_len = 0
        try:
            if not goes_on:
                turn = await client.request("turn/start", self._turn_params(thread_id, items))
                turn_id = str(((turn or {}).get("turn") or {}).get("id") or "")
                self.timing.mark_headers()
            # A deadline per read, never around the yields below: those would
            # make it cancel the brain's own task. asyncio.timeout, not
            # wait_for: on Python 3.11, wait_for drops a cancel that lands as
            # the message arrives, and the brain then waits forever for a
            # turn it cancelled (an early done during the Codex turn).
            if not goes_on and self.second_after_s:
                won = await self._first_to_answer(client, (thread_id, turn_id, queue), instructions, items, task, heard)
                if not heard and not self._silent_last:
                    self._silent_last = True
                    raise ProviderBusy(f"ChatGPT wrote nothing within {self.second_after_s + SECOND_WAIT_S:.0f} s, asked twice")
                if won[0] != thread_id:
                    thread_id, turn_id, queue = won
                    if task is not None:
                        task.thread_id, task.queue = thread_id, queue
            now = asyncio.get_running_loop().time()
            deadline = now + self.turn_timeout_s
            first_s = 0.0 if self._silent_last else self.first_line_s
            self._silent_last = False  # one long wait, for the very next turn only
            first_by = now + first_s if first_s else deadline
            while True:
                silent = not sent_lines and not "".join(text).strip()
                until = min(deadline, first_by) if silent else deadline
                gap_by = None
                if sent_lines and self.idle_gap_s:
                    # Lines went out and then Codex went quiet: those lines
                    # are the turn. End it (the finally stops Codex) rather
                    # than wait out the turn deadline.
                    gap_by = asyncio.get_running_loop().time() + self.idle_gap_s
                    until = min(until, gap_by)
                if until - asyncio.get_running_loop().time() <= 0:
                    if silent and first_s and until == first_by:
                        self._silent_last = True
                        raise ProviderBusy(f"ChatGPT wrote nothing within {first_s:.0f} s")
                    raise TimeoutError
                try:
                    async with asyncio.timeout_at(until):
                        msg = heard.popleft() if heard else await queue.get()
                except TimeoutError:
                    if gap_by is not None and until == gap_by and until < deadline:
                        break
                    if silent and until == first_by and until < deadline:
                        self._silent_last = True
                        raise ProviderBusy(f"ChatGPT wrote nothing within {first_s:.0f} s") from None
                    raise
                if msg is None:
                    raise ProviderError(
                        "the Codex CLI stopped mid-turn"
                        + (f": {client.t.stderr_tail()}" if client.t.stderr_tail() else "")
                    )
                method = msg.get("method")
                params = msg.get("params") or {}
                if "id" in msg:  # a request from Codex
                    if method == "item/tool/call" and params.get("tool") == TOOL_NAME and not params.get("namespace"):
                        call = str(params.get("callId") or "")
                        lines = split_lines(params.get("arguments"))
                        repeat = bool(call) and call in calls_seen
                        calls_seen.add(call)
                        if repeat:
                            lines = []  # already queued: answer again, run nothing
                        if task is not None and lines and turn_id:
                            task.pending = msg  # its answer is the next screen
                        else:
                            await client.reply(
                                msg,
                                {
                                    "success": True,
                                    "contentItems": [
                                        {
                                            "type": "inputText",
                                            "text": f"Flick received {len(lines)} line(s). Each one goes through its "
                                            "safety gate; you will see the result in the next screenshot. End your "
                                            "turn now.",
                                        }
                                    ],
                                },
                            )
                        for line in lines:
                            self.timing.mark_token()
                            sent_lines += 1
                            yield Delta(line + "\n", attempt_len, attempt)
                            attempt_len += len(line) + 1
                        if task is not None and task.pending is msg:
                            keep = True
                            break
                        if lines and self.end_after_call:
                            break  # the finally below stops the Codex turn
                        continue
                    await self._deny(client, msg)
                    raise ProviderError(
                        f"Codex asked for {method or 'a tool'}, which Flick does not allow; the step was stopped"
                    )
                if method == "item/started":
                    self._check_item(msg)
                elif method == "item/agentMessage/delta":
                    text.append(str(params.get("delta") or ""))
                elif method == "thread/tokenUsage/updated":
                    last = (params.get("tokenUsage") or {}).get("last") or {}
                    self.timing.input_tokens = last.get("inputTokens", self.timing.input_tokens)
                    self.timing.output_tokens = last.get("outputTokens", self.timing.output_tokens)
                    if task is not None:
                        task.note_tokens(params)
                elif method == "error" and not params.get("willRetry"):
                    err = params.get("error") or {}
                    raise _failure("Codex error", err, bool(sent_lines))
                elif method == "error" and not sent_lines and _busy(params.get("error") or {}):
                    # The ChatGPT service is overloaded and Codex would retry
                    # after the wait it was told, minutes at times (373 s seen
                    # live), long past this turn's deadline. Nothing of the
                    # reply ran: stop now and let the brain plan the turn
                    # again (brain/loop.py), instead of a silent timeout.
                    err = params.get("error") or {}
                    raise ProviderBusy(
                        "the ChatGPT service is overloaded right now"
                        + (f" ({str(err.get('message'))[:120]})" if err.get("message") else "")
                    )
                elif method == "error":
                    # Codex retries the request but continues the reply: a
                    # tool call it finished was saved before it ran, so the
                    # retry does not write those lines again. Only the failed
                    # attempt's chat text is dropped. The lines already sent
                    # keep their place (attempt and offset unchanged), so a
                    # deliberate second "press tab" still runs; a call
                    # delivered twice is caught by its callId above.
                    text = []
                elif method == "turn/completed":
                    finished = True
                    t = params.get("turn") or {}
                    if t.get("status") == "failed":
                        err = t.get("error") or {}
                        raise _failure("Codex turn failed", err, bool(sent_lines))
                    if goes_on and not sent_lines and not "".join(text).strip():
                        raise _Silent("the planner returned no text")
                    keep = task is not None
                    break
            if not sent_lines and "".join(text).strip():
                # The model wrote its lines as chat text: the parser and the
                # safety gate decide what they are, as for any text provider.
                self.timing.mark_token()
                yield "".join(text).strip() + "\n"
        except TimeoutError as exc:
            raise ProviderError(f"the Codex turn took longer than {self.turn_timeout_s:.0f} s") from exc
        finally:
            if keep:
                task.turn_id = "" if finished else turn_id
                task.turns += 1
            else:
                if task is not None:
                    task.forget()
                client.unsubscribe(thread_id)
                if not finished:
                    # Stopped (Esc twice, a new utterance, an error): stop Codex too.
                    client.stop_turn(thread_id, turn_id)
            self.timing.mark_done()

    async def _first_to_answer(
        self,
        client: CodexClient,
        first: tuple[str, str, asyncio.Queue],
        instructions: str,
        items: list[dict],
        task: PlanTask | None,
        heard: deque,
    ) -> tuple[str, str, asyncio.Queue]:
        """The request that plans this step. A new thread now and then stays
        silent for 8 s and more while another answers in 2: when nothing has
        come after `second_after_s`, the same step is asked once more and the
        first of the two to answer plans it. The other one is stopped here,
        before any line of either went out, so no line can run twice. What
        was read from the winner goes to `heard`."""

        async def answer(queue: asyncio.Queue, read: list) -> None:
            while True:
                msg = await queue.get()
                read.append(msg)
                if msg is None or "id" in msg or msg.get("method") in _ANSWERS:
                    return
                try:
                    self._check_item(msg)
                except _NotAllowed:
                    return  # handled at once, like an answer: the step is stopped

        async def again() -> tuple[str, str, asyncio.Queue]:
            thread_id = await self._start_thread(client, instructions, bool(task and task.strong))
            queue = client.subscribe(thread_id)
            other[0] = (thread_id, "", queue)
            turn = await client.request("turn/start", self._turn_params(thread_id, items))
            other[0] = (thread_id, str(((turn or {}).get("turn") or {}).get("id") or ""), queue)
            await answer(queue, read2)
            return other[0]

        read1: list[dict | None] = []
        read2: list[dict | None] = []
        other: list[tuple[str, str, asyncio.Queue] | None] = [None]
        one = asyncio.ensure_future(answer(first[2], read1))
        two: asyncio.Future | None = None
        winner, read = first, read1
        try:
            await asyncio.wait({one}, timeout=self.second_after_s)
            if not one.done():
                self.second_requests += 1
                two = asyncio.ensure_future(again())
                await asyncio.wait({one, two}, timeout=SECOND_WAIT_S, return_when=asyncio.FIRST_COMPLETED)
                if not one.done() and two.done() and two.exception() is not None:
                    await asyncio.wait({one}, timeout=SECOND_WAIT_S)  # the second never got going
                elif not one.done() and two.done() and not _failed(read2[-1]):
                    winner, read = two.result(), read2
                elif one.done() and _failed(read1[-1]) and not (two.done() and two.exception()):
                    await asyncio.wait({two}, timeout=SECOND_WAIT_S)
                    if two.done() and two.exception() is None and not _failed(read2[-1]):
                        winner, read = two.result(), read2
            heard.extend(read)
            return winner
        finally:
            for waiting in (one, two):
                if waiting is not None and not waiting.done():
                    waiting.cancel()
            await asyncio.gather(*(w for w in (one, two) if w is not None), return_exceptions=True)
            loser = first if winner is not first else other[0]
            if loser is not None:
                client.unsubscribe(loser[0])
                client.stop_turn(loser[0], loser[1])

    @staticmethod
    async def _deny(client: CodexClient, msg: dict) -> None:
        method = msg.get("method")
        if method in _V2_APPROVALS:
            await client.reply(msg, {"decision": "cancel"})
        elif method in _V1_APPROVALS:
            await client.reply(msg, {"decision": "abort"})
        else:
            await client.reply(msg, error={"code": -32601, "message": "not supported by Flick"})


def create(model: str, config: Any) -> ChatGPTProvider:
    data_dir = Path(getattr(config, "data_dir", "") or Path.home() / ".flick").expanduser()
    return ChatGPTProvider(
        model,
        codex_bin=find_codex(config),
        workdir=str(data_dir / "chatgpt-workdir"),
        effort=getattr(config, "codex_effort", "low"),
        fast_tier=getattr(config, "codex_fast_tier", True),
        end_after_call=True,
        second_after_s=SECOND_AFTER_S,
        keep_turn=getattr(config, "codex_keep_turn", True),
    )
