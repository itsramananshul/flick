"""Run with the desktop environment, from desktop. Each column is a fixed split."""
import argparse
import time
from pathlib import Path

from flick import instant
from flick.config import Config
from flick.server.session import Session

root = Path(__file__).parent
session = Session(Config(provider="fake", decider="fake", stt="fake"), ws=None)
session.state["front_is_browser"] = True
session.platform = "macos"


def action(text, ideal=False):
    if ideal and text.lower().startswith("go to ") and (url := instant.known_site(text[6:])):
        text = "open " + url
    a = instant.match(text, platform="macos", browser=True)
    if a and a.kind == "open":
        return "open", a.text.casefold()
    return a


def score(rows, details=False):
    started = correct = count = 0
    start = time.perf_counter()
    for expected, heard in rows:
        count += 1
        text = session.as_request(heard)
        result = session.sorted_idle(text, playing=False)
        active = result.kind == "start"
        started += active
        ok = active and action(expected, True) is not None and action(result.text) == action(expected, True)
        correct += ok
        if details and ((expected and not ok) or (not expected and not active)):
            print(heard, "=>", result.text, "expected", expected)
    print(count, started, correct, round(1000 * (time.perf_counter() - start) / count, 3), "ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("split", choices=["dev", "holdout", "audio"])
    parser.add_argument("--details", action="store_true")
    parser.add_argument("--audio", type=Path)
    args = parser.parse_args()
    if args.split == "audio":
        score([(r[0], r[-1]) for r in (line.split("|") for line in args.audio.read_text().splitlines())], args.details)
    else:
        n = 0 if args.split == "dev" else 1
        for name in ("requests", "talk"):
            pairs = [line.split("|") for line in (root / (name + ".txt")).read_text().splitlines()]
            score([(r[0] if name == "requests" else "", r[n - 2]) for r in pairs], args.details)
