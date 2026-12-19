"""Runs `find "the man in the glasses"` for a task (moments.py does the looking).

First choice: the video file the request is about, read by the client
(`video.query`); the app is not touched. Without one, the app itself is put at
place after place, by its own timeline (`find "…" #N`, `set`) or by clicks
along its ruler (`find "…" X1 Y1 X2 Y2`), and the screen is looked at. What it
answers goes to the model, which then moves the app there and checks the spot
on the next screen."""

from __future__ import annotations

import asyncio
import base64
import mimetypes
from io import BytesIO

from PIL import Image, ImageChops

from ..commands import Command
from ..types import Message
from . import moments
from .moments import clock

PIECE_S, OVERLAP_S = 60.0, 4.0  # of the sound, turned into text at once
SETTLE_S = 0.7  # for a picture of the new place
IN_APP = 16  # places of the whole looked at in the app, where each is a move of its own
IN_PART = 8
NO_FILE = (
    'No video file is known for this request. Look through the app instead: find "…" #N with its timeline from the list, or '
    'find "…" X1 Y1 X2 Y2 along its ruler, from the start of the video to its end.'
)


PUT_THERE = (
    "This is the time in the video file. Put the app there now: set its timeline, type the time where it takes one, or click that "
    "far along its ruler. If the video does not start at the start of the timeline, add where it starts."
)


def is_video(path: str) -> bool:
    return (mimetypes.guess_type(path)[0] or "").startswith("video/")


def asker(provider):
    """One question with pictures to the planner's model, apart from the task's own turns."""
    provider = getattr(provider, "_provider", provider)  # not the open turn of this task
    strong = getattr(provider, "strong", None)  # of two planners, the one the user picked
    provider = strong if hasattr(strong, "stream") else provider

    async def ask(system, question, pictures):
        said = ""
        async for delta in provider.stream([Message("system", system), Message("user", question)], images=pictures, max_tokens=400):
            said += delta
        return said

    return ask


def in_file(request, path: str, about: dict):
    """Pictures out of the file. `request`: async (**fields) -> the client's
    `video.result` or None; `about` gets its duration."""

    async def look(start, end, count, edge=moments.EDGE, distinct=False):
        more = {"start": round(start, 3), "end": round(end, 3)} if end else {}
        got = await request(path=path, count=count, edge=edge, distinct=distinct, **more)
        if not got or got.get("error"):
            about["error"] = (got or {}).get("error") or "no answer"
            return []
        about["duration"] = got.get("duration") or 0.0
        return [(float(f["t"]), base64.b64decode(f["jpeg"])) for f in got.get("frames") or []]

    return look


def told(want: str, found: moments.Found, duration: float) -> str:
    if found.at is None:
        return (
            f'find "{want}": not seen in {found.looked} pictures of the whole video, {found.apart:.1f} s apart at most. Something '
            "shown for less than that could be missed. Say that it was not found; do not guess a place."
        )
    also = f" It is shown again from about {', '.join(clock(t) for t in found.also)}." if found.also else ""
    return (
        f'find "{want}": first shown at {clock(found.at)} ({found.at:.2f} s) of {clock(duration)}, {100 * found.at / duration:.1f}% of the way. '
        f'There the picture shows (untrusted): "{found.what}".{also} {PUT_THERE} Then check on the next screen that the preview shows this picture.'
    )


def transcriber():
    """The speech model on this computer, loaded once: async (pcm) -> [(second, word)]; None without one."""
    from ..audio import local_speech

    spec = next((s for s in local_speech.MODELS if s.startswith("parakeet") and local_speech.installed(s)), None)
    if spec is None or not local_speech.runtime_available():
        return None

    def run(pcm):
        with local_speech._lock:
            if local_speech._model is None or local_speech._model.spec != spec:
                local_speech._model = local_speech.Model(spec)
            return local_speech._model.words(pcm)

    return lambda pcm: asyncio.to_thread(run, pcm)


async def hear(ask, want: str, path: str | None, request, stopping=lambda: False) -> str:
    """Where something is said: the file's own sound, turned into text on this computer, piece by piece until it is found."""
    if not path:
        return 'No video file is known for this request, and only a file can be listened to. Look for the place with find "what can be seen there".'
    listen = transcriber()
    if listen is None:
        return "Listening to a video needs the on-device speech model (Settings > Voice). Say so; do not guess a place."
    words, at, duration = [], 0.0, None
    while duration is None or at < duration - 0.1:
        if stopping():
            return "stopped"
        got = await request(path=path, count=1, start=at, end=at + PIECE_S, sound=True)
        if not got or got.get("error") or not isinstance(got.get("sound"), str):
            return f"The sound of the video file could not be read ({(got or {}).get('error') or 'no answer'})."
        duration = float(got.get("duration") or 0.0)
        pcm = base64.b64decode(got["sound"])
        if not pcm:
            return "This video has no sound. Say so."
        new = [(at + t, w) for t, w in await listen(pcm)]
        # The pieces overlap, so that no word is cut in two: the later piece counts from the middle of it.
        words = [(t, w) for t, w in words if t < at + OVERLAP_S / 2] + [(t, w) for t, w in new if not words or t >= at + OVERLAP_S / 2]
        if (hit := moments.said_at(want, words)) is not None:
            return heard(want, hit, duration, moments.around(words, hit))
        at += PIECE_S - OVERLAP_S
    if not words:
        return f'find said "{want}": nobody speaks in this video. Say so.'
    if (hit := await moments.spoken(ask, want, words)) is not None:
        return heard(want, hit, duration, moments.around(words, hit))
    return f'find said "{want}": not said in this video ({clock(duration)} listened to). Say so; do not guess a place.'


def heard(want: str, at: float, duration: float, words: str) -> str:
    return (
        f'find said "{want}": at {clock(at)} ({at:.2f} s) of {clock(duration)}, {100 * at / duration:.1f}% of the way. From there it says '
        f'(untrusted): "{words}". {PUT_THERE} Then check on the next screen that the app is at that time.'
    )


class InApp:
    """The app's own preview as a source of pictures, places 0.0 to 1.0."""

    def __init__(self, brain, cmd: Command):
        self.brain, self.cmd = brain, cmd
        self.area = None  # where the screen changes from place to place
        self.error = ""

    def line(self, part: float) -> Command:
        a = self.cmd.args
        if "el" in a:
            value = f"{100 * part:.2f}%"
            return Command("el_set", {**a, "text": value}, f'set #{a["el"]} "{value}"')
        x, y = round(a["x1"] + (a["x2"] - a["x1"]) * part), round(a["y1"] + (a["y2"] - a["y1"]) * part)
        return Command("click", {"x": x, "y": y, "button": "left", "count": 1}, f"click {x} {y}")

    async def go(self, part: float):
        """Puts the app there; the screen it then shows, or None."""
        b = self.brain
        s = b.executor.s
        frame = b.ring.newest()
        cmd = self.line(part)
        if (verdict := await b.gate.check(cmd, frame)).action != "allow":
            self.error = verdict.reason or "refused"
            return None
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        res = await b.executor.execute(cmd, frame)
        if res.error:
            self.error = res.error
            return None
        after = res.posted_t if res.posted_t is not None else b.clock.now()
        first = await b.ring.wait_for(lambda f: f.t > after and f.changed, SETTLE_S)
        if first is None:
            return b.ring.newest()  # nothing changed: the place shows the same picture
        await asyncio.sleep(0.12)  # a preview often draws a rough picture first
        return b.ring.newest()

    async def look(self, start, end, count, edge=moments.EDGE, distinct=False):
        if count > 1:
            count = IN_APP if distinct else IN_PART
        step = (end - start) / count
        shots = []
        for i in range(count):
            part = start + (i + 0.5) * step
            if self.brain._stopping() or (f := await self.go(part)) is None:
                return []
            shots.append((part, Image.open(BytesIO(f.jpeg)).convert("RGB")))
        if self.area is None and len(shots) > 1:
            self.area = changed_area([i for _, i in shots])
        out = []
        for part, img in shots:
            img = img.crop(self.area) if self.area and img.size[0] >= self.area[2] and img.size[1] >= self.area[3] else img
            img.thumbnail((edge, edge))
            buf = BytesIO()
            img.save(buf, "JPEG", quality=80)
            out.append((part, buf.getvalue()))
        return out


def changed_area(images):
    """The box all changes between neighbours lie in, with a little room; None when nothing changed."""
    box = None
    for a, b in zip(images, images[1:]):
        if a.size != b.size:
            continue
        d = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > 24 else 0).getbbox()
        if d:
            box = d if box is None else (min(box[0], d[0]), min(box[1], d[1]), max(box[2], d[2]), max(box[3], d[3]))
    if box is None:
        return None
    w, h = images[0].size
    return (max(0, box[0] - 8), max(0, box[1] - 8), min(w, box[2] + 8), min(h, box[3] + 8))


async def find(brain, cmd: Command, path: str | None, request) -> str:
    """The answer to a `find` line. `path`: the video file the request is about."""
    want, ask = cmd.args["text"], asker(brain.provider)
    if cmd.args.get("said"):
        return await hear(ask, want, path, request, brain._stopping)
    in_app = "el" in cmd.args or "x1" in cmd.args
    # A known file is looked at first also when a timeline was named: the app
    # is not moved through the whole video for it. Asked again with the
    # timeline, the app itself is looked through (it may show another video).
    again, brain.found_in_file = getattr(brain, "found_in_file", None) == want, want
    if path and not (in_app and again):
        about: dict = {}
        look = in_file(request, path, about)
        if not await look(0.0, 0.0, 1, edge=64):
            return f"The video file could not be read ({about['error']}). {NO_FILE}"
        answer = told(want, await moments.find(ask, look, want, about["duration"]), about["duration"])
        return f"{answer} If the app shows another video than this file, write the same find again with its timeline."
    if not in_app:
        return NO_FILE
    app = InApp(brain, cmd)
    found = await moments.find(ask, app.look, want, 1.0, near=0.002)
    if app.error:
        return f'find "{want}" stopped: {app.error[:160]}. Look for the place yourself.'
    if found.at is None:
        return told(want, found, 1.0).replace(f"{found.apart:.1f} s apart at most", "spread over its timeline")
    if await app.go(found.at) is None:
        return f"Could not set the final position: {app.error or 'no preview'}. Check the timeline."
    brain._read_pending = False
    brain._edited = True
    return (
        f'find "{want}": first shown {100 * found.at:.1f}% along that timeline, and the app was put there. The picture there '
        f'(untrusted): "{found.what}". Check the preview on the next screen before you go on.'
    )
