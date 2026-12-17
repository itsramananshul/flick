"""Turn deadlines and busy waits, so a turn never hangs for minutes.

- A rate-limited or overloaded HTTP model (429, 502, 503) is a busy reply
  that carries the wait the service named (Retry-After, or Google's
  retryDelay); the brain waits that long (at most BUSY_WAIT_MAX_S) and plans
  the turn once more, and gives up at once when the wait is longer.
- Codex that wrote lines and then went quiet ends the turn after an idle gap
  instead of the whole turn deadline.
- Claude Code checks the sign-in once, not before every turn.
"""

import asyncio
import dataclasses
import stat
import sys
import time

import httpx
import pytest
from test_busy_retry import run as run_busy
from test_brain import _clicks

from flick.brain import loop
from flick.providers import _http, claude_code
from flick.providers.base import Message, ProviderBusy, ProviderError, busy_reply, retry_after_s


@pytest.mark.parametrize(
    "header, body, want",
    [
        ("3", "", 3.0),
        ("0.5", "", 0.5),
        (None, '{"error":{"details":[{"retryDelay": "7s"}]}}', 7.0),
        ("soon", "", None),
        (None, "", None),
    ],
)
def test_the_wait_a_busy_service_names(header, body, want):
    assert retry_after_s(header, body) == want


def _post(status, headers=None, body=b'{"error":{"message":"slow down"}}'):
    def handler(request):
        return httpx.Response(status, headers=headers or {}, content=body)

    async def main():
        c = httpx.AsyncClient(transport=httpx.MockTransport(handler))
        _http._clients["https://m.example"] = (asyncio.get_running_loop(), c)
        try:
            async for _ in _http.sse_json("https://m.example/v1/chat", headers={}, payload={}):
                pass
        finally:
            _http._clients.pop("https://m.example", None)
            await c.aclose()

    with pytest.raises(ProviderError) as info:
        asyncio.run(main())
    return info.value


def test_http_rate_limit_is_busy_with_the_named_wait():
    exc = _post(429, {"retry-after": "2"})
    assert busy_reply(exc) and exc.retry_after == 2.0
    assert "429" in str(exc) and "slow down" in str(exc)


def test_http_overload_without_a_wait_is_busy_and_other_errors_are_not():
    assert busy_reply(_post(503)) and _post(503).retry_after is None
    assert not busy_reply(_post(400))
    assert not busy_reply(_post(500))


def test_the_brain_waits_the_named_time_then_plans_again():
    t0 = time.monotonic()
    result, provider, backend = run_busy(ProviderBusy("busy", retry_after=0.3), "click 100 200\n", max_turns=1)
    assert time.monotonic() - t0 >= 0.3
    assert len(provider.calls) == 2 and _clicks(backend) == 1
    assert result.status != "error", result.error


def test_a_longer_wait_than_a_turn_should_hang_on_ends_the_task_at_once():
    t0 = time.monotonic()
    result, provider, _ = run_busy(ProviderBusy("busy", retry_after=loop.BUSY_WAIT_MAX_S + 60), "click 1 1\n")
    assert time.monotonic() - t0 < 5
    assert len(provider.calls) == 1
    assert result.status == "error" and "busy" in result.error


def test_codex_quiet_after_its_lines_ends_the_turn_after_the_idle_gap():
    from test_busy_retry import _stream_with
    from test_stream_repeats import _call

    async def turn(t):
        await t.from_codex.put(_call(7, "c1", ["press tab"]))
        # ...and nothing more: no turn/completed.

    async def later(t):
        asyncio.get_running_loop().create_task(turn(t))

    from test_chatgpt_provider import MSGS, run_memory

    async def consume(p):
        p.idle_gap_s = 0.3
        out = []
        t0 = time.monotonic()
        async for c in p.stream(MSGS):
            out.append(str(c))
        await asyncio.sleep(0.05)
        return out, time.monotonic() - t0

    (out, took), t = run_memory(later, consume)
    assert "".join(out) == "press tab\n"
    assert took < 5, "ended after the idle gap, not the turn deadline"
    assert any(m.get("method") == "turn/interrupt" for m in t.sent), "Codex is stopped too"


@pytest.mark.skipif(sys.platform == "win32", reason="a shell script stands in for the CLI")
def test_claude_code_checks_the_sign_in_once_not_every_turn(tmp_path, monkeypatch):
    cli = tmp_path / "claude"
    cli.write_text(
        "#!/bin/sh\ncat >/dev/null\n"
        'echo \'{"type":"system","subtype":"init","tools":[],"mcp_servers":[]}\'\n'
        'echo \'{"type":"result","subtype":"success","is_error":false,"result":"done \\"ok\\""}\'\n'
    )
    cli.chmod(cli.stat().st_mode | stat.S_IXUSR)
    checks = []
    monkeypatch.setattr(claude_code.accounts, "find", lambda *a, **k: str(cli))
    monkeypatch.setattr(claude_code.accounts, "child_env", lambda *a, **k: {"PATH": "/usr/bin:/bin"})
    monkeypatch.setattr(claude_code.accounts, "run_status", lambda *a, **k: checks.append(a) or (0, "ok"))
    signed_in = dataclasses.replace(claude_code.accounts.CLAUDE, classify=lambda *a: claude_code.accounts.SIGNED_IN)
    monkeypatch.setattr(claude_code.accounts, "CLAUDE", signed_in)
    monkeypatch.setattr(claude_code, "_signed_in", {})
    p = claude_code.ClaudeCodeProvider("default")

    async def turns():
        out = []
        for _ in range(3):
            async for c in p.stream([Message("user", "hi")]):
                out.append(c)
        return out

    assert asyncio.run(turns()) == ['done "ok"'] * 3
    assert len(checks) == 1
    assert claude_code.ClaudeCodeProvider.timeout <= 45
