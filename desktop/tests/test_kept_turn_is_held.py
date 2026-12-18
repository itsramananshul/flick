"""Early planning holds every line back until the words are final, also when
the planner keeps one turn open for the whole task."""

import asyncio

import pytest

from flick.providers.held import HeldProvider
from flick.providers.router import RoutedProvider
from test_brain import make


class Kept:
    """What open_task returns: streams past any hold when used directly."""

    name = "kept"
    closed = False

    def __init__(self, lines):
        self.lines = lines

    async def stream(self, messages, *, images=(), tools=(), max_tokens=800):
        yield self.lines

    def close(self):
        self.closed = True


class Planner(Kept):
    name = "planner"

    def open_task(self):
        self.kept = Kept(self.lines)
        return self.kept


@pytest.mark.parametrize("routed", [False, True])
def test_nothing_runs_before_the_words_are_final(routed):
    async def go():
        planner = Planner('press a\ndone "ok"\n')
        held = HeldProvider(RoutedProvider(Kept("press b\n"), planner) if routed else planner)
        brain, _, backend, _ = make("", verify_done=False)
        brain.provider = held
        brain.cfg.dry_run = False
        run = asyncio.create_task(brain.run("press a"))
        await asyncio.sleep(0.3)
        assert held.asked, "planned early"
        assert not backend.posted and not brain.confirmed, "and nothing ran"
        held.commit.set()
        result = await asyncio.wait_for(run, 10)
        assert result.status == "done" and backend.posted
        assert planner.kept.closed and brain.provider is held

    asyncio.run(go())


def test_a_planner_without_one_stays_as_it_is():
    held = HeldProvider(Kept("x"))
    assert held.open_task() is None
