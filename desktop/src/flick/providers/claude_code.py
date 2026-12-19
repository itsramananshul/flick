"""One non-interactive Claude Code turn per request, with no built-in tools.

Keep requests, planner instructions and frames on stdin. Only the final text
from a successful, tool-free turn reaches Flick's command parser.
"""

from __future__ import annotations

import asyncio
import json
import os
import re
import signal
import subprocess
import tempfile
import time
from pathlib import Path
from typing import AsyncIterator, Sequence

from .. import accounts
from . import chatgpt
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

# --bare would disable the CLI's own Claude account login. Safe mode keeps
# that login but skips user customizations. Never retry with weaker flags.
FLAGS = (
    "--print", "--verbose", "--safe-mode", "--restricted",
    "--tools", "", "--strict-mcp-config", "--mcp-config", '{"mcpServers":{}}',
    "--permission-mode", "dontAsk", "--permission-prompts", "none",
    "--disable-slash-commands", "--no-chrome", "--no-session-persistence",
    "--system-prompt-snapshot", "off", "--settings", '{"disableAllHooks":true}',
    "--input-format", "stream-json", "--output-format", "stream-json",
    "--system-prompt", "Follow the Flick planner instructions. Return plain command lines only. Never call tools.",
)
# `system` events that only report progress: a token count while it thinks, and
# what the session is for. Accepted before or after init; they never count as init.
STATUS_SUBTYPES = frozenset({"thinking_tokens", "dev_intent"})
REFUSED = "Claude Code did not confirm a tool-free turn. Check your CLI version and managed settings."
LIMITED = "Claude has reached its usage limit. Choose another AI in Settings or try again later."
MAX_OUTPUT = 1024 * 1024


def _request(messages: list[Message], images: Sequence[Frame]) -> bytes:
    blocks = [{"type": "image", "source": {"type": "base64", "media_type": f.mime, "data": f.b64()}} for f in images]
    text = "\n\n".join(f"[{m.role}]\n{m.content}" for m in messages)
    blocks.append({"type": "text", "text": text})
    return (json.dumps({"type": "user", "message": {"role": "user", "content": blocks}}) + "\n").encode()


async def _reply(reader: asyncio.StreamReader) -> str:
    initialized = False
    result = None
    size = 0
    async for line in reader:
        size += len(line)
        if size > MAX_OUTPUT:
            raise ProviderError(REFUSED)
        event = json.loads(line)
        if not isinstance(event, dict) or result is not None:
            raise ProviderError(REFUSED)
        kind = event.get("type")
        if kind == "system" and event.get("subtype") in STATUS_SUBTYPES:
            continue  # progress notes from newer CLIs (2.1.35x): no text, no tool, no answer
        if kind == "system" and event.get("subtype") == "init":
            if initialized or event.get("tools") != [] or event.get("mcp_servers") != []:
                raise ProviderError(REFUSED)
            initialized = True
        elif not initialized:
            raise ProviderError(REFUSED)
        elif kind == "assistant":
            message = event.get("message")
            content = message.get("content") if isinstance(message, dict) else None
            if not isinstance(content, list) or any(
                not isinstance(block, dict) or block.get("type") not in {"text", "thinking", "redacted_thinking"}
                for block in content
            ):
                raise ProviderError(REFUSED)
        elif kind == "result" and event.get("subtype") == "success" and event.get("is_error") is False:
            result = event.get("result")
            if not isinstance(result, str) or not result.strip() or event.get("permission_denials"):
                raise ProviderError(REFUSED)
        elif kind != "rate_limit_event":
            if kind == "result" and event.get("is_error") and "limit" in str(event.get("result")).lower():
                raise ProviderError(LIMITED)
            raise ProviderError(REFUSED)
    if result is None:
        raise ProviderError(REFUSED)
    lines = result.splitlines()
    if len(lines) > chatgpt.MAX_LINES_PER_CALL or any(len(s) > chatgpt.MAX_LINE_CHARS for s in lines):
        raise ProviderError("Claude Code returned too many commands or an oversized line.")
    return result


# A signed-in check holds this long (s) for the same CLI: asking
# `claude auth status` before every turn added its run time to each turn.
AUTH_FRESH_S = 300.0
_signed_in: dict[str, float] = {}  # CLI path -> monotonic time it said signed in


class ClaudeCodeProvider:
    supports_images = True
    supports_audio_in = False
    coordinate_space = "pixels"
    timeout = 45.0

    def __init__(self, model: str):
        self.model = model or "default"
        if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}", self.model):
            raise ProviderError("Invalid Claude Code model name.")
        self.name = f"claude-code:{self.model}"
        self.timing = StreamTiming()

    async def _turn(self, request: bytes) -> str:
        cli = accounts.CLAUDE
        home, env = Path.home(), dict(os.environ)
        exe = accounts.find(cli, env, home)
        if not exe:
            raise ProviderError("No trusted Claude Code CLI found. Install Claude Code and sign in first.")
        child = accounts.child_env(cli, exe, env, home)
        checked = _signed_in.get(str(exe))
        if checked is None or time.monotonic() - checked > AUTH_FRESH_S:
            _signed_in.pop(str(exe), None)
            with tempfile.TemporaryDirectory(prefix="flick-auth-") as cwd:
                status = await asyncio.to_thread(accounts.run_status, [exe, *cli.args], child, cwd)
            if not status or cli.classify(*status) != accounts.SIGNED_IN:
                raise ProviderError("Sign in with your Claude account, then check claude auth status in Terminal.")
            del status
            _signed_in[str(exe)] = time.monotonic()
        args = [] if self.model == "default" else ["--model", self.model]
        with tempfile.TemporaryDirectory(prefix="flick-claude-") as cwd:
            proc = await asyncio.create_subprocess_exec(
                exe, *FLAGS, *args, cwd=cwd, env=child, start_new_session=os.name != "nt",
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
                limit=MAX_OUTPUT,
            )
            try:
                assert proc.stdin and proc.stdout
                proc.stdin.write(request)
                await proc.stdin.drain()
                proc.stdin.close()
                text = await _reply(proc.stdout)
                if await proc.wait() != 0:
                    _signed_in.pop(str(exe), None)  # signed out since? check again next turn
                    raise ProviderError(REFUSED)
                return text
            finally:
                if proc.returncode is None:
                    try:
                        if os.name == "nt":
                            proc.kill()
                        else:
                            os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    await proc.communicate()

    async def stream(
        self, messages: list[Message], *, images: Sequence[Frame] = (), tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        self.timing = StreamTiming()
        try:
            async with asyncio.timeout(self.timeout):
                text = await self._turn(_request(messages, images))
        except TimeoutError:
            raise ProviderError("Claude Code timed out.") from None
        except (OSError, ValueError):
            raise ProviderError(REFUSED) from None
        self.timing.mark_headers()
        self.timing.mark_token()
        self.timing.mark_done()
        yield text


def create(model: str, config) -> ClaudeCodeProvider:
    return ClaudeCodeProvider(model)
