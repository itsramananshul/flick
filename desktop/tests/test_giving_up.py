"""A done that says the task was not possible is sent back once, so that one
failed way is not the end of it; a refusal is never worked around."""

import asyncio

import pytest

from flick.brain.loop import GAVE_UP
from flick.decide.fake import FakeDecider
from flick.safety.gate import Verdict
from test_done_after_pixels import live


def test_a_give_up_is_asked_once_for_another_way():
    brain, provider = live(['press a\ndone "I couldn\'t change the colour."\n', 'press b\ndone "It is blue."\n'])
    result = asyncio.run(brain.run("make it blue"))
    assert (result.status, result.summary) == ("done", "It is blue.")
    assert "One way that failed is not the end" in provider.calls[1]["messages"][1].content


def test_a_give_up_said_beside_the_done_counts_too():
    """Live: say "I couldn't apply the red", done "The title is still black"."""
    no = 'drag 1 1 9 9\nsay "I couldn\'t apply the red."\ndone "The title is still black."\n'
    brain, provider = live([no, 'press b\ndone "It is red."\n', 'done "It is red."\n'], early_done_threshold=None)
    result = asyncio.run(brain.run("make the title red"))
    assert (result.status, result.summary, brain.said) == ("done", "It is red.", [])
    assert "One way that failed is not the end" in provider.calls[1]["messages"][1].content


def test_a_second_give_up_is_taken():
    brain, provider = live(['press a\ndone "Unable to do it."\n', 'done "Unable to do it."\n'])
    assert asyncio.run(brain.run("make it blue")).summary == "Unable to do it."
    assert len(provider.calls) == 2


def test_a_refused_step_is_not_worked_around():
    brain, provider = live(['click 100 100\n', 'done "I can\'t press that: it was refused."\n'], decider=FakeDecider({"risk": 0, "step_done": 0.1}))
    final = brain.gate.finalize

    async def deny(cmd, *a, **k):
        return Verdict("deny", "the user said no") if cmd.verb == "click" else await final(cmd, *a, **k)

    brain.gate.finalize = deny
    result = asyncio.run(brain.run("delete it"))
    assert result.status != "done" or len(provider.calls) == 2
    assert brain._gave_up, "a denied line: no other way is asked for"


@pytest.mark.parametrize("text", ["I couldn't", "could not", "cannot", "can't", "can’t", "unable to", "wasn't able", "isn't possible"])
def test_the_words_of_giving_up(text):
    assert GAVE_UP.search(text)


@pytest.mark.parametrize("text", ["Opened Cannon", "Drew the can", "Turned it blue", "Wrote a note"])
def test_other_words_are_not(text):
    assert not GAVE_UP.search(text)


def test_giving_up_asks_for_the_stronger_model():
    brain, provider = live(['press a\ndone "I couldn\'t do it."\n', 'press b\ndone "Done."\n'])
    asked = []
    provider.stronger = lambda: asked.append(1) or True
    asyncio.run(brain.run("make it blue"))
    assert asked == [1]


@pytest.mark.parametrize("with_say", [True, False])
@pytest.mark.parametrize("refusal", [True, False])
def test_answer_once_after_retrying_only_a_refusal(with_say, refusal):
    words = "Pass me the salt." if refusal else "What is the capital of Peru?"
    reply = "I can't physically pass you the salt." if refusal else "The capital of Peru is Lima."
    lines = (f'say "{reply}"\n' if with_say else "") + f'done "{reply}"\n'
    brain, provider = live([lines, lines])
    brain.cfg.verify_done = True
    escalated = []
    provider.stronger = lambda: escalated.append(True) or True
    result = asyncio.run(brain.run(words))
    assert (result.status, result.summary) == ("done", reply)
    assert len(provider.calls) == 1 + int(refusal)
    assert escalated == ([True] if refusal else [])
    assert brain.said + ([result.reply] if result.reply else []) == [reply]


def test_stronger_model_can_act_after_an_unattempted_rename():
    reply = "I can't rename this file."
    brain, provider = live([f'say "{reply}"\ndone "{reply}"\n',
                            'press f2\ntype "notes"\npress return\ndone "Renamed to notes."\n',
                            'done "Renamed to notes."\n'], early_done_threshold=None)
    escalated = []
    provider.stronger = lambda: escalated.append(True) or True
    result = asyncio.run(brain.run("Rename this file to notes"))
    assert escalated == [True] and brain._tried
    assert (result.status, result.summary) == ("done", "Renamed to notes.")
    assert brain.said == [] and not result.reply


@pytest.mark.parametrize("claim", ["Opened Mail.", "I sent it.", "The file was deleted.", "I can’t check, but I saved it."])
def test_claim_without_action_still_requires_verification(claim):
    from test_brain import make
    brain, *_ = make(f'say "{claim}"\ndone "{claim}"\n', dry_run=False, max_turns=1,
                     decider=FakeDecider({"risk": 0, "step_done": 0.1}))
    result = asyncio.run(brain.run("Did you handle this?"))
    assert result.status == "unverified" and not result.reply
