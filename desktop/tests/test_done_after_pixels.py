"""A done written in the same turn as drawing or clicking by pixel is taken
only after the model has seen the picture of what those lines did."""

import asyncio
from types import SimpleNamespace

import pytest

from flick.types import Frame
from test_brain import DISPLAY, make


def live(scripts, **cfg):
    """A brain whose every action visibly changes the screen."""
    brain, provider, backend, decider = make(scripts, verify_done=False, max_turns=9, **cfg)
    brain.cfg.dry_run = False
    post = backend.post

    def posted(*a, **k):
        out = post(*a, **k)
        brain.ring.push(Frame(b"\xff\xd8new%d" % len(backend.posted), 1280, 831, brain.clock.now(), display=DISPLAY))
        return out

    backend.post = posted
    return brain, provider


@pytest.mark.parametrize(
    "lines",
    ["drag 100 100 300 300", "click 100 100\nclick 200 200", 'click 100 100\ntype "Sun"', "double 100 100\npress a\nclick 5 5"],
)
def test_the_result_of_pixel_steps_is_seen_before_done(lines):
    brain, provider = live([f'{lines}\ndone "drew it"\n', 'done "it is all there"\n'])
    result = asyncio.run(brain.run("draw it"))
    assert (result.status, result.summary) == ("done", "it is all there")
    second = provider.calls[1]
    assert "before seeing what your last lines did" in second["messages"][1].content
    assert second["images"], "with the picture"


@pytest.mark.parametrize("lines", ["click 100 100", "press tab", 'press down\npress down\npress return'])
def test_a_plain_step_is_done_at_once(lines):
    brain, provider = live([f'{lines}\ndone "ok"\n'])
    assert asyncio.run(brain.run("do it")).status == "done"
    assert len(provider.calls) == 1


def test_it_is_asked_twice_at_most():
    brain, provider = live([f'drag 1 {i} 300 300\ndone "drawn {i}"\n' for i in range(1, 6)])
    result = asyncio.run(brain.run("draw it"))
    assert (result.status, result.summary) == ("done", "drawn 3")
    assert len(provider.calls) == 3


def test_text_the_field_read_back_needs_no_look():
    brain, provider = live(['click 100 100\ntype "Sun"\ndone "typed it"\n'])
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        if cmd.verb == "type":
            res.field_value = "Sun"
        return res

    brain.executor.execute = execute
    assert asyncio.run(brain.run("write Sun")).summary == "typed it"
    assert len(provider.calls) == 1


def test_a_click_where_the_list_has_no_control_is_looked_at():
    brain, _ = live(['done "x"\n'])
    brain.table = SimpleNamespace(
        elements={
            1: {"role": "AXImage", "x": 0, "y": 0, "w": 900, "h": 700},
            2: {"role": "AXButton", "x": 100, "y": 100, "w": 50, "h": 20},
        }
    )
    brain._turn_actions = ["click 300 300"]
    assert brain._unseen(), "only a picture there: a swatch, a canvas"
    brain._turn_actions = ["click 120 110"]
    assert not brain._unseen(), "a listed button"
    brain.table = None
    brain._turn_actions = ["click 300 300"]
    assert not brain._unseen(), "a client without a list"
