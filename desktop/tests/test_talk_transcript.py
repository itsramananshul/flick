"""The user's words on the strip while they speak, and as they were understood."""

import asyncio
import json

import pytest
from test_early_stt import quiet, voiced
from test_server import client, send, until

from flick.server.session import HEADER, PARTIAL_EVERY_S, PARTIAL_TAIL_S


class GrowingSTT:
    """One word per second of audio it is given."""

    def __init__(self):
        self.calls = []

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm) / rate / 2)
        return " ".join("open the third link on this page now please".split()[: max(1, round(len(pcm) / rate / 2))])


async def speak(ws, *chunks, seq=1):
    for chunk in chunks:
        for i in range(0, len(chunk), 960):
            await ws.send(HEADER.pack(2, 0, seq) + chunk[i : i + 960])
            seq += 1
        await asyncio.sleep(0.02)
    return seq


async def heard(ws, stop_at, timeout=2):
    """Every live.transcript up to the first event `stop_at` accepts."""
    out = []
    async with asyncio.timeout(timeout):
        while True:
            e = json.loads(await ws.recv())
            if e["type"] == "live.transcript":
                out.append(e["data"])
            if stop_at(e):
                return out


def final(e):
    return e["type"] == "live.transcript" and e["data"]["final"]


@pytest.fixture
def stt(monkeypatch):
    it = GrowingSTT()
    monkeypatch.setattr("flick.server.session.make_stt", lambda *a, **kw: it)
    return it


def test_partial_words_then_the_final_request(stt):
    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            s.capabilities.add("talk.transcript")
            await speak(ws, *[voiced(200) for _ in range(15)], quiet(400))
            await asyncio.sleep(0.05)
            await send(ws, "input.audio.end")
            return await heard(ws, final)

    lines = asyncio.run(run())
    assert len(lines) >= 4 and all(d["role"] == "user" for d in lines)
    assert [d["final"] for d in lines] == [False] * (len(lines) - 1) + [True]
    sizes = [len(d["text"]) for d in lines]
    assert sizes == sorted(sizes) and sizes[0] < sizes[-1]  # the words grow
    assert lines[-1]["text"].startswith("open the third")


def test_a_client_that_does_not_show_them_gets_none(stt):
    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, *[voiced(200) for _ in range(10)], quiet(400))
            await send(ws, "input.audio.end")
            return await heard(ws, lambda e: e["type"] == "task.updated")

    assert asyncio.run(run()) == []
    assert len(stt.calls) == 1  # the early run only


def test_cloud_speech_is_not_called_for_partial_words(stt):
    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "off"
            s.capabilities.add("talk.transcript")
            await speak(ws, *[voiced(200) for _ in range(10)], quiet(400))
            await send(ws, "input.audio.end")
            return await heard(ws, final)

    lines = asyncio.run(run())
    assert len(lines) == 1 and lines[0]["final"] and len(stt.calls) == 1


def test_a_long_recording_is_transcribed_by_its_last_words(stt):
    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            s.capabilities.add("talk.transcript")
            await speak(ws, *[voiced(1000) for _ in range(PARTIAL_TAIL_S + 5)])

    asyncio.run(run())
    assert max(stt.calls) <= PARTIAL_TAIL_S
    assert len(stt.calls) <= (PARTIAL_TAIL_S + 5) / PARTIAL_EVERY_S + 1


def test_sound_without_words_is_said_so(stt, monkeypatch):
    """The client ends a recording on it: a loud room never goes quiet."""

    async def nothing(pcm, rate):
        return ""

    monkeypatch.setattr(stt, "transcribe", nothing)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            s.capabilities.add("talk.transcript")
            await speak(ws, *[voiced(200) for _ in range(8)])
            return await heard(ws, lambda e: e["type"] == "live.transcript")

    assert asyncio.run(run()) == [{"role": "user", "text": "", "final": False}]


def test_a_cancelled_recording_is_forgotten(stt):
    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            await send(ws, "input.audio.end", cancel=True)
            await send(ws, "input.audio.end")
            assert (await until(ws, "error"))["code"] == "audio_empty"
            assert not s.tasks.list() and s.early is None and s.spec is None

    asyncio.run(run())
