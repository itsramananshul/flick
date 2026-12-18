"""A `wait` longer than the grammar takes is capped, not refused; a time the
user named is waited out in full."""

import asyncio

import pytest

from flick.brain.loop import named_times, wait_ms
from test_done_after_pixels import live


def waited(task, line):
    brain, provider = live([f"press tab\n{line}\n", 'done "ok"\n'], early_done_threshold=None)
    spans = []

    async def wait(asked):
        spans.append(asked)

    brain._wait_for_screen = wait
    asyncio.run(brain.run(task))
    return spans, provider.calls[1]["messages"][1].content


@pytest.mark.parametrize("line, seconds", [("wait 15000", 15), ("wait 20000", 20), ("wait 500", 0.5), ("wait 3 s", 3)])
def test_a_long_wait_is_never_refused(line, seconds):
    spans, context = waited("open the page", line)
    assert spans == [seconds]
    assert "rejected" not in context


@pytest.mark.parametrize(
    "task, asked, seconds",
    [
        ("open YouTube and play a video", 20.0, 3.0),  # the page never settles: the cap
        ("wait 20 seconds, then press play", 20.0, 20.0),
        ("wait two minutes and look again", 120.0, 120.0),
        ("wait 20 seconds, then press play", 10.0, 10.0),  # written in two parts
        ("wait 20 seconds, then press play", 15.0, 3.0),  # this one is for the page
        ("wait a few seconds", 4.0, 4.0),
        ("set a timer for 30 seconds", 15.0, 3.0),
    ],
)
def test_how_long_a_wait_runs(task, asked, seconds):
    brain, _ = live(['done "x"\n'])
    brain.task = task
    start, now = brain.clock.now(), [0.0]
    brain.clock = type("Clock", (), {"now": lambda self: start + now[0]})()

    async def run():
        real = asyncio.sleep

        async def sleep(s):
            now[0] += max(s, 0.001)
            await real(0)

        asyncio.sleep = sleep
        try:
            await brain._wait_for_screen(asked)
        finally:
            asyncio.sleep = real

    asyncio.run(run())
    assert now[0] == pytest.approx(seconds, abs=0.05)


def test_times_and_lines_are_read():
    assert named_times("wait half a minute, then every 5 seconds") == [30.0, 5.0]
    assert named_times("wait a couple of seconds") == [None]
    assert named_times("open the 3 second clip") == named_times("set a timer for 5 minutes") == []
    assert named_times("pause for 5 minutes") == [300.0]
    assert [wait_ms(x) for x in ("wait 20000", "wait 2.5 s", "wait", "press 1")] == [20000, 2500, None, None]
