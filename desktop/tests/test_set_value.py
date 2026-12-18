"""`set #N "0:12"`: a slider, a timeline or a volume control at a value (capability `set`)."""

import pytest

from flick.brain.prompt import system_prompt
from flick.commands import Command, parse_line
from flick.server.dispatch import recoverable
from flick.ways import steps

SLIDER = {"n": 3, "role": "AXSlider", "title": "Playhead", "value": "0"}
TABLE = {3: SLIDER}


def parse(text):
    class Table(dict):
        table = "t1"

    return parse_line(text, width=1000, height=800, elements=Table(TABLE))


@pytest.mark.parametrize("value", ["0:12", "1:02:03.5", "35%", "35 %", "7", "-3.5", "0,5"])
def test_a_time_a_percentage_or_a_number(value):
    cmd = parse(f'set #3 "{value}"')
    assert isinstance(cmd, Command) and cmd.verb == "el_set" and cmd.args["text"] == value and cmd.args["el"] == 3
    assert cmd.line == f'set #3 "{value}"' if hasattr(cmd, "line") else cmd.as_written == f'set #3 "{value}"'


@pytest.mark.parametrize("line", ['set #3 "loud"', "set #3", 'set #3 "1:2:3:4"', 'set #3 "1; rm"', 'set #9 "5"'])
def test_anything_else_is_refused(line):
    assert not isinstance(parse(line), Command)


def test_prose_is_no_command():
    assert parse("set the volume to 5") is None


def test_offered_only_to_a_client_that_can():
    assert 'set #N "0:12"' not in system_prompt(app_client=True, elements=True)
    assert 'set #N "0:12"' in system_prompt(app_client=True, elements=True, sets=True)
    assert 'set #N "0:12"' not in system_prompt(app_client=True, sets=True)  # no table, no ids


def test_a_refusal_goes_back_to_the_model():
    for error in ("set_no_range", "set_failed", "set_out_of_range: it is at 3 (it runs from 0 to 63.4)"):
        assert recoverable(error, "drive")


def test_a_way_keeps_the_control_and_not_the_value():
    assert steps([parse('set #3 "0:12"')]) == ['set "Playhead"']
