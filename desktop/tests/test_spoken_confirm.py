"""Always listening while Auto asks "Close Safari?": a spoken yes or no
answers the question on screen. Live, "yes, close it" was folded into the
task as a new instruction; that steered (cancelled) the turn that was asking,
and the close asked again. Other speech now waits until the question is
answered and never cancels the turn."""

import asyncio

import pytest

from flick.audio.utterance import confirm_answer
from test_hands_free_listening import errors, make_session
from test_spoken_takeover import _running


async def _asking(session, key="c1"):
    ask = asyncio.create_task(
        session.request(key, "confirm.request", 5, confirm_id=key, summary="close Safari", countdown_s=60)
    )
    while key not in session.asking:
        await asyncio.sleep(0)
    return ask


@pytest.mark.parametrize("text, answer", [("yes", True), ("Yes, close it.", True), ("do it", True), ("go ahead", True),
                                          ("okay", True), ("no", False), ("Cancel.", False), ("don't", False)])
@pytest.mark.parametrize("entry", ["hear", "heard", "take_over"])
def test_a_spoken_yes_or_no_answers_the_question(monkeypatch, text, answer, entry):
    async def run():
        session, events = make_session(monkeypatch, [])
        task, folded = _running(session, "close Safari")
        try:
            ask = await _asking(session)
            if entry == "heard":
                session.capabilities.add("talk.continuous")
                await session.on_words(text, session.early)
                assert not session.stop_heard
            await getattr(session, entry)(text)
            assert await asyncio.wait_for(ask, 1) is answer
            assert folded == [], "an answer is never a follow-up"
            assert not session.job.done(), "the task goes on"
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_other_speech_waits_for_the_answer_and_cancels_nothing(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, [])
        task, folded = _running(session, "close Safari")
        try:
            ask = await _asking(session)
            await session.hear("the weather is nice")
            await session.hear("open Mail please")  # a command of its own waits too
            await asyncio.sleep(0.3)
            assert not ask.done(), "still asking"
            assert folded == [] and not session.job.done(), "no steer, no replace"
            session.resolve("c1", True)
            assert await ask is True
            await asyncio.sleep(0.2)
            assert session.job.cancelled() or folded, "after the answer the speech is acted on as before"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("text", ["the weather is nice", "yes and also open Mail", "no, the blue one", "close Safari"])
def test_not_answers(text):
    assert confirm_answer(text) is None

