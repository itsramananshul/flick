import asyncio
from unittest.mock import AsyncMock

import pytest

from flick import talk
from flick.server.session import DETAIL, Session, history_hint
from test_one_mic_mode import Decider, settle, talking


@pytest.mark.parametrize("reply", ["yeah", "yep", "yes please", "sure", "right", "okay", "no, I said circle"])
@pytest.mark.parametrize("typed", [True, False])
def test_question_context_once(monkeypatch, reply, typed):
    async def run():
        session, _, _ = talking(monkeypatch)
        session.start = Session.start.__get__(session)
        session._start = AsyncMock()
        session.remember_question("round", "Show the ring?")
        try:
            if typed:
                await session.take_over(reply)
            else:
                await session.heard(reply)
                await settle(session)
            args = session._start.await_args
            assert args.args == (reply,)
            assert "round" in args.kwargs["clarification"] and "ring" in args.kwargs["clarification"]
            assert args.kwargs["planned"] and session.question is None
            assert session.question_reply("yeah") == ("yeah", "")
        finally:
            await session.close()

    asyncio.run(run())


def test_quick_question_no_expiry_and_new_task(monkeypatch):
    async def run():
        session, _, _ = talking(monkeypatch)
        session.start = Session.start.__get__(session)
        session._start = AsyncMock()
        session.decider_model = Decider('say "Show the ring?"')
        try:
            assert await session.quick_reply("round")
            assert session.sorted_idle("yeah").kind == "start"
            await session.take_over("no")
            assert session.question is None
            session.remember_question("round", "Show the ring?")
            session.asked_at -= talk.ANSWER_S + 1
            await session.take_over("sure")
            session._start.assert_not_awaited()
            session.remember_question("round", "Show the ring?")
            await session.take_over("open documents")
            assert "clarification" not in session._start.await_args.kwargs
            assert session.question is None
        finally:
            await session.close()

    asyncio.run(run())


@pytest.mark.parametrize("typed", [True, False])
def test_a_missing_detail_goes_to_the_request_that_asked_for_it(monkeypatch, typed):
    async def run():
        session, _, _ = talking(monkeypatch)
        session.start = Session.start.__get__(session)
        session._start = AsyncMock()
        try:
            for waited in (0, 10, talk.ANSWER_S + 60):
                session.remember_question("type 1 2 3 4 5 6 7 8", "Where should I type it?")
                session.asked_at -= waited
                session._start.reset_mock()
                if typed:
                    await session.take_over("in the browser")
                else:
                    await session.heard("in the browser")
                    await settle(session)
                args = session._start.await_args
                assert args.args == ("in the browser",)
                hint = args.kwargs["clarification"]
                assert hint.startswith(DETAIL) and "type 1 2 3 4 5 6 7 8" in hint and "Where should I type it?" in hint
                assert "not safety approval" in hint and args.kwargs["planned"]
                assert session.question is None, "used once"
            session.remember_question("type 1 2 3", "Where should I type it?")
            session.asked_at -= talk.DETAIL_S + 1
            assert session.question_reply("in the browser") == ("in the browser", "")
        finally:
            await session.close()

    asyncio.run(run())


def test_the_planner_is_told_that_a_part_goes_on_from_the_last_task():
    hint = history_hint([("type 1 2 3", "typed 1 2 3", True, "in Notes; last steps: type")], 10.4)
    assert "go on where it ended" in hint and "ended 10 seconds ago" in hint
    assert "unless the user asked for it" in hint
    assert "seconds ago" not in history_hint([("a", "b", True)])


def test_dictated_corrections_are_content():
    text = "type the first sentence, no, I said the second one"
    assert talk.resolve(text) == text


def test_a_visible_screen_skips_text_only_sorting(monkeypatch):
    from flick.types import Frame

    async def run():
        session, _, started = talking(monkeypatch)
        session.ring.push(Frame(b"", 1, 1, 1))
        session.quick_reply = AsyncMock()
        try:
            await session.heard("get me the current document")
            await settle(session)
            session.quick_reply.assert_not_awaited()
            assert started == ["get me the current document"]
        finally:
            await session.close()

    asyncio.run(run())


def test_a_question_cannot_dispatch_the_proposed_action_in_the_same_response():
    from test_brain import make

    brain, provider, _, _ = make('say "Close the selected window?"\npress cmd+w\ndone "Closed"\n',
                                  dry_run=False, app_response_timeout_s=0.01)
    result = asyncio.run(brain.run("maybe close the window"))
    assert result.status == "asked" and len(provider.calls) == 1
    assert not any(line.startswith("press ") for line in brain.confirmed)


def test_a_repeat_question_after_clarification_stops_without_acting():
    from test_brain import make

    brain, _, _, _ = make('say "Open the selected folder?"\nclick 80 120\n', dry_run=False)
    brain.clarified = True
    result = asyncio.run(brain.run("yes please"))
    assert not result.summary.endswith("?")
    assert not any(line.startswith("click ") for line in brain.confirmed)


def test_deferred_timing_only_affects_the_end_of_a_spoken_request():
    for timing in ("afterwards", "when you finish", "later on"):
        assert "future intention" in talk.spoken_hint(f"I might move this {timing}.")
    assert talk.spoken_hint("Show what happened afterwards in the story") == talk.SPOKEN
    assert talk.spoken_hint("type later") == talk.spoken_hint("type hello")
    assert talk.sort_busy("afterwards, show the document").kind == "later"
