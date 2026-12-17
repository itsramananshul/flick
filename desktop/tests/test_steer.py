"""Steer: what the user says while a task runs wins at once.

Live on the Mac: "close Safari" said during "scroll down and keep scrolling"
waited for the scroll turn to finish (and its queued lines to run) before the
model ever saw it. Now a follow-up said after a turn's prompt was built
cancels that turn: its model call ends, the lines it has not run yet never
run, and the next turn is planned from the newest words. Offline: fake
provider, fake backend.
"""

import asyncio
import time

from test_brain import _clicks, _live
from test_unreadable_reply_retry import Planner

from flick.decide.fake import FakeDecider


class Slow(Planner):
    """Like Planner; a float in a reply is a pause (seconds) in the stream."""

    async def stream(self, messages, **kw):
        self.calls.append({"messages": messages, "images": 0})
        reply = self.replies.pop(0) if self.replies else 'done "nothing left"\n'
        for part in reply if isinstance(reply, list) else [reply]:
            if isinstance(part, float):
                await asyncio.sleep(part)
            else:
                yield part


def _brain(*replies, max_turns=4):
    brain, _, backend, _ = _live(
        "", decider=FakeDecider({"risk": 0, "step_done": 0.99}), max_turns=max_turns, early_done_threshold=None
    )
    brain.provider = Slow(*replies)
    return brain, backend


def _prompt(call) -> str:
    return call["messages"][1].content


def test_speaking_mid_turn_cancels_it_and_the_next_turn_acts_on_the_new_words():
    brain, backend = _brain(["click 100 200\n", 30.0, "click 300 400\n"], 'done "closed"\n')

    async def main():
        async def speak():
            while _clicks(backend) < 1:
                await asyncio.sleep(0.01)
            brain.follow_up("close Safari")

        t0 = time.monotonic()
        speaker = asyncio.create_task(speak())
        result = await brain.run("scroll down and keep scrolling")
        await speaker
        return result, time.monotonic() - t0

    result, took = asyncio.run(main())
    assert took < 10, "the stalled turn was cancelled, not waited out"
    assert _clicks(backend) == 1, "the cancelled turn's later line never ran"
    calls = brain.provider.calls
    assert len(calls) >= 2  # (a third: the fake screen never changes, so done is checked again)
    assert "close Safari" in _prompt(calls[1])
    assert "latest instruction" in _prompt(calls[1])
    assert result.status != "error", result.error


def test_a_follow_up_the_turn_already_carries_does_not_cancel_it():
    brain, backend = _brain(["click 100 200\n", 0.2, 'done "ok"\n'])
    brain.follow_up("and make it quick")  # before the first prompt: that turn hears it
    logged = []
    log = brain._log
    brain._log = lambda event, **kw: (logged.append(event), log(event, **kw))

    result = asyncio.run(brain.run("open the report"))
    calls = brain.provider.calls
    assert "make it quick" in _prompt(calls[0])
    assert "steered" not in logged
    assert _clicks(backend) == 1
    assert result.status != "error", result.error


def test_a_steered_turn_does_not_use_up_the_turn_budget():
    brain, backend = _brain(["click 100 200\n", 30.0], 'done "closed"\n', max_turns=1)

    async def main():
        async def speak():
            while _clicks(backend) < 1:
                await asyncio.sleep(0.01)
            brain.follow_up("close Safari")

        speaker = asyncio.create_task(speak())
        result = await brain.run("scroll down")
        await speaker
        return result

    result = asyncio.run(main())
    assert len(brain.provider.calls) == 2, "the one-turn budget still had its turn after the steer"
    assert result.status != "max_turns" or result.turns <= 1
