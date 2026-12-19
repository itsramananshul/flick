"""Capture diagnostics must not turn an ordinary retry into a risky action."""

import asyncio

import pytest

from brain_host import as_brain_host
from flick.brain.loop import command_status
from flick.commands import parse_line
from flick.decide.local import LocalDecider
from flick.safety.gate import SafetyGate


@pytest.fixture(autouse=True)
def mac_host(monkeypatch):
    as_brain_host(monkeypatch, "macos")


def assess(line, task, recent):
    gate = SafetyGate(LocalDecider(), platform="macos")
    return asyncio.run(gate.assess(parse_line(line), context=f"Task: {task}\nRecent: {recent}")).action


@pytest.mark.parametrize(("line", "task", "reason"), [
    ('menu "View > Settings…"', "Show the board from the other side.",
     "held: waiting for a fresh frame after the app resumed sending the screen"),
    ("drag 727 650 648 542", "Move the piece two squares forward.",
     "held: the app is not sending the screen (frame held: the focused element may be a password field)"),
])
def test_capture_retry_keeps_the_original_auto_decision(line, task, reason):
    assert assess(line, task, "") == "allow"
    assert assess(line, task, f"{line} (error: {reason})") == "confirm"
    assert assess(line, task, f"{line} ({command_status(reason)})") == "allow"


@pytest.mark.parametrize("line", [
    'menu "Edit > Delete"', 'menu "Store > Buy"', 'menu "Message > Send"',
    'menu "Account > Sign Out"', "press cmd+q", "press cmd+w",
])
def test_real_confirmation_survives_a_capture_retry(line):
    status = command_status("held: waiting for a fresh frame after the app resumed sending the screen")
    assert assess(line, "Do it", f"click 10 10 ({status})") == "confirm"
