"""A transcript as the request that was meant: what speech-to-text writes
differently from how the same request is typed.

- Words glued to the command verb: "OpenWikipedia.org" is "Open
  Wikipedia.org", "GoToGithub.com" is "Go To Github.com". Only a known verb
  at the very start, and only when a capital letter follows it, so a name
  ("OpenAI", "PlayStation") is split only where it could not be one: the
  names in KEEP stay whole.
- A spelled-out address: "wikipedia dot org" is "wikipedia.org", "docs dot
  google dot com slash d" is "docs.google.com/d". Only when the last part
  is a usual ending (ENDINGS), so "connect the dot to the line" stays.
- "goto" is "go to".

Used for spoken requests only (server/session.py), never for text to type
or say ("type wikipedia dot org" keeps its words): instant.verbatim.
"""

from __future__ import annotations

import re

# Endings an address is spelled out with. Not every top-level domain: "to",
# "in", "it", "me" and "one" are ones too, and "connect the dot to the line"
# is no address.
ENDINGS = frozenset(
    "com org net io co ai dev app edu gov tv uk de fr ca au jp es nl ch se info xyz tech gg ly fm".split()
)

_VERBS = "Open|Close|Launch|Visit|Search|Google|Find|Play|Pause|Scroll|Click|Press|Type|Go|Goto|Switch|Show|Start|Quit"
_GLUED = re.compile(rf"^({_VERBS})(To|For|Up|Down)?(?=[A-Z0-9])")
# Names that begin with a command verb and a capital letter.
KEEP = ("openai", "opencode", "openoffice", "openvpn", "openstreetmap", "opentable", "playstation", "playwright",
        "showtime", "startpage", "typescript", "typeform", "gopro", "godaddy", "godot", "findmy", "pressreader",
        "clickup", "searchgpt", "googlemaps", "googledrive", "googledocs")  # fmt: skip
_DOTTED = re.compile(r"\b[\w-]+(?:\s+dot\s+[\w-]+)+\b", re.I)
_SLASH = re.compile(r"(?<=\w)\s+slash\s+(?=\w)", re.I)


def _address(m: re.Match) -> str:
    parts = re.split(r"\s+dot\s+", m.group(0), flags=re.I)
    # The address ends at the last part that is a usual ending.
    for end in range(len(parts), 1, -1):
        if parts[end - 1].lower() in ENDINGS:
            rest = "".join(" dot " + p for p in parts[end:])
            return ".".join(parts[:end]) + rest
    return m.group(0)


def addresses(s: str) -> str:
    """`s` with each spelled-out address written as one ("wikipedia dot org")."""
    fixed = _DOTTED.sub(_address, s)
    if fixed != s:
        # "github.com slash anthropics": a path, only right after an address.
        fixed = re.sub(r"(\.[A-Za-z]{2,})\s+slash\s+(?=\w)", r"\1/", fixed)
    return fixed


def spoken(text: str) -> str:
    """`text` (one spoken request) as it would be typed."""
    s = (text or "").strip()
    first = s.split(None, 1)[0] if s else ""
    if first and not first.lower().rstrip(".,!?").startswith(KEEP):
        s = _GLUED.sub(lambda m: m.group(1) + (" " + m.group(2) if m.group(2) else "") + " ", s, count=1)
    s = re.sub(r"^goto\b", "go to", s, flags=re.I)
    return addresses(s)
