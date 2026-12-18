"""`find "what"`: a moment in a video by what can be seen (server/moments.py, server/seek.py)."""

import asyncio
import base64
import json
import re
from io import BytesIO

import pytest
from PIL import Image

from flick.brain.prompt import system_prompt
from flick.commands import Command, grid_to_frame, parse_line
from flick.config import Config
from flick.providers.chatgpt import PlanTask
from flick.server import moments, seek
from flick.server.session import Session

LENGTH, SHOWN = 120.0, (61.3, 70.0)  # it can be seen from 61.3 to 70 s


def picture(red):
    buf = BytesIO()
    Image.new("RGB", (64, 36), "red" if red else "gray").save(buf, "JPEG")
    return buf.getvalue()


async def look(start, end, count, edge=320, distinct=False):
    at = [start] if start == end else [start + (i + 0.5) * (end - start) / count for i in range(count)]
    return [(t, picture(SHOWN[0] <= t < SHOWN[1])) for t in at]


def model(asked, sure=True):
    """A model that sees red, also on the sheets."""

    async def ask(system, question, pictures):
        asked.append(question)
        if question.startswith("Does"):
            r, g, _ = Image.open(BytesIO(pictures[0].jpeg)).convert("RGB").getpixel((20, 20))
            return f'done "{{\\"yes\\": {"true" if r > 200 and g < 90 and sure else "false"}, \\"what\\": \\"a red wall\\"}}"'
        n = int(re.search(r"1 to (\d+)", question)[1])
        shows = []
        for i in range(n):
            sheet = Image.open(BytesIO(pictures[i // 16].jpeg)).convert("RGB")
            r, g, _ = sheet.getpixel((i % 4 * 68 + 60, i % 16 // 4 * 40 + 32))
            if r > 200 and g < 90:
                shows.append(i + 1)
        return json.dumps({"shows": shows, "maybe": []})

    return ask


def test_the_first_moment_to_a_fifth_of_a_second():
    asked = []
    found = asyncio.run(moments.find(model(asked), look, "a red wall", LENGTH))
    assert 0 <= found.at - SHOWN[0] <= moments.NEAR_S
    assert found.what == "a red wall" and not found.also and len(asked) <= 5


def test_not_there_is_said_with_what_was_looked_at():
    asked = []

    async def nothing(start, end, count, edge=320, distinct=False):
        return [(t, picture(False)) for t, _ in await look(start, end, count)]

    found = asyncio.run(moments.find(model(asked), nothing, "a red wall", LENGTH))
    assert found.at is None and found.looked == moments.WHOLE and len(asked) == 1
    said = seek.told("a red wall", found, LENGTH)
    assert "not seen in 48 pictures" in said and "2.5 s apart" in said


def test_a_small_picture_that_deceives_is_no_find():
    assert asyncio.run(moments.find(model([], sure=False), look, "a red wall", LENGTH)).at is None


def test_a_small_picture_taken_for_it_does_not_move_the_moment():
    """Live: on the second sheet the model also named six pictures of another man, from before."""
    sees, first = model([]), []

    async def ask(system, question, pictures):
        got = await sees(system, question, pictures)
        if not question.startswith("Does") and "1 to 16" in question and not first:
            first.append(got)
            return json.dumps({"shows": [1, 2, 3, *json.loads(got)["shows"]]})
        return got

    found = asyncio.run(moments.find(ask, look, "a red wall", LENGTH))
    assert first and 0 <= found.at - SHOWN[0] <= moments.NEAR_S


def test_clock():
    assert [moments.clock(s) for s in (12.4, 59.96, 3723.5, 0)] == ["0:12.4", "1:00", "1:02:03.5", "0:00"]


def test_the_lines():
    table = {3: {"n": 3, "role": "AXSlider", "title": "Playhead"}}
    parse = lambda s: parse_line(s, width=1000, height=800, elements=table)  # noqa: E731
    assert parse('find "the man in the glasses"').args == {"text": "the man in the glasses"}
    assert parse('find "a dog" #3').args["el"] == 3
    ruler = parse('find "a dog" 100 700 900 700')
    assert (ruler.args["x1"], ruler.args["x2"]) == (100, 900)
    assert grid_to_frame(ruler, 2000, 1000).args["x2"] == 1800
    assert parse("find the button that saves") is None
    for bad in ('find "a dog" #9', 'find "a dog" 1 2', 'find "a dog" in the file', 'find "a dog" 100 700 9000 700'):
        assert not isinstance(parse(bad), Command)


def test_offered_only_to_a_client_that_reads_videos():
    assert 'find "the man' in system_prompt(app_client=True, elements=True, video=True)
    assert 'find "the man' not in system_prompt(app_client=True, elements=True)


@pytest.mark.parametrize(
    "answer, path",
    [
        ({"files": {"paths": ["~/a.txt", "~/Movies/talk.mov"]}}, "~/Movies/talk.mov"),
        ({"document": "~/front.mp4", "files": {"paths": ["~/b.mov"]}}, "~/front.mp4"),
        ({"document": "~/plan.pptx"}, None),
        (None, None),
    ],
)
def test_which_file_a_request_is_about(answer, path):
    s = Session(Config())
    s.note_video(answer)
    assert (s.video and s.video[1]) == path


def test_the_file_is_asked_for_by_its_name_and_read_by_the_client():
    asked = []

    async def request(**fields):
        asked.append(fields)
        got = await look(fields.get("start", 0.0), fields.get("end", LENGTH), fields["count"])
        return {"duration": LENGTH, "frames": [{"t": t, "jpeg": base64.b64encode(j).decode()} for t, j in got]}

    about = {}
    run = seek.in_file(request, "~/Movies/talk.mov", about)

    async def go():
        assert len(await run(0.0, 0.0, 1, edge=64)) == 1
        return await moments.find(model([]), run, "a red wall", about["duration"])

    found = asyncio.run(go())
    assert all(f["path"] == "~/Movies/talk.mov" for f in asked) and abs(found.at - SHOWN[0]) < 0.3
    said = seek.told("a red wall", found, LENGTH)
    assert "first shown at 1:01" in said and "51." in said


def test_a_known_file_is_looked_at_before_the_apps_timeline():
    """Live: the open turn's own `strong` (a flag) was taken for a provider, and
    the app was moved through the whole video although its file was known."""

    class Plan:
        async def stream(self, messages, *, images=(), max_tokens=0):
            yield await model([])(messages[0].content, messages[1].content, images)

    class Brain:
        provider = PlanTask(Plan())
        _stopping = staticmethod(lambda: False)

    async def request(**fields):
        got = await look(fields.get("start", 0.0), fields.get("end", LENGTH), fields["count"])
        return {"duration": LENGTH, "frames": [{"t": t, "jpeg": base64.b64encode(j).decode()} for t, j in got]}

    brain, line = Brain(), Command("find", {"text": "a red wall", "el": 1}, 'find "a red wall" #1')
    assert "first shown at 1:01" in asyncio.run(seek.find(brain, line, "~/Movies/talk.mov", request))
    # The same again: now the app itself is looked through, which this one cannot do.
    with pytest.raises(AttributeError):
        asyncio.run(seek.find(brain, line, "~/Movies/talk.mov", request))


def test_the_part_of_the_screen_that_changes():
    a, b = Image.new("RGB", (200, 100), "gray"), Image.new("RGB", (200, 100), "gray")
    b.paste("white", (50, 20, 90, 60))
    assert seek.changed_area([a, b]) == (42, 12, 98, 68)
    assert seek.changed_area([a, a]) is None


TALK = [(0.3, "Welcome"), (0.8, "to"), (0.9, "the"), (1.0, "garden."), (70.0, "Plant"), (70.4, "the"), (70.6, "tomatoes"), (71.2, "now.")]


def test_words_that_are_said():
    assert moments.said_at("plant the tomatoes", TALK) == 70.0
    assert moments.said_at("Plant the tomatos!", TALK) == 70.0  # heard a little differently
    assert moments.said_at("water the roses", TALK) is None and moments.said_at("", TALK) is None


def test_a_film_is_listened_to_piece_by_piece_until_it_is_found(monkeypatch):
    asked = []

    async def request(**fields):
        asked.append(fields)
        return {"duration": 200.0, "frames": [], "sound": base64.b64encode(json.dumps(fields["start"]).encode()).decode()}

    async def listen(pcm):
        start = json.loads(pcm)
        return [(t - start, w) for t, w in TALK if start <= t < start + seek.PIECE_S]

    monkeypatch.setattr(seek, "transcriber", lambda: listen)
    hear = lambda want, ask=None: asyncio.run(seek.hear(ask, want, "~/talk.mov", request))  # noqa: E731
    assert "at 1:10 (70.00 s) of 3:20" in hear("plant the tomatoes")
    assert len(asked) == 2 and all(f["sound"] is True and f["path"] == "~/talk.mov" for f in asked)

    async def sense(system, question, pictures):
        assert not pictures and "[70.0] Plant the tomatoes now." in question
        return 'done "{\\"words\\": \\"Plant the tomatoes\\"}"'

    assert "at 1:10" in hear("where it is about vegetables", sense)

    async def nowhere(system, question, pictures):
        return '{"words": null}'

    assert "not said in this video" in hear("the price of gold", nowhere)


def test_no_file_no_speech_model_no_sound(monkeypatch):
    async def silent(**fields):
        return {"duration": 10.0, "frames": [], "sound": ""}

    monkeypatch.setattr(seek, "transcriber", lambda: None)
    assert "on-device speech model" in asyncio.run(seek.hear(None, "x", "~/a.mov", silent))
    assert "only a file can be listened to" in asyncio.run(seek.hear(None, "x", None, silent))
    monkeypatch.setattr(seek, "transcriber", lambda: 1)
    assert "no sound" in asyncio.run(seek.hear(None, "x", "~/a.mov", silent))


def test_the_line_for_words():
    parse = lambda s: parse_line(s, width=1000, height=800)  # noqa: E731
    assert parse('find said "plant the tomatoes"').args == {"text": "plant the tomatoes", "said": True}
    assert not isinstance(parse('find said "x" 1 2 3 4'), Command)
    assert parse("find said words") is None
