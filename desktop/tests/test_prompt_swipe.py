"""The prompt tells the model how to swipe a carousel.

Windows, Chrome, apple.com/iphone, "swipe the carousel left, then swipe it
back right": the model dragged the mouse across the carousel, which does not
move it (web carousels follow a touch or a sideways wheel, not a mouse drag),
then wrote done without seeing the result. A sideways scroll at a point on
the carousel moves it one item each way.
"""

import pytest

from flick.brain.prompt import system_prompt


@pytest.mark.parametrize("platform", ["macos", "windows", "linux"])
def test_a_swipe_is_a_sideways_scroll_on_the_carousel(platform):
    prompt = system_prompt(platform=platform)
    assert "To swipe a carousel or photo gallery, scroll sideways at a point on it" in prompt
    assert "DX > 0 shows the next item" in prompt
