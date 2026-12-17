"""Post-correction of a spoken request: a name the recognizer heard almost
right becomes the name the user meant ("open sofari" -> "open Safari",
"open you too" -> "open YouTube").

Only the words after a verb that names an app or site ("open", "close",
"quit", "launch", "switch to", "go to", "in", "on") are compared, and only
with names Flick knows: common apps, the apps the client reports (front,
target) and the well-known sites. A name replaces the words only when it is
clearly the closest one; anything else is left exactly as heard. Typed text
is never corrected (session.listen calls this for speech only).
"""

from __future__ import annotations

import re

from ..instant import KNOWN_SITES

# Apps most Macs and PCs have, as people say them. The client's own names
# (front app, target app) are added per request.
COMMON_APPS = (
    "Safari", "Calculator", "Notes", "Mail", "Messages", "Music", "Photos", "Finder", "Terminal",
    "System Settings", "Calendar", "Maps", "FaceTime", "Preview", "TextEdit", "App Store", "Reminders",
    "Contacts", "Podcasts", "Books", "News", "Weather", "Clock", "Freeform", "Keynote", "Pages", "Numbers",
    "Google Chrome", "Chrome", "Firefox", "Microsoft Edge", "Slack", "Spotify", "WhatsApp", "Discord", "Zoom",
    "Telegram", "Visual Studio Code", "Xcode", "Activity Monitor", "Microsoft Word", "Microsoft Excel",
    "PowerPoint", "Outlook", "Teams", "Notion", "Figma", "VLC", "Steam",
    # Windows
    "Notepad", "Paint", "File Explorer", "Task Manager", "Command Prompt", "PowerShell", "Snipping Tool",
    "Edge", "Word", "Excel",
)

_AFTER = re.compile(r"\b(open|close|quit|launch|start|switch\s+to|go\s+to|in|on)\s+(?:the\s+)?", re.I)
# Where a name ends: "open calculater and type 8".
_END = re.compile(r"[,.!?;:]|\s(?:and|then|to|with|for|please|now)\b", re.I)
_KEY = re.compile(r"[^a-z0-9]")
# Below this the closest name is not close enough.
MIN_RATIO = 0.75
# The best name must beat the next one by this much.
MARGIN = 0.08


def _key(s: str) -> str:
    return _KEY.sub("", s.lower())


def vocabulary(extra=()) -> dict[str, str]:
    """Spoken key -> the name to use."""
    names = {_key(n): n for n in COMMON_APPS}
    for site in KNOWN_SITES:
        names.setdefault(_key(site), " ".join(w.capitalize() if w.islower() else w for w in site.split()))
    names["youtube"] = "YouTube"
    for n in extra:
        if isinstance(n, str) and 0 < len(n) <= 60:
            names[_key(n)] = n
    names.pop("", None)
    return names


def _similarity(a: str, b: str) -> float:
    """1 - edit distance / the longer length."""
    if a == b:
        return 1.0
    row = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        prev, row[0] = row[0], i
        for j, cb in enumerate(b, 1):
            prev, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, prev + (ca != cb))
    return 1 - row[len(b)] / max(len(a), len(b))


def closest(words: str, names: dict[str, str]) -> str | None:
    """The name `words` most likely mean, or None (keep them)."""
    k = _key(words)
    if len(k) < 5 or len(k) > 40 or k in names:
        return None
    scored = sorted(((_similarity(k, n), n) for n in names), reverse=True)
    best, key = scored[0]
    second = scored[1][0] if len(scored) > 1 else 0.0
    if best >= MIN_RATIO and best - second >= MARGIN:
        return names[key]
    return None


def correct(text: str, extra=()) -> str:
    """`text` with each misheard app or site name after its verb replaced."""
    text = text or ""
    names = vocabulary(extra)
    out, pos = [], 0
    for m in _AFTER.finditer(text):
        if m.start() < pos:
            continue
        rest = text[m.end() :]
        end = _END.search(rest)
        words = (rest[: end.start()] if end else rest).split()[:3]
        # An exact name first ("safari dude": Safari, then "dude" stays),
        # then the closest one, the longest run of words first.
        exact = [(n, names[_key(" ".join(words[:n]))]) for n in range(len(words), 0, -1)
                 if _key(" ".join(words[:n])) in names]
        fuzzy = [(n, c) for n in range(len(words), 0, -1) if (c := closest(" ".join(words[:n]), names))]
        for n, name in (exact or fuzzy)[:1]:
            # The words as they appear in the text, up to the n-th one.
            span = re.match(r"\s*" + r"\s+".join(map(re.escape, words[:n])), rest)
            if " ".join(words[:n]).lower() == name.lower():
                break  # said right: keep the words as heard
            if span is not None:
                out.append(text[pos : m.end()] + name)
                pos = m.end() + span.end()
    out.append(text[pos:])
    return "".join(out)
