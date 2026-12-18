"""`media play` / `media pause`: the client looks at what is playing first (capability `media`)."""

import asyncio

import pytest
from test_instant import NoNetwork, ack, as_brain_host, client, send, until

from flick import instant
from flick.brain.prompt import system_prompt
from flick.commands import Command, GUIDE_VERBS, parse_line
from flick.config import Config
from flick.server.dispatch import recoverable
from flick.server.session import PLAYS, Session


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
