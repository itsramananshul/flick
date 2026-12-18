"""`media play` / `media pause`: the client looks at what is playing first (capability `media`)."""

import asyncio
from io import BytesIO
from types import SimpleNamespace

import pytest
from PIL import Image
from test_instant import NoNetwork, ack, as_brain_host, client, send, until

from flick import instant
from flick.brain.prompt import system_prompt
from flick.commands import Command, GUIDE_VERBS, parse_line
from flick.config import Config
from flick.server.dispatch import recoverable
from flick.server.session import MOVES_A_LITTLE, PLAYS, Session, changed_share, play_step
from flick.types import Frame


def parse(text):
    return parse_line(text, width=1000, height=800)


def session(*caps, front="Slidework"):
    s = Session(Config())
    s.capabilities = set(caps)
    s.state["frontmost_app"] = front
    return s


def line(s, text):
    intent = s.media_intent(instant.match(text, last_scroll=None, now=0.0, platform="macos"))
    return instant.plan(intent, 1000, 800)


def test_the_line():
    assert parse("media pause").args == {"play": False, "any": False}
    assert parse("media play any").args == {"play": True, "any": True}
    assert not isinstance(parse("media pause any"), Command)
    assert parse("media is on") is None
    assert "media" not in GUIDE_VERBS


@pytest.mark.parametrize("text, wanted", [("pause", "media pause"), ("Pause the video.", "media pause"), ("play", "media play any"),
                                          ("resume", "media play any"), ("unpause", "media play any"), ("play/pause", "press playpause")])
def test_pause_and_play_look_first(text, wanted):
    assert line(session("media"), text) == [wanted]


def test_an_older_client_still_gets_the_key():
    assert line(session(), "pause") == ["press playpause"]


def test_play_in_the_app_just_worked_in_starts_nothing_else():
    s = session("media")
    s._history = [(s.clock.now(), s.mode, "add this video", "Added.", True, "in Slidework; last steps: menu")]
    assert line(s, "play") == ["media play"]
    assert line(s, "resume the music") == ["media play any"]
    s.state["frontmost_app"] = "Notes"
    assert line(s, "play") == ["media play any"]


def test_without_a_player_the_model_looks():
    for error in ("no_player", "media_failed"):
        assert recoverable(error, "drive")
    assert "media play" in system_prompt(app_client=True, elements=True, media=True)
    assert "media play" not in system_prompt(app_client=True, elements=True)


def test_stop_pauses_only_when_flick_has_nothing_to_stop(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive", decider="fake") as (ws, s):
            s.capabilities = {*s.capabilities, "media"}
            await s.stop_said("stop", sound=False)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "media pause"
            # While Flick itself is at work, the same word ends that and nothing else.
            assert not s.may_pause("stop")
            await ack(ws, c, ok=False, error="no_player")
            # Nothing was playing: no error and no model.
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 3)
            assert not s.stopped and s.may_pause("stop")

    asyncio.run(asyncio.wait_for(run(), 10))


def test_a_video_that_says_stop_does_not_stop_itself():
    s = session("media")
    s.mode = "drive"
    assert not s.may_pause("stop", sound=True)
    assert s.may_pause("Flick, stop", sound=True)
    assert s.may_pause("stop", sound=False)  # typed, push to talk, or a silent video
    s.playing_for_user = True
    assert s.may_pause("stop", sound=True)
    s.capabilities = set()
    assert not s.may_pause("stop")


def test_a_request_to_play():
    for text in ("play it", "Play the second video", "and now play", "resume"):
        assert PLAYS.match(text)
    for text in ("open the player", "display the notes", "what is playing"):
        assert not PLAYS.match(text)


def test_a_silent_player_without_a_named_control_is_stopped_by_what_started_it(monkeypatch):
    """Live in a drawn editor: nothing says Pause and there is no sound, but the picture moves."""
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)

    async def run(moving, step, wanted):
        async with client("drive", decider="fake") as (ws, s):
            s.capabilities = {*s.capabilities, "media"}
            s.playing_for_user, s.play_step, s.confirmations = True, step, False
            s.state["frontmost_app"] = "Reelbench"
            s._to_model_after = lambda job, text, user, listed=True: handed.append(text)
            handed, left = [], list(moving)

            async def moves():
                return left.pop(0)

            s.screen_moves = moves
            await s.stop_said("stop", sound=False)
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "media pause"
            await ack(ws, c, ok=False, error="no_player")
            if step and step[0] == "Reelbench" and moving[0]:
                c = (await until(ws, "computer.commands"))["cmds"][0]
                assert c["line"] == "press space"
                await ack(ws, c)
            await asyncio.wait_for(s.job, 5)
            assert bool(handed) == wanted

    for moving, step, wanted in [
        ([True, False], ("Reelbench", "press space"), False),  # it moved, and stands still now
        ([True, True], ("Reelbench", "press space"), True),  # the key did not stop it: the model
        ([False], ("Reelbench", "press space"), False),  # nothing moved: the key would have started it
        ([True], ("Notes", "press space"), True),  # started in another app: the model looks
        ([True], None, True),
    ]:
        asyncio.run(asyncio.wait_for(run(moving, step, wanted), 10))


def test_the_step_that_started_it():
    class Ran:
        _ran = [("Cut", parse("click 5 5")), ("Cut", parse("press space")), ("Cut", parse("wait 500"))]

    assert play_step(Ran) == ("Cut", "press space")
    Ran._ran = [("Cut", parse("press space")), ("Cut", parse('type "x"'))]
    assert play_step(Ran) is None


def test_how_much_of_the_screen_moves():
    def frame(box):
        img = Image.new("RGB", (640, 400), "gray")
        if box:
            img.paste("white", box)
        buf = BytesIO()
        img.save(buf, "JPEG")
        return Frame(buf.getvalue(), 640, 400, 0.0)

    assert changed_share(frame(None), frame((0, 0, 320, 200))) == pytest.approx(0.25, abs=0.03)
    assert changed_share(frame(None), frame((10, 10, 11, 20))) < MOVES_A_LITTLE  # a caret
    assert changed_share(frame(None), frame((10, 10, 60, 24))) >= MOVES_A_LITTLE  # the digits of a time display


def test_a_calm_film_that_flick_started_still_moves():
    """Live: "stop" was said over a scene where hardly anything moved, and the film went on."""
    def frame(t, x):
        img = Image.new("RGB", (640, 400), "gray")
        img.paste("white", (x, 10, x + 20, 24))
        buf = BytesIO()
        img.save(buf, "JPEG")
        return Frame(buf.getvalue(), 640, 400, t)

    class Ring:
        def __init__(self, frames):
            self.frames = frames

        def newest(self):
            return self.frames[0]

        async def wait_for(self, ok, timeout):
            return next((f for f in self.frames if ok(f)), None)

    calm = [frame(0.0, 10), frame(0.5, 10), frame(1.0, 10), frame(1.5, 40)]
    for frames, ours, moves in [(calm, True, True), (calm, False, False), (calm[:3], True, False)]:
        s = SimpleNamespace(ring=Ring(frames), playing_for_user=ours)
        assert asyncio.run(Session.screen_moves(s)) is moves
