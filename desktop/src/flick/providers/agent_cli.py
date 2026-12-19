"""Other agent CLIs as one-shot planners: OpenCode, Pi, Gemini CLI, Qwen Code,
Cursor Agent and a custom command (`FLICK_CUSTOM_CLI`).

Each turn runs the CLI once in a private empty folder with a trimmed
environment (no API keys; the CLI uses its own sign-in), with its tools, MCP
servers, extensions and sessions turned off by its own flags, and the request on
stdin. Only a complete, tool-free answer reaches Flick's command parser: a tool
event, an error, a non-zero exit, partial or oversized output all fail closed.
Never give a CLI an executor or trust partial stdout. Flick never reads another
tool's credential files.

Two things of the user's own come along, and nothing else:
- OpenCode's provider definitions (`provider` / `providers` from their
  opencode.json or opencode.jsonc), so a model such as `litellm/...` resolves inside Flick's empty
  config. Their MCP servers, plugins, agents and instructions stay out. Only the
  environment variables those providers name with `{env:NAME}` are passed on.
- When the user keeps keys in varlock and a proxy session is unlocked, the CLI
  runs under `varlock proxy run`: it holds placeholder keys and the proxy swaps
  in the real ones on the wire. Flick only reads the session list; it never
  decrypts anything.

On Windows the CLI is the package's own program, never npm's `.cmd` launcher:
a trusted .exe, or a trusted node.exe with the package's script
(`accounts.launcher`). It runs with no console window, in a job object that
ends it and everything it started when the turn ends.
"""
from __future__ import annotations

import asyncio
import json
import os
import re
import shlex
import signal
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import AsyncIterator, Sequence

from .. import accounts
from . import chatgpt, claude_code
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

LIMIT = 1024 * 1024
REFUSED = "No complete, tool-free planner answer. Check the CLI version, sign-in and model access."


LIMITED = re.compile(r"(usage|rate|request|token|spend\w*|plan|free|daily|weekly|monthly|5-hour|session)[ _-]*limit|"
                     r"limit (reached|exceeded)|quota|too many requests|insufficient (balance|credits?|funds)|"
                     r"out of credits?|resource[_ ]exhausted|\b429\b", re.I)
UNAVAILABLE = re.compile(r"model[^.]{0,80}(unavailable|not found|not supported|does not exist)|"
                         r"(unavailable|unknown|unsupported|invalid) model|no[- ]route", re.I)


def failure(vendor: str, raw: bytes) -> str:
    """Why a CLI ended without an answer. Its own words are only matched, never shown."""
    said = []
    text = raw.decode(errors="replace")
    for chunk in [text, *text.splitlines()]:
        try:
            event = json.loads(chunk)
        except ValueError:
            continue
        if isinstance(event, dict) and (event.get("type") == "error" or event.get("error") or event.get("is_error")):
            said.append(json.dumps([event.get(k) for k in ("error", "message", "result")]))
    words = " ".join(said)
    name = next((c.account for c in accounts.CLIS if c.id == vendor), "This AI")
    if LIMITED.search(words):
        return f"{name} has reached its usage limit. Choose another AI in Settings or try again later."
    if UNAVAILABLE.search(words):
        return f"{name} can't use this model now. Choose another model in Settings."
    return REFUSED


ENV_REF = re.compile(r"\{env:([A-Za-z_][A-Za-z0-9_]{0,127})\}")
SESSION_ID = re.compile(r"[A-Za-z0-9_-]{1,64}")


def jsonc(text: str):
    """JSON with // and /* */ comments and trailing commas (OpenCode's .jsonc)."""
    out, i, n = [], 0, len(text)
    while i < n:
        c = text[i]
        if c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            out.append(text[i : j + 1])
            i = j + 1
        elif text.startswith("//", i):
            i = text.find("\n", i)
            i = n if i < 0 else i
        elif text.startswith("/*", i):
            j = text.find("*/", i + 2)
            if j < 0:
                raise ValueError("unterminated comment")
            out.append(" ")
            i = j + 2
        else:
            if c in "}]":
                k = len(out) - 1
                while k >= 0 and out[k].isspace():
                    k -= 1
                if k >= 0 and out[k] == ",":
                    out[k] = " "  # a trailing comma
            out.append(c)
            i += 1
    return json.loads("".join(out))


def opencode_providers(env: dict[str, str], home: Path) -> dict:
    """The user's own OpenCode provider definitions, and nothing else of their config."""
    base = Path(env.get("XDG_CONFIG_HOME") or home / ".config") / "opencode"
    found: dict = {}
    for name in ("opencode.json", "opencode.jsonc"):
        try:
            config = jsonc((base / name).read_text(encoding="utf-8"))
        except FileNotFoundError:
            continue
        except (OSError, ValueError, UnicodeDecodeError):
            return {}  # a config Flick cannot read fully is not used at all
        if isinstance(config, dict):
            for k in ("provider", "providers"):
                if isinstance(config.get(k), dict):
                    found[k] = {**found.get(k, {}), **config[k]}
    return found


def varlock_prefix(env: dict[str, str], home: Path) -> list[str]:
    """`varlock proxy run --session ID --` while an unlocked varlock proxy session is
    running, else []. Reads the session list only (no decrypt, so no Touch ID prompt)."""
    varlock = accounts.launcher("varlock", env, home)
    if not varlock:
        return []
    try:
        out = subprocess.run([*varlock, "proxy", "status", "--format", "json"], stdin=subprocess.DEVNULL,
                             capture_output=True, timeout=10, cwd=home, env=chatgpt.child_env(varlock[0], env, home),
                             creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        sessions = json.loads(out.stdout or b"[]") if out.returncode == 0 else []
    except (OSError, ValueError, subprocess.SubprocessError):
        return []
    for session in sessions if isinstance(sessions, list) else []:
        if not isinstance(session, dict):
            continue
        sid, owner = session.get("id"), session.get("ownerPid")
        if not isinstance(sid, str) or not SESSION_ID.fullmatch(sid) or session.get("endedAt"):
            continue
        if isinstance(owner, int) and owner > 0 and os.name == "nt":
            from . import windows_cli

            if not windows_cli.alive(owner):
                continue
        elif isinstance(owner, int) and owner > 0:
            try:
                os.kill(owner, 0)
            except ProcessLookupError:
                continue  # a stale session left by a proxy that is gone
            except PermissionError:
                pass
        return [*varlock, "proxy", "run", "--session", sid, "--"]
    return []


# Sets one variable, then runs the rest of its arguments: Windows has no
# /usr/bin/env. The brain's own Python, isolated (-I), so nothing is imported
# from the working folder or the user's site-packages.
ENV_SHIM = ("import os, subprocess, sys; k, v = sys.argv[1].split('=', 1); os.environ[k] = v; "
            "sys.exit(subprocess.call(sys.argv[2:]))")


def set_env(assignment: str) -> list[str]:
    if os.name == "nt":
        return [sys.executable, "-I", "-c", ENV_SHIM, assignment]
    return ["/usr/bin/env", assignment]


def split_template(text: str) -> list[str]:
    """FLICK_CUSTOM_CLI as arguments. On Windows a path keeps its backslashes."""
    if os.name != "nt":
        return shlex.split(text)
    return [a[1:-1] if len(a) > 1 and a[0] == a[-1] == '"' else a for a in shlex.split(text, posix=False)]


def reply(vendor: str, raw: bytes) -> str:
    text = raw.decode().strip()
    if vendor == "gemini-cli":
        obj = json.loads(text)
        if not isinstance(obj, dict) or obj.get("error") or obj.get("stats", {}).get("tools", {}).get("totalCalls"):
            raise ProviderError(REFUSED)
        text = obj.get("response")
    elif vendor in {"opencode", "cursor-agent", "qwen-code"}:
        parts = []
        finished = False
        for line in text.splitlines():
            event = json.loads(line)
            kind = event["type"]
            if finished:
                raise ProviderError(REFUSED)
            if vendor == "opencode":
                if kind == "text":
                    parts.append(event["part"]["text"])
                elif kind == "step_finish" and event["part"].get("reason") == "stop":
                    finished = True
                elif kind not in {"step_start", "reasoning"}:
                    raise ProviderError(REFUSED)
            elif kind == "result" and event.get("subtype") == "success" and not event.get("is_error"):
                parts = [event["result"]]
                finished = True
            elif kind == "assistant":
                if any(b["type"] not in {"text", "thinking"} for b in event["message"]["content"]):
                    raise ProviderError(REFUSED)
            elif kind not in {"system", "user", "thinking"}:
                raise ProviderError(REFUSED)
        if not finished:
            raise ProviderError(REFUSED)
        text = "\n".join(parts)
    if not isinstance(text, str) or not text.strip():
        raise ProviderError(REFUSED)
    lines = text.strip().splitlines()
    if len(lines) > chatgpt.MAX_LINES_PER_CALL or any(len(s) > chatgpt.MAX_LINE_CHARS for s in lines):
        raise ProviderError(REFUSED)
    return "\n".join(lines)


class CLIPlanner:
    supports_audio_in = False
    coordinate_space = "pixels"
    timeout = 45.0

    def __init__(self, vendor: str, model: str):
        self.vendor = vendor
        self.model = model or "default"
        if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9./_:#-]{0,180}", self.model):
            raise ProviderError("Invalid CLI model.")
        self.name = f"{vendor}:{self.model}"
        self.supports_images = vendor != "cursor-agent"
        self.timing = StreamTiming()

    def invocation(self, folder: Path, messages: list[Message], frames: Sequence[Frame]):
        vendor = self.vendor
        prompt = "Return Flick command lines only. Do not use tools.\n" + "\n\n".join(
            f"[{m.role}]\n{m.content}" for m in messages
        )
        model = [] if self.model == "default" else ["--model", self.model]
        if vendor == "custom-cli":
            # Only a local setting may select an executable. Never parse the model, a
            # socket parameter, or the prompt as a command. Substitute after splitting.
            template = split_template(os.environ.get("FLICK_CUSTOM_CLI", ""))
            if not template or not {"{prompt}", "{screenshot}"}.issubset(template[1:]):
                raise ProviderError("Set FLICK_CUSTOM_CLI to an absolute program with {prompt} and {screenshot} arguments.")
            exe = chatgpt.trusted_executable(template[0])
            if not exe:
                raise ProviderError("Custom CLI needs a trusted absolute executable.")
            # The user's own program: the same trimmed environment (no API keys),
            # its own HOME so it can use its own sign-in.
            launch = [exe]
            env = chatgpt.child_env(exe)
            env.pop("CODEX_HOME", None)
        else:
            cli = next(c for c in accounts.CLIS if c.id == vendor)
            launch = accounts.launcher(vendor)
            if not launch:
                raise ProviderError(f"Install a trusted {cli.account} executable first.")
            env = accounts.child_env(cli, launch[0], dict(os.environ), Path.home())
        env["NO_COLOR"] = "1"
        files = []
        if vendor in {"opencode", "pi", "gemini-cli", "custom-cli"}:
            for i, frame in enumerate(frames):
                path = folder / f"frame-{i}.jpg"
                path.write_bytes(frame.jpeg)
                files.append(str(path))
        request = prompt.encode()
        if vendor == "opencode":
            providers = opencode_providers(dict(os.environ), Path.home())
            if providers:
                own = folder / "opencode"
                own.mkdir(mode=0o700)
                (own / "opencode.json").write_text(json.dumps(providers), encoding="utf-8")
                (own / "opencode.json").chmod(0o600)
                for name in set(ENV_REF.findall(json.dumps(providers))):
                    if name in os.environ:
                        env[name] = os.environ[name]
            env.update(XDG_CONFIG_HOME=str(folder), OPENCODE_DISABLE_PROJECT_CONFIG="1",
                       OPENCODE_DISABLE_CLAUDE_CODE="1", OPENCODE_DISABLE_DEFAULT_PLUGINS="1",
                       OPENCODE_CONFIG_CONTENT=json.dumps({"permission": {"*": "deny"}, "snapshot": False,
                                                           "share": "disabled", "autoupdate": False}))
            # --archived keeps Flick's one-shot turns out of the user's session list.
            args = ["run", "--standalone", "--archived", "--format", "json", *model]
            for f in files:
                args.extend(["--file", f])
        elif vendor == "pi":
            args = ["--print", "--no-session", "--no-tools", "--no-mcp", "--no-extensions",
                    "--no-skills", "--no-prompt-templates", "--no-context-files", *model, *("@" + f for f in files)]
        elif vendor in {"gemini-cli", "qwen-code"}:
            settings = folder.parent / "restrictions.json"
            settings.write_text(json.dumps({"tools": {"core": ["__flick_no_tools__"]},
                                            "mcp": {"allowed": ["__flick_none__"]},
                                            "hooksConfig": {"enabled": False}, "security": {"disableYoloMode": True}}))
            args = ["--approval-mode", "plan", "--allowed-mcp-server-names", "__flick_none__",
                    "--extensions", "none", *model]
            if vendor == "gemini-cli":
                env["GEMINI_CLI_SYSTEM_SETTINGS_PATH"] = str(settings)
                policy = folder.parent / "deny.toml"
                policy.write_text('[[rule]]\ntoolName = "*"\ndecision = "deny"\npriority = 999\n')
                args.extend(["--policy", str(policy), "--output-format", "json", "--prompt",
                             "Plan only. " + " ".join("@" + Path(f).name for f in files)])
                # Prevent @file expansion from screen text or user instructions.
                request = prompt.replace("@", "\\@").encode()
            else:
                env["QWEN_CODE_SYSTEM_SETTINGS_PATH"] = str(settings)
                args.extend(["--input-format", "stream-json", "--output-format", "stream-json"])
                request = claude_code._request(messages, frames)
        elif vendor == "cursor-agent":
            args = ["--print", "--mode=ask", "--sandbox", "enabled", "--output-format", "stream-json", *model]
            request = b"No image is attached. Use only the element table. Never guess coordinates.\n" + request
        else:
            values = {"{prompt}": prompt, "{screenshot}": files[-1] if files else ""}
            args = [values.get(arg, arg) for arg in template[1:]]
            request = b""
        prefix = varlock_prefix(dict(os.environ), Path.home())
        if prefix and "XDG_CONFIG_HOME" in env:
            # varlock finds its sessions under the user's own config folder; only the
            # CLI itself gets Flick's private one.
            private = env.pop("XDG_CONFIG_HOME")
            if os.environ.get("XDG_CONFIG_HOME"):
                env["XDG_CONFIG_HOME"] = os.environ["XDG_CONFIG_HOME"]
            prefix += set_env(f"XDG_CONFIG_HOME={private}")
        return [*prefix, *launch, *args], env, request

    async def _turn(self, messages, images):
        with tempfile.TemporaryDirectory(prefix="flick-plan-") as root:
            cwd = Path(root) / "work"
            cwd.mkdir(mode=0o700)
            argv, env, request = self.invocation(cwd, messages, images)
            windows = os.name == "nt"
            proc = await asyncio.create_subprocess_exec(
                *argv, cwd=cwd, env=env, start_new_session=not windows, stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
            job = None
            try:
                if windows:
                    from . import windows_cli

                    job = windows_cli.Job()
                    job.adopt(proc.pid)
                assert proc.stdin and proc.stdout
                proc.stdin.write(request)
                proc.stdin.close()
                data = bytearray()
                while chunk := await proc.stdout.read(65536):
                    data.extend(chunk)
                    if len(data) > LIMIT:
                        raise ProviderError(REFUSED)
                if await proc.wait():
                    raise ProviderError(failure(self.vendor, bytes(data)))
                try:
                    return reply(self.vendor, bytes(data))
                except (ProviderError, ValueError, KeyError, TypeError, AttributeError):
                    raise ProviderError(failure(self.vendor, bytes(data))) from None
            finally:
                if job is not None:
                    job.close()  # ends the CLI and anything it started
                if proc.returncode is None:
                    try:
                        if windows:
                            proc.kill()
                        else:
                            os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    await proc.communicate()

    async def stream(self, messages: list[Message], *, images: Sequence[Frame] = (),
                     tools: Sequence[ToolSpec] = (), max_tokens: int = 800) -> AsyncIterator[str]:
        self.timing = StreamTiming()
        try:
            async with asyncio.timeout(self.timeout):
                answer = await self._turn(messages, images)
        except TimeoutError:
            raise ProviderError("CLI planner timed out.") from None
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            raise ProviderError(REFUSED) from None
        self.timing.mark_headers()
        self.timing.mark_token()
        self.timing.mark_done()
        yield answer


def create(model: str, config, *, vendor: str) -> CLIPlanner:
    return CLIPlanner(vendor, model)
