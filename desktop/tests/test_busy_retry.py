"""An overloaded model service gets the turn planned once more.

Live on the Mac (Calculator, ChatGPT plan): the ChatGPT service answered a
turn with `serverOverloaded` and Codex scheduled its own retry 373 s later.
Flick waited out its 90 s turn deadline and the task stopped with "the Codex
turn took longer than 90 s", with 896 already on screen. Now the provider
stops at once with ProviderBusy when nothing of the reply ran, and the brain
plans the same turn once more after a short pause. Never twice for one turn,
never after a line of the turn went out. Offline: fake Codex, fake provider.
"""

import asyncio

import pytest
from test_unreadable_reply_retry import Planner, turn_of

from flick.decide.fake import FakeDecider
from flick.providers import chatgpt
from flick.providers.base import ProviderBusy, ProviderError, busy_reply
from test_brain import _clicks, _live

OVERLOADED = {"message": "We're currently experiencing high demand", "codexErrorInfo": "serverOverloaded"}


# ------------------------------------------------------------------ provider
def _stream(turn):
    from test_chatgpt_provider import MSGS, run_memory

    async def consume(p):
        out = []
        try:
            async for c in p.stream(MSGS):
                out.append(str(c))
        except ProviderError as exc:
            await asyncio.sleep(0.05)  # the interrupt is sent fire-and-forget
            return out, exc
        return out, None

    return run_memory(turn, consume)


def test_codex_overloaded_before_any_line_stops_at_once_as_busy():
    from test_chatgpt_provider import note

    async def turn(t):
        await t.from_codex.put(note("error", error=OVERLOADED, willRetry=True))
        # Codex would now wait minutes; nothing else arrives.

    (out, exc), t = _stream(turn)
    assert out == []
    assert isinstance(exc, ProviderBusy) and busy_reply(exc)
    assert "overloaded" in str(exc)
    assert any(m.get("method") == "turn/interrupt" for m in t.sent), "Codex's own retry is stopped"


def test_codex_overloaded_after_a_line_went_out_keeps_waiting_for_the_retry():
    from test_chatgpt_provider import note
    from test_stream_repeats import _call

    async def turn(t):
        await t.from_codex.put(_call(7, "c1", ["press tab"]))
        await t.from_codex.put(note("error", error=OVERLOADED, willRetry=True))
        await t.from_codex.put(_call(8, "c2", ['done "ok"']))
        await t.from_codex.put(note("turn/completed", turn={"id": "U", "status": "completed"}))

    (out, exc), _ = _stream(turn)
    assert exc is None
    assert "".join(out) == 'press tab\ndone "ok"\n'


def test_other_codex_retries_are_not_busy():
    from test_chatgpt_provider import note

    async def turn(t):
        await t.from_codex.put(note("error", error={"message": "stream reset"}, willRetry=True))
        await t.from_codex.put(
            note("error", error={"message": "limit", "codexErrorInfo": "usageLimitExceeded"}, willRetry=True)
        )
        await t.from_codex.put(note("item/agentMessage/delta", itemId="b", delta='done "ok"'))
        await t.from_codex.put(note("turn/completed", turn={"id": "U", "status": "completed"}))

    (out, exc), _ = _stream(turn)
    assert exc is None and "".join(out) == 'done "ok"\n'


# --------------------------------------------------------------------- brain
def run(*replies, max_turns=4):
    brain, _, backend, _ = _live(
        "",
        decider=FakeDecider({"risk": 0, "step_done": 0.99}),
        max_turns=max_turns,
        early_done_threshold=None,
        busy_retry_s=0,
    )
    brain.provider = Planner(*replies)
    result = asyncio.run(brain.run("work out 128 times 7"))
    return result, brain.provider, backend


BUSY = ProviderBusy("the ChatGPT service is overloaded right now")


def test_busy_before_any_line_plans_the_same_turn_once_more():
    result, provider, backend = run(BUSY, "click 100 200\n", max_turns=1)
    assert len(provider.calls) == 2
    assert _clicks(backend) == 1
    assert result.status != "error", result.error
    assert turn_of(provider.calls[0]) == turn_of(provider.calls[1]) == "Turn 1 of 1"
    assert result.turns == 1


def test_busy_twice_for_one_turn_stops_with_a_clear_message():
    result, provider, backend = run(BUSY, BUSY, 'click 1 1\ndone "never"\n')
    assert len(provider.calls) == 2, "never a third call for one turn"
    assert _clicks(backend) == 0
    assert result.status == "error"
    assert "overloaded" in result.error and "also when Flick asked again" in result.error


def test_busy_after_a_line_went_out_is_not_planned_again():
    result, provider, backend = run(["click 100 200\n", BUSY], 'click 100 200\ndone "twice"\n')
    assert len(provider.calls) == 1, "a line of the turn was handed on: planning again could repeat it"
    assert _clicks(backend) <= 1
    assert result.status == "error" and "overloaded" in result.error


def test_each_turn_gets_its_own_busy_retry():
    result, provider, backend = run(BUSY, "click 100 200\n", BUSY, "click 300 400\n", max_turns=2)
    assert [turn_of(c) for c in provider.calls] == ["Turn 1 of 2", "Turn 1 of 2", "Turn 2 of 2", "Turn 2 of 2"]
    assert _clicks(backend) == 2
    assert result.status != "error", result.error


@pytest.mark.parametrize("exc", [ProviderError("HTTP 500 from 127.0.0.1: model crashed"), RuntimeError("x")])
def test_other_errors_are_not_busy(exc):
    assert not busy_reply(exc)


# ------------------------------------------------------- first-line deadline
def _stream_with(first_line_s, turn):
    from test_chatgpt_provider import MSGS, run_memory

    async def consume(p):
        p.first_line_s = first_line_s
        out = []
        try:
            async for c in p.stream(MSGS):
                out.append(str(c))
        except ProviderError as exc:
            await asyncio.sleep(0.05)
            return out, exc
        return out, None

    return run_memory(turn, consume)


def test_a_turn_that_writes_nothing_is_abandoned_early_as_busy():
    async def turn(t):
        pass  # Codex accepted the turn and then says nothing

    (out, exc), t = _stream_with(0.2, turn)
    assert out == [] and isinstance(exc, ProviderBusy)
    assert "wrote nothing within" in str(exc)
    assert any(m.get("method") == "turn/interrupt" for m in t.sent)


def test_the_turn_after_a_silent_one_waits_for_the_turn_deadline():
    """Live (Windows, 2048): ChatGPT's first line came 9 to 16 s and more
    after the turn started at times; the retry's 8 s ran out like the first
    and the task failed. Now the retry after a silent turn (the brain's last
    try) waits for the turn deadline, then the window is short again once a
    turn wrote."""
    from test_chatgpt_provider import note
    from test_stream_repeats import _call

    turns = []

    async def turn(t):
        turns.append(asyncio.get_running_loop().time())
        if len(turns) == 1:
            return  # writes nothing
        await asyncio.sleep(0.5)  # longer than the 0.2 s window
        await t.from_codex.put(_call(7, "c1", ['done "ok"']))
        await t.from_codex.put(note("turn/completed", turn={"id": "U", "status": "completed"}))

    async def later(t):
        asyncio.get_running_loop().create_task(turn(t))

    from test_chatgpt_provider import MSGS, run_memory

    async def consume(p):
        p.first_line_s = 0.2
        results = []
        for _ in range(3):
            out = []
            try:
                async for c in p.stream(MSGS):
                    out.append(str(c))
                results.append(("ok", "".join(out)))
            except ProviderError as exc:
                results.append(("busy", str(exc)))
            await asyncio.sleep(0.05)
        return results

    results, _ = run_memory(later, consume)
    assert results[0] == ("busy", "ChatGPT wrote nothing within 0 s"), results
    assert results[1] == ("ok", 'done "ok"\n'), results
    # It wrote: the third turn has the short window again and 0.5 s is too long.
    assert results[2][0] == "busy", results


def test_the_first_line_deadline_ends_once_a_line_arrived():
    from test_chatgpt_provider import note
    from test_stream_repeats import _call

    async def turn(t):
        await t.from_codex.put(_call(7, "c1", ["press tab"]))
        await asyncio.sleep(0.4)  # longer than the first-line deadline
        await t.from_codex.put(_call(8, "c2", ['done "ok"']))
        await t.from_codex.put(note("turn/completed", turn={"id": "U", "status": "completed"}))

    async def later(t):
        asyncio.get_running_loop().create_task(turn(t))

    (out, exc), _ = _stream_with(0.2, later)
    assert exc is None and "".join(out) == 'press tab\ndone "ok"\n'
