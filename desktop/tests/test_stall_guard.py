"""The same kind of action that changes nothing stops after a few turns.

Live on the Mac: "scroll down and keep scrolling" sent scroll 920 650 0 650,
then 0 700, 0 550, 0 600 ... while the page never moved. The exact-repeat
guard (tests/test_planner_repeats.py) never fired because the amounts
differed. Now turns are compared by the verbs of their actions, places, keys
and amounts left out: three in a row without a visible change at the points
they acted on tell the model to change approach, five stop the run with the
reason. The turn limit itself is unchanged.

A review found two ways round it: a click nudged across a 100 px grid line
started a new count each turn, and any changed frame counted as progress,
which a playing video sends all the time. And a done the check refused could
be claimed again every turn until the turn limit: three in a row now end the
run unverified.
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
    # The place no longer matters: a click nudged across a grid line is the same stall.
    assert shape(["click 399 200"]) == shape(["click 401 200"]) == shape(["click 900 700"])
    assert shape(["press pagedown"]) == shape(["press return"]) != shape(["click 1 1"])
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


class _Ring:
    """Frames marked changed since the turn began, with their metadata."""

    def __init__(self, metas, windows=1, width=1280, height=800):
        self.metas = metas
        self.changes = len(metas)
        self._newest = SimpleNamespace(width=width, height=height, meta={"windows": windows})

    def newest(self):
        return self._newest

    def changes_since(self, n):
        return self.metas[n:]


def _brain(ring, windows=1):
    b = Brain.__new__(Brain)
    b.ring, b.space, b._windows_at_turn = ring, "pixels", windows
    return b


def test_a_video_playing_elsewhere_is_not_progress():
    video = [{"changed_rect": [700, 100, 500, 300], "windows": 1}] * 6  # a player at the top right
    b = _brain(_Ring(video))
    assert not b._moved_at(0, ["click 200 600"]), "the click far from the video did nothing"
    assert b._moved_at(0, ["click 900 250"]), "a click on the player itself"
    assert b._moved_at(0, ['type "x"']), "keys and typing: any change counts"


def test_a_change_at_the_point_a_dialog_or_an_unplaced_change_is_progress():
    near = [{"changed_rect": [180, 590, 60, 30], "windows": 1}]
    assert _brain(_Ring(near))._moved_at(0, ["click 200 600"])
    dialog = [{"changed_rect": [400, 200, 400, 300], "windows": 2}]
    assert _brain(_Ring(dialog))._moved_at(0, ["click 200 600"]), "a window opened, wherever it shows"
    assert _brain(_Ring([{"windows": 1}]))._moved_at(0, ["click 200 600"]), "the client did not say where"
    assert _brain(_Ring([None]))._moved_at(0, ["click 200 600"]), "too old to know"
    assert not _brain(_Ring([]))._moved_at(0, ["click 200 600"]), "nothing changed at all"


def test_the_grid_converts_points_to_frame_pixels():
    b = _brain(_Ring([{"changed_rect": [600, 380, 80, 40], "windows": 1}]))
    b.space = "norm1000"
    assert b._moved_at(0, ["click 500 500"])  # (640, 400) in a 1280 x 800 frame
    assert not b._moved_at(0, ["click 100 100"])


def test_a_refused_done_three_turns_in_a_row_ends_the_run_unverified():
    result, provider = run(['done "scrolled"\n'] * 8, max_turns=8)
    assert result.status == "unverified"
    assert len(provider.calls) == 3
    assert "3 turns in a row" in result.error
