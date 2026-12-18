"""Spoken requests as they would be typed, and small talk answered at once.

No TCP, model or OS input.
"""

import asyncio
import json

import pytest

from test_early_stt import CountingSTT, voiced
from test_server import HEADER, client, send

from flick import instant
from flick.audio.spoken import spoken
from flick.providers.fake import FakeProvider


@pytest.mark.parametrize(
    "heard, meant",
    [
        ("OpenWikipedia.org", "Open Wikipedia.org"),
        ("GoToGithub.com", "Go To Github.com"),
        ("ScrollDown", "Scroll Down"),
        ("SearchForCats", "Search For Cats"),
        ("open wikipedia dot org", "open wikipedia.org"),
        ("Open docs dot google dot com.", "Open docs.google.com."),
        ("open bbc dot co dot uk", "open bbc.co.uk"),
        ("goto youtube dot com slash feed", "go to youtube.com/feed"),
    ],
)
def test_what_speech_to_text_glues_or_spells_out_is_put_right(heard, meant):
    assert spoken(heard) == meant


@pytest.mark.parametrize(
    "heard",
    [
        "OpenAI is hiring",  # a name, not "Open AI"
        "PlayStation store",
        "Open Safari.",
        "connect the dot to the line",  # "to" is a top-level domain too
        "put a dot in the box",
        "version two dot five",
        "Search for dot matrix printers",
        "open the settings",
    ],
)
def test_everything_else_stays_as_heard(heard):
    assert spoken(heard) == heard


@pytest.mark.parametrize(
    "heard, address",
    [
        ("OpenWikipedia.org", "https://Wikipedia.org"),
        ("open wikipedia dot org", "https://wikipedia.org"),
        ("Go to github dot com.", "https://github.com"),
    ],
)
def test_a_spoken_address_opens_without_a_model(heard, address):
    intent = instant.match(spoken(heard), platform="macos")
    assert intent is not None and (intent.kind, intent.text) == ("open", address)


@pytest.mark.parametrize(
    "text, reply",
    [
        ("Hi", "Hi! How can I help?"),
        ("Hello there.", "Hi! How can I help?"),
        ("hey Flick!", "Hi! How can I help?"),
        ("Good morning", "Hi! How can I help?"),
        ("thanks", "You're welcome."),
        ("Thank you.", "You're welcome."),
        ("How are you?", "Doing well. What can I do for you?"),
    ],
)
def test_a_greeting_alone_is_answered_at_once(text, reply):
    intent = instant.match(text, platform="macos")
    assert intent is not None and intent.kind == "say"
    assert instant.plan(intent, 100, 100) == [f'say "{reply}"']


@pytest.mark.parametrize(
    "text",
    ["hey what's this", "hi can you summarize this page", "thanks, now close it", "what's up with this error", "high"],
)
def test_a_greeting_with_a_request_is_the_request(text):
    intent = instant.match(text, platform="macos")
    assert intent is None or intent.kind != "say"


def test_a_typed_request_keeps_its_words():
    # "type ..." is text to type: nothing in it is put right.
    assert instant.verbatim("type wikipedia dot org")


def session_run(monkeypatch, heard):
    """Speak `heard`; returns (the events' kinds and data until the task ended, the planner)."""
    stt, planner = CountingSTT(text=heard), FakeProvider(script='done "model"\n')
    monkeypatch.setattr("flick.server.session.make_stt", lambda *a, **kw: stt)
    monkeypatch.setattr("flick.server.session.get_provider", lambda *a, **kw: planner)

    async def run():
        seen = []
        async with client() as (ws, s):
            chunk = voiced(600)
            for seq, i in enumerate(range(0, len(chunk), 960), 1):
                await ws.send(HEADER.pack(2, 0, seq) + chunk[i : i + 960])
            await send(ws, "input.audio.end")
            async with asyncio.timeout(5):
                while True:
                    event = json.loads(await ws.recv())
                    seen.append((event["type"], event["data"]))
                    if event["type"] == "computer.commands":
                        for c in event["data"]["cmds"]:
                            await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                    if event["type"] == "task.updated" and event["data"].get("state") in ("done", "failed", "stopped"):
                        return seen

    return asyncio.run(run()), planner


def test_hi_is_answered_with_no_model(monkeypatch):
    seen, planner = session_run(monkeypatch, "Hi.")
    said = [d.get("text") for k, d in seen if k == "say"]
    assert "Hi! How can I help?" in said and not planner.calls
    assert seen[-1][1]["state"] == "done"


def test_a_glued_address_opens_with_no_model(monkeypatch):
    seen, planner = session_run(monkeypatch, "OpenWikipedia.org")
    lines = [c["line"] for k, d in seen if k == "computer.commands" for c in d["cmds"]]
    assert lines == ['open "https://Wikipedia.org"'] and not planner.calls


@pytest.mark.parametrize("text", ["open wikipedia dot org", "go to github dot com", "Open docs dot google dot com."])
def test_a_typed_spelled_out_address_opens_too(text):
    intent = instant.match(text, platform="macos")
    assert intent is not None and intent.kind == "open" and intent.text.startswith("https://") and " " not in intent.text


def test_a_quoted_name_keeps_its_words():
    intent = instant.match('open "notes dot com"', platform="macos")
    assert intent is None or intent.text == "notes dot com"


@pytest.mark.parametrize(
    "text",
    ["what's on my screen", "What is on my screen?", "what am I looking at", "describe this page", "summarize this"],
)
def test_a_question_about_the_screen_is_acknowledged_at_once(text):
    assert instant.match(text, platform="macos") is None  # the model answers it
    assert instant.acknowledgement(text) == "Looking at your screen"


@pytest.mark.parametrize("text", ["what's the weather", "what is the capital of France", "read my email and reply to it"])
def test_other_questions_get_no_word_about_the_screen(text):
    assert instant.acknowledgement(text) is None


@pytest.mark.parametrize("text", ["who are you", "What can you do?", "bye", "never mind"])
def test_more_small_talk_needs_no_model(text):
    intent = instant.match(text, platform="macos")
    assert intent is not None and intent.kind == "say" and intent.text


def test_the_apps_fast_planner_flags(monkeypatch):
    from flick.cli import apply_fast_planner
    from flick.config import Config

    monkeypatch.setenv("FLICK_LITELLM_BASE_URL", "https://elsewhere.example/v1")
    cfg = Config(fast_provider="litellm:from-the-config-file")
    apply_fast_planner(cfg, None, None)  # a brain started by hand: untouched
    assert cfg.fast_provider == "litellm:from-the-config-file"
    apply_fast_planner(cfg, "off", "https://ignored.example/v1")  # the app's setting is off
    assert cfg.fast_provider == "" and "litellm" not in cfg.base_urls
    apply_fast_planner(cfg, "litellm:small", "https://models.example/v1/")
    assert cfg.fast_provider == "litellm:small"
    assert cfg.base_url("litellm") == "https://models.example/v1"  # the address the app named, not the inherited one
    with pytest.raises(ValueError):
        apply_fast_planner(Config(), "litellm:small", "http://models.example/v1")  # cleartext to another computer
