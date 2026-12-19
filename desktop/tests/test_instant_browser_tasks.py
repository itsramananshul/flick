"""Browser tasks said in a few words run with no model call: sideways
scrolling and swipes, the system volume, and "keep scrolling", which goes on
a page at a time until the page ends or the user says something else.

Live on the Mac, "keep scrolling" scrolled once (a repeat of the last scroll)
or, with no scroll just before, went to the model, which took a 3 to 5 s turn
per page. "Swipe left" and "lower the volume" went to the model too.
"""

import asyncio

import pytest

from flick import instant
from flick.commands import Command, parse_line
from flick.server import session as session_mod
from test_hands_free_listening import errors, make_session, settle, utterance
from test_instant import NoNetwork, ack, client, send, until


@pytest.mark.parametrize(
    "text, extra",
    [
        ("scroll right", dict(dx=360, dy=0)),
        ("scroll left 2", dict(dx=-240)),
        ("scroll to the right a bit", dict(dx=120)),
        ("Scroll left a lot.", dict(dx=-960)),
        # A swipe moves the content with the finger, as on a phone.
        ("swipe left", dict(hpages=0.5)),
        ("Swipe right.", dict(hpages=-0.5)),
        ("slide to the left", dict(hpages=0.5)),
        ("slide right 3 times", dict(dx=-360)),
    ],
)
def test_sideways_scrolls_and_swipes(text, extra):
    m = instant.match(text, platform="macos")
    assert m is not None and m.kind == "scroll"
    for k, v in extra.items():
        assert getattr(m, k) == v


def test_a_swipe_plans_half_the_frame_width():
    assert instant.plan(instant.match("swipe left"), 1280, 800) == ["scroll 640 400 640 0"]
    assert instant.plan(instant.match("swipe right"), 1280, 800) == ["scroll 640 400 -640 0"]


@pytest.mark.parametrize(
    "text, key, count",
    [
        ("lower the volume", "volumedown", 2),
        ("Turn the volume down.", "volumedown", 2),
        ("turn down the sound", "volumedown", 2),
        ("volume down a little", "volumedown", 1),
        ("make it quieter", "volumedown", 2),
        ("raise the volume", "volumeup", 2),
        ("turn the volume up a lot", "volumeup", 4),
        ("louder", "volumeup", 2),
        ("please increase the volume", "volumeup", 2),
    ],
)
def test_volume_phrases_press_the_volume_keys(text, key, count):
    m = instant.match(text, platform="macos")
    assert m == instant.Intent("press", keys=(key,), count=count)
    lines = instant.plan(m, 1280, 800)
    assert lines == [f"press {key}"] * count
    assert all(isinstance(parse_line(line, width=1280, height=800), Command) for line in lines)


def test_volume_phrases_press_the_volume_keys_on_windows_too():
    # The Windows client has VK_VOLUME_DOWN and VK_VOLUME_UP (keys.rs).
    intent = instant.match("lower the volume", platform="windows")
    assert intent is not None and intent.keys == ("volumedown",) and intent.count == 2
    assert instant.match("turn the volume up", platform="windows").keys == ("volumeup",)


@pytest.mark.parametrize(
    "text",
    [
        "turn the volume down in Spotify",
        "lower the volume of the video",
        "mute",
        "turn it down",
        "swipe left on the photo",
    ],
)
def test_longer_volume_and_swipe_requests_go_to_the_model(text):
    assert instant.match(text, platform="macos") is None


@pytest.mark.parametrize(
    "text, pages",
    [
        ("keep scrolling", 1.0),
        ("Keep scrolling.", 1.0),
        ("keep scrolling up", -1.0),
        ("scroll down and keep scrolling", 1.0),
        ("scroll up and keep scrolling", -1.0),
        ("scroll down continuously", 1.0),
        ("scroll down until the end", 1.0),
        ("scroll down all the way to the bottom of the page", None),  # "to": the model
        ("scroll down till the bottom", 1.0),
    ],
)
def test_keep_scrolling_is_a_scroll_that_goes_on(text, pages):
    m = instant.match(text, platform="macos")
    if pages is None:
        assert m is None
    else:
        assert m == instant.Intent("scroll_on", pages=pages)


def test_keep_scrolling_follows_the_direction_of_the_scroll_just_before():
    up = (10.0, 0, -360)
    assert instant.match("keep scrolling", last_scroll=up, now=12.0).pages == -1.0
    assert instant.match("keep scrolling", last_scroll=up, now=40.0).pages == 1.0  # long ago: down
    assert instant.match("keep scrolling down", last_scroll=up, now=12.0).pages == 1.0


def _scrolled(changes):
    """wait_change_after stand-in: a frame for each True, None for each False."""
    seen = iter(changes)

    async def wait_change_after(self_or_t, *args, **kw):
        await asyncio.sleep(0)
        return object() if next(seen, False) else None

    return wait_change_after


def test_keep_scrolling_stops_where_the_page_stops_moving(monkeypatch):
    NoNetwork(monkeypatch)
    monkeypatch.setattr(session_mod, "SCROLL_ON_PAUSE_S", 0.01)

    async def run():
        async with client("drive") as (ws, s):
            # Two pages move the screen, then two steps change nothing: the end.
            monkeypatch.setattr(s.ring, "wait_change_after", _scrolled([True, True, False, False]))
            await send(ws, "input.text.append", text="keep scrolling")
            lines = []
            for _ in range(4):
                c = (await until(ws, "computer.commands"))["cmds"][0]
                lines.append(c["line"])
                assert c["mode"] == "drive"
                await ack(ws, c)
            done = await until(ws, "task.updated", state="done")
            assert done["title"] == "keep scrolling"
            await asyncio.wait_for(s.job, 1)
            assert lines == ["scroll 64 48 0 120"] * 4  # a page (at least a notch), from the frame centre
            assert s.scroll_job is not None and s.scroll_job.done()
            assert not s.scrolling_on()

    asyncio.run(run())


def test_keep_scrolling_stops_on_a_refused_step(monkeypatch):
    NoNetwork(monkeypatch)
    monkeypatch.setattr(session_mod, "SCROLL_ON_PAUSE_S", 0.01)

    async def run():
        async with client("drive") as (ws, s):
            monkeypatch.setattr(s.ring, "wait_change_after", _scrolled([True] * 50))
            await send(ws, "input.text.append", text="scroll down continuously")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await ack(ws, c, ok=False, error="no_target_app")
            await until(ws, "error", code="instant")
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


def test_anything_said_while_it_scrolls_replaces_the_scrolling(monkeypatch):
    """Not only a verb-led command: "that one" or "wait" ends the scrolling
    too, because nothing else would (an instant command never takes a
    follow-up, and the next sentence would wait up to 20 s for the turn)."""

    async def run():
        session, events = make_session(monkeypatch, ["the video about cats"])
        started = []

        async def start(text, **kw):
            assert not session.turn_busy(), "the scrolling is stopped first"
            started.append(text)

        session.start = start
        task = session.tasks.add("keep scrolling", activate=True)
        session.current = task.id
        session.job = session.scroll_job = asyncio.create_task(asyncio.sleep(30))
        old = session.job
        try:
            assert session.scrolling_on()
            await utterance(session)
            await settle(session)
            assert old.cancelled()
            assert started == ["the video about cats"]
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_the_planner_may_batch_key_presses_in_a_game():
    """Only independent repeated keys are exempt from the short turn limit."""
    from flick.brain.prompt import _PROMPTS

    for platform, prompt in _PROMPTS.items():
        assert "choose the batch size by confidence" in prompt, platform
        assert "up to 12 presses in one turn" in prompt, platform
        assert "(at most 6)" in prompt, platform  # everything else still stops early


@pytest.mark.parametrize("platform", ["macos", "windows"])
def test_lower_the_volume_runs_two_presses_through_the_gate_without_asking(monkeypatch, platform):
    NoNetwork(monkeypatch)
    # The session names no platform, so the host's counts: pin each in turn.
    monkeypatch.setattr(instant, "resolve_platform", lambda p: p or platform)

    async def run():
        async with client("drive") as (ws, s):  # Auto: confirmations on
            await send(ws, "input.text.append", text="lower the volume")
            for _ in range(2):
                assert (await until(ws, "computer.safety.finished"))["outcome"] == "allow"
                c = (await until(ws, "computer.commands"))["cmds"][0]
                assert c["line"] == "press volumedown"
                await ack(ws, c)
            await until(ws, "task.updated", title="lower the volume", state="done")
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())


@pytest.mark.parametrize("text", ["Let's open Safari.", "lets open safari", "Let’s open Safari", "let us open Safari"])
def test_lets_open_an_app_is_instant(text):
    # Live: "Let's open Safari." waited for a model turn (about 9 s) for one `open` line.
    intent = instant.match(text, platform="macos")
    assert intent is not None and intent.kind == "open" and intent.text.lower() == "safari"


def test_go_ahead_and_is_only_a_prefix():
    assert instant.match("go ahead and scroll down", platform="macos").kind == "scroll"
    assert instant.match("Let it be", platform="macos") is None


@pytest.mark.parametrize(
    "text, link",
    [
        ("go to en.wikipedia.org/wiki/Mount_Everest", "https://en.wikipedia.org/wiki/Mount_Everest"),
        ("Go to youtube.com", "https://youtube.com"),
        ("visit https://example.org/a?b=1", "https://example.org/a?b=1"),
        ("navigate to github.com", "https://github.com"),
        ("let's head over to wikipedia.org", "https://wikipedia.org"),
    ],
)
def test_go_to_a_web_address_opens_it_at_once(text, link):
    # Live: "go to en.wikipedia.org/wiki/Mount_Everest" waited 3.5 s for a
    # model turn that wrote the same `open` line.
    intent = instant.match(text, platform="macos")
    assert intent is not None and intent.kind == "open" and intent.text == link


@pytest.mark.parametrize(
    "text", ["go to Settings", "go to the inbox", "visit Notes", "go to back", "go to mailto:a@b.co"]
)
def test_go_to_anything_but_a_web_address_is_for_the_model(text):
    intent = instant.match(text, platform="macos")
    assert intent is None or intent.kind != "open"


def test_the_planner_sees_how_many_key_presses_ran_past_its_last_batch():
    """Live: asked for 30 moves of 2048, the planner saw only the last 12
    confirmed commands, lost count, played to game over and began a new game
    (99 s for a task done after about 20 s). The context now counts them."""
    from flick.brain.prompt import build_context
    from flick.types import Frame

    frame = Frame(b"\xff\xd8jpeg", 1280, 800, 0.0)
    keys = ["up", "down", "left", "right"]
    confirmed = ["press #21 (ok)"] + [f"press {keys[i % 4]} (ok)" for i in range(31)]
    confirmed += ["press up (error: off_target_window)", 'note "17 presses" (ok)']
    ctx = build_context(
        task="play 2048: 30 moves", frame=frame, turn=4, max_turns=40, held="none", confirmed=confirmed, feedback=[]
    )
    assert "Key presses that ran in this task: 31 (down 8, left 8, up 8, right 7)" in ctx
    # A short task shows its commands in full and needs no count.
    short = build_context(
        task="t", frame=frame, turn=2, max_turns=40, held="none", confirmed=["press up (ok)"] * 5, feedback=[]
    )
    assert "Key presses that ran" not in short
    from flick.brain.prompt import _PROMPTS

    assert all('count them with "Key presses that ran"' in p for p in _PROMPTS.values())


# The test display: origin (100, 50), 64 x 48 pt, sent as 128 x 96 px frames.
WINDOW = [100, 50, 32, 24]  # the front window: the display's top-left quarter, centre (116, 62) = px (32, 24)


def test_a_scroll_lands_at_the_pointer_only_inside_the_front_window(monkeypatch):
    """Review: "keep scrolling" scrolled wherever the pointer had been left,
    over the Dock, the menu bar or another window. Outside the front
    window's content it now lands at that window's centre."""
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "client.state", held=[], pointer=dict(x=150, y=80), front_window=WINDOW)
            for pointer, line in [(dict(x=150, y=80), "scroll 32 24 0 360"), (dict(x=110, y=55), "scroll 20 10 0 360")]:
                await send(ws, "input.text.append", text="scroll down", pointer=pointer)
                c = (await until(ws, "computer.commands"))["cmds"][0]
                assert c["line"] == line
                await ack(ws, c)
                await asyncio.wait_for(s.job, 1)
            # A click stays at the pointer, window or not.
            await send(ws, "input.text.append", text="click", pointer=dict(x=150, y=80))
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "click 100 60"
            await ack(ws, c)
            await asyncio.wait_for(s.job, 1)
            # Unknown window (a client that does not report it): the pointer, as before.
            await send(ws, "client.state", held=[], pointer=dict(x=150, y=80))
            await send(ws, "input.text.append", text="scroll down", pointer=dict(x=150, y=80))
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "scroll 100 60 0 360"
            await ack(ws, c)

    asyncio.run(run())


def test_keep_scrolling_where_nothing_scrolls_says_so(monkeypatch):
    NoNetwork(monkeypatch)
    monkeypatch.setattr(session_mod, "SCROLL_ON_PAUSE_S", 0.01)

    async def run():
        async with client("drive") as (ws, s):
            monkeypatch.setattr(s.ring, "wait_change_after", _scrolled([False, False]))
            await send(ws, "input.text.append", text="keep scrolling")
            for _ in range(2):
                await ack(ws, (await until(ws, "computer.commands"))["cmds"][0])
            err = await until(ws, "error", code="instant")
            assert err["message"].startswith("Nothing scrolled here")
            await asyncio.wait_for(s.job, 1)
            assert s.stopped, "not reported as done"

    asyncio.run(run())


def test_keep_scrolling_goes_on_past_a_minute(monkeypatch):
    """The owner's rule is "until stopped": no 60 s cap, only the task's own limit."""
    NoNetwork(monkeypatch)
    monkeypatch.setattr(session_mod, "SCROLL_ON_PAUSE_S", 0.01)
    assert not hasattr(session_mod, "SCROLL_ON_MAX_S")

    async def run():
        async with client("drive") as (ws, s):
            t = [0.0]
            real = s.clock.now

            def now():
                t[0] += 7.0  # every reading a few seconds later: 40 steps are minutes
                return real() + t[0]

            monkeypatch.setattr(s.clock, "now", now)
            monkeypatch.setattr(s.ring, "wait_change_after", _scrolled([True] * 40 + [False, False]))
            await send(ws, "input.text.append", text="keep scrolling")
            for _ in range(42):
                await ack(ws, (await until(ws, "computer.commands"))["cmds"][0])
            await until(ws, "task.updated", title="keep scrolling", state="done")
            await asyncio.wait_for(s.job, 2)

    asyncio.run(asyncio.wait_for(run(), 20))
