"""Always listening: the app ends each utterance with input.audio.end and
hands_free true. Utterances queue in order, noise stays quiet, "stop" ends the
running task, and speech while a task runs is folded into that task."""

import asyncio
import json
from types import SimpleNamespace

import pytest

from flick.audio.utterance import is_stop
from flick.brain.loop import Brain
from flick.config import Config
from flick.server.session import HEADER, Session

from test_server import frame

SPEECH = b"\x00\x20" * 2400  # 0.1 s at 24 kHz, loud enough for heard_speech


def make_session(monkeypatch, heard):
    """A session whose speech-to-text returns the next text from `heard`."""
    texts = list(heard)
    events = []

    async def transcribe(pcm, rate):
        await asyncio.sleep(0)
        return texts.pop(0)

    async def send(raw):
        events.append(json.loads(raw))

    monkeypatch.setattr("flick.server.session.make_stt", lambda *_: SimpleNamespace(transcribe=transcribe))
    session = Session(Config(provider="fake", decider="fake", stt="fake"), ws=SimpleNamespace(send=send))
    return session, events


async def utterance(session, seq=1, hands_free=True):
    await session.receive(HEADER.pack(2, 0.6, seq) + SPEECH)
    await session.receive(json.dumps({"type": "input.audio.end", "data": {"hands_free": hands_free}}))


async def settle(session):
    while session.transcription is not None and not session.transcription.done():
        await asyncio.sleep(0.01)


def errors(events):
    return [e["data"] for e in events if e["type"] == "error"]


def test_hands_free_starts_the_next_task_when_idle(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["open Chrome"])
        started = []

        async def start(text, **kw):
            started.append((text, kw.get("user")))

        session.start = start
        try:
            await utterance(session)
            await settle(session)
            assert started == [("open Chrome", True)]
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_hands_free_utterances_queue_instead_of_still_transcribing(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["open YouTube", "volume up"])
        started = []

        async def start(text, **kw):
            started.append(text)

        session.start = start
        try:
            await utterance(session, 1)
            await utterance(session, 2)  # ends while the first is still transcribing
            await settle(session)
            assert started == ["open YouTube", "volume up"]
            assert not [e for e in errors(events) if e["code"] == "audio_busy"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_push_to_talk_still_refuses_a_second_utterance_while_transcribing(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["open YouTube", "volume up"])
        session.start = lambda *a, **k: asyncio.sleep(0)
        try:
            await utterance(session, 1, hands_free=False)
            await utterance(session, 2, hands_free=False)
            await settle(session)
            assert [e["code"] for e in errors(events)] == ["audio_busy"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_hands_free_noise_and_empty_ends_are_quiet(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["[BLANK_AUDIO]"])
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        try:
            await utterance(session)
            await settle(session)
            # An end with no audio at all (the app's detector closed on nothing).
            await session.receive(json.dumps({"type": "input.audio.end", "data": {"hands_free": True}}))
            await settle(session)
            assert not started
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_hands_free_flag_must_be_a_bool(monkeypatch):
    async def run():
        session, _ = make_session(monkeypatch, [])
        try:
            with pytest.raises(ValueError):
                await session.receive(json.dumps({"type": "input.audio.end", "data": {"hands_free": "yes"}}))
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_speech_while_a_task_runs_is_folded_into_it(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["search for lo-fi beats"])
        said = []
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        task = session.tasks.add("open YouTube", activate=True)
        session.current = task.id
        session.planning = SimpleNamespace(follow_up=said.append)
        session.job = asyncio.create_task(asyncio.sleep(10))
        try:
            await utterance(session)
            await settle(session)
            assert said == ["search for lo-fi beats"]
            assert not started, "no second task: the running one takes it"
            assert "User added: search for lo-fi beats" in session.tasks.notes(task.id)
            assert not errors(events)
        finally:
            session.job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_stop_ends_the_task_and_the_next_utterance_starts_a_new_one(monkeypatch):
    async def run():
        session, _ = make_session(monkeypatch, ["stop", "open the first video"])
        started = []
        task = session.tasks.add("search for X", activate=True)
        session.current = task.id
        session.planning = SimpleNamespace(follow_up=lambda text: pytest.fail("stop is not folded"))
        session.job = asyncio.create_task(asyncio.sleep(10))
        job = session.job
        try:
            await utterance(session, 1)
            await settle(session)
            assert job.cancelled()
            assert session.describe(session.tasks.get(task.id))["state"] == "stopped"
            session.planning = None

            async def start(text, **kw):
                started.append(text)

            session.start = start
            await utterance(session, 2)
            await settle(session)
            assert started == ["open the first video"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_an_utterance_waits_for_a_busy_turn_it_cannot_join(monkeypatch):
    """An instant command holds the turn without a planner: the next
    instruction starts once it ends, instead of failing as busy."""

    async def run():
        session, events = make_session(monkeypatch, ["volume up"])
        started = []

        async def start(text, **kw):
            assert not session.turn_busy()
            started.append(text)

        session.start = start
        release = asyncio.Event()
        session.job = asyncio.create_task(release.wait())
        try:
            await utterance(session)
            await asyncio.sleep(0.1)
            assert not started
            release.set()
            await settle(session)
            assert started == ["volume up"]
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_late_speech_after_the_last_turn_becomes_the_next_task(monkeypatch):
    async def run():
        session, _ = make_session(monkeypatch, [])
        started = []

        async def start(text, **kw):
            started.append(text)

        session.start = start
        b = SimpleNamespace(unheard=lambda: ["open the first video"])

        async def finishing_plan():
            session.follow_up_late(b, SimpleNamespace(status="done"))
            await asyncio.sleep(0.05)

        session.job = asyncio.create_task(finishing_plan())
        try:
            await session.job
            await settle(session)
            assert started == ["open the first video"]
            # A stopped or failed task does not carry late speech on.
            session.follow_up_late(b, SimpleNamespace(status="stopped"))
            await settle(session)
            assert started == ["open the first video"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_brain_follow_up_reaches_the_next_prompt_once():
    b = Brain.__new__(Brain)
    b.transcript, b.feedback, b.heard = [], [], 0
    b.follow_up("search for X")
    assert b.unheard() == ["search for X"]
    assert b.transcript == ["search for X"]
    assert any("search for X" in f and "Fold it into the task" in f for f in b.feedback)
    b.heard = len(b.transcript)  # what building the next prompt records
    assert b.unheard() == []


@pytest.mark.parametrize("text", ["stop", "Cancel.", "wait", "Wait, wait", "hold on"])
def test_spoken_stop_words(text):
    assert is_stop(text)


@pytest.mark.parametrize("text", ["wait for the page to load", "hold on to that file", "open Chrome"])
def test_instructions_are_not_stop_words(text):
    assert not is_stop(text)


def test_first_frame_does_not_matter_for_hands_free(monkeypatch):
    """Sanity: a session with a frame still treats hands-free audio the same."""

    async def run():
        session, _ = make_session(monkeypatch, ["open Chrome"])
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        try:
            await session.receive(frame())
            await utterance(session)
            await settle(session)
            assert started == ["open Chrome"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))
