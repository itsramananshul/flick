"""Text that is pressed by what it says, and a done after a line that never ran."""

import asyncio

from flick.commands import Command, LineParser, Rejected, element_by_name, element_describe, element_name, element_names
from flick.decide.fake import FakeDecider
from flick.safety.gate import SafetyGate
from test_brain import make

ITEM = {"role": "AXStaticText", "value": "Black & White...", "enabled": True, "rect": [10, 10, 90, 16]}
FIELD = {"role": "AXTextField", "value": "Delete everything", "enabled": True, "rect": [10, 40, 90, 16]}


def parse(line, table):
    [p] = LineParser(width=1280, height=800, elements=table).feed(line + "\n")
    return p


def test_text_goes_by_what_it_says():
    assert element_names(ITEM) == ["Black & White..."]
    assert element_describe(ITEM) == 'statictext "Black & White..."'
    p = parse('press #7 "Black & White..."', {7: ITEM})
    assert isinstance(p, Command) and p.args["el"] == 7
    assert element_by_name({7: ITEM, 8: FIELD}, "black & white...") == 7


def test_what_is_typed_in_a_field_is_not_its_name():
    assert element_name(FIELD) == "" and element_names(FIELD) == []
    assert element_by_name({8: FIELD}, "Delete everything") is None  # never found by the user's own text
    # The table shows the value, so the model may say it back for that id.
    assert isinstance(parse('press #8 "Delete everything"', {8: FIELD}), Command)


def test_risky_text_is_judged_like_a_button_of_that_name():
    delete = {**ITEM, "value": "Delete account"}
    cmd = parse("press #1", {1: delete})
    assert "Delete account" in SafetyGate.floor(cmd, "", [delete])
    # A paragraph that mentions the word is not a control of that name.
    story = {**ITEM, "value": "You can delete your account at any time from the settings page of this site."}
    assert SafetyGate.floor(parse("press #1", {1: story}), "", [story]) == ""


def test_done_after_a_line_that_never_ran_is_refused():
    scripts = ['press #93 "Gone"\ndone "pressed it"\n', 'done "it was already fine"\n']
    brain, provider, _, _ = make(scripts, decider=FakeDecider({"risk": 0, "step_done": 0.9}))
    result = asyncio.run(brain.run("press it"))
    assert len(provider.calls) == 2
    told = provider.calls[1]["messages"][1].content
    assert "this never ran" in told and "#93" in told
    assert result.status == "done" and result.summary == "it was already fine"


def test_claiming_done_over_missed_lines_ends_unverified():
    brain, provider, _, _ = make('press #93 "Gone"\ndone "pressed it"\n', max_turns=9)
    result = asyncio.run(brain.run("press it"))
    assert result.status == "unverified" and "did not run" in result.error
    assert len(provider.calls) == 3


def test_a_badly_written_say_does_not_hold_up_done():
    brain, provider, _, _ = make('say\ndone "answered"\n')
    assert asyncio.run(brain.run("t")).status == "done"
    assert len(provider.calls) == 1


def test_rejected_is_still_reported_for_a_wrong_name():
    assert isinstance(parse('press #7 "Sepia"', {7: ITEM}), Rejected)
