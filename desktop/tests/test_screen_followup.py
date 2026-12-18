import pytest

from flick import talk


@pytest.mark.parametrize("text", ["Add this picture.", "Insert that image", "Rotate this shape", "Crop this photo",
                                  "Duplicate this layer", "Resize that box", "Align these objects", "Group these shapes"])
def test_screen_followup(text):
    assert talk.sort_idle(text).kind == "ignore"
    assert talk.sort_idle(text, recent_task=True).kind == "start"
    assert talk.sort_busy(text).kind in {"command", "add"}
    assert talk.sort_idle(text, recent_task=True, playing=True).kind == "ignore"
    assert talk.sort_idle(text, recent_task=True, since_talk=0.1).kind == "ignore"


@pytest.mark.parametrize("text", ["Add this picture later", "I will add this picture", "Add this to your list",
                                  "Rotate the tires", "Crop this year is good", "Insert that card now",
                                  "Duplicate the key", "Stack the files for tomorrow", "Bring the screen to the meeting"])
def test_followup_stays_out_of_conversation(text):
    assert talk.sort_idle(text, recent_task=True).kind == "ignore"
