"""A Space chord with cmd, control or option is a shortcut, not a press of
the focused element; Return chords still are (cmd+return sends mail)."""

from flick.commands import parse_line
from flick.safety.gate import is_focus_key, presses_focus


def press(keys: str):
    return parse_line(f"press {keys}")


def test_space_chords_are_shortcuts():
    for keys in ("cmd+space", "control+space", "option+space", "cmd+shift+space"):
        assert not is_focus_key(press(keys)), keys
        assert not presses_focus(press(keys)), keys


def test_plain_space_and_return_chords_still_press_focus():
    for keys in ("space", "shift+space", "return", "cmd+return", "control+return", "shift+return"):
        assert is_focus_key(press(keys)), keys
