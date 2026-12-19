"""Measure idle speech with a quiet desktop. Column one is for development."""
from pathlib import Path
import sys

from flick import talk
from flick.config import Config
from flick.server.session import Session

session = Session(Config(provider="fake", decider="fake", stt="fake"), ws=None)
for index in (0, 1):
    for name in ("instructions", "conversation"):
        rows = [line.split("|")[index] for line in Path(__file__).with_name(name + ".txt").read_text().splitlines()]
        for direct in (True, False):
            started = 0
            for raw in rows:
                result = talk.sort_idle(raw) if direct else session.sorted_idle(session.as_request(raw), playing=False)
                active = result.kind == "start"
                started += active
                if (index == 0 or "--all" in sys.argv) and direct and active != (name == "instructions"):
                    print(raw, result.text)
            print(index, name, "talk" if direct else "session", started, "/", len(rows))
