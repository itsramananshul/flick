"""Push to talk and typed text over a running task take over like always
listening does. Live, both were refused with "busy, stop the active task
first": a new instruction now replaces the task, an addition joins it."""

import asyncio
import json

import pytest

from test_hands_free_listening import errors, make_session, settle, utterance
from test_spoken_takeover import _running


async def typed(session, text):
    await session.receive(json.dumps({"type": "input.text.append", "data": {"text": text}}))
    await settle(session)


def _starts(session):
    started = []

    async def start(text, **kw):
        assert not session.turn_busy(), "the old task is stopped first"
        started.append((text, kw.get("user")))

    session.start = start
    return started


def test_typed_new_instruction_replaces_the_running_task(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, [])
        started = _starts(session)
        task, folded = _running(session, "Scroll down and keep scrolling")
        old = session.job
        try:
            await typed(session, "close Safari")
            assert old.cancelled() and folded == []
            assert started == [("close Safari", True)]
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_typed_addition_joins_the_running_task(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, [])
        started = _starts(session)
        task, folded = _running(session, "find a hotel in Rome")
        try:
            await typed(session, "the cheaper one")
            assert folded == ["the cheaper one"] and started == []
            assert not session.job.done()
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_push_to_talk_over_a_running_task_takes_over(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["Close Safari.", "the second one"])
        started = _starts(session)
        task, folded = _running(session, "find a hotel in Rome")
        try:
            await utterance(session, seq=1, hands_free=False)
            await settle(session)
            assert started == [("Close Safari.", True)], "replaced, not refused as busy"
            task, folded = _running(session, "find a hotel in Rome")
            await utterance(session, seq=2, hands_free=False)
            await settle(session)
            assert folded == ["the second one"]
            assert not [e for e in errors(events) if "busy" in e.get("message", "")]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_typed_text_when_idle_starts_at_once(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, [])
        started = _starts(session)
        try:
            await typed(session, "open Mail")
            assert started == [("open Mail", True)]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_a_history_replay_still_never_takes_over(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, [])
        task, folded = _running(session, "find a hotel in Rome")
        try:
            with pytest.raises(ValueError, match="busy"):  # refused as before: a replayed title may be model text
                await session.receive(
                    json.dumps({"type": "input.text.append", "data": {"text": "close Safari", "replay": True}})
                )
            assert folded == [] and not session.job.done()
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))
