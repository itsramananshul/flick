"""Measure local routing and verb recovery. This does not measure execution."""
import re
import sys
from pathlib import Path

from flick import talk
from score import session

root = Path(__file__).parent


def measure(rows, details=False):
    for direct in (True, False):
        started = correct = false = 0
        for verb, raw in rows:
            result = talk.sort_idle(raw) if direct else session.sorted_idle(session.as_request(raw), playing=False)
            active = result.kind == "start"
            if verb:
                tail = re.sub(r"^(?:(?:\w+ )?(?:you|u|ya)|and|lick|couldja|flik|flic|hey|click) ", "", raw, flags=re.I)
                expected = verb + " " + tail.partition(" ")[2]
                started += active
                ok = active and result.text == expected
                correct += ok
            else:
                false += active
                ok = not active
            if details and not ok:
                print(raw, "=>", result.text)
        print("talk" if direct else "session", started, correct, false)


if __name__ == "__main__":
    for i, split in enumerate(("dev", "holdout")):
        print(split)
        rows = []
        for name in ("requests", "talk"):
            for line in (root / f"long-{name}.txt").read_text().splitlines():
                parts = line.split("|")
                rows.append((parts[0] if name == "requests" else "", parts[i - 2]))
        measure(rows, split == "dev" and "--details" in sys.argv)
    if "--probes" in sys.argv:
        measure([s.split("|") for s in Path(sys.argv[-1]).read_text().splitlines()], True)
