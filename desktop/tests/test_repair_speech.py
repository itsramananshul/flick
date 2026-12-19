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
def test_raw_words_reach_the_planner(monkeypatch, words):
    s, _ = make_session(monkeypatch, [])
    held = []
    s.hold = lambda text, ended: held.append(text)
    asyncio.run(s.heard(words))
    assert held == [words]


def test_names_and_controls(monkeypatch):
    s, _ = make_session(monkeypatch, [])
    assert s.as_request("u open safari") == "open Safari"
    assert s.as_request("open suffer E") == "open Safari"
    assert s.as_request("go to you tube") == "open https://www.youtube.com"
    assert repair.repair("click Prynt", controls=["Print"]) == "click Print"
    assert repair.repair("click Delet", controls=["Delete"]) == "click Delet"
    assert repair.repair("click Prynt", controls=["Print", "Pront"]) == "click Prynt"
    assert s.as_request("close this tap") == "close this tap"
    s.confirmations = False
    for raw in ("close this tap", "quit sofari", "send a note", "type scroll dawn", "write open sofari", "stop"):
        assert s.as_request(raw) == raw
    assert talk.addressed(s.as_request("Flick, scroll dawn"))


def test_real_name_still_needed_for_sound(monkeypatch):
    s, _ = make_session(monkeypatch, [])
    assert s.sorted_idle(s.as_request("Flick, school down"), playing=True).kind == "start"
    for raw in ("click scroll down", "lick scroll down", "an you scroll down"):
        assert s.sorted_idle(s.as_request(raw), playing=True).kind == "ignore"


def test_strip_shows_repair_and_correction_replaces_the_name(monkeypatch):
    import time

    s, events = make_session(monkeypatch, [])
    s.capabilities.update({"talk.continuous", "talk.transcript"})
    held = []
    s.hold = lambda text, ended: held.append(text)
    asyncio.run(s.heard("u open safari"))
    assert held == ["open Safari"] and events[-1]["data"]["text"] == held[0]
    s.last_said = (held[0], time.monotonic())
    asyncio.run(s.heard("no, Chrome"))
    assert held[-1] == "open Chrome"
