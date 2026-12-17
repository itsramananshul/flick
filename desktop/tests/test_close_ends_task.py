"""A requested close or quit ends the task once it ran.

On Windows, a Full access "close" test closed the target and then went on to
"the next current tab": four of the owner's real Notepad tabs closed and
unsaved text was lost. Now, once the line that closes what the user asked
for ran, no other line of the turn runs (a say or done still may) and the
task ends as done, without another turn.
"""

import asyncio

import pytest
from test_brain import _live
from test_quit_command import QuitBlocked

from flick.act.executor import ExecResult
from flick.audio.utterance import is_close_request
from flick.decide.fake import FakeDecider


@pytest.mark.parametrize(
    "text, want",
    [
        ("Close Safari.", True),
        ("quit Calculator", True),
        ("can you close this tab", True),
        ("okay, exit TextEdit", True),
        ("open Safari", False),
        ("scroll down and keep scrolling", False),
        ("what's the closest cafe", False),
    ],
)
def test_close_requests(text, want):
    assert is_close_request(text) is want


class Recorder:
    """Stands in for the Mac client: every line succeeds; records what ran."""

    def __init__(self, inner):
        self.inner, self.ran = inner, []

    async def execute(self, cmd, frame):
        self.ran.append(cmd.as_written)
        if cmd.verb == "quit":
            return ExecResult(cmd, posted_t=0.0)
        return await self.inner.execute(cmd, frame)

    def __getattr__(self, name):
        return getattr(self.inner, name)


def _run(task, *replies):
    brain, provider, _, _ = _live(
        list(replies), decider=FakeDecider({"risk": 0, "step_done": 0.99}), early_done_threshold=None
    )
    brain.gate.confirmations = False  # Full access

    async def approve(cmd, verdict):
        return True  # close shortcuts still ask: the user says yes

    brain.gate.confirm = approve
    brain.executor = Recorder(brain.executor)
    result = asyncio.run(brain.run(task))
    return result, brain.executor.ran, provider


def test_after_the_tab_closes_nothing_else_closes():
    result, ran, provider = _run(
        "close this tab", "press cmd+w\npress cmd+w\nclick 300 200\npress cmd+w\n", 'done "closed the next tab too"\n'
    )
    assert ran == ["press cmd+w"], "never on to the next tab"
    assert result.status == "done"
    assert len(provider.calls) == 1, "no further turn after the close ran"


def test_after_the_app_quits_the_task_ends():
    result, ran, provider = _run("quit Calculator", 'quit "Calculator"\nquit "Chess"\n', 'quit "Notes"\n')
    assert ran == ['quit "Calculator"']
    assert result.status == "done" and len(provider.calls) == 1


def test_a_say_after_the_close_still_runs():
    result, ran, _ = _run("close Safari", 'quit "Safari"\nsay "Closed Safari"\ndone "closed"\n')
    assert ran[0] == 'quit "Safari"' and not any(r.startswith(("quit", "press")) for r in ran[1:])
    assert result.status == "done"


def test_a_task_that_is_not_a_close_request_goes_on_after_a_close_shortcut():
    result, ran, provider = _run("tidy up my tabs", "press cmd+w\n", 'done "tidied"\n')
    assert ran[0] == "press cmd+w"
    assert len(provider.calls) >= 2


def test_a_blocked_quit_is_not_a_finished_close():
    brain, provider, _, _ = _live(
        ['quit "TextEdit"\n', 'say "TextEdit asked to save, so I left it open"\ndone "left open"\n'],
        decider=FakeDecider({"risk": 0, "step_done": 0.99}),
        early_done_threshold=None,
    )
    brain.gate.confirmations = False
    brain.executor = QuitBlocked(brain.executor)
    asyncio.run(brain.run("quit TextEdit"))
    assert len(provider.calls) == 2, "the model gets a turn to tell the user"
