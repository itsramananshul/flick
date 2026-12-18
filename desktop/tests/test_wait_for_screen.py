"""`wait` ends when the screen has changed and is still, not after the time
the model wrote; only a time the user named is waited out."""

import asyncio
import time

import pytest

from flick.brain.loop import TIMED
from flick.types import Frame
from test_brain import DISPLAY, make

BIG, SPINNER = [0, 0, 1280, 800], [600, 400, 20, 20]


def waited(line, changes, task="open the page", monkeypatch=None, cap=None):
    """Seconds a lone wait took; `changes`: (after s, rect) pairs."""
    brain, _, _, _ = make([f"{line}\n", 'done "ok"\n'], verify_done=False, max_turns=3)
    brain.cfg.dry_run = False
    if cap is not None:
        monkeypatch.setattr("flick.brain.loop.WAIT_MAX_S", cap)
    took = []
    wait = brain._wait_for_screen

    async def timed(asked):
        async def push():
            for at, rect in changes:
                await asyncio.sleep(at)
                n = brain.ring.newest().seq
                brain.ring.push(
                    Frame(b"\xff\xd8x%d" % n, 1280, 831, brain.clock.now(), display=DISPLAY, meta={"changed_rect": rect})
                )

        pushing = asyncio.create_task(push())
        t0 = time.monotonic()
        await wait(asked)
        took.append(time.monotonic() - t0)
        pushing.cancel()

    brain._wait_for_screen = timed
    assert asyncio.run(brain.run(task)).status == "done"
    return took[0]


def test_it_ends_when_the_page_is_there(monkeypatch):
    assert 0.4 <= waited("wait 10000", [(0.2, BIG)]) < 1.2


def test_it_goes_on_while_the_page_still_moves():
    assert waited("wait 10000", [(0.2, BIG)] * 4) > 1.1


@pytest.mark.parametrize("changes", [[], [(0.05, SPINNER)] * 3])
def test_nothing_but_a_spinner_waits_to_the_limit(monkeypatch, changes):
    assert 0.6 <= waited("wait 10000", changes, monkeypatch=monkeypatch, cap=0.6) < 1.2


def test_a_short_wait_stays_short():
    assert waited("wait 100", []) < 0.35


def test_a_time_the_user_named_is_waited_out(monkeypatch):
    took = waited("wait 900", [(0.1, BIG)], task="wait 1 second, then say hi", monkeypatch=monkeypatch, cap=0.3)
    assert took >= 0.9


@pytest.mark.parametrize("text", ["wait 5 seconds then click", "press it after ten seconds", "pause for a few seconds", "wait 10s"])
def test_named_times(text):
    assert TIMED.search(text)


@pytest.mark.parametrize("text", ["set a timer for 5 minutes", "play the second video", "buy 3 tickets", "open a site"])
def test_other_words_name_no_time(text):
    assert not TIMED.search(text)
