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


@pytest.mark.parametrize("raw", [
    "you open the window when it gets hot", "you turn the page of your book",
    "you play songs on Sundays", "you read the news every evening", "you play the video and I'll sing",
    "you make videos for your friends", "you write the email while I finish lunch",
    "you send a file to your brother every week", "you search for a restaurant near home",
    "you play your music beautifully", "you turn the page before dinner",
    "you play video games all afternoon", "you watch videos for days", "you scroll through videos all night",
    "you open the kitchen window after breakfast", "you play the song so well",
])
def test_talk_with_computer_words_stays_local(monkeypatch, raw):
    s, _ = make_session(monkeypatch, [])
    s.decider = lambda: pytest.fail("talk sent to a model")
    s.hold = lambda *_: pytest.fail("talk acted on")
    asyncio.run(s.heard(raw))


@pytest.mark.parametrize("raw,expected", [
    ("u open my browser and visit the files page", "open my browser and visit the files page"),
    ("you search for blue balloons on the web", "search for blue balloons on the web"),
    ("u write Red Kite in the document", "write Red Kite in the document"),
    ("an you move the second window to the right", "move the second window to the right"),
    ("creat a file called Travel", "create a file called Travel"),
])
def test_open_ended_speech(monkeypatch, raw, expected):
    s, events = make_session(monkeypatch, [])
    s.capabilities.update({"talk.continuous", "talk.transcript"})
    held = []
    s.hold = lambda text, ended: held.append(text)

    class Model:
        async def stream(self, messages, **kw):
            assert raw in messages[0].content
            yield "REQUEST"

    s.decider_model = Model()
    assert talk.is_request(raw)
    assert not s.may_plan_early(raw)
    assert s.sorted_idle(raw, playing=True).kind == "ignore"
    assert talk.sort_idle(raw, since_talk=0).kind == "ignore"
    assert talk.sort_idle(raw + " now" * 30).kind == "ignore"
    asyncio.run(s.heard(raw))
    assert held == [expected] and events[-1]["data"]["text"] == expected


def test_no_task_for_dismissed_opening(monkeypatch):
    s, events = make_session(monkeypatch, [])
    s.capabilities.update({"talk.continuous", "talk.transcript"})
    s.hold = lambda *_: pytest.fail("dismissed speech started a task")

    class Model:
        async def stream(self, messages, **kw):
            yield "IGNORE"

    s.decider_model = Model()
    asyncio.run(s.heard("you move that window a bit"))
    assert [e["type"] for e in events] == ["live.transcript"]


def test_recovery_needs_a_device_object_and_never_invents_a_risky_verb():
    assert repair.extended("you press Follow along", controls=["Follow along"]) == "press Follow along"
    assert repair.extended("you press Follow along") is None
    for verb in ("deleet", "senn", "by", "cloze", "kwit", "sine"):
        assert not repair.extended(verb + " the file")


@pytest.mark.parametrize("raw", [
    "an open my downloads folder and sort the files by size", "an turn the volume up a bit",
    "could ya rename this document Draft 2", "hoping safari and go to the previous page",
    "you look up the weather in Paris", "you book a flight to Denver",
    "you rename this folder to Maps", "you show me the latest email",
    "you start a new spreadsheet", "you make this picture brighter",
    "couldja open my downloads", "you go to the next slide and make the title bold",
    "you show me the pictures on this page", "you look for the invoice in my inbox",
    "you search the web for a recipe and open the first result",
])
def test_order_shape(raw):
    assert talk.sort_idle(raw).kind == "start"


@pytest.mark.parametrize("raw", [
    "you play too many videos", "you send me the funniest emails", "you open the app and the neighbors get mad",
    "you read that email from mom", "you open the window it's hot in here", "you play a lot of music on Spotify",
    "you make the nicest slides", "you watch videos with friends", "you read this page and Tom laughed",
    "you open the file you downloaded", "you read the email that arrived yesterday",
    "you play the video and it makes us laugh", "you open a window and everyone complains",
    "you move the folder and my files disappear", "you get so much email",
    "you put the phone on the table", "you go to the movies on Friday",
])
def test_statement_beats_device_nouns(monkeypatch, raw):
    s, _ = make_session(monkeypatch, [])
    assert talk.sort_idle(raw).kind == s.sorted_idle(s.as_request(raw)).kind == "ignore"


@pytest.mark.parametrize("raw", [
    "you send this email", "an delete my file", "ould you buy the song", "lick close this tab",
    "you close the window", "and quit the app", "you sign out of this app",
    "u open my mail and send an email", "an you log out of the browser",
])
def test_no_risky_recovered_opening(monkeypatch, raw):
    s, _ = make_session(monkeypatch, [])
    for s.confirmations in (True, False):
        assert s.as_request(raw) == raw
        assert s.sorted_idle(raw).kind == talk.sort_idle(raw).kind == "ignore"


@pytest.mark.parametrize("raw,expected", [
    ("an scroll back to the top", "scroll back to the top"),
    ("and zoom in on this chart", "zoom in on this chart"),
    ("ould you zoom in on this", "zoom in on this"),
    ("could ya search YouTube for toy boats", "search YouTube for toy boats"),
    ("an translate this page into Spanish", "translate this page into Spanish"),
    ("oping Chrome and go to the news", "open Chrome and go to the news"),
    ("you bookmark this page for later", "bookmark this page for later"),
])
def test_clear_opening_with_device_context(raw, expected):
    assert talk.sort_idle(raw).text == expected


@pytest.mark.parametrize("raw", [
    "you search the neighborhood for our dog", "you scroll back to the top every time",
    "you zoom in on this so often", "you translate books for your friends",
    "you bookmark everything all the time", "and go back to the top of the mountain",
    "you search YouTube for funny things when you should be working",
])
def test_conversation_with_navigation_words(raw):
    assert talk.sort_idle(raw).kind == "ignore"


@pytest.mark.parametrize("reply,accepted", [
    ('done "REQUEST"', True), ('say "REQUEST"', True), ('done "IGNORE"', False),
    ('done "REQUEST"\npress return', False), ('not a request', False), ("", False),
])
def test_planner_wrapped_verdict(monkeypatch, reply, accepted):
    s, _ = make_session(monkeypatch, [])
    held = []
    s.hold = lambda text, ended: held.append(text)

    class Model:
        async def stream(self, messages, **kw):
            yield reply

    s.decider_model = Model()
    asyncio.run(s.heard("You scroll down a little bit."))
    assert held == (["scroll down a little bit."] if accepted else [])
