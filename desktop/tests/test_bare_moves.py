"""A second turn of bare pointer moves does not run: the model is told to click.

Live: asked to click something, the model spent three turns (13 s) writing
only `move X Y`, hunting with the pointer and never clicking."""

import asyncio

from flick.brain.loop import BARE_MOVE_HINT
from test_brain import _clicks, _live, _screen_moves_after_each_action


def _moves(backend):
    return sum(e.kind == "mouse_move" for e in backend.posted)


def test_a_second_turn_of_bare_moves_is_skipped_and_the_model_told_to_click():
    scripts = ["move 445 515\n", "move 83 627\n", "click 83 627\n", 'done "clicked"\n']
    brain, provider, backend, _ = _live(scripts, max_turns=4)
    _screen_moves_after_each_action(brain)
    asyncio.run(brain.run("click the play button"))
    feedback = provider.calls[2]["messages"][1].content
    assert BARE_MOVE_HINT in feedback
    assert "move 83 627 (skipped: a bare move does nothing)" in feedback
    assert _clicks(backend) == 1


def test_moves_after_a_click_still_run():
    scripts = ["click 10 10\n", "move 83 627\n", 'done "hovered"\n']
    brain, provider, backend, _ = _live(scripts, max_turns=3)
    _screen_moves_after_each_action(brain)
    asyncio.run(brain.run("hover the menu"))
    assert all(BARE_MOVE_HINT not in c["messages"][1].content for c in provider.calls)


def test_moves_with_the_mouse_held_draw_as_before():
    scripts = ["hold mouse left\nmove 10 10\n", "move 20 20\nmove 30 30\n", "release mouse\n", 'done "drawn"\n']
    brain, provider, backend, _ = _live(scripts, max_turns=4)
    _screen_moves_after_each_action(brain)
    asyncio.run(brain.run("draw a line in the canvas"))
    assert all(BARE_MOVE_HINT not in c["messages"][1].content for c in provider.calls)



def test_a_move_folds_into_the_click_after_it():
    scripts = ["move 445 515\nclick 83 627\n", 'done "clicked"\n']
    brain, provider, backend, _ = _live(scripts, max_turns=2)
    _screen_moves_after_each_action(brain)
    asyncio.run(brain.run("click the play button"))
    assert _clicks(backend) == 1
    assert not any(c.startswith("move 445 515") for c in brain.confirmed)
    assert all(BARE_MOVE_HINT not in c["messages"][1].content for c in provider.calls)


def test_a_move_before_anything_else_still_runs_first():
    scripts = ['move 445 515\ntype "hi"\nmove 83 627\n', 'done "hovered"\n']
    brain, provider, backend, _ = _live(scripts, max_turns=2)
    _screen_moves_after_each_action(brain)
    asyncio.run(brain.run("hover the menu"))
    ran = [c.split(" (")[0] for c in brain.confirmed]
    assert ran[:3] == ["move 445 515", 'type "hi"', "move 83 627"]
