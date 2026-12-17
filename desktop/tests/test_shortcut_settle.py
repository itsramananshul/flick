"""Keys after a shortcut wait for what the shortcut opened (Spotlight after Cmd+Space)."""

import asyncio
import time
from types import SimpleNamespace

from flick.brain.loop import SHORTCUT_SETTLE_S, Brain, is_shortcut
from flick.commands import parse_line


def line(text):
    return parse_line(text)


def test_only_real_shortcuts_count():
    assert is_shortcut(line("press cmd+space"))
    assert is_shortcut(line("press ctrl+c"))
    assert not is_shortcut(line("press return"))
    assert not is_shortcut(line("press shift+="))
    assert not is_shortcut(line("type \"Calculator\""))


class Clock:
    def __init__(self):
        self.t0 = time.monotonic()

    def now(self):
        return time.monotonic() - self.t0


def brain_after_shortcut(ring, clock, dry_run=False):
    return SimpleNamespace(
        _shortcut_sent=(ring.changes, clock.now()),
        cfg=SimpleNamespace(dry_run=dry_run),
        clock=clock,
        ring=ring,
        _stopping=lambda: False,
    )


def settle(brain, text):
    started = time.monotonic()
    asyncio.run(Brain._settle_after_shortcut(brain, line(text)))
    return time.monotonic() - started


def test_typing_waits_until_the_screen_changes():
    ring, clock = SimpleNamespace(changes=4), Clock()
    brain = brain_after_shortcut(ring, clock)

    async def spotlight_opens():
        await asyncio.sleep(0.15)
        ring.changes += 1

    async def both():
        started = time.monotonic()
        await asyncio.gather(Brain._settle_after_shortcut(brain, line('type "Calculator"')), spotlight_opens())
        return time.monotonic() - started

    waited = asyncio.run(both())
    assert 0.15 <= waited < SHORTCUT_SETTLE_S
    assert brain._shortcut_sent is None


def test_nothing_changing_waits_at_most_the_limit_and_only_once():
    ring, clock = SimpleNamespace(changes=4), Clock()
    brain = brain_after_shortcut(ring, clock)
    assert SHORTCUT_SETTLE_S - 0.05 <= settle(brain, "press return") < SHORTCUT_SETTLE_S + 0.2
    assert settle(brain, 'type "x"') < 0.05


def test_clicks_and_dry_runs_do_not_wait():
    ring, clock = SimpleNamespace(changes=4), Clock()
    brain = brain_after_shortcut(ring, clock)
    assert settle(brain, "click 10 10") < 0.05 and brain._shortcut_sent is not None
    assert settle(brain_after_shortcut(ring, clock, dry_run=True), 'type "x"') < 0.05


def brain_after_typing(ring, clock, dry_run=False):
    return SimpleNamespace(
        _typed_t=clock.now(),
        cfg=SimpleNamespace(dry_run=dry_run),
        clock=clock,
        ring=ring,
        _stopping=lambda: False,
    )


def test_return_after_typing_waits_for_the_results_to_stop_changing():
    from flick.brain.loop import TYPED_QUIET_S

    ring, clock = SimpleNamespace(changes=1), Clock()
    brain = brain_after_typing(ring, clock)

    async def results_arrive():
        for _ in range(3):  # the text, then two rounds of results
            await asyncio.sleep(0.2)
            ring.changes += 1

    async def both():
        started = time.monotonic()
        await asyncio.gather(Brain._settle_before_return(brain, line("press return")), results_arrive())
        return time.monotonic() - started

    waited = asyncio.run(both())
    assert 0.6 + TYPED_QUIET_S - 0.05 <= waited < 1.6
    assert brain._typed_t is None


def test_only_return_waits_and_never_past_the_limit():
    from flick.brain.loop import TYPED_SETTLE_MAX_S

    ring, clock = SimpleNamespace(changes=1), Clock()
    brain = brain_after_typing(ring, clock)
    assert settle_return(brain, "press tab") < 0.05 and brain._typed_t is not None

    async def keeps_changing():
        while True:
            await asyncio.sleep(0.1)
            ring.changes += 1

    async def run():
        started = time.monotonic()
        spinner = asyncio.ensure_future(keeps_changing())
        await Brain._settle_before_return(brain, line("press return"))
        spinner.cancel()
        return time.monotonic() - started

    assert TYPED_SETTLE_MAX_S - 0.1 <= asyncio.run(run()) < TYPED_SETTLE_MAX_S + 0.2


def settle_return(brain, text):
    started = time.monotonic()
    asyncio.run(Brain._settle_before_return(brain, line(text)))
    return time.monotonic() - started


def brain_after_click(ring, clock, dry_run=False):
    return SimpleNamespace(cfg=SimpleNamespace(dry_run=dry_run), clock=clock, ring=ring, _stopping=lambda: False)


def settle_page(brain, text, *tasks):
    async def timed():
        started = time.monotonic()
        await Brain._settle_page(brain, line(text))
        return time.monotonic() - started

    async def both():
        waited, *_ = await asyncio.gather(timed(), *tasks)
        return waited

    return asyncio.run(both())


def test_after_return_a_click_or_a_scroll_the_next_look_waits_for_the_screen_to_stop():
    from flick.brain.loop import PAGE_QUIET_S

    ring, clock = SimpleNamespace(changes=1), Clock()

    async def page_loads():
        for _ in range(3):  # suggestions close, the page paints, its images land
            await asyncio.sleep(0.15)
            ring.changes += 1

    for text in ("press return", "click 10 10", "double 10 10", "scroll 10 10 0 100"):
        waited = settle_page(brain_after_click(ring, clock), text, page_loads())
        assert 0.45 + PAGE_QUIET_S - 0.05 <= waited < 1.1, text
    # Already still: one quiet period.
    assert PAGE_QUIET_S - 0.05 <= settle_page(brain_after_click(ring, clock), "press return") < PAGE_QUIET_S + 0.2


def test_the_page_wait_is_bounded_and_only_after_what_keeps_moving():
    from flick.brain.loop import PAGE_SETTLE_MAX_S

    ring, clock = SimpleNamespace(changes=1), Clock()

    async def video_plays():
        for _ in range(30):
            await asyncio.sleep(0.05)
            ring.changes += 1

    waited = settle_page(brain_after_click(ring, clock), "click 10 10", video_plays())
    assert PAGE_SETTLE_MAX_S - 0.05 <= waited < 1.6
    for text in ('type "x"', "press tab", "move 10 10"):
        assert settle_page(brain_after_click(ring, clock), text) < 0.05, text
    assert settle_page(brain_after_click(ring, clock, dry_run=True), "press return") < 0.05


def test_after_opening_a_web_address_the_next_look_waits_for_the_page():
    # Live: `open "https://www.youtube.com/results?..."`, then the next look
    # saw the page half drawn and spent a model turn on `wait 1500`.
    from flick.brain.loop import OPEN_QUIET_S, OPEN_SETTLE_MAX_S

    ring, clock = SimpleNamespace(changes=1), Clock()

    async def page_loads():
        for _ in range(8):  # longer than a click's 1 s cap: a whole page arriving
            await asyncio.sleep(0.18)
            ring.changes += 1

    waited = settle_page(brain_after_click(ring, clock), 'open "https://example.com/results?q=x"', page_loads())
    assert 1.44 + OPEN_QUIET_S - 0.05 <= waited < OPEN_SETTLE_MAX_S + 0.2
    # An app or a folder opens no page: no wait.
    assert settle_page(brain_after_click(ring, clock), 'open "Safari"') < 0.05
