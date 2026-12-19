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


@pytest.mark.parametrize("platform", ["macos", "windows", "linux"])
def test_repaired_close_still_reaches_auto_confirmation(monkeypatch, platform):
    from brain_host import as_brain_host
    from flick.commands import parse_line
    from flick.decide.fake import FakeDecider
    from flick.safety.gate import SafetyGate

    as_brain_host(monkeypatch, platform)
    s, _ = make_session(monkeypatch, [])
    text = s.as_request("close this tap")
    intent = instant.match(text, platform=platform, browser=True)
    line, = instant.plan(intent, 400, 300)
    gate = SafetyGate(FakeDecider({"risk": 0}), platform=platform)
    assert asyncio.run(gate.check(parse_line(line))).action == "confirm"
    s.confirmations = False
    assert instant.match(s.as_request("close this tap"), platform=platform, browser=True) is None


def test_decision_uses_the_current_screen_and_recent_requests(monkeypatch):
    from test_server import frame

    s, _ = make_session(monkeypatch, [])
    s.media(frame())
    s.state["frontmost_app"] = "Document viewer"
    s._history.append((s.clock.now(), s.mode, "show the diagrams", "shown", True, ""))
    observations = []
    held = []

    class Model:
        supports_images = True

        async def stream(self, messages, *, images, max_tokens):
            observations.append((messages[0].content, images))
            yield "scroll up"

    s.decider_model = Model()
    s.hold = lambda text, ended: held.append(text)
    asyncio.run(s.heard("scroll uhpm"))
    (prompt, images), = observations
    assert "Document viewer" in prompt and "show the diagrams" in prompt and "scroll uhpm" in prompt
    assert images == [s.ring.newest()] and held == ["scroll up"]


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


def test_control_choices_are_current_and_wait_for_an_answer(monkeypatch):
    from test_gate_bypasses import el
    from test_server import frame

    s, events = make_session(monkeypatch, [])
    s.capture_mode = "screen"
    s.media(frame())
    controls = [el(1, "AXButton", "Print"), el(2, "AXButton", "Pront", 30, 30)]
    s.elements.receive(dict(table="two", frame_seq=17, frame=[128, 96], elements=controls))
    held = []
    s.hold = lambda text, ended: held.append(text)
    asyncio.run(s.heard("click Prynt"))
    assert not held and events[-1]["type"] == "say"
    asyncio.run(s.heard("Print"))
    assert held == ["click Print"]
    assert s.element_intent(held[0]).text == 'press #1 "Print"'
    s.elements.receive(dict(table="one", frame_seq=18, frame=[128, 96], elements=controls[:1]))
    assert s.as_request("click Prynt") == "click Print"
