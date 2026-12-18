"""Shortcuts written with the symbol Shift makes are the keys that make it."""

import pytest

from flick.act.keys import plain_press
from flick.commands import LineParser


def read(line):
    (cmd,) = LineParser(width=100, height=100, rewrite=plain_press).feed(line + "\n")
    return cmd


@pytest.mark.parametrize(
    "line, keys, sent",
    [
        ("press cmd+shift+>", ["cmd", "shift", "."], "press cmd+shift+."),
        ("press cmd+?", ["cmd", "shift", "/"], "press cmd+shift+/"),
        ("press ?", ["shift", "/"], "press shift+/"),
        ("press cmd+_", ["cmd", "shift", "-"], "press cmd+shift+-"),
    ],
)
def test_a_shifted_symbol(line, keys, sent):
    cmd = read(line)
    assert (cmd.args["keys"], cmd.raw) == (keys, sent)


@pytest.mark.parametrize("line", ["press cmd++", "press cmd+shift+t", "press a", "press return"])
def test_other_keys_go_as_written(line):
    assert read(line).raw == line


def test_a_buttons_label_is_not_read_as_keys():
    for line in ('press #8 "+"', 'press #8 "C++"', 'press #8 "A+"'):
        assert plain_press(line) == line


def test_the_plus_key_alone_can_be_pressed():
    assert plain_press("press +") == "press shift+="
