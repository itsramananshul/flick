"""Closing a window or quitting an app asks by every path, not only by its
shortcut. A live Windows run (Auto mode, "Close Notepad without saving")
pressed Notepad's title-bar Close button through UI Automation and Notepad
closed without the question Alt+F4 gets. Now pressing, clicking, or pressing
the focus key on a Close, Quit or Exit button or menu item asks like Alt+F4,
Ctrl+W or Cmd+Q: at any risk score and in mode off, on Windows and macOS
alike (the red close button). Full access (confirmations off) never asks
about these buttons or anything else; Auto asks."""

import asyncio
import json
import re
from pathlib import Path

import pytest

from brain_host import as_brain_host
from test_elements import client, table
from test_gate_bypasses import FIELD, run
from test_server import send

from flick.commands import parse_line
from flick.decide.fake import FakeDecider
from flick.providers.fake import FakeProvider
from flick.safety import gate as g
from flick.safety.gate import SafetyGate, close_name, closes_element


def el(n, role, title=None, x=0, y=0, w=20, h=10, **kw):
    out = dict(n=n, role=role, x=x, y=y, w=w, h=h, **kw)
    if title is not None:
        out["title"] = title
    return out


# Windows (UI Automation roles as the Windows client reports them), in the
# test frame (128 x 96).
WIN_CLOSE = el(2, "button", "Close", 100, 2, id="Close")
WIN_CLOSE_TAB = el(3, "button", "Close Tab", 40, 14)
WIN_EXIT = el(4, "menuitem", "Exit", 10, 60)
WIN_MINIMIZE = el(5, "button", "Minimize", 70, 2, id="Minimize")
# macOS: the red button has no title, only its description and identifier.
MAC_RED = el(6, "AXButton", None, 8, 8, w=12, h=12, label="close button", id="_XCUI:CloseWindow")
MAC_QUIT = el(7, "AXMenuItem", "Quit TextEdit", 10, 30)
MAC_CLOSE_WINDOW = el(8, "AXMenuItem", "Close Window", 10, 45)

CLOSERS = [WIN_CLOSE, WIN_CLOSE_TAB, WIN_EXIT, MAC_RED, MAC_QUIT, MAC_CLOSE_WINDOW]


@pytest.mark.parametrize(
    "name",
    [
        "Close",
        "close",
        " Close ",
        "Close Tab",
        "Close tab (Ctrl+W)",
        "Close Window",
        "Close All",
        "Close all tabs",
        "Close other tabs",
        "close button",  # how macOS describes the red button
        "_XCUI:CloseWindow",
        "Quit",
        "Quit TextEdit",
        "Quit Google Chrome",
        "Exit",
        "Exit Notepad",
        "Schließen",
        "Fermer",
        "Cerrar",
        "Beenden",
        "閉じる",
    ],
)
def test_close_names(name):
    assert close_name(name), name


@pytest.mark.parametrize(
    "name",
    [
        "Closed captions",
        "close_button",  # an id; web pages use it to dismiss a banner (test_risk_word_forms)
        "Close sidebar",
        "Close search",
        "Closet",
        "Exit full screen",
        "Exit Full Screen",
        "Exit reader view",
        "Exit focus mode",
        "Quit tour",
        "Minimize",
        "Maximize",
        "Save",
        "Disclose",
        "Enclose in quotes",
        "Exits",
        "",
    ],
)
def test_names_that_do_not_close(name):
    assert not close_name(name), name


def test_a_closing_element_needs_its_own_name_outside_a_dialog_and_not_a_text_field():
    assert closes_element(WIN_CLOSE) == 'quits or closes: button "Close"'
    assert closes_element(MAC_RED) == 'quits or closes: button "close button"'
    assert not closes_element(WIN_MINIMIZE)
    # A dialog's Close backs out of the dialog.
    assert not closes_element(dict(WIN_CLOSE, dialog="Do you want to save changes to Untitled?"))
    # Typing into a field named Exit closes nothing.
    assert not closes_element(el(9, "field", "Exit"))
    # An unnamed button inside "Close" is not a close button.
    assert not closes_element(el(9, "button", None, ancestor="Close"))
    assert not closes_element(None) and not closes_element("Close")


@pytest.mark.parametrize("platform", ["windows", "macos", "linux"])
@pytest.mark.parametrize("closer", CLOSERS, ids=lambda e: e.get("title") or e.get("label"))
def test_pressing_a_close_element_asks_at_risk_zero_without_asking_the_decider(monkeypatch, platform, closer):
    as_brain_host(monkeypatch, platform)
    cmd = parse_line(f"press #{closer['n']}", elements=table(FIELD, closer))
    decider = FakeDecider({"risk": 0})
    v = asyncio.run(SafetyGate(decider, platform=platform).check(cmd))
    assert v.action == "confirm" and v.reason.startswith("quits or closes: "), v
    assert not decider.calls  # a rule, not a score
    # Mode off (no risk scores) still asks.
    v = asyncio.run(SafetyGate(FakeDecider({"risk": 0}), platform=platform, mode="off").check(cmd))
    assert v.action == "confirm" and v.reason.startswith("quits or closes: "), v
    # Full access (confirmations off) presses it without asking, risk check on or off.
    for gate in (
        SafetyGate(FakeDecider({"risk": 0}), platform=platform, confirmations=False),
        SafetyGate(FakeDecider({"risk": 0}), platform=platform, mode="off", confirmations=False),
    ):
        v = asyncio.run(gate.check(cmd))
        assert v.action == "allow" and v.reason.startswith("quits or closes: "), (gate.mode, v)
        assert v.reason.endswith("(confirmations off)"), v


@pytest.mark.parametrize("line", ["click 110 7", "double 110 7", "hold mouse", "release mouse", "press space"])
def test_clicking_or_pressing_onto_a_close_button_asks(monkeypatch, line):
    """A click on the Close button's coordinates (the element under the
    point), a mouse button on it, or the focus key with it focused."""
    as_brain_host(monkeypatch, "windows")
    auto = SafetyGate(FakeDecider({"risk": 0}), platform="windows")
    v = asyncio.run(auto.assess(parse_line(line), targets=[WIN_CLOSE]))
    assert v.action == "confirm" and v.reason == 'quits or closes: button "Close"', v
    v = auto.ordered_verdict(parse_line(line), v)
    assert v.action == "confirm" and v.reason == 'quits or closes: button "Close"', v
    # Full access: the same line runs.
    full = SafetyGate(FakeDecider({"risk": 0}), platform="windows", confirmations=False)
    v = asyncio.run(full.assess(parse_line(line), targets=[WIN_CLOSE]))
    v = full.ordered_verdict(parse_line(line), v)
    assert v.action == "allow" and v.reason == 'quits or closes: button "Close" (confirmations off)', v


@pytest.mark.parametrize("line", ["press alt+f4", "press ctrl+w"])
def test_close_shortcuts_ask_in_auto_and_run_in_full_access(monkeypatch, line):
    as_brain_host(monkeypatch, "windows")
    auto = SafetyGate(FakeDecider({"risk": 0}), platform="windows")
    v = auto.ordered_verdict(parse_line(line), asyncio.run(auto.assess(parse_line(line))))
    assert v.action == "confirm" and v.reason.startswith("quits or closes: "), v
    full = SafetyGate(FakeDecider({"risk": 0}), platform="windows", confirmations=False)
    v = full.ordered_verdict(parse_line(line), asyncio.run(full.assess(parse_line(line))))
    assert v.action == "allow" and v.reason.endswith("(confirmations off)"), v


@pytest.mark.parametrize("line", ['type "abc"', "press a", "focus #2", 'type #2 "x"'])
def test_lines_that_do_not_press_the_close_button_do_not_ask_by_this_rule(monkeypatch, line):
    as_brain_host(monkeypatch, "windows")
    gate = SafetyGate(FakeDecider({"risk": 0}), platform="windows")
    cmd = parse_line(line, elements=table(FIELD, WIN_CLOSE))
    assert gate.closing_target(cmd, [WIN_CLOSE]) is None


def test_minimize_and_ordinary_buttons_still_run(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    cmd = parse_line("press #5", elements=table(FIELD, WIN_MINIMIZE))
    v = asyncio.run(SafetyGate(FakeDecider({"risk": 0}), platform="windows").check(cmd))
    assert v.action == "allow", v


@pytest.mark.parametrize("platform, closer", [("windows", WIN_CLOSE), ("macos", MAC_RED), ("windows", WIN_EXIT)])
def test_over_the_wire_pressing_close_asks_and_a_no_posts_nothing(monkeypatch, platform, closer):
    """The live run's line, in Background mode at a low risk score: the
    client gets a confirmation naming the button, never the press."""
    line = f"press #{closer['n']}"
    ran, asked = run(monkeypatch, [FIELD, closer], f'{line}\ndone "closed"\n', platform=platform)
    assert len(asked) == 1 and "quits or closes" not in asked[0], asked
    assert line in asked[0] and (closer.get("title") or closer.get("label")) in asked[0], asked
    assert line not in ran, ran


def test_over_the_wire_a_click_on_the_close_button_names_it(monkeypatch):
    ran, asked = run(monkeypatch, [FIELD, WIN_CLOSE], 'click 110 7\ndone "closed"\n', platform="windows")
    assert asked == ['click 110 7 (button "Close")'] and not any(r.startswith("click") for r in ran), (ran, asked)


# A pixel click on a Close button the table leaves out. Live (Windows, Auto,
# 17 December 2026): `click 1889 113` on Calculator's title-bar X closed it
# without asking, at risk 0.5: the whole-screen table holds no title-bar
# buttons, so the gate had no target. The gate now asks the client what is
# under the point (ax.query with `at`, capability ax.hit).
X_BUTTON = dict(role="button", title="Close Calculator", id="Close", x=100, y=0, w=28, h=10)


class AtPoint(SafetyGate):
    """A gate whose client answers `found` for every point it is asked about."""

    def __init__(self, found, **kw):
        kw.setdefault("platform", "windows")
        super().__init__(FakeDecider({"risk": 0}), **kw)
        self.found, self.asked = found, []

    async def target_at(self, x, y):
        self.asked.append((x, y))
        return self.found


@pytest.mark.parametrize("line", ["click 110 4", "double 110 4"])
def test_a_pixel_click_the_table_does_not_name_asks_the_client_what_is_there(monkeypatch, line):
    as_brain_host(monkeypatch, "windows")
    auto = AtPoint(X_BUTTON)
    v = auto.ordered_verdict(parse_line(line), asyncio.run(auto.assess(parse_line(line))))
    assert v.action == "confirm" and v.reason == 'quits or closes: button "Close Calculator"', v
    assert auto.asked == [(110, 4)]
    # A tab in the table can hold a close button the table leaves out.
    auto = AtPoint(dict(role="button", title="Close", x=108, y=2, w=8, h=8))
    v = asyncio.run(auto.assess(parse_line(line), targets=[el(3, "tab", "Inbox", 60, 0, w=60)]))
    assert v.action == "confirm" and v.reason == 'quits or closes: button "Close"', v
    # Full access never asks. The client still says what is there: a prompt of
    # the system is named to the user, one for a password is not pressed.
    full = AtPoint(X_BUTTON, confirmations=False)
    v = full.ordered_verdict(parse_line(line), asyncio.run(full.assess(parse_line(line))))
    assert v.action == "allow" and not v.reason and full.asked, v


def test_what_the_client_finds_at_the_point_asks_only_when_it_closes(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    for found in (None, dict(X_BUTTON, title="Minimize", id="Minimize"), dict(X_BUTTON, dialog="Save As")):
        gate = AtPoint(found)
        v = asyncio.run(gate.assess(parse_line("click 110 4")))
        assert v.action == "allow" and gate.asked, (found, v)
    # A button the table names is taken as it is: no round trip.
    gate = AtPoint(X_BUTTON)
    v = asyncio.run(gate.assess(parse_line("click 75 4"), targets=[WIN_MINIMIZE]))
    assert v.action == "allow" and not gate.asked, v
    # Lines that are not pixel clicks never ask the client.
    for line in ("press a", 'type "x"', "move 110 4", "press enter"):
        gate = AtPoint(X_BUTTON)
        asyncio.run(gate.assess(parse_line(line)))
        assert not gate.asked, line


def test_on_a_mac_the_red_button_under_a_pixel_click_asks_in_auto(monkeypatch):
    """As the Mac client answers: AX role names, no title on the red button."""
    as_brain_host(monkeypatch, "macos")
    line = parse_line("click 14 14")
    auto = AtPoint(MAC_RED, platform="macos")
    v = auto.ordered_verdict(line, asyncio.run(auto.assess(line)))
    assert v.action == "confirm" and v.reason == 'quits or closes: button "close button"', v
    full = AtPoint(MAC_RED, platform="macos", confirmations=False)
    v = full.ordered_verdict(line, asyncio.run(full.assess(line)))
    assert v.action == "allow" and not v.reason and full.asked, v
    # A listed button is taken as it is; a browser tab (a radio button) is not.
    listed = AtPoint(MAC_RED, platform="macos")
    asyncio.run(listed.assess(line, targets=[el(1, "AXButton", "Send")]))
    assert not listed.asked
    tab = AtPoint(dict(role="AXButton", label="Close", x=10, y=10, w=8, h=8), platform="macos")
    v = asyncio.run(tab.assess(line, targets=[el(1, "AXRadioButton", "Inbox")]))
    assert tab.asked and v.action == "confirm", v


def test_over_the_wire_a_click_on_an_x_the_table_leaves_out_is_asked_about(monkeypatch):
    """The live run's line, from a client with ax.hit: the brain asks what
    is under the point, and the confirmation names the button."""

    async def go():
        monkeypatch.setenv("FLICK_FAKE_ANSWERS", json.dumps({"risk": 0.5 * 4, "step_done": 1.0}))
        planner = FakeProvider(script=['click 110 4\ndone "closed"\n'])
        monkeypatch.setattr("flick.server.session.get_provider", lambda *_: planner)
        ran, asked, queried = [], [], []
        async with client(decider="fake", platform="windows") as (ws, s):
            s.capabilities.add("ax.hit")
            await send(ws, "input.text.append", text="Close the calculator.")
            async with asyncio.timeout(5):
                while True:
                    event = json.loads(await ws.recv())
                    kind, data = event["type"], event["data"]
                    if kind == "ax.query":
                        found = [X_BUTTON] if "at" in data else []
                        queried += [data["at"]] if "at" in data else []
                        await send(ws, "ax.result", query_id=data["query_id"], app=None, elements=found)
                    elif kind == "computer.commands":
                        for c in data["cmds"]:
                            ran.append(c["line"])
                            await send(
                                ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)]
                            )
                    elif kind == "confirm.request":
                        asked.append(data["summary"])
                        await send(ws, "confirm.reply", confirm_id=data["confirm_id"], approved=False)
                    elif kind == "task.updated" and data.get("state") in ("done", "failed", "stopped", "cancelled"):
                        return ran, asked, queried

    as_brain_host(monkeypatch, "windows")
    ran, asked, queried = asyncio.run(go())
    assert queried == [[110, 4]], queried
    assert asked == ['click 110 4 (button "Close Calculator")'], asked
    assert not any(r.startswith("click") for r in ran), ran


RUST = Path(__file__).resolve().parents[1] / "clients/brain/gate/src/rules.rs"


@pytest.mark.parametrize("name", ["CLOSE_NAME", "QUIT_APP_NAME", "NOT_QUIT_NAME"])
def test_the_rust_gate_uses_the_same_close_patterns(name):
    m = re.search(rf"pub const {name}: &str = (?:concat!\((.*?)\)|(r\".*?\"));", RUST.read_text(encoding="utf-8"), re.S)
    assert m, name
    rust = "".join(re.findall(r'r"(.*?)"', m.group(1) or m.group(2), re.S))
    assert rust == getattr(g, name)
