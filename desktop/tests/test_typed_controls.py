"""Strip controls take the same path as speech on either desktop client."""

import asyncio
import json

import pytest
from test_one_mic_mode import pausing


async def typed(session, text, **data):
    await session.receive(json.dumps({"type": "input.text.append", "data": {"text": text, **data}}))


@pytest.mark.parametrize("platform", ["macos", "windows"])
@pytest.mark.parametrize(
    "stop, resume",
    [
        ("stop", "go on"),
        ("Pause.", "Continue."),
        ("Flick, pause please", "Okay, carry on."),
        ("Stop, stop!", "Flick, keep going"),
        ("wait a second", "resume"),
        ("arrête", "go ahead"),
    ],
)
def test_strip_pauses_and_resumes_the_same_run(monkeypatch, platform, stop, resume):
    async def run():
        session, _, started, task = pausing(monkeypatch)
        session.platform = platform
        session.capabilities.clear()  # a keyboard-only client too
        job, brain = session.job, session.planning
        try:
            await typed(session, stop)
            assert job.cancelled() and session.status == "Paused"
            assert not started and session.resumable()["key"] == task.id
            await typed(session, resume)
            (title, args), = started
            assert title == task.title and args["key"] == task.id
            assert args["resume"] is brain and args["user"]
        finally:
            await session.close()

    asyncio.run(run())


@pytest.mark.parametrize("platform", ["macos", "windows"])
def test_control_words_inside_a_sentence_reach_the_task(monkeypatch, platform):
    async def run():
        session, _, started, _ = pausing(monkeypatch)
        session.platform = platform
        additions = []
        session.planning.follow_up = additions.append
        words = "the next stop should have a pause before we go on"
        try:
            await typed(session, words)
            assert additions == [words] and not started and not session.job.done()
        finally:
            await session.close()

    asyncio.run(run())


def test_pause_over_a_task_is_also_a_spoken_control(monkeypatch):
    async def run():
        session, _, started, task = pausing(monkeypatch)
        try:
            await session.heard("Pause.")
            assert session.resumable()["key"] == task.id
            await session.heard("go on")
            assert started[0][1]["key"] == task.id
        finally:
            await session.close()

    asyncio.run(run())


def test_idle_pause_and_history_titles_keep_their_own_routes(monkeypatch):
    async def run():
        session, _, started, _ = pausing(monkeypatch)
        try:
            await typed(session, "stop", replay=True)
            assert started == [("stop", {"user": False})] and not session.job.done()
            await session.stop()
            await typed(session, "pause")
            assert started[-1] == ("pause", {"user": True})
        finally:
            await session.close()

    asyncio.run(run())
