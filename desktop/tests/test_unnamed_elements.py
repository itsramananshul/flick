"""An element the list shows without a name is pressed by its number, also
when the model adds the name it read off the picture."""

import asyncio

import pytest

from flick.brain.loop import given_name
from flick.elements import ElementStore, ElementTable
from test_done_after_pixels import live

BARE = {"role": "AXStaticText", "x": 10, "y": 10, "w": 50, "h": 20}
ELEMENTS = {1: BARE, 2: {**BARE, "role": "AXButton", "title": "Share", "y": 60}}


@pytest.mark.parametrize(
    "line, name",
    [
        ('press #1 "Black & White..."', "Black & White..."),
        ('click #1: "Delete"', "Delete"),
        ('press #1 "Share"', None),  # another element has that name: the number is wrong
        ('press #2 "Format"', None),  # its own name says otherwise
        ("press #1", None),
        ('press #9 "Gone"', None),
    ],
)
def test_only_a_name_nothing_contradicts_is_taken(line, name):
    assert given_name(line, ELEMENTS) == name
    assert given_name(line, {1: {**BARE, "value": "48"}}) is None


def test_the_line_runs_and_the_gate_reads_the_name():
    brain, provider = live(['press #1 "Delete all"\n', 'done "ok"\n'], early_done_threshold=None)
    seen = []

    async def dispatch(cmd, *a, **k):
        seen.append(cmd)

    brain._dispatch = dispatch

    brain.elements = ElementStore()
    brain.elements.put(ElementTable("t1", 1 << 20, 1280, 831, ELEMENTS))
    asyncio.run(brain.run("delete them"))
    assert seen and (seen[0].verb, seen[0].args["el"], seen[0].raw) == ("el_press", 1, 'press #1 "Delete all"')
    assert seen[0].args["element"]["label"] == "Delete all"
    assert "label" not in ELEMENTS[1]
