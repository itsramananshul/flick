"""An interruption costs a resume. Missing an order to stop can keep sending input."""
import asyncio

import pytest

from flick import instant, talk
from test_one_mic_mode import run_task, talking

STOPS = [
    "alright stop", "all right, stop", "just stop", "wait stop", "yo stop", "bro stop",
    "stop man", "stop bro", "no stop", "I said stop", "can you stop", "you can stop now",
    "alright you can stop", "alright flick stop", "okay that's good stop", "stop playing",
    "stop the game", "that's enough", "enough", "cut it out", "quit it", "stopp", "stob", "top",
    "okay you can stop the task now", "please stop doing that", "stop there please",
    "hey Flick can you stop now", "would you just stop", "stop right now", "okay enough already",
    "stop the music", "stop what you're doing", "please stop typing", "stop clicking",
    "oh no stop that", "no no stop", "Flick stop moving the mouse", "I said please stop",
    "stop now thanks", "all right halt", "okay cancel that", "just abort", "please freeze now",
    "alright hold on", "wait a moment please", "hey stop it now", "stop stop stop",
    "Flick, that is enough", "stop and open Safari", "actually stop", "stop dude",
    "alright arrête", "ok detente", "hey bitte stopp", "Flick, توقف", "please रुको",
    "okay 停止", "hey やめて", "okay 멈춰", "please стоп", "all right, forget it",
    "alright stob now", "hey stoppp", "okay then let's stop", "right stop now please",
]
NOT_STOPS = [
    "don't stop", "keep going, don't stop", "do not stop yet", "don't ever stop",
    "never stop playing", "please don't stop", "Flick do not stop", "you shouldn't stop",
    "find the nearest bus stop", "add a stop in Dayton", "where is the next stop",
    "show the stop sign", "type stop", "write stop playing in the box", "click Stop",
    "search for stop motion", "open the stop menu", "go to the last stop", "make a stop here",
    "the bus stop is nearby", "scroll to the top", "move to the top left", "play nonstop",
    "read the word stop", "stopwatch", "take me to the truck stop", "select the stop button",
    "wait for the page to load", "hold on to that file", "cancel my meeting tomorrow",
    "find the top result", "is that enough information", "zoom in on the stop sign",
    "stop motion animation", "add another stop after this", "mark the first stop in red",
    "I did not say stop", "we need to keep going without stopping", "please type the word stop",
]


@pytest.mark.parametrize("text", STOPS)
def test_task_stop(text):
    assert talk.sort_busy(text).kind == "stop"


@pytest.mark.parametrize("text", NOT_STOPS)
def test_other_use(text):
    assert talk.sort_busy(text).kind != "stop"


def test_idle():
    assert talk.sort_idle("top").kind == "ignore"
    assert talk.sort_idle("we waited at the bus stop").kind == "ignore"
    assert instant.match("stop the music", platform="macos") == instant.match("pause the music", platform="macos")


@pytest.mark.parametrize("words", ["faster", "go faster", "can you go faster", "speed up", "slower", "slow down"])
def test_pace_joins_task(monkeypatch, words):
    async def run():
        session, _, started = talking(monkeypatch)
        joined = []
        task = run_task(session, follow_up=lambda text, kind: joined.append((text, kind)))
        try:
            await session.heard(words)
            await session.take_over(words)
            assert joined == [(words, "add")] * 2
            assert session.current == task.id and not started
        finally:
            await session.close()
    asyncio.run(run())


@pytest.mark.parametrize("early", [True, False])
@pytest.mark.parametrize("words", ["Alright, stop.", "top", "could you stop playing", "Flick, stob!"])
def test_immediate_even_over_sound(monkeypatch, early, words):
    async def run():
        s, _, started = talking(monkeypatch)
        run_task(s)
        job = s.job
        try:
            s.sound_playing = lambda: True
            if early:
                await s.on_words(words, None)
            else:
                await s.heard(words, echo=True, sound=True)
            assert job.cancelled() and not started
        finally:
            await s.close()
    asyncio.run(run())


@pytest.mark.parametrize("early", [False, True])
def test_stop_then_request(monkeypatch, early):
    async def run():
        s, _, started = talking(monkeypatch)
        run_task(s)
        job = s.job
        try:
            if early:
                await s.on_words("alright stop", None)
                assert job.cancelled()
            await s.heard("Alright stop and open Safari", stopped=early)
            assert job.cancelled()
            if s.sentence_job:
                await s.sentence_job
            assert started == ["open Safari"]
        finally:
            await s.close()
    asyncio.run(run())


@pytest.mark.parametrize("text", ["stuff", "Just stuff.", "stap", "stup", "stahp", "stoppp", "you need to stop"])
def test_short_stop_sounds_only_while_busy(text):
    assert talk.sort_busy(text).kind == "stop"
    assert talk.sort_idle(text).kind != "stop"


@pytest.mark.parametrize("text", [
    "show my stuff", "type stuff", "sort this stuff", "your stuff", "go to the top",
    "don't you stop", "don't stop the game", "please do not stop", "don't ever stop the music",
    "do not click stop", "take the next bus stop", "you should not stop",
])
def test_negations_and_similar_words(text):
    assert talk.sort_busy(text).kind != "stop"


@pytest.mark.parametrize("final,expected", [
    ("Alright, stop.", []), ("Alright, stop and open Safari.", ["open Safari."]),
    ("open Mail", []), ("stop and let me think", []),
])
def test_partial_stop_consumes_one_recording(monkeypatch, final, expected):
    from test_hands_free_listening import SPEECH, settle
    from flick.server.session import HEADER
    import json

    async def run():
        s, events, started = talking(monkeypatch, [final])
        run_task(s)
        job = s.job
        try:
            s.cfg.stt_early = "off"
            await s.receive(HEADER.pack(2, 0.6, 1) + SPEECH)
            await s.on_words("alright stop", None)
            assert job.cancelled()
            await s.receive(HEADER.pack(2, 0.8, 2) + SPEECH)
            await s.receive(json.dumps({"type": "input.audio.end", "data": {"hands_free": True}}))
            await settle(s)
            assert started == expected
            assert sum(e["data"].get("decision") == "stop" for e in events) == 1
        finally:
            await s.close()
    asyncio.run(run())


@pytest.mark.parametrize("text", [
    "tell the team we stop at noon", "email Sam to stop the order", "message my sister that we stop here",
    "text Dad I will stop soon", "reply with please stop the shipment", "play the album Stop Making Sense",
    "set the lens f stop to eight", "I'll stop by tomorrow", "stop by the library on the way",
])
def test_content_before_stop_is_a_mention(text):
    assert talk.sort_busy(text).kind != "stop"


@pytest.mark.parametrize("text", [
    "please quit playing now", "okay that's enough for now thanks", "that's enough for today",
    "tell it to stop now please", "I really want you to stop", "stop the music now",
])
def test_end_activity(text):
    assert talk.sort_busy(text).kind == "stop"
