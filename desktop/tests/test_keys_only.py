"""A task for a number of moves sticks to the arrow keys once the moves began.

Live on Windows: asked for 30 moves of 2048, the planner pressed the game's
New Game element mid-game and the score went back to zero."""

import asyncio
import json

import pytest
from brain_host import as_brain_host
from test_brain import DISPLAY, _screen_moves_after_each_action, make
from test_gate_preview import run_task, turns

from flick.brain import loop
from flick.types import Frame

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
    assert not keys_only(task, PLAYING, "press", ["escape"])  # closes a popup, never restarts the game
    for quiet in ("wait", "say", "done", "note", "inspect"):
        assert not keys_only(task, PLAYING, quiet)


def test_a_click_to_focus_the_game_before_the_first_move_is_fine():
    assert not keys_only("play 2048: 30 moves", ["click 640 400 (ok)"], "click")
    assert not keys_only("play 2048: 30 moves", [], "el_press")


def test_arrows_that_changed_nothing_have_not_begun_the_moves():
    # Live on the Mac: 2048's welcome popup took the first 12 arrows; its close button must still run.
    assert not keys_only("play 2048: 30 moves", PLAYING, "el_press", landed=False)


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
    _screen_moves_after_each_action(brain)
    result = asyncio.run(brain.run("play 2048: 3 moves"))
    assert result.status == "done"
    assert "click 640 120 (skipped: the moves are played with the arrow keys only)" in brain.confirmed
    assert "press up (ok)" in brain.confirmed


def test_a_popup_that_took_the_first_arrows_can_still_be_closed(monkeypatch):
    as_brain_host(monkeypatch, "windows")
    scripts = ["press down\npress left\n", "click 640 120\npress up\n", 'done "played"\n']
    brain, provider, backend, _ = make(
        scripts, platform="windows", dry_run=False, app_response_timeout_s=0.01, early_done_threshold=None, max_turns=6
    )
    result = asyncio.run(brain.run("play 2048: 3 moves"))  # the screen never changes: the arrows did nothing
    assert result.status == "done"
    assert "click 640 120 (ok)" in brain.confirmed


def test_an_ad_playing_beside_the_game_does_not_begin_the_moves(monkeypatch):
    # Live on the Mac: an ad beside the board kept changing while 2048's
    # welcome popup took the arrows; the close button was still refused.
    as_brain_host(monkeypatch, "windows")
    scripts = ["press down\npress left\n", "click 640 120\npress up\n", 'done "played"\n']
    brain, provider, backend, _ = make(
        scripts, platform="windows", dry_run=False, app_response_timeout_s=0.01, early_done_threshold=None, max_turns=6
    )
    brain._changing_areas = [[1000, 500, 200, 150]]  # seen changing on its own while the turn was planned
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        ad = Frame(b"\xff\xd8ad" + bytes([brain.ring.seq]), 1280, 831, brain.ring.newest().t, display=DISPLAY)
        ad.meta["changed_rect"] = [1010, 510, 100, 100]
        brain.ring.push(ad)
        return res

    brain.executor.execute = execute
    result = asyncio.run(brain.run("play 2048: 3 moves"))
    assert result.status == "done"
    assert "click 640 120 (ok)" in brain.confirmed


def test_in_the_app_a_skipped_click_does_not_stop_the_task(monkeypatch):
    # Live on the Mac: the session took the skip for a refusal and stopped
    # the task ("command failed or denied") before the turn's arrow keys.
    monkeypatch.setattr(loop, "keys_only", lambda task, confirmed, verb, keys=(), landed=True: verb == "click")
    turns(monkeypatch, ["click 4 6", "press down"])
    seen, _ = asyncio.run(run_task())
    sent = [c for e in seen if e["type"] == "computer.commands" for c in e["data"]["cmds"]]
    assert any("down" in json.dumps(c) for c in sent)  # the arrow key after the skipped click went out
    assert not any("click" in json.dumps(c) for c in sent)
    states = [e["data"].get("state") for e in seen if e["type"] == "task.updated"]
    assert states[-1] == "done"


def test_the_move_count_starts_again_after_the_popup_is_closed():
    # Live on the Mac: 2048's welcome popup took the first 12 arrows; the
    # planner counted them and stopped 12 moves short of 30.
    from flick.brain.prompt import key_presses

    confirmed = ["press down (ok)"] * 12 + ['press #16 "" (ok)'] + ["press left (ok)"] * 5 + ['note "x" (ok)']
    count = key_presses(confirmed)
    assert count.startswith('Key presses that ran after press #16 "": 5 (left 5)')
    assert "the 12 before it may not have reached the game" in count
    # A skipped click changed nothing: the count goes on.
    skipped = ["press up (ok)"] * 3 + ["click 4 5 (skipped: the moves are played with the arrow keys only)"]
    assert key_presses(skipped + ["press up (ok)"]) == "Key presses that ran in this task: 4 (up 4)"
