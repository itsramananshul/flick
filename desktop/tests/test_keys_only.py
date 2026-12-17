"""A task for a number of moves sticks to the arrow keys once the moves began.

Live on Windows: asked for 30 moves of 2048, the planner pressed the game's
New Game element mid-game and the score went back to zero."""

import asyncio

import pytest
from brain_host import as_brain_host
from test_brain import make

from flick.brain.prompt import _PROMPTS, keys_only

PLAYING = ["click 640 400 (ok)", "press down (ok)", "press left (ok)"]


@pytest.mark.parametrize("task", ["play 2048: 30 moves", "Play thirty moves of 2048", "make 5 more moves"])
def test_once_the_moves_began_only_arrow_keys_run(task):
    assert keys_only(task, PLAYING, "el_press")
    assert keys_only(task, PLAYING, "click")
    assert keys_only(task, PLAYING, "type")
    assert keys_only(task, PLAYING, "press", ["control", "r"])  # a reload restarts the game too
    assert keys_only(task, PLAYING, "press", ["f5"])
    assert not keys_only(task, PLAYING, "press", ["up"])
    for quiet in ("wait", "say", "done", "note", "inspect"):
        assert not keys_only(task, PLAYING, quiet)


def test_a_click_to_focus_the_game_before_the_first_move_is_fine():
    assert not keys_only("play 2048: 30 moves", ["click 640 400 (ok)"], "click")
    assert not keys_only("play 2048: 30 moves", [], "el_press")


@pytest.mark.parametrize("task", ["play 2048", "open the game and start a new game", "move the file to Documents"])
def test_other_tasks_are_not_limited(task):
    assert not keys_only(task, PLAYING, "el_press")
    assert not keys_only(task, PLAYING, "click")


def test_every_platform_is_told_to_play_the_moves_with_the_arrow_keys():
    assert all("arrow keys only" in p for p in _PROMPTS.values())


def test_a_new_game_click_is_skipped_mid_game_on_windows(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    scripts = ["press down\npress left\n", "click 640 120\npress up\n", 'done "played"\n']
    brain, provider, backend, _ = make(
        scripts, platform="windows", dry_run=False, app_response_timeout_s=0.01, early_done_threshold=None, max_turns=6
    )
    result = asyncio.run(brain.run("play 2048: 3 moves"))
    assert result.status == "done"
    assert "click 640 120 (skipped: the moves are played with the arrow keys only)" in brain.confirmed
    assert "press up (ok)" in brain.confirmed
