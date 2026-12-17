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
  opencode.json), so a model such as `litellm/...` resolves inside Flick's empty
  config. Their MCP servers, plugins, agents and instructions stay out. Only the
  environment variables those providers name with `{env:NAME}` are passed on.
- When the user keeps keys in varlock and a proxy session is unlocked, the CLI
  runs under `varlock proxy run`: it holds placeholder keys and the proxy swaps
  in the real ones on the wire. Flick only reads the session list; it never
  decrypts anything.
"""
from __future__ import annotations

import asyncio
import json
import os
import re
import shlex
import signal
import subprocess
import tempfile
from pathlib import Path
from typing import AsyncIterator, Sequence

from .. import accounts
from . import chatgpt, claude_code
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

LIMIT = 1024 * 1024
REFUSED = "No complete, tool-free planner answer. Check the CLI version, sign-in and model access."


ENV_REF = re.compile(r"\{env:([A-Za-z_][A-Za-z0-9_]{0,127})\}")
SESSION_ID = re.compile(r"[A-Za-z0-9_-]{1,64}")


def opencode_providers(env: dict[str, str], home: Path) -> dict:
    """The user's own OpenCode provider definitions, and nothing else of their config."""
    base = Path(env.get("XDG_CONFIG_HOME") or home / ".config")
    try:
        config = json.loads((base / "opencode" / "opencode.json").read_text())
    except (OSError, ValueError):
        return {}
    if not isinstance(config, dict):
        return {}
    return {k: config[k] for k in ("provider", "providers") if isinstance(config.get(k), dict)}


def varlock_prefix(env: dict[str, str], home: Path) -> list[str]:
    """`varlock proxy run --session ID --` while an unlocked varlock proxy session is
    running, else []. Reads the session list only (no decrypt, so no Touch ID prompt)."""
    exe = None
    for folder in [*chatgpt._candidate_dirs(home), *chatgpt._path_dirs(env)]:
        if chatgpt._safe_owner(Path(folder)) and (exe := chatgpt.trusted_executable(os.path.join(folder, "varlock"))):
            break
    if not exe:
        return []
    try:
        out = subprocess.run([exe, "proxy", "status", "--format", "json"], stdin=subprocess.DEVNULL,
                             capture_output=True, timeout=5, cwd=home, env=chatgpt.child_env(exe, env, home))
        sessions = json.loads(out.stdout or b"[]") if out.returncode == 0 else []
    except (OSError, ValueError, subprocess.SubprocessError):
        return []
    for session in sessions if isinstance(sessions, list) else []:
        if not isinstance(session, dict):
            continue
        sid, owner = session.get("id"), session.get("ownerPid")
        if not isinstance(sid, str) or not SESSION_ID.fullmatch(sid):
            continue
        if isinstance(owner, int) and owner > 0:
            try:
                os.kill(owner, 0)
            except ProcessLookupError:
                continue  # a stale session left by a proxy that is gone
            except PermissionError:
                pass
        return [exe, "proxy", "run", "--session", sid, "--"]
    return []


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
    timeout = 90.0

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
            template = shlex.split(os.environ.get("FLICK_CUSTOM_CLI", ""))
            if not template or not {"{prompt}", "{screenshot}"}.issubset(template[1:]):
                raise ProviderError("Set FLICK_CUSTOM_CLI to an absolute program with {prompt} and {screenshot} arguments.")
            exe = chatgpt.trusted_executable(template[0])
            if not exe:
                raise ProviderError("Custom CLI needs a trusted absolute executable.")
            # The user's own program: the same trimmed environment (no API keys),
            # its own HOME so it can use its own sign-in.
            env = chatgpt.child_env(exe)
            env.pop("CODEX_HOME", None)
        else:
            cli = next(c for c in accounts.CLIS if c.id == vendor)
            exe = accounts.find(cli)
            if not exe:
                raise ProviderError(f"Install a trusted {cli.account} executable first.")
            env = accounts.child_env(cli, exe, dict(os.environ), Path.home())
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
                (own / "opencode.json").write_text(json.dumps(providers))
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
            prefix += ["/usr/bin/env", f"XDG_CONFIG_HOME={private}"]
        return [*prefix, exe, *args], env, request

    async def _turn(self, messages, images):
        with tempfile.TemporaryDirectory(prefix="flick-plan-") as root:
            cwd = Path(root) / "work"
            cwd.mkdir(mode=0o700)
            argv, env, request = self.invocation(cwd, messages, images)
            proc = await asyncio.create_subprocess_exec(
                *argv, cwd=cwd, env=env, start_new_session=True, stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
            )
            try:
                assert proc.stdin and proc.stdout
                proc.stdin.write(request)
                proc.stdin.close()
                data = bytearray()
                while chunk := await proc.stdout.read(65536):
                    data.extend(chunk)
                    if len(data) > LIMIT:
                        raise ProviderError(REFUSED)
                if await proc.wait():
                    raise ProviderError(REFUSED)
                return reply(self.vendor, bytes(data))
            finally:
                if proc.returncode is None:
                    try:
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
