import asyncio

import pytest

from flick import instant, talk
from flick.audio import repair
from test_hands_free_listening import make_session


@pytest.mark.parametrize("words", [
    "you scroll down", "an you scroll down", "and scroll down", "lick scroll down", "click scroll down",
    "school down", "crawl down", "scroll town", "scroll dawn please", "scroll down",
])
def test_direction(monkeypatch, words):
    s, _ = make_session(monkeypatch, [])
    text = s.as_request(words)
    assert s.sorted_idle(text).kind == "start"
    assert instant.match(text) == instant.match("scroll down")
    assert s.sorted_idle(text, playing=True).kind == "ignore"


@pytest.mark.parametrize("words", [
    "we should scroll down later", "I told her to scroll down", "you open the door and I'll get the bags",
    "you close at nine?", "slow down", "stand up", "and you open the door", "you open the store on Sundays",
])
def test_conversation_never_needs_a_decider(monkeypatch, words):
    s, _ = make_session(monkeypatch, [])
    s.decider = lambda: pytest.fail("conversation reached a model")
    s.hold = lambda *_: pytest.fail("conversation started a task")
    asyncio.run(s.heard(words))


def test_names_and_controls(monkeypatch):
    s, _ = make_session(monkeypatch, [])
    assert s.as_request("u open safari") == "open Safari"
    assert s.as_request("open suffer E") == "open Safari"
    assert s.as_request("go to you tube") == "open https://www.youtube.com"
    assert repair.repair("click Prynt", controls=["Print"]).text == "click Print"
    assert repair.repair("click Delet", controls=["Delete"]).text == "click Delet"
    assert repair.repair("click Prynt", controls=["Print", "Pront"]).unsure
    assert s.as_request("close this tap") == "close this tab"
    s.confirmations = False
    for raw in ("close this tap", "quit sofari", "send a note", "type scroll dawn", "write open sofari", "stop"):
        assert s.as_request(raw) == raw
    assert talk.addressed(s.as_request("Flick, scroll dawn"))


@pytest.mark.parametrize("reply", ["scroll up", "IGNORE", "buy something", "scroll down and send it"])
def test_uncertain_command_before_a_task(monkeypatch, reply):
    s, events = make_session(monkeypatch, [])
    s.capabilities.update({"talk.continuous", "talk.transcript"})
    calls = []
    held = []

    class Model:
        async def stream(self, messages, **kwargs):
            calls.append(messages[0].content)
            yield reply

    s.decider_model = Model()
    s.hold = lambda text, ended: held.append(text)
    asyncio.run(s.heard("scroll uhpm"))
    assert len(calls) == 1 and "scroll uhpm" in calls[0]
    assert held == (["scroll up"] if reply == "scroll up" else [])
    assert not any(e["type"] in {"say", "task.updated"} for e in events)


def test_real_name_still_needed_for_sound(monkeypatch):
    s, _ = make_session(monkeypatch, [])
    assert s.sorted_idle(s.as_request("Flick, school down"), playing=True).kind == "start"
    for raw in ("click scroll down", "lick scroll down", "an you scroll down"):
        assert s.sorted_idle(s.as_request(raw), playing=True).kind == "ignore"


def test_clarification_waits_for_user(monkeypatch):
    s, events = make_session(monkeypatch, [])
    s.hold = lambda *_: pytest.fail("ambiguous choice acted on")
    asyncio.run(s.resolve_speech("click Prynt", ("click Print", "click Pront"), None))
    assert events[-1]["type"] == "say"
    assert events[-1]["data"]["text"] == "Did you mean click Print or click Pront?"
