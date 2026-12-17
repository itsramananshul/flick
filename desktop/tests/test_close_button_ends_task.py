"""A Close or Close Tab button ends a close task, as a close shortcut does.

A Windows Full access run of "Close the current Notepad tab without saving"
pressed the tab's Close button, then kept closing "the current tab": four of
the owner's tabs closed and their unsaved text was lost. Full access never
asks, so the task must end once the close the user asked for ran, whether by
shortcut, by `press #N` on the button or by a click on it.

No TCP, model or OS input: real WebSocket frames against a fake planner.
"""

import asyncio
import json

import pytest

from brain_host import as_brain_host
from test_gate_bypasses import FIELD, LOW
from test_gate_close_buttons import WIN_CLOSE, WIN_CLOSE_TAB
from test_elements import client, payload
from test_server import send

from flick.providers.fake import FakeProvider


async def full_access(monkeypatch, elements, script, task):
    """Run `task` in Full access (confirmations off) on Windows; return the
    lines the client ran, the questions asked, and the planner's turns."""
    monkeypatch.setenv("FLICK_FAKE_ANSWERS", json.dumps({"risk": LOW, "step_done": 1.0}))
    planner = FakeProvider(script=script)
    monkeypatch.setattr("flick.server.session.get_provider", lambda *_: planner)
    as_brain_host(monkeypatch, "windows")
    ran, asked = [], []
    async with client(decider="fake", mode="background", platform="windows") as (ws, s):
        s.confirmations = False  # Full access (the owner's app turns it off at session.create)
        await send(ws, "ax.elements", **payload(*elements))
        await asyncio.sleep(0.05)
        await send(ws, "input.text.append", text=task)
        async with asyncio.timeout(5):
            while True:
                event = json.loads(await ws.recv())
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        ran.append(c["line"])
                        await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                elif kind == "confirm.request":
                    asked.append(data["summary"])
                    await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                elif kind == "task.updated" and data.get("state") in ("done", "failed", "stopped", "cancelled"):
                    return ran, asked, planner


@pytest.mark.parametrize(
    "closer, lines",
    [
        (WIN_CLOSE_TAB, ["press #3", "press #3"]),
        (WIN_CLOSE_TAB, ["click 50 19", "click 50 19"]),
        (WIN_CLOSE, ["press #2", "press #2"]),
    ],
)
def test_full_access_presses_the_close_button_once_and_the_task_ends(monkeypatch, closer, lines):
    script = ["\n".join(lines) + '\ndone "closed the next one too"\n', 'press #3\ndone "and another"\n']
    ran, asked, planner = asyncio.run(
        full_access(monkeypatch, [FIELD, closer], script, "Close the current Notepad tab without saving")
    )
    assert asked == [], "Full access never asks"
    assert [r for r in ran if not r.startswith("done")] == [lines[0]], "never on to the next tab"
    assert len(planner.calls) == 1, "no further turn after the close ran"


def test_a_click_that_closes_nothing_does_not_end_the_task(monkeypatch):
    # The field, not the button: a click there is not a close.
    script = ["click 10 3\n", 'done "clicked"\n']
    ran, asked, planner = asyncio.run(
        full_access(monkeypatch, [FIELD, WIN_CLOSE_TAB], script, "Close the current Notepad tab without saving")
    )
    assert asked == [] and ran[0] == "click 10 3"
    assert len(planner.calls) == 2
