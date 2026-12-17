"""`quit "App"`: quit an app like its Quit menu, never forced.

Live on the Mac, "close Safari" became cmd+q, which a background app never
gets, and it asked even in Full access. Now the model writes quit "Safari":
the Mac client asks the app to quit (NSRunningApplication.terminate, in the
background too). Auto asks first; Full access does not. An app that answers
with a dialog (unsaved changes) stays open: Flick presses Escape once, keeps
the work and tells the user.
"""

import asyncio

from test_brain import _live

from flick.act.executor import ExecResult
from flick.brain.prompt import OPEN_COMMAND_LINE
from flick.commands import MUTATING, Command, Rejected, parse_line
from flick.decide.fake import FakeDecider
from flick.safety.gate import SafetyGate


def test_quit_parses_an_app_name_and_nothing_else():
    cmd = parse_line('quit "Safari"')
    assert isinstance(cmd, Command) and cmd.verb == "quit" and cmd.args["text"] == "Safari"
    assert "quit" in MUTATING
    assert isinstance(parse_line('quit "https://example.com"'), Rejected)
    assert isinstance(parse_line('quit ""'), Rejected)
    assert 'quit "Name"' in OPEN_COMMAND_LINE


def _verdict(confirmations: bool):
    gate = SafetyGate(FakeDecider({"risk": 0}))
    gate.confirmations = confirmations
    cmd = parse_line('quit "Safari"')
    return gate.ordered_verdict(cmd, asyncio.run(gate.assess(cmd)))


def test_auto_asks_before_quitting_and_full_access_does_not():
    asked = _verdict(confirmations=True)
    assert asked.action == "confirm" and "quit Safari" in asked.reason
    assert _verdict(confirmations=False).action == "allow"


class QuitBlocked:
    """Stands in for the Mac client: the app shows a save dialog."""

    def __init__(self, inner):
        self.inner, self.ran = inner, []

    async def execute(self, cmd, frame):
        self.ran.append(cmd.as_written)
        if cmd.verb == "quit":
            return ExecResult(cmd, error="quit_blocked: TextEdit is still open, most likely asking about unsaved changes")
        return await self.inner.execute(cmd, frame)

    def __getattr__(self, name):
        return getattr(self.inner, name)


def test_a_quit_a_dialog_blocks_is_reported_to_the_model_not_retried():
    brain, provider, _, _ = _live(
        ['quit "TextEdit"\n', 'say "TextEdit asked to save, so I left it open"\ndone "left open"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.99}),
        early_done_threshold=None,
    )
    brain.gate.confirmations = False  # Full access: quit runs without asking
    brain.executor = QuitBlocked(brain.executor)
    result = asyncio.run(brain.run("quit TextEdit"))
    ran = brain.executor.ran
    assert ran[0] == 'quit "TextEdit"'
    assert "press escape" not in ran, "the Mac client presses Escape on that app's dialog itself"
    second = provider.calls[1]["messages"][1].content
    assert "did not finish" in second and "pressed Escape once" in second
    assert result.status != "stopped", "a blocked quit is reported, not a refused line that stops the task"


# ------------------------------------------------- through the app's session
def _server_planner(monkeypatch, turns, seen):
    from test_background_recovery import planner

    planner(monkeypatch, turns, seen)


def test_on_the_wire_a_blocked_quit_is_reported_and_the_task_goes_on(monkeypatch):
    """Live: the client's quit_blocked came back as a rejected line and the
    task stopped ("command failed or denied") instead of telling the user."""
    from brain_host import as_brain_host
    from test_background_recovery import refuse
    from test_server import ack, client, send, until

    as_brain_host(monkeypatch, "macos")
    seen = []
    _server_planner(monkeypatch, [['quit "TextEdit"'], ['say "TextEdit asked to save, so I left it open"', 'done "left open"']], seen)

    async def run():
        async with client("background", platform="macos") as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            s.confirmations = False  # Full access
            await send(ws, "input.text.append", text="quit TextEdit")
            first = (await until(ws, "computer.commands"))["cmds"][0]
            assert first["line"] == 'quit "TextEdit"'
            await refuse(ws, first, "quit_blocked: TextEdit is still open, most likely asking about unsaved changes")
            nxt = (await until(ws, "computer.commands"))["cmds"][0]
            assert nxt["line"].startswith("say")
            await ack(ws, nxt)
            last = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, last)
            await until(ws, "task.updated", state="done")
            assert not s.stopped

    asyncio.run(run())
    assert "pressed Escape once" in seen[1][1]


def test_on_the_wire_a_finished_quit_ends_the_task(monkeypatch):
    from brain_host import as_brain_host
    from test_server import ack, client, send, until

    as_brain_host(monkeypatch, "macos")
    seen = []
    _server_planner(monkeypatch, [['quit "Calculator"', 'quit "Chess"'], ['quit "Notes"']], seen)

    async def run():
        async with client("background", platform="macos") as (ws, s):
            s.cfg.provider = "openrouter:test/planner"
            s.confirmations = False  # Full access
            await send(ws, "input.text.append", text="quit Calculator")
            first = (await until(ws, "computer.commands"))["cmds"][0]
            assert first["line"] == 'quit "Calculator"'
            await ack(ws, first)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
    assert len(seen) == 1, "no further turn once Calculator quit"
