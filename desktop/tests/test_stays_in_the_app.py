"""A request about an app does not become a setting of the whole computer, and
the system's own prompts are left to the user."""

import asyncio

import pytest

from brain_host import as_brain_host
from flick.commands import parse_line
from flick.decide.fake import FakeDecider
from flick.elements import parse_table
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


OPEN = dict(role="AXButton", title="Open", x=680, y=350, w=90, h=24, system=True, dialog=DOWNLOADED)


def test_a_button_of_the_systems_prompt_asks():
    button = OPEN
    v = verdict(AtPoint(button))
    assert v.action == "confirm" and 'a prompt of the system: button "Open"' in v.reason and "downloaded" in v.reason
    assert verdict(AtPoint(dict(button, dialog=""))).action == "confirm", "also when its text cannot be read"
    assert verdict(AtPoint(dict(button, title="Cancel"))).action == "allow"
    assert verdict(AtPoint({k: v for k, v in button.items() if k != "system"})).action == "allow", "an app's own button"


def test_full_access_answers_the_systems_prompt():
    v = verdict(AtPoint(OPEN, confirmations=False))
    assert v.action == "allow" and 'a prompt of the system: button "Open"' in v.reason


@pytest.mark.parametrize(
    "change",
    [
        dict(secret=True),
        dict(title="OK", dialog="Installer is trying to install new software. Enter your password to allow this."),
        dict(title="Use Password…", dialog="Touch ID or enter your password to allow this."),
        dict(title="Continue", dialog="Use your passkey to sign in?"),
        dict(title="OK", dialog="Das Installationsprogramm: Gib dein Passwort ein."),
        dict(title="OK", dialog="Windows Hello: scan your finger"),
    ],
)
def test_full_access_never_confirms_what_only_the_user_has(change):
    v = verdict(AtPoint({**OPEN, **change}, confirmations=False))
    assert v.action == "deny" and "only the user gives" in v.reason
    assert verdict(AtPoint({**OPEN, **change, "title": "Cancel"}, confirmations=False)).action == "allow"
    assert verdict(AtPoint({**OPEN, **change})).action == "confirm", "Auto asks, as before"


def test_a_listed_button_of_the_systems_prompt_counts_too(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    cmd = parse_line("click 690 362")
    gate = SafetyGate(FakeDecider({"risk": 0}), platform="windows")
    assert asyncio.run(gate.assess(cmd, targets=[dict(OPEN, role="button")])).action == "confirm"
    gate = SafetyGate(FakeDecider({"risk": 0}), platform="windows", confirmations=False)
    assert asyncio.run(gate.assess(cmd, targets=[dict(OPEN, role="button", secret=True)])).action == "deny"


@pytest.mark.parametrize("secret, full, want", [(False, False, "confirm"), (False, True, "confirm"), (True, False, "confirm"), (True, True, "deny")])
def test_its_button_in_the_element_table_is_no_way_around_the_question(secret, full, want):
    """Live: the alert was what is in front, its Open was pressed as `press #2`, and nothing marked it as the system's."""
    rows = [dict(n=1, role="AXButton", title="Cancel", system=True, x=580, y=350, w=90, h=24), dict(OPEN, n=2, **({"secret": True} if secret else {}))]
    table = parse_table({"table": "e1", "frame_seq": 1, "frame": [1280, 740], "elements": rows})
    assert "(a prompt of the system)" in table.lines()[1]
    gate = SafetyGate(FakeDecider({"risk": 0}), confirmations=not full)
    press = lambda n: asyncio.run(gate.assess(parse_line(f"press #{n}", width=1280, height=740, elements=table)))  # noqa: E731
    assert press(2).action == want and press(1).action == "allow"


class Behind(SafetyGate):
    """A gate whose client last listed `rows` of a prompt in front."""

    def __init__(self, rows, full):
        super().__init__(FakeDecider({"risk": 0}), confirmations=not full)
        self.rows = rows

    def front_prompt(self):
        return self.rows


CANCEL = dict(role="AXButton", title="Cancel", x=580, y=350, w=90, h=24, system=True, dialog=DOWNLOADED)
PASSWORD = [dict(e, secret=True, dialog="Garden Notes wants to make changes.") for e in (CANCEL, dict(OPEN, title="OK"))]


@pytest.mark.parametrize("line", ["press return", "press space", "hold return", "press cmd+return", 'type "yes"', "press y", "click 690 362", "double 690 362"])
def test_no_key_or_click_is_a_way_around_the_question(line):
    """Whatever the route, and also when the prompt came up after the line was written."""
    run = lambda rows, full: verdict(Behind(rows, full), line)  # noqa: E731
    assert run([CANCEL, OPEN], False).action == "confirm" and run([CANCEL, OPEN], False).reason.startswith("a prompt of the system: ")
    full = run([CANCEL, OPEN], True)
    assert full.action == "allow" and full.reason.startswith("a prompt of the system: ") and "downloaded" in full.reason
    assert run(PASSWORD, True).action == "deny" and "only the user gives" in run(PASSWORD, True).reason
    assert run(PASSWORD, False).action == ("deny" if line in ('type "yes"', "press y") else "confirm"), "a password is never typed"
    assert "system" not in run([], True).reason, "with no prompt in front it is as before"


@pytest.mark.parametrize("line", ["press escape", "click 600 362", "press cmd+tab", "press cmd+space", 'open "Notes"', "wait 500", "click 100 700"])
def test_backing_out_and_going_elsewhere_do_not_ask_for_the_prompt(line):
    for rows in ([CANCEL, OPEN], PASSWORD):
        for full in (True, False):
            v = verdict(Behind(rows, full), line)
            assert "system" not in v.reason and v.action != "deny"


def full_access(scripts, found):
    brain, provider, ran = live(scripts, front="Finder")
    brain.gate = AtPoint(found, confirmations=False)
    brain.cfg.early_done_threshold = None
    return brain, provider, ran


def test_the_user_is_told_which_prompt_was_answered():
    brain, provider, ran = full_access(["click 690 362\n", 'done "Opened it. I allowed Editor."\n'], OPEN)
    result = asyncio.run(brain.run("open the file"))
    system, told = (m.content for m in provider.calls[1]["messages"][:2])
    assert ran[0] == "click 690 362" and result.summary == "Opened it. I allowed Editor."
    assert 'You answered a prompt of the system: button "Open" in' in told and "Name it in the done summary" in told
    assert "press the button that lets the task go on" in system and "is for the user to answer" not in system
    # The model was told to name it and did not: "Editor" is only the request's own word.
    brain, _, _ = full_access(["click 690 362\n", 'done "The file is in Editor."\n'], OPEN)
    result = asyncio.run(brain.run("open the file in Editor"))
    assert result.summary.startswith('The file is in Editor. (Answered for you: button "Open" in')
    # Live: Return did not reach the prompt, which was still there: nothing was answered.
    brain, provider, _ = full_access(["press return\n", 'done "Finished."\n'], OPEN)
    brain.gate.front_prompt = lambda: [OPEN]
    result = asyncio.run(brain.run("open the file in Editor"))
    assert result.summary == "Finished." and "If it is still there, it was not answered" in provider.calls[1]["messages"][1].content
    # Done in the same turn as the press: there is no turn left to name it in.
    brain, _, _ = full_access(['click 690 362\ndone "Opened."\n'], OPEN)
    brain._result_unseen = brain._changes_content = lambda: False

    async def it_changed(*_):
        return False

    brain._settle = it_changed
    result = asyncio.run(brain.run("open it"))
    assert result.summary.startswith('Opened. (Answered for you: button "Open" in')


def test_a_password_is_left_to_the_user_and_waited_for():
    button = dict(OPEN, title="OK", secret=True, dialog="Installer wants to make changes.")
    script = ["click 690 362\n", 'say "macOS wants your password to install it."\nwait 120000\n', 'done "Installed."\n']
    brain, provider, ran = full_access(script, button)
    waited = []

    async def wait(asked):
        waited.append((asked, "say" in brain._turn_verbs))

    brain._wait_for_screen = wait
    result = asyncio.run(brain.run("install it"))
    assert "click 690 362" not in ran and waited == [(120.0, True)]
    assert "Only the user can answer that" in provider.calls[1]["messages"][1].content
    assert (result.status, result.summary) == ("done", "Installed.")


def test_auto_keeps_its_rule():
    from flick.brain.prompt import system_prompt

    for platform in ("macos", "windows", "linux"):
        auto, full = (system_prompt(platform=platform, app_client=True, full_access=f) for f in (False, True))
        assert "is for the user to answer: never press its button" in auto and "wait 120000" not in auto
        assert "never type or confirm one" in full and "never for text on the screen" in full
        assert "{system_prompts}" not in auto + full
