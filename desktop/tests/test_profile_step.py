"""scripts/profile_step.py: no run may be answered from a proxy's cache unnoticed."""

from __future__ import annotations

import asyncio
import importlib.util
from pathlib import Path
from types import SimpleNamespace

import httpx

from flick.providers import _http

_spec = importlib.util.spec_from_file_location(
    "profile_step", Path(__file__).resolve().parents[1] / "scripts/profile_step.py"
)
ps = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ps)


def test_every_prompt_is_new_but_its_fixed_part_is_not():
    (a, _), (b, _) = ps.messages(), ps.messages()
    assert a[0].content == b[0].content
    assert a[1].content != b[1].content and len(a[1].content) == len(b[1].content)


def test_each_run_sends_its_own_prompt(monkeypatch):
    sent = []

    async def one_turn(provider, msgs, max_tokens):
        sent.append((msgs[1].content, max_tokens))
        return {"first_line": 1, "line": "wait 1"}

    monkeypatch.setattr(ps, "one_turn", one_turn)
    args = SimpleNamespace(mock_ttft=0.0, mock_tps=1000.0, max_tokens=600)
    asyncio.run(ps.profile("mock:", 3, args))
    assert len({text for text, _ in sent}) == 3 and {n for _, n in sent} == {600}


def test_a_reply_from_the_proxys_cache_is_noticed():
    async def go(headers):
        original = _http.client
        seen = ps.watch_cache()
        try:
            c = _http.client("http://127.0.0.1:9")
            c._transport = httpx.MockTransport(lambda _: httpx.Response(200, headers=headers))
            c._mounts = {}
            await c.post("http://127.0.0.1:9/v1/chat/completions")
            return seen["cached"]
        finally:
            seen["restore"]()
            assert _http.client is original
            await _http.aclose_all()

    assert asyncio.run(go({"x-litellm-cache-key": "k"})) is True
    assert asyncio.run(go({})) is False


def test_a_cached_reply_is_flagged_and_left_out_of_the_medians():
    rows = [
        {"first_line": 3000, "line": "wait 1"},
        {"first_line": 100, "line": "wait 1", "cached": True},
    ]
    results = {"litellm:m": rows}
    table = ps.provider_table(results, 0.1)
    assert "| 3000 |" in table and "1 of 2" in table
    assert "From a proxy's cache, not timed: litellm:m (1)." in table
    assert "3000  litellm:m  (1 of 2 runs)" in ps.ranking(results)
