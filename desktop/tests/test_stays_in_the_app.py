"""A request about an app does not become a setting of the whole computer, and
the system's own prompts are left to the user."""

import asyncio

import pytest

from brain_host import as_brain_host
from flick.commands import parse_line
from flick.decide.fake import FakeDecider
from flick.safety.gate import SafetyGate
from test_brain import make

DOWNLOADED = "“Editor” is an app downloaded from the Internet. Are you sure you want to open it?"


@pytest.fixture(autouse=True)
def mac(monkeypatch):
    as_brain_host(monkeypatch, "macos")


def live(scripts, front="Editor", platform="macos"):
    brain, provider, backend, _ = make(scripts, verify_done=False, max_turns=6, platform=platform)
    brain.cfg.dry_run = False
    brain.frontmost_app = lambda: front
    ran = []

    async def execute(cmd, frame):
        from flick.act.executor import ExecResult

        ran.append(cmd.raw)
        app = cmd.args["text"] if cmd.verb == "open" else None
        return ExecResult(cmd, posted_t=brain.clock.now(), opened_app=app)

    brain.executor.execute = execute
    return brain, provider, ran


@pytest.mark.parametrize("platform, name", [("macos", "System Settings"), ("windows", "Settings")])
def test_the_systems_settings_are_not_opened_for_a_request_about_the_app(monkeypatch, platform, name):
    as_brain_host(monkeypatch, platform)
    brain, provider, ran = live([f'open "{name}"\nclick 5 5\n', 'say "Which app do you mean?"\n'], platform=platform)
    result = asyncio.run(brain.run("change the colour theme to a light one"))
    assert ran == ['say "Which app do you mean?"'], "neither the settings nor the click after them"
    assert result.status == "asked"
    told = provider.calls[1]["messages"][1].content
    assert "named neither the computer nor a system setting" in told and "'Editor'" in told


@pytest.mark.parametrize("task", ["turn on dark mode", "open System Settings", "make the Mac's text bigger", "turn off Bluetooth"])
def test_a_request_about_the_computer_opens_them(task):
    brain, _, ran = live(['open "System Settings"\ndone "ok"\n'])
    asyncio.run(brain.run(task))
    assert ran[0] == 'open "System Settings"'


def test_it_is_asked_once_so_another_language_still_works():
    brain, _, ran = live(['open "System Settings"\n', 'open "System Settings"\ndone "ok"\n'])
    asyncio.run(brain.run("schalte den dunklen Modus ein"))
    assert ran[0] == 'open "System Settings"'


def test_arriving_there_another_way_is_held_too():
    from types import SimpleNamespace

    brain, _, _ = live(["done"])
    brain.task = "change the theme"
    brain._settings_at_start = False
    dock = {"role": "AXDockItem", "title": "System Settings", "x": 680, "y": 640, "w": 40, "h": 40}
    brain.table = SimpleNamespace(elements={7: dock})
    assert brain._leaves_for_settings(parse_line("click 699 664"))
    assert not brain._leaves_for_settings(parse_line("click 300 300"))
    brain.frontmost_app = lambda: "System Settings"
    assert brain._leaves_for_settings(parse_line("click 300 300")), "opened some other way"
    assert not brain._leaves_for_settings(parse_line('open "Editor"'))
    brain._settings_at_start = True
    assert not brain._leaves_for_settings(parse_line("click 300 300")), "the user was in them"


def test_an_app_that_did_not_come_forward_is_said_once():
    brain, provider, _ = live(['open "Editor"\n', "wait 10\n", 'say "macOS asks whether to open it. Is that all right?"\n'], front="Finder")

    asyncio.run(brain.run("in Editor rename add to total"))
    second, third = (c["messages"][1].content for c in provider.calls[1:3])
    assert '"Editor" is not in front' in second and "for the user to answer" in second
    assert "for the user to answer" not in third.split("Feedback", 1)[-1]


class AtPoint(SafetyGate):
    def __init__(self, found, **kw):
        super().__init__(FakeDecider({"risk": 0}), platform="macos", **kw)
        self.found = found

    async def target_at(self, x, y):
        return self.found


def verdict(gate, line="click 690 362"):
    return gate.ordered_verdict(parse_line(line), asyncio.run(gate.assess(parse_line(line))))


def test_a_button_of_the_systems_prompt_asks():
    button = dict(role="AXButton", title="Open", x=680, y=350, w=90, h=24, system=True, dialog=DOWNLOADED)
    v = verdict(AtPoint(button))
    assert v.action == "confirm" and 'a prompt of the system: button "Open"' in v.reason and "downloaded" in v.reason
    assert verdict(AtPoint(dict(button, dialog=""))).action == "confirm", "also when its text cannot be read"
    assert verdict(AtPoint(dict(button, title="Cancel"))).action == "allow"
    assert verdict(AtPoint({k: v for k, v in button.items() if k != "system"})).action == "allow", "an app's own button"
