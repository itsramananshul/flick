"""Measure routing and preservation of finished speech. This does not measure execution."""
import sys
from pathlib import Path

from flick import talk
from score import session

root = Path(__file__).parent


def measure(rows, details=False):
    for direct in (True, False):
        started = unchanged = 0
        for _, raw in rows:
            result = talk.sort_idle(raw) if direct else session.sorted_idle(session.as_request(raw), playing=False)
            active = result.kind == "start"
            started += active
            unchanged += active and result.text == raw
            if details and (not active or result.text != raw):
                print(raw, "=>", result.kind, result.text)
        print("talk" if direct else "session", len(rows), started, unchanged)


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
