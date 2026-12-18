"""More requests that run without a model: close tab, the clipboard chords,
play and pause, a web search in the browser in front, and a press of the
one listed control a request names.

No TCP, model or OS input.
"""

import asyncio
import json

import pytest

from brain_host import as_brain_host
from test_elements import client, payload
from test_gate_bypasses import LOW, el
from test_server import frame, send

from flick import instant
from flick.act.keys import parse_combo
from flick.elements import parse_table
from flick.providers.fake import FakeProvider

W, H = 400, 300


def lines(text, **kw):
    intent = instant.match(text, **kw)
    return instant.plan(intent, W, H) if intent else None


# ---------------------------------------------------------------- the grammar
@pytest.mark.parametrize("text", ["close tab", "close this tab", "Close the current tab.", "bro close the tab"])
def test_close_tab_is_one_chord_in_a_browser_only(text):
    assert lines(text, platform="macos", app="Google Chrome") == ["press cmd+w"]
    assert lines(text, platform="windows", app="msedge.exe") == ["press control+w"]
    assert lines(text, platform="macos", app="Notes") is None  # cmd+w closes a note's window there
    assert lines(text, platform="macos") is None  # the app is not known


def test_closing_anything_else_is_the_models():
    for text in ("close the window", "close Safari", "close all tabs", "close the other tabs", "close tab 3"):
        assert instant.match(text, platform="macos", app="Safari") is None, text


@pytest.mark.parametrize(
    "text, mac, other",
    [
        ("copy", "cmd+c", "control+c"),
        ("copy that", "cmd+c", "control+c"),
        ("paste", "cmd+v", "control+v"),
        ("paste it here", None, None),
        ("cut", "cmd+x", "control+x"),
        ("select all", "cmd+a", "control+a"),
        ("select everything", "cmd+a", "control+a"),
        ("redo", "cmd+shift+z", "control+y"),
        ("copy the first paragraph", None, None),
        ("paste my address", None, None),
    ],
)
def test_clipboard_chords(text, mac, other):
    assert lines(text, platform="macos", app="Notes") == ([f"press {mac}"] if mac else None)
    assert lines(text, platform="windows", app="notepad") == ([f"press {other}"] if other else None)


@pytest.mark.parametrize("text", ["pause", "Pause.", "resume", "play", "pause the video", "pause it", "play/pause"])
def test_play_and_pause_are_the_media_key_on_the_mac(text):
    assert lines(text, platform="macos") == ["press playpause"]
    assert lines(text, platform="windows") == ["press playpause"]
    assert lines(text, platform="linux") is None  # the Linux client has no such key yet
    assert parse_combo("playpause") == ["playpause"]


@pytest.mark.parametrize("text", ["play some jazz", "play the second video", "pause for a second and open notes", "play 2048"])
def test_playing_something_is_a_task(text):
    assert instant.match(text, platform="macos", app="Safari") is None


@pytest.mark.parametrize(
    "text, query",
    [
        ("search for mechanical keyboards", "mechanical keyboards"),
        ("Search for flights to Delhi.", "flights to Delhi"),
        ("google best pizza near me", "best pizza near me"),
        ("look up the weather tomorrow", "the weather tomorrow"),
        ("can you search for amazon", "amazon"),
        ('search for "cats and dogs"', "cats and dogs"),
    ],
)
def test_a_web_search_goes_through_the_address_bar(text, query):
    assert lines(text, platform="macos", app="Google Chrome") == [
        "press cmd+l",
        f'type "{query}"',
        "press del",  # drops a completion to a site visited before: it is a search
        "press return",
    ]
    assert lines(text, platform="windows", app="chrome.exe")[0] == "press control+l"
    assert lines(text, platform="windows", app="Roo") == lines(text, platform="windows", app="Google Chrome")


@pytest.mark.parametrize(
    "text",
    [
        "search for bridges on YouTube",
        "search for the invoice in my mail",
        "search for shoes and add the first one to the cart",
        "search for hotels, then sort by price",
        "search",
        "search this page",
    ],
)
def test_a_search_somewhere_else_or_with_more_steps_is_a_task(text):
    assert instant.match(text, platform="macos", app="Safari") is None or instant.match(
        text, platform="macos", app="Safari"
    ).kind != "search"


def test_a_search_needs_a_browser_in_front():
    assert instant.match("search for mechanical keyboards", platform="macos", app="Notes") is None
    assert instant.match("search for mechanical keyboards", platform="macos") is None


# ------------------------------------------------------- one listed control
def table(*els):
    return parse_table(dict(table="t1", frame_seq=1, frame=[W, H], elements=list(els)))


PAGE = table(
    el(1, "AXTextField", "Search", 2, 2, w=60),
    el(2, "AXButton", "Sign in", 80, 2),
    el(3, "AXLink", "Pricing", 2, 20),
    el(4, "AXLink", "Docs", 30, 20),
    el(5, "AXButton", "Send", 60, 20),
    el(6, "AXButton", "Send", 60, 60, layer="dialog"),
    el(7, "AXButton", "Archive", 90, 20, enabled=False),
    el(8, "AXLink", "Docs", 30, 80),
    el(9, "AXTab", "Settings", 2, 40),
    el(10, "AXButton", "Settings", 40, 40),
    el(11, "AXStaticText", "Welcome", 2, 100),
    el(12, "AXDockItem", "Notes", 2, 280, layer="dock"),
    el(13, "AXButton", 'Say "hi"', 2, 120),
)


@pytest.mark.parametrize(
    "text, line",
    [
        ("click sign in", 'press #2 "Sign in"'),
        ("Press the Sign In button.", 'press #2 "Sign in"'),
        ("tap on pricing", 'press #3 "Pricing"'),
        ("go to pricing", 'press #3 "Pricing"'),
        ("open the pricing link", 'press #3 "Pricing"'),
        ("click send", 'press #6 "Send"'),  # the one in the open dialog is on top
        ("click the settings tab", 'press #9 "Settings"'),
        ("click the settings button", 'press #10 "Settings"'),
        ("switch to notes", 'press #12 "Notes"'),
        ('click "Sign in"', 'press #2 "Sign in"'),
        ("click say hi", "press #13"),  # a name with quotes in it: by id alone
    ],
)
def test_a_named_control_is_pressed_by_its_id(text, line):
    assert instant.element_line(text, PAGE) == line


@pytest.mark.parametrize(
    "text",
    [
        "click docs",  # two links of that name
        "click settings",  # a tab and a button
        "click archive",  # disabled
        "click search",  # a text field is typed into, not pressed
        "click welcome",  # plain text
        "click the logo",  # not listed
        "click sign",  # part of a name is not the name
        "click sign in and wait",  # more than a name
        "click the pricing tab",  # a link, not a tab
        "sign in",  # no verb: a task ("sign in" may need a password)
        "click",
    ],
)
def test_anything_less_than_one_exact_match_goes_to_the_model(text):
    assert instant.element_line(text, PAGE) is None


def test_no_table_no_match():
    assert instant.element_line("click sign in", None) is None


# ----------------------------------------------------------------- the session
async def run(monkeypatch, text, elements=(), app="Google Chrome", fail=None, script='done "the model did it"\n'):
    """Say `text` with the whole screen shared and `app` in front; returns
    (the lines the client ran, the planner). `fail`: the error the client
    answers the first line with."""
    monkeypatch.setenv("FLICK_FAKE_ANSWERS", json.dumps({"risk": LOW, "step_done": 1.0}))
    planner = FakeProvider(script=script)
    monkeypatch.setattr("flick.server.session.get_provider", lambda *_: planner)
    as_brain_host(monkeypatch, "macos")
    ran = []
    async with client(decider="fake", mode="drive", target=None, platform="macos") as (ws, s):
        s.confirmations = False
        s.cfg.provider = "openai-compatible:test"  # a planner that may act on the whole screen
        s.state["frontmost_app"] = app
        if elements:
            await send(ws, "ax.elements", **payload(*elements))
            await asyncio.sleep(0.05)
        await send(ws, "input.text.append", text=text)
        async with asyncio.timeout(5):
            while True:
                event = json.loads(await ws.recv())
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        ran.append(c["line"])
                        result = dict(cmd_id=c["cmd_id"], at=1, ok=True)
                        if fail and len(ran) == 1:
                            result = dict(cmd_id=c["cmd_id"], at=1, ok=False, error=fail)
                        await send(ws, "computer.command.results", results=[result])
                        if not result["ok"]:  # the screen had moved on: the next frame and its list
                            await ws.send(frame(18, "red"))
                            await send(ws, "ax.elements", **payload(*elements, table="t2", seq=18))
                elif kind == "task.updated" and data.get("state") in ("done", "failed", "stopped", "cancelled"):
                    if not s.turn_busy() and (s.handoff is None or s.handoff.done()):
                        return ran, planner
                elif kind == "computer.label.updated" and data.get("label") == "Listening" and ran:
                    await asyncio.sleep(0.05)
                    if not s.turn_busy() and (s.handoff is None or s.handoff.done()):
                        return ran, planner


BUTTONS = [el(n, "AXButton", name, 10 * n, 10) for n, name in enumerate(("Back", "Reload", "Sign in", "Share"), 1)]


def test_a_search_runs_with_no_model(monkeypatch):
    ran, planner = asyncio.run(run(monkeypatch, "search for mechanical keyboards"))
    assert ran == ["press cmd+l", 'type "mechanical keyboards"', "press del", "press return"]
    assert planner.calls == []


def test_a_search_types_nothing_when_the_page_keeps_the_keyboard(monkeypatch):
    missed = "address_bar_missed: the browser's address field did not take the keyboard"
    ran, planner = asyncio.run(run(monkeypatch, "search for mechanical keyboards", fail=missed))
    assert ran[0] == "press cmd+l" and not any(line.startswith(("type", "press return")) for line in ran)
    assert len(planner.calls) >= 1  # the model takes it


def test_a_named_button_is_pressed_with_no_model(monkeypatch):
    ran, planner = asyncio.run(run(monkeypatch, "click sign in", BUTTONS))
    assert ran == ["press #3"] and planner.calls == []


def test_a_control_that_moved_goes_to_the_model(monkeypatch):
    ran, planner = asyncio.run(run(monkeypatch, "click sign in", BUTTONS, fail="stale_target"))
    assert ran[0] == "press #3" and len(planner.calls) >= 1  # nothing was pressed: the model plans it


def test_a_request_the_list_cannot_settle_goes_to_the_model(monkeypatch):
    twice = BUTTONS + [el(9, "AXLink", "Sign in", 10, 60)]
    ran, planner = asyncio.run(run(monkeypatch, "click sign in", twice))
    assert len(planner.calls) >= 1 and "press #3" not in ran
