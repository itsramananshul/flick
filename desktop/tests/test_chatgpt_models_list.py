"""The plan's model list: an answer that did not come in time is never kept,
the last good one is used at once, and the features list is asked once."""

import asyncio
import json
from types import SimpleNamespace

import pytest

from flick.providers import chatgpt
from flick.providers.base import ProviderError

TERRA = {"id": chatgpt.PREFERRED_MODEL, "inputModalities": ["text", "image"], "serviceTiers": [{"id": "priority"}]}
BIG = {"id": "big", "isDefault": True, "inputModalities": ["text", "image"], "serviceTiers": []}


class Client(chatgpt.CodexClient):
    def __init__(self, answers):
        super().__init__(None)
        self.answers, self.asked = list(answers), 0

    async def request(self, method, params=None, timeout=0):
        self.asked += 1
        answer = self.answers.pop(0)
        if isinstance(answer, float):
            await asyncio.sleep(answer)
            answer = self.answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return {"data": answer, "nextCursor": None}


def settle(client, p):
    return p._settle(client)


def test_a_late_list_counts_from_the_next_step(monkeypatch, tmp_path):
    monkeypatch.setattr(chatgpt, "MODELS_WAIT_S", 0.02)

    async def go():
        client, p = Client([0.1, [TERRA, BIG]]), chatgpt.ChatGPTProvider("", workdir=str(tmp_path / "w"))
        await p._settle(client)
        assert p._ask_model == "" and not client.settled, "not known yet: nothing is kept"
        await asyncio.sleep(0.15)
        await p._settle(client)
        assert (p._ask_model, p._ask_tier) == (chatgpt.PREFERRED_MODEL, "priority")
        assert client.asked == 1

    asyncio.run(go())


@pytest.mark.parametrize("bad", [ProviderError("no answer"), []])
def test_no_answer_is_asked_again(bad, tmp_path):
    async def go():
        client, p = Client([bad, [TERRA, BIG]]), chatgpt.ChatGPTProvider("", workdir=str(tmp_path / "w"))
        await p._settle(client)
        await p._settle(client)
        await asyncio.sleep(0.01)
        await p._settle(client)
        assert p._ask_model == chatgpt.PREFERRED_MODEL

    asyncio.run(go())


def test_the_last_good_list_is_used_at_once_and_asked_again(tmp_path):
    async def go():
        p = chatgpt.ChatGPTProvider("", workdir=str(tmp_path / "w"))
        await p._settle(Client([[TERRA, BIG]]))
        kept = json.loads((tmp_path / "chatgpt-models.json").read_text())
        assert [m["id"] for m in kept] == [chatgpt.PREFERRED_MODEL, "big"]

        later, q = Client([0.05, [BIG]]), chatgpt.ChatGPTProvider("", workdir=str(tmp_path / "w"))
        async with asyncio.timeout(0.04):
            await q._settle(later)
        assert q._ask_model == q.model_used == chatgpt.PREFERRED_MODEL
        await asyncio.sleep(0.08)
        await q._settle(later)
        assert q._ask_model == "", "the plan no longer has it: its own default"

    asyncio.run(go())


def test_the_features_are_asked_once_per_codex(tmp_path, monkeypatch):
    exe = tmp_path / "codex"
    exe.write_bytes(b"stub")
    asked = []

    def run(argv):
        asked.append(argv)
        return SimpleNamespace(returncode=0, stdout="apps stable true\nplugins stable true\n")

    cache = tmp_path / "flick" / "names.json"
    assert chatgpt.cached_features(str(exe), run, cache) == {"apps", "plugins"}
    chatgpt.cached_features(str(exe), run, cache)
    monkeypatch.setattr(chatgpt, "_FEATURES", {})  # a new brain
    assert chatgpt.cached_features(str(exe), run, cache) == {"apps", "plugins"}
    assert len(asked) == 1
    exe.write_bytes(b"a newer stub")
    chatgpt.cached_features(str(exe), run, cache)
    assert len(asked) == 2
