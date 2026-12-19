"""Line-command grammar, incremental parser and validation.

One command per line; a line is executed as soon as its newline arrives.

    move X Y            click X Y [left|right|middle] [xN]     double X Y
    drag X1 Y1 X2 Y2    scroll X Y DX DY                        type "text"
    press KEY[+KEY]     hold KEY | release KEY                  wait MS
    hold mouse [left|right|middle] | release mouse
    inspect X Y W H     say "short spoken reply"                done "summary"
    task add "..." | task activate ID | task done ID | note "..."
    point "Click the Apply button"   (hand one mouse step to the pointer lane)
    open "Safari" | open "Downloads"  (open or bring forward an app, or open a
                                       folder; the client resolves the name)
    menu "File > Export…"   (choose an entry of the menus of the app in front)
    lookup "words"      (search those menus; the brain answers, nothing is sent)
    find "what" | find "what" #N | find "what" X1 Y1 X2 Y2
                        (a moment in a video, by what can be seen: in the
                         video file itself, else through timeline N, or a
                         ruler from its start to its end; the brain looks)
    find said "words"   (the same, by what is said in the video file)
    howto "question"    (how the app in front does something, from the web; the
                         brain asks, never the client)
    copy X Y W H        (copy that part of the screenshot to the clipboard as
                         an image; the brain crops the frame, the client only
                         puts the picture on the clipboard)
    press #N | click #N  type #N "text"  focus #N   (act on element N of the
                                                     accessibility table)
    set #N "0:12"       (put slider, timeline or volume control N at a value: a
                         time, "35%" of its range, or a number; capability `set`)
    press #N "name"     (the name the table shows for #N, as a check: a
                         slipped id is caught, or put right when exactly one
                         element has that name)
    select #N           (the same as press #N: a row, tab or option)
    scroll #N DX DY | scroll #N down|up|left|right [PIXELS]
                        (scroll at element N's centre)
    point X Y ["label"] | point #N ["label"]        (Guide: show, never act)
    circle X Y R    arrow X1 Y1 X2 Y2    highlight X Y W H    clear
    box, ellipse, line, stroke, step, label, card, text, pen, marker, erase,
    answer                                          (drawings and the answer
                                                     card on the overlay, see
                                                     draw.py; an `ink ` prefix
                                                     is accepted)

Coordinates are screenshot pixels. Element lines are valid only when the
parser has the element table the model was shown (`elements=`); the id must
be in it. They carry no coordinates: the client acts on the element itself. The parser is lenient with what models
actually write: bullets, numbering, backticks, code fences, commas between
numbers, `click(10, 20)` and smart quotes are accepted. Prose lines that do
not start with a verb are ignored (kept in `LineParser.prose`).
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from typing import Any, Union

from . import draw
from .act.keys import MODIFIERS, normalize_key, parse_combo
from .open_links import SCHEME, link_error
from .wording import display_answer

# Every drawing verb (draw.py); the `ink ` prefix takes any of them.
INK_VERBS = draw.DRAW_VERBS
VERBS = {
    "move",
    "click",
    "double",
    "drag",
    "scroll",
    "type",
    "press",
    "hold",
    "release",
    "wait",
    "inspect",
    "say",
    "done",
    "task",
    "note",
    "point",
    "focus",
    "focus_open",
    "open",
    "quit",
    "menu",
    "media",
    "set",
    "lookup",
    "howto",
    "find",
    "ink",
    "copy",
    "select",
} | INK_VERBS
VERB_ALIASES = {
    "doubleclick": "double",
    "double_click": "double",
    "dblclick": "double",
    "rightclick": "click",
    "right_click": "click",
    "mouse_move": "move",
    "hover": "move",
    "key": "press",
    "hotkey": "press",
    "keypress": "press",
    "sleep": "wait",
    "finish": "done",
    "write": "type",
    "tap": "click",
} | draw.DRAW_ALIASES
# Commands that change the outside world (used by safety and timing).
# Element commands (internal verbs; the wire line is `press #N`, `type #N "..."`,
# `focus #N`). They act on an accessibility element by its id in the table.
ELEMENT_VERBS = {"el_press", "el_type", "el_focus", "el_set"}
MUTATING = {"focus_open", "click", "double", "drag", "type", "press", "hold", "scroll", "open", "quit", "copy", "menu", "media"} | ELEMENT_VERBS
POINTER = {"move", "click", "double", "drag", "scroll", "inspect"}
# Mouse drawing in one turn, enforced by the brain where lines run (not only
# said in the prompt): at most this many strokes (a `drag` line, or a `hold
# mouse` ... `release mouse` path), and at most this many `move` points while
# the button is held. Past either, the rest of the turn is skipped (a release
# that lets go of a held button still runs) and the model goes on next turn.
MAX_STROKES_PER_TURN = 6
MAX_STROKE_POINTS = 40
# Rectangles of the screenshot: X Y W H.
RECT_VERBS = {"inspect", "highlight", "copy"}
# Guide mode shows, it never acts: `point X Y` (point_at), `point #N`
# (el_point), drawings and the answer card only draw on the client's overlay.
SHOW_VERBS = {"point_at", "el_point"} | draw.ALL_DRAW_VERBS
# Element-id lines the client resolves in its table (acting or not).
ELEMENT_REF_VERBS = ELEMENT_VERBS | {"el_point"} | draw.ELEMENT_DRAW_VERBS
# Lines with screenshot coordinates (grid conversion, stale checks).
COORD_VERBS = POINTER | {"point_at", "circle", "arrow", "highlight", "copy"}
# Everything Guide mode lets through. Anything else (including `open`) is
# refused in code (brain and client), so a verb added later is refused until
# it is listed here.
GUIDE_VERBS = {"say", "done", "note", "task", "wait", "inspect"} | SHOW_VERBS
STRING_VERBS = {"type", "say", "done", "note", "point", "open", "quit", "menu", "lookup", "howto"}
MAX_WAIT_MS = 10_000
MIN_COPY_PX = 8  # copy X Y W H: smaller than this is a slip, not a picture
MAX_TYPE_CHARS = 2_000
MAX_POINT_CHARS = 200
MAX_OPEN_CHARS = 200
MAX_MENU_CHARS = 400
MAX_LABEL_CHARS = 120
MAX_ELEMENT_ID = 100_000
_SET_VALUE = re.compile(r"-?\d{1,9}(?:[.,]\d{1,6})?|\d{1,3}(?:[.,]\d{1,6})?\s?%|(?:\d{1,3}:)?\d{1,3}:\d{2}(?:[.,]\d{1,3})?")
_ELEMENT = re.compile(r"#(\d{1,6})\b(.*)$", re.S)
# `press #3 (button "Send")`: the role words before the quoted name, at most.
ECHO_ROLE_CHARS = 41
# `scroll #N down`: how far a direction word scrolls, in pixels.
SCROLL_STEP_PX = 600
MAX_SCROLL_PX = 10_000
_SCROLL_WORDS = {"down": (0, 1), "up": (0, -1), "right": (1, 0), "left": (-1, 0)}
# The table shows at most this much of a name (elements.PROMPT_VALUE_CHARS).
SHOWN_NAME_CHARS = 60


def _echo_name(tail: str) -> str | None:
    """`(button "Send")`: how the brain itself describes an element line
    (describe_command); models copy it back. The quoted name, quotes
    included, or None when the tail is not that form."""
    if not (tail.startswith("(") and tail.endswith(")")):
        return None
    inner = tail[1:-1].strip()
    start = inner.find('"')
    role = inner[:start].strip() if start > 0 else ""
    if not role or len(role) > ECHO_ROLE_CHARS:
        return None
    if not all(c == " " or (c.isascii() and c.isalpha()) for c in role):
        return None
    quoted = inner[start:]
    i = 1
    while i < len(quoted):  # the name closes at its first unescaped quote: the last character
        if quoted[i] == "\\":
            i += 2
            continue
        if quoted[i] == '"':
            break
        i += 1
    return quoted if i == len(quoted) - 1 else None


def quote(text: str) -> str:
    """Double-quoted, with the escapes `_unquote` (and the Swift parser) read."""
    s = text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n").replace("\t", "\\t")
    return f'"{s}"'


NAME_KEYS = ("title", "label", "placeholder", "help", "id")
# Text on the screen: what it says is its value, and nothing else names it.
# Apps that draw their own controls often give only this ("Black & White..."
# in a menu that is plain text to the accessibility tree).
TEXT_VALUE_ROLES = frozenset({"AXStaticText", "AXHeading", "AXCell"})


def _own_text(el: dict) -> str:
    """What a piece of text says, or "" for anything else (what is typed in a
    field is the user's text, not the field's name)."""
    v = el.get("value")
    return v.strip() if el.get("role") in TEXT_VALUE_ROLES and isinstance(v, str) else ""


def element_name(el: dict) -> str:
    """The element's visible name: title, label, placeholder, help (tooltip),
    then id."""
    for k in NAME_KEYS:
        v = el.get(k)
        if isinstance(v, str) and v.strip():
            return v.strip()
    return ""


def element_role(el: dict) -> str:
    """AXButton -> button, AXTextField -> textfield."""
    r = str(el.get("role") or "")
    return (r[2:] if r.startswith("AX") else r).lower() or "element"


def element_describe(el: dict) -> str:
    """`button "Send"`; text by what it says; an unnamed element by its
    nearest named ancestor (`button in "Message actions"`). Untrusted app
    text, name capped at 80."""
    name = element_name(el) or _own_text(el)
    if name:
        return f"{element_role(el)} {quote(name[:80])}"
    ancestor = el.get("ancestor")
    if isinstance(ancestor, str) and ancestor.strip():
        return f"{element_role(el)} in {quote(ancestor.strip()[:80])}"
    return element_role(el)


def element_names(el: dict) -> list[str]:
    """Every name the element goes by, for the safety gate's name floor: all
    of title, label, placeholder, help and id (an icon button titled "🗑"
    may have id "delete-button"), what a short piece of text says (a label
    someone can press, not a paragraph that mentions a risky word), and the
    nearest named ancestor when the element has no name of its own."""
    out = [v.strip() for k in NAME_KEYS if isinstance(v := el.get(k), str) and v.strip()]
    if (said := _own_text(el)) and len(said) <= SHOWN_NAME_CHARS and said not in out:
        out.append(said)
    if not out and isinstance(a := el.get("ancestor"), str) and a.strip():
        out.append(a.strip())
    return out


def _same_name(a: str) -> str:
    return " ".join(a.split()).lower()


def element_is_named(el: dict, name: str) -> bool:
    """Is `name` what the table shows for this element? Any of its names, or
    its value, whole or as far as the table's line shows it, letter case and
    spacing aside."""
    want = _same_name(name)
    if not want:
        return False
    value = el.get("value")
    for own in [*element_names(el), *([value] if isinstance(value, str) else [])]:
        have = _same_name(own)
        if want == have or want == _same_name(own[:SHOWN_NAME_CHARS]):
            return True
    return False


def element_by_name(elements, name: str) -> int | None:
    """The id of the one enabled element the table shows under `name`, or
    None when no element or more than one has it."""
    items = getattr(elements, "elements", elements)
    if not isinstance(items, dict):
        return None
    found = [
        n
        for n, el in items.items()
        if isinstance(el, dict)
        and el.get("enabled") is not False
        and element_is_named({k: v for k, v in el.items() if k != "value" or _own_text(el)}, name)
    ]
    return found[0] if len(found) == 1 else None


def element_dialog(el: dict) -> str:
    """The title and text of the dialog, sheet or alert the element
    sits in (`Delete "Report 12"? This cannot be undone.`), or ""."""
    d = el.get("dialog")
    return d.strip() if isinstance(d, str) else ""


def command_element(cmd: "Command") -> dict | None:
    return cmd.args.get("element") if cmd.verb in ELEMENT_REF_VERBS or cmd.verb == "menu" else None


def element_text(cmd: "Command") -> str:
    """What an element id stands for: `button "Send"` (name capped at 80
    characters), or "" for other commands. Role and name come from the
    target app, so callers treat this as untrusted app text."""
    el = command_element(cmd)
    return element_describe(el) if el else ""


def describe_command(cmd: "Command") -> str:
    """The line plus what an element id stands for, for the confirmation pill
    and logs: `press #12 (button "Send")`."""
    what = element_text(cmd) if cmd.verb != "menu" else ""  # its line says it all
    return f"{cmd.raw} ({what})" if what else cmd.raw


@dataclass
class Command:
    verb: str
    args: dict[str, Any]
    raw: str
    index: int = 0
    # The line as the model wrote it, when `raw` was rewritten (coordinates
    # converted from the model's grid). Shown back to that model.
    source: str | None = None

    def summary(self) -> str:
        return self.raw

    @property
    def as_written(self) -> str:
        return self.source or self.raw


@dataclass
class Rejected:
    raw: str
    reason: str
    index: int = 0


Parsed = Union[Command, Rejected]

_PREFIX = re.compile(r"^\s*(?:[-*•>]+\s*|\d+[.)]\s+|`+)?")
_NUM = r"-?\d+(?:\.\d+)?"
_SMART = str.maketrans({"“": '"', "”": '"', "„": '"', "‘": "'", "’": "'"})


def _unquote(text: str) -> str:
    s = text.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'":
        s = s[1:-1]
        out, i = [], 0
        while i < len(s):
            ch = s[i]
            if ch == "\\" and i + 1 < len(s):
                nxt = s[i + 1]
                out.append({"n": "\n", "t": "\t", '"': '"', "'": "'", "\\": "\\"}.get(nxt, "\\" + nxt))
                i += 2
                continue
            out.append(ch)
            i += 1
        return "".join(out)
    return s


def _unterminated_quote(text: str) -> bool:
    """True when `text` opens a quote that never closes (a cut-off line)."""
    s = text.strip()
    if not s or s[0] not in "\"'":
        return False
    i = 1
    while i < len(s):
        if s[i] == "\\":
            i += 2
            continue
        if s[i] == s[0]:
            return False
        i += 1
    return True


def _clean(line: str) -> str:
    s = line.translate(_SMART).strip()
    s = _PREFIX.sub("", s, count=1)
    s = s.rstrip("`").strip()
    # click(10, 20) / click 10,20 -> click 10 20
    s = re.sub(r"^([A-Za-z_]+)\((.*)\)\s*;?$", r"\1 \2", s)
    return s


def _nums(tokens: list[str], n: int) -> list[int] | None:
    if len(tokens) < n:
        return None
    out = []
    for t in tokens[:n]:
        if not re.fullmatch(_NUM, t):
            return None
        value = float(t)
        if not -(2**31) <= value <= 2**31 - 1:
            return None
        out.append(round(value))
    return out


def _label(tail: str) -> str | None:
    """An optional quoted label after a point: "" when absent, None when the
    tail is not one short quoted string."""
    tail = tail.strip()
    if tail.startswith(":"):
        tail = tail[1:].strip()
    if not tail:
        return ""
    if not (len(tail) >= 2 and tail[0] in "\"'" and tail[-1] == tail[0]):
        return None
    text = " ".join(_unquote(tail).split())
    if len(text) > MAX_LABEL_CHARS or not text.isprintable():
        return None
    return text


def _element_line(verb: str, verb_raw: str, verb_word: str, rest: str, raw: str, index: int, elements) -> Parsed | None:
    """`press #N`, `click #N`, `type #N "text"`, `focus #N`, `point #N "label"`."""

    def bad(reason: str) -> Rejected:
        return Rejected(raw=raw, reason=reason, index=index)

    m = _ELEMENT.match(rest)
    if not m:
        return None if verb_word[0].isupper() else bad(f"{verb} needs #N (an element id from the table)")
    n, tail = int(m.group(1)), m.group(2).strip()
    if not 1 <= n <= MAX_ELEMENT_ID:
        return bad(f"no element #{n} in the table")
    text = None
    label = None
    named = None  # the name written after `press #N`, as a check on the id
    if verb == "point":
        label = _label(tail)
        if label is None:
            return bad('point #N takes an optional quoted label: point #N "label"')
        kind = "el_point"
    elif verb == "scroll":
        return _element_scroll(n, tail, raw, index, elements)
    elif verb in {"press", "click", "select"}:
        if tail and verb_raw not in {"rightclick", "right_click"}:
            echo = _echo_name(tail)
            quoted = tail if echo is None else echo
            if len(quoted) >= 2 and quoted[0] in "\"'" and quoted[-1] == quoted[0] and not _unterminated_quote(quoted):
                # An empty name ("") is the model copying an element the
                # table lists without one: no name to check, not an option.
                named = " ".join(_unquote(quoted).split())
                tail = ""
        if verb_raw in {"rightclick", "right_click"} or tail:
            return bad("press #N takes no options; use coordinates for right or multiple clicks")
        kind = "el_press"
    elif verb == "focus":
        if tail:
            return bad("focus #N takes no options")
        kind = "el_focus"
    elif verb == "set":
        text = _unquote(tail) if len(tail) >= 2 and tail[0] in "\"'" and tail[-1] == tail[0] else tail
        text = " ".join(text.split())
        if not _SET_VALUE.fullmatch(text):
            return bad('set #N needs a time, a percentage or a number: set #N "0:12", set #N "35%", set #N "7"')
        kind = "el_set"
    else:
        if tail.startswith(":"):
            tail = tail[1:].strip()
        if not (len(tail) >= 2 and tail[0] in "\"'" and tail[-1] == tail[0]):
            return bad('type #N needs quoted text: type #N "text"')
        text = _unquote(tail)
        if not text:
            return bad("type needs text")
        if len(text) > MAX_TYPE_CHARS:
            return bad(f"type text longer than {MAX_TYPE_CHARS} chars")
        kind = "el_type"
    if elements is None:
        return bad("no element table this turn; use coordinates")
    el = elements.get(n)
    if named and not (isinstance(el, dict) and element_is_named(el, named)):
        # The id and the name disagree. The name is what the model read off
        # the table; when exactly one element has it, that is the one meant.
        other = element_by_name(elements, named)
        if other is None:
            if not isinstance(el, dict):
                return bad(f"no element #{n} in the table")
            return bad(
                f"wrong_element: #{n} is {element_describe(el)}, not {quote(named[:80])}; "
                "use the id of the line that shows that name"
            )
        n, el = other, elements.get(other)
    if not isinstance(el, dict):
        return bad(f"no element #{n} in the table")
    if kind not in {"el_focus", "el_point"} and el.get("enabled") is False:
        return bad(f"element #{n} is disabled")
    args: dict[str, Any] = {"el": n, "element": el, "table": getattr(elements, "table", None)}
    if kind == "el_point":
        args["label"] = label or element_name(el)[:MAX_LABEL_CHARS]
        line = f"point #{n}" + (f" {quote(label)}" if label else "")
    elif text is None:
        line = f"{'focus' if kind == 'el_focus' else 'press'} #{n}"
    else:
        args["text"] = text
        line = f"{'set' if kind == 'el_set' else 'type'} #{n} {quote(text)}"
    return Command(kind, args, line, index, source=raw if raw != line else None)


def _element_scroll(n: int, tail: str, raw: str, index: int, elements) -> Parsed:
    """`scroll #N DX DY` or `scroll #N down|up|left|right [PIXELS]`: a scroll
    at the centre of element N, as the pixel line it stands for. The point
    is in frame pixels whatever space the model writes (`el_at` says so)."""

    def bad(reason: str) -> Rejected:
        return Rejected(raw=raw, reason=reason, index=index)

    usage = "scroll #N needs DX DY or a direction: scroll #N 0 600, scroll #N down"
    tokens = [t for t in re.split(r"[\s,]+", tail) if t]
    if tokens and tokens[0].lower() in _SCROLL_WORDS:
        amount = SCROLL_STEP_PX
        if len(tokens) > 1:
            v = _nums(tokens[1:], 1)
            if v is None or len(tokens) > 2 or v[0] <= 0:
                return bad(usage)
            amount = v[0]
        sx, sy = _SCROLL_WORDS[tokens[0].lower()]
        dx, dy = sx * amount, sy * amount
    else:
        v = _nums(tokens, 2)
        if v is None or len(tokens) > 2:
            return bad(usage)
        dx, dy = v
    if abs(dx) > MAX_SCROLL_PX or abs(dy) > MAX_SCROLL_PX:
        return bad(f"scroll amount over {MAX_SCROLL_PX} pixels")
    if elements is None:
        return bad("no element table this turn; use coordinates")
    el = elements.get(n)
    if not isinstance(el, dict):
        return bad(f"no element #{n} in the table")
    x, y = el["x"] + el["w"] // 2, el["y"] + el["h"] // 2
    line = f"scroll {x} {y} {dx} {dy}"
    return Command("scroll", {"x": x, "y": y, "dx": dx, "dy": dy, "el_at": n}, line, index, source=raw)


def parse_line(
    line: str, *, width: int | None = None, height: int | None = None, index: int = 0, elements=None
) -> Parsed | None:
    """Parse one line. Returns None for blank lines and prose.

    `elements`: the element table the model was shown this turn (anything
    with `.get(n) -> dict`, optionally `.table` for its id). Without it,
    element lines are rejected so the model falls back to coordinates.
    """
    s = _clean(line)
    if not s or s.startswith("#") or s.startswith("//"):
        return None
    m = re.match(r"([A-Za-z_]+)\b(.*)$", s)
    if not m:
        return None
    verb = m.group(1).lower()
    rest = m.group(2).strip()
    verb_raw = verb
    verb = VERB_ALIASES.get(verb, verb)
    if verb not in VERBS:
        return None
    # A capitalised prose sentence like "Move the mouse to..." has no numbers;
    # treat verb lines that clearly aren't commands as prose, not errors.
    raw = s

    def bad(reason: str) -> Rejected:
        return Rejected(raw=raw, reason=reason, index=index)

    def in_bounds(x: int, y: int) -> bool:
        if width is None or height is None:
            return x >= 0 and y >= 0
        return 0 <= x < width and 0 <= y < height

    if verb == "focus_open":
        if not re.fullmatch(r"[1-9]|[12][0-9]|3[0-2]", rest):
            return bad("focus_open needs an open item number")
        return Command(verb, {"n": int(rest)}, raw, index)
    verb_word = m.group(1)
    if verb == "ink":
        sub = re.match(r"([A-Za-z_]+)\b(.*)$", rest)
        sub_verb = draw.DRAW_ALIASES.get(sub.group(1).lower(), sub.group(1).lower()) if sub else ""
        if sub_verb not in INK_VERBS:
            return None if verb_word[0].isupper() else bad("ink needs a shape: box, circle, arrow, line, pen, clear...")
        verb, rest = sub_verb, sub.group(2).strip()

    if verb in ("select", "set") and not rest.startswith("#"):
        return None  # "select the file..." is prose; only `select #N` is a command
    if verb == "focus" or (verb in {"press", "click", "type", "point", "select", "scroll", "set"} and rest.startswith("#")):
        return _element_line(verb, verb_raw, m.group(1), rest, raw, index, elements)

    if verb == "point" and re.match(_NUM, rest):
        # Guide mode: show a place (the pointer overlay flies there with a label).
        pm = re.match(rf"({_NUM})[\s,]+({_NUM})(.*)$", rest, re.S)
        xy = _nums([pm.group(1), pm.group(2)], 2) if pm else None
        if xy is None:
            return bad('point needs X Y: point X Y "label"')
        if not in_bounds(*xy):
            return bad(f"point {xy[0]},{xy[1]} outside screenshot")
        label = _label(pm.group(3))
        if label is None:
            return bad('point X Y takes an optional quoted label: point X Y "label"')
        return Command("point_at", {"x": xy[0], "y": xy[1], "label": label}, raw, index)

    if verb == "find":
        fm = re.match(r"""(?:said\s+)?(["'])(.+?)(?<!\\)\1\s*(.*)$""", rest, re.S)
        if fm is None:
            return None  # "find the button" is prose
        said = fm.group(0)[: fm.start(1)].strip()
        what, where = " ".join(_unquote(fm.group(1) + fm.group(2) + fm.group(1)).split()), fm.group(3).strip()
        if not (what and len(what) <= MAX_OPEN_CHARS and what.isprintable()):
            return bad(f"find needs a few words (1-{MAX_OPEN_CHARS} printable chars)")
        args = {"text": what}
        if said:
            if where:
                return bad('find said "words" takes nothing more')
            args["said"] = True
        elif where.startswith("#"):
            at = _element_line("set", "set", "set", f'{where} "0%"', raw, index, elements)
            if not isinstance(at, Command):
                return at
            args |= {k: v for k, v in at.args.items() if k != "text"}
        elif where:
            v = _nums([t for t in re.split(r"[\s,]+", where) if t], 4)
            if v is None or not (in_bounds(v[0], v[1]) and in_bounds(v[2], v[3])) or v[0] == v[2]:
                return bad('find takes nothing more, a timeline #N, or the ruler from its start to its end: find "…" X1 Y1 X2 Y2')
            args |= {"x1": v[0], "y1": v[1], "x2": v[2], "y2": v[3]}
        return Command(verb, args, raw, index)

    if verb in INK_VERBS:
        return draw.parse(verb, verb_word, rest, raw, index, in_bounds, (width, height), elements, Command)

    if verb in STRING_VERBS:
        quoted = len(rest) >= 2 and rest[0] in "\"'" and rest[-1] == rest[0]
        if not quoted and m.group(1)[0].isupper():
            return None  # "Type the query into..." is prose, not a command
        if rest.startswith(":"):
            rest = rest[1:].strip()
        if _unterminated_quote(rest):
            return bad("unterminated quoted string")
        text = _unquote(rest)
        if verb in ("say", "done"):
            bounded = display_answer(text)
            if bounded != text:
                text = bounded
                raw = f"{verb} {quote(text)}"
        if verb in {"type"} and not text:
            return bad("type needs text")
        if verb == "type" and len(text) > MAX_TYPE_CHARS:
            return bad(f"type text longer than {MAX_TYPE_CHARS} chars")
        if verb == "point" and not (text.strip() and len(text) <= MAX_POINT_CHARS and text.isprintable()):
            return bad(f"point needs one short instruction (1-{MAX_POINT_CHARS} printable chars)")
        if verb == "open":
            if not (text.strip() and len(text) <= MAX_OPEN_CHARS and text.isprintable()):
                return bad(f"open needs an app, folder or link (1-{MAX_OPEN_CHARS} printable chars)")
            if error := link_error(text):
                return bad(error)
        if verb == "quit" and not (
            text.strip() and len(text) <= MAX_OPEN_CHARS and text.isprintable() and not SCHEME.match(text.strip())
        ):
            return bad(f"quit needs an app name (1-{MAX_OPEN_CHARS} printable chars)")
        if verb in ("lookup", "howto") and not (text.strip() and len(text) <= MAX_OPEN_CHARS and text.isprintable()):
            return bad(f"{verb} needs a few words (1-{MAX_OPEN_CHARS} printable chars)")
        if verb == "menu":
            path = [p.strip() for p in text.split(" > ") if p.strip()]
            if len(path) < 2 or len(text) > MAX_MENU_CHARS or not text.isprintable():
                return bad('menu needs a path like "File > Export…"')
            # Checked like the press of a menu item with this name; the submenus it sits in
            # ("Table > Delete > Row") count as a name too, the menu bar's own titles do not:
            # "Format" there holds fonts and colours, not a disk.
            item = {"role": "AXMenuItem", "title": path[-1], "help": " > ".join(path[1:])}
            return Command(verb, {"text": text, "path": path, "element": item}, raw, index)
        return Command(verb, {"text": text}, raw, index)

    tokens = [t for t in re.split(r"[\s,]+", rest) if t]

    if verb == "media":
        words = [t.lower() for t in tokens]
        if words not in (["play"], ["play", "any"], ["pause"]):
            return bad("media needs play or pause") if words and words[0] in ("play", "pause", "stop") else None
        return Command(verb, {"play": words[0] == "play", "any": len(words) == 2}, raw, index)

    if verb in {"move", "double"}:
        xy = _nums(tokens, 2)
        if xy is None:
            return bad(f"{verb} needs X Y") if tokens and re.match(_NUM, tokens[0]) else None
        if not in_bounds(*xy):
            return bad(f"point {xy[0]},{xy[1]} outside screenshot")
        return Command(verb, {"x": xy[0], "y": xy[1]}, raw, index)

    if verb == "click":
        xy = _nums(tokens, 2)
        if xy is None:
            return bad("click needs X Y") if tokens and re.match(_NUM, tokens[0]) else None
        if not in_bounds(*xy):
            return bad(f"point {xy[0]},{xy[1]} outside screenshot")
        button = "right" if verb_raw in {"rightclick", "right_click"} else "left"
        count = 1
        for t in tokens[2:]:
            tl = t.lower()
            if tl in {"left", "right", "middle"}:
                button = tl
            elif re.fullmatch(r"x[1-3]", tl):
                count = int(tl[1:])
            else:
                return bad(f"unknown click option {t!r}")
        if not 1 <= count <= 3:
            return bad("click count must be 1-3")
        return Command("click", {"x": xy[0], "y": xy[1], "button": button, "count": count}, raw, index)

    if verb == "drag":
        v = _nums(tokens, 4)
        if v is None:
            return bad("drag needs X1 Y1 X2 Y2")
        if not (in_bounds(v[0], v[1]) and in_bounds(v[2], v[3])):
            return bad("drag point outside screenshot")
        return Command("drag", {"x1": v[0], "y1": v[1], "x2": v[2], "y2": v[3]}, raw, index)

    if verb == "scroll":
        v = _nums(tokens, 4)
        if v is None:
            return bad("scroll needs X Y DX DY")
        if not in_bounds(v[0], v[1]):
            return bad("scroll point outside screenshot")
        return Command("scroll", {"x": v[0], "y": v[1], "dx": v[2], "dy": v[3]}, raw, index)

    if verb == "inspect":
        v = _nums(tokens, 4)
        if v is None:
            return bad("inspect needs X Y W H")
        if v[2] <= 0 or v[3] <= 0:
            return bad("inspect needs positive W H")
        return Command("inspect", {"x": v[0], "y": v[1], "w": v[2], "h": v[3]}, raw, index)

    if verb == "copy":
        v = _nums(tokens, 4)
        if v is None:
            return bad("copy needs X Y W H")
        if v[2] < MIN_COPY_PX or v[3] < MIN_COPY_PX:
            return bad(f"copy needs W and H of at least {MIN_COPY_PX}")
        if not in_bounds(v[0], v[1]):
            return bad("copy region starts outside screenshot")
        return Command("copy", {"x": v[0], "y": v[1], "w": v[2], "h": v[3]}, raw, index)

    if verb == "press":
        if not tokens:
            return bad("press needs KEY[+KEY]")
        combo = parse_combo(rest.replace(" ", "")) if "+" in rest else parse_combo(tokens[0])
        if combo is None:
            return bad(f"unknown key in {rest!r}")
        return Command("press", {"keys": combo}, raw, index)

    if verb in {"hold", "release"}:
        if not tokens:
            return bad(f"{verb} needs KEY")
        if tokens[0].lower() == "mouse":
            # hold mouse [left|right|middle] / release mouse: press or release a
            # button at the current pointer (pair with move for drags).
            button = tokens[1].lower() if len(tokens) > 1 else "left"
            if button not in {"left", "right", "middle"}:
                return bad(f"unknown mouse button {tokens[1]!r}")
            return Command(verb, {"key": "mouse", "button": button, "modifier": False}, raw, index)
        key = normalize_key(tokens[0])
        if key is None:
            if verb == "release" and tokens[0].lower() == "all":
                return Command("release", {"key": "all"}, raw, index)
            return bad(f"unknown key {tokens[0]!r}")
        return Command(verb, {"key": key, "modifier": key in MODIFIERS}, raw, index)

    if verb == "wait":
        v = _nums(tokens, 1)
        if v is None:
            return bad("wait needs MS")
        if not 0 <= v[0] <= MAX_WAIT_MS:
            return bad(f"wait must be 0-{MAX_WAIT_MS} ms")
        return Command("wait", {"ms": v[0]}, raw, index)

    if verb == "task":
        sub, _, tail = rest.partition(" ")
        sub = sub.lower()
        if sub == "add":
            if _unterminated_quote(tail):
                return bad("unterminated quoted string")
            text = _unquote(tail)
            if not text:
                return bad("task add needs text")
            return Command("task", {"op": "add", "text": text}, raw, index)
        if sub in {"activate", "done"}:
            tid = tail.strip().strip('"')
            if not re.fullmatch(r"[0-9]{1,18}", tid):
                return bad(f"task {sub} needs a numeric ID")
            return Command("task", {"op": sub, "id": int(tid)}, raw, index)
        return bad("task needs add|activate|done")

    return None


# --------------------------------------------------------------- coordinates
# How a model writes X and Y. "pixels": screenshot pixels (the grammar's
# native space). "norm1000": a 0-1000 grid over the screenshot, x then y,
# used by Gemini and Qwen3-VL. Lines in "norm1000" are
# validated on the grid, then converted to the frame's pixels (the whole
# display or the app crop, whichever the frame is) and rewritten, so the
# safety gate, the logs and the client only ever see pixels.
PIXELS, NORM1000 = "pixels", "norm1000"
COORDINATE_SPACES = (PIXELS, NORM1000)
GRID = 1000


def grid_to_px(value: int, size: int) -> int:
    """0-1000 grid -> [0, size - 1] pixels (same rule as Gemini computer use)."""
    v = max(0, min(GRID - 1, value))
    return max(0, min(size - 1, int(v / GRID * size)))


def grid_len_to_px(value: int, size: int) -> int:
    """A width or height on the grid -> pixels, at least 1."""
    return max(1, round(max(0, min(GRID, value)) / GRID * size))


def format_command(cmd: Command) -> str:
    """Canonical line for a pointer command (used after a coordinate change)."""
    if cmd.verb in draw.ALL_DRAW_VERBS:
        return draw.format_line(cmd)
    a = cmd.args
    if cmd.verb in {"move", "double"}:
        return f"{cmd.verb} {a['x']} {a['y']}"
    if cmd.verb == "click":
        tail = f" {a['button']}" + (f" x{a['count']}" if a["count"] > 1 else "")
        return f"click {a['x']} {a['y']}{tail}"
    if cmd.verb == "drag":
        return f"drag {a['x1']} {a['y1']} {a['x2']} {a['y2']}"
    if cmd.verb == "find":
        return f"find {quote(a['text'])} {a['x1']} {a['y1']} {a['x2']} {a['y2']}"
    if cmd.verb == "scroll":
        return f"scroll {a['x']} {a['y']} {a['dx']} {a['dy']}"
    if cmd.verb in RECT_VERBS:
        return f"{cmd.verb} {a['x']} {a['y']} {a['w']} {a['h']}"
    if cmd.verb == "point_at":
        return f"point {a['x']} {a['y']}" + (f" {quote(a['label'])}" if a.get("label") else "")
    if cmd.verb == "circle":
        return f"circle {a['x']} {a['y']} {a['r']}"
    if cmd.verb == "arrow":
        return f"arrow {a['x1']} {a['y1']} {a['x2']} {a['y2']}"
    return cmd.raw


def grid_to_frame(cmd: Command, width: int, height: int) -> Parsed:
    """Convert a command written on the 0-1000 grid to frame pixels.

    Points, inspect and highlight sizes are scaled; a circle's radius is
    scaled by the mean of the frame's width and height (the grid stretches
    the two axes differently). Scroll amounts (DX DY) stay as they are, since
    the grammar defines them as an amount to scroll, not a place.
    """
    if cmd.verb in draw.ALL_DRAW_VERBS:
        return draw.to_frame(cmd, width, height)
    if (cmd.verb not in COORD_VERBS and cmd.verb != "find") or "el_at" in cmd.args or (cmd.verb == "find" and "x1" not in cmd.args):
        return cmd  # `scroll #N`: its point is the element's, already in frame pixels
    a = dict(cmd.args)
    for kx, ky in (("x", "y"), ("x1", "y1"), ("x2", "y2")):
        if kx in a:
            a[kx], a[ky] = grid_to_px(a[kx], width), grid_to_px(a[ky], height)
    if cmd.verb in RECT_VERBS:
        a["w"], a["h"] = grid_len_to_px(a["w"], width), grid_len_to_px(a["h"], height)
    if cmd.verb == "circle":
        a["r"] = grid_len_to_px(a["r"], round((width + height) / 2))
    out = Command(cmd.verb, a, cmd.raw, cmd.index, source=cmd.raw)
    out.raw = format_command(out)
    return out


@dataclass
class LineParser:
    """Feed streamed text; get complete, validated commands back immediately.

    `width`/`height` are the frame's pixel size. With `space="norm1000"` the
    model's numbers are read on a 0-1000 grid and converted to that size.
    """

    width: int | None = None
    height: int | None = None
    buffer: str = ""
    count: int = 0
    in_fence: bool = False
    prose: list[str] = field(default_factory=list)
    space: str = PIXELS
    elements: Any = None  # the element table shown to the model this turn
    rewrite: Any = None  # the brain's own spelling fix for a line, before it is read (keys.plain_press)

    _cut_quote: bool = field(default=False, init=False)

    def __post_init__(self) -> None:
        if self.space not in COORDINATE_SPACES:
            raise ValueError(f"unknown coordinate space {self.space!r}; use one of {COORDINATE_SPACES}")
        if self.space == NORM1000 and not (self.width and self.height and self.width > 0 and self.height > 0):
            # Without the frame size, grid points cannot be converted and
            # would reach the client as if they were pixels.
            raise ValueError(f"{NORM1000} needs the frame width and height, got {self.width}x{self.height}")

    def feed(self, chunk: str) -> list[Parsed]:
        self.buffer += chunk
        out: list[Parsed] = []
        while "\n" in self.buffer:
            line, self.buffer = self.buffer.split("\n", 1)
            out.extend(self._line(line))
        return out

    def flush(self) -> list[Parsed]:
        line, self.buffer = self.buffer, ""
        return self._line(line) if line.strip() else []

    def _line(self, line: str) -> list[Parsed]:
        if self._cut_quote:
            return []
        stripped = line.strip()
        if stripped.startswith("```"):
            self.in_fence = not self.in_fence
            rest = stripped.lstrip("`").strip()
            # ```text  -> language tag, ignore; ```click 1 2``` -> command
            if not rest or re.fullmatch(r"[A-Za-z0-9_-]+", rest) and rest.lower() not in VERBS:
                return []
            line = rest
        if self.rewrite is not None:
            line = self.rewrite(line)
        if self.space == NORM1000:
            # Validate on the grid (0..1000 inclusive), then convert.
            p = parse_line(line, width=GRID + 1, height=GRID + 1, index=self.count, elements=self.elements)
            if isinstance(p, Command):
                p = grid_to_frame(p, self.width, self.height)
        else:
            p = parse_line(line, width=self.width, height=self.height, index=self.count, elements=self.elements)
        if p is None:
            if stripped:
                self.prose.append(stripped)
            return []
        # A raw newline inside a quoted command destroys framing. Everything
        # following it in this response could be text, even a valid command.
        if isinstance(p, Rejected) and "unterminated" in p.reason:
            self._cut_quote = True
        self.count += 1
        return [p]


def parse_all(
    text: str, *, width: int | None = None, height: int | None = None, space: str = PIXELS, elements=None
) -> list[Parsed]:
    p = LineParser(width=width, height=height, space=space, elements=elements)
    return p.feed(text) + p.flush()


def coordinate_space(provider, override: str | None = None) -> str:
    """The space a planner writes coordinates in: `override` (config) when it
    names a space, else the provider's own `coordinate_space`, else pixels."""
    if override and override != "auto":
        if override not in COORDINATE_SPACES:
            raise ValueError(f"unknown coordinate space {override!r}; use auto or one of {COORDINATE_SPACES}")
        return override
    space = getattr(provider, "coordinate_space", PIXELS)
    return space if space in COORDINATE_SPACES else PIXELS


def model_space(model: str) -> str:
    """Convention by model id, for adapters that serve many vendors' models."""
    model = model.lower()
    # Qwen3-VL uses relative coordinates. Qwen2.5-VL uses pixels.
    name = model.rsplit("/", 1)[-1]
    if re.match(r"qwen3-vl(?:$|[:-])", name):
        return NORM1000
    return NORM1000 if "gemini" in model else PIXELS
