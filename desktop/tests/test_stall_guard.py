"""The same kind of action that changes nothing stops after a few turns.

Live on the Mac: "scroll down and keep scrolling" sent scroll 920 650 0 650,
then 0 700, 0 550, 0 600 ... while the page never moved. The exact-repeat
guard (tests/test_planner_repeats.py) never fired because the amounts
differed. Now turns are compared by the shape of their actions (verb, place
on a 100 px grid, key), amounts left out: three in a row without a visible
change tell the model to change approach, five stop the run with the reason.
The turn limit itself is unchanged.
"""

import asyncio
from types import SimpleNamespace

from flick.brain.loop import STALL_STOP, STALL_WARN, Brain, RunResult
from flick.decide.fake import FakeDecider
from test_brain import _live
from test_unreadable_reply_retry import Planner


def test_the_shape_drops_amounts_and_typed_text():
    shape = Brain.action_shape
    assert shape(["scroll 920 650 0 650"]) == shape(["scroll 921 655 0 700"])
    assert shape(["scroll 920 650 0 650"]) != shape(["scroll 300 200 0 650"])
    assert shape(["press pagedown"]) != shape(["press return"])
    assert "secret" not in repr(shape(['type "secret"']))


def run(replies, max_turns=12):
    brain, _, backend, _ = _live(
        "", decider=FakeDecider({"risk": 0, "step_done": 0.1}), max_turns=max_turns, early_done_threshold=None
    )
    brain.provider = Planner(*replies)
    result = asyncio.run(brain.run("scroll down and keep scrolling"))
    return result, brain.provider


def test_scrolls_that_never_move_the_page_stop_with_the_reason():
    replies = [f"scroll 920 650 0 {600 + 10 * i}\nwait 100\nscroll 920 650 0 {600 + 10 * i}\n" for i in range(12)]
    result, provider = run(replies)
    assert result.status == "stuck"
    assert len(provider.calls) == STALL_STOP
    assert result.summary.startswith("Stopped: scroll changed nothing on screen")
    warned = provider.calls[STALL_WARN]["messages"][1].content  # the turn after the warning
    assert "change approach" in warned


def test_another_approach_resets_the_count():
    replies = ["scroll 920 650 0 600\n"] * 2 + ["click 943 376\npress pagedown\n"] + ["scroll 920 650 0 650\n"] * 2
    replies += ['done "ok"\n']
    result, provider = run(replies, max_turns=6)
    assert result.status != "stuck"


def test_a_visible_change_resets_the_count():
    b = Brain.__new__(Brain)
    b._stall_shape, b._stall_streak, b.feedback = (), 0, []
    b._log = lambda *a, **k: None
    r = RunResult("max_turns")
    for _ in range(STALL_STOP - 1):
        assert not b._stalled(["scroll 920 650 0 650"], False, r)
    assert not b._stalled(["scroll 920 650 0 650"], True, r)  # the page moved: progress
    assert b._stall_streak == 0
    for _ in range(STALL_STOP - 1):
        assert not b._stalled(["scroll 920 650 0 650"], False, r)
    assert b._stalled(["scroll 920 650 0 650"], False, r)
    assert r.status == "stuck"
