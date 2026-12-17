"""Typed text is checked against the field, not only the next screenshot.

A live Windows Background run of "Open Notepad and type Hello from Flick"
left "Hello from FlickFlick": keys are posted to the window and the client
acknowledges before Notepad has drawn them, and the capture can hand back an
older frame, so the model saw part of the phrase and typed the rest again.
Now the client reads the field back after `type` (UI Automation on Windows)
and the brain tells the model what it holds.

No TCP, model or OS input: real WebSocket frames against a fake planner.
"""

import asyncio

from brain_host import as_brain_host
from test_background_recovery import planner
from test_server import client, frame, send, until

from flick.brain.loop import typed_read_back
from flick.server.dispatch import MAX_FIELD_VALUE


def test_read_back_says_the_text_is_there_and_not_to_type_it_again():
    said = typed_read_back("Hello from Flick", "notes\r\nHello from Flick")
    assert "'notes\\nHello from Flick'" in said and "untrusted app text" in said
    assert "do not type it again" in said
    # A line break typed as \n matches the field's \r.
    assert "do not type it again" in typed_read_back("a\nb", "a\rb")


def test_read_back_without_the_text_asks_for_a_look_before_typing_more():
    said = typed_read_back("Hello from Flick", "Hello from Fli")
    assert "does not show the typed text" in said and "type only what is missing" in said
    assert "do not type it again" not in said


async def ack_with(ws, c, observed):
    # Posted at 0.25 on the client clock: the next frame (ts 0.5) shows it.
    await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=0.25, ok=True, observed=observed)])


def run_type(monkeypatch, observed):
    as_brain_host(monkeypatch, "windows")
    seen = []
    planner(monkeypatch, [['type "Hello"'], ['done "typed"']], seen)

    async def run():
        async with client("background", platform="windows") as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            await send(ws, "input.text.append", text="Open Notepad and type Hello from Flick")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'type "Hello"'
            await ack_with(ws, c, observed)
            await ws.send(frame(18, "red"))  # the screen after typing
            await send(ws, "media.frame.meta", seq=18, display=7)
            last = (await until(ws, "computer.commands"))["cmds"][0]
            assert last["line"] == 'done "typed"'
            await ack_with(ws, last, {"via": "noop"})
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    return seen[1][1]


def test_the_planner_hears_the_field_holds_the_typed_text(monkeypatch):
    feedback = run_type(monkeypatch, {"via": "pid-events", "field_value": "Hello"})
    assert "type 'Hello': read back, the end of the field is 'Hello'" in feedback
    assert "do not type it again" in feedback


def test_no_read_back_or_an_oversized_one_adds_nothing(monkeypatch):
    assert "read back" not in run_type(monkeypatch, {"via": "pid-events"})
    big = {"via": "pid-events", "field_value": "x" * (MAX_FIELD_VALUE + 1)}
    assert "read back" not in run_type(monkeypatch, big)
