"""The planner loop.

Per turn: take the newest frame, build context, stream the model, parse each
complete line and push it onto a dispatch queue while the model keeps
writing. A single dispatcher task runs safety -> executor in order. After the
stream ends, wait for the screen to react, then start the next turn with the
newest frame, held modifiers and confirmed commands.
"""

from __future__ import annotations

import asyncio
import re
import sys
import time
from contextlib import nullcontext
from dataclasses import dataclass, field, replace
from typing import Callable, TextIO, Protocol

from ..act.events import HeldState, OSEvent
from ..act.executor import ExecResult
from ..act.focus import FrontApp, bring_to_front
from ..act.keys import parse_combo, plain_press
from ..act.mapping import Mapping
from ..clock import ActionTiming, SessionClock
from .. import draw
from ..commands import (
    GUIDE_VERBS,
    MAX_LABEL_CHARS,
    MAX_WAIT_MS,
    MAX_STROKE_POINTS,
    MAX_STROKES_PER_TURN,
    POINTER,
    MUTATING,
    NORM1000,
    Command,
    LineParser,
    Rejected,
    coordinate_space,
    element_is_named,
    element_name,
    element_describe,
    element_dialog,
    element_is_named,
    element_role,
    parse_line,
    quote,
)
from ..audio.utterance import is_close_request
from ..decide import base as dq
from ..decide.base import Decider
from ..open_links import SCHEME
from ..providers.base import Message, Provider, ProviderError, busy_reply, unreadable_reply
from ..providers.router import simple_request
from ..redact import error_text
from ..safety.gate import (
    AX_FOCUS_FAILED,
    CHORD_MODIFIERS,
    CLOSE_REASON,
    FOCUS_KEYS,
    MODIFIER_KEYS,
    SECRET_ONLY_USER,
    SYSTEM_PROMPT,
    SafetyGate,
    Verdict,
    leaves_field_at,
    presses_return,
)
from ..safety.acting import acting
from ..safety.killswitch import KillSwitch
from ..tasks import TaskStore
from ..telemetry import Telemetry
from ..types import Frame
from ..platforms import resolve_platform
from .prompt import ARROW_KEYS, build_context, keys_only, system_prompt
from .stream_guard import StreamGuard

DEICTIC = re.compile(r"\b(this|that|these|those|here|there|it)\b", re.I)
# How long a run or batch that ends on an error, a cancel or a closed
# connection waits for the move back and release that let go of the mouse.
LET_GO_TIMEOUT_S = 3.0
# The CLI input monitor's interrupt for a key the user pressed. While a
# terminal confirmation is open it is the user's answer, not a takeover.
# The Return (or keypad Enter) that closed the prompt can reach the monitor's
# callback a little late: for ANSWER_GRACE_S after the prompt closes only
# those keys are still the answer; any other key is a takeover.
ANSWER_KEY = "user key_down"
ANSWER_GRACE_S = 0.1
RETURN_KEYCODES = frozenset({0x0D}) if sys.platform == "win32" else frozenset({36, 76})
# The sink saw a stop after its last await before posting the line: the
# line was never sent (server/dispatch.py WireSink.execute).
STOPPED_BEFORE_SEND = "stopped_before_send"
# A keyboard line after a terminal confirmation whose target app could not be
# brought back to the front (issue #236): refused, nothing typed.
TARGET_NOT_IN_FRONT = "target app is not in front; nothing was typed"
# After an approved click while a refocus is due: how long to wait for the
# app it brings forward to read back as frontmost (_retarget).
RETARGET_WAIT_S = 0.5
# Apps a pending click is never typed into, without asking (lower case):
# password, authorization and Touch ID sheets, Gatekeeper and other system
# dialogs, notification alerts. CoreServicesUIAgent's real id is
# com.apple.coreservices.uiagent; both spellings are listed.
ADOPT_NEVER = frozenset(
    {
        "com.apple.securityagent",
        "com.apple.coreservicesuiagent",
        "com.apple.coreservices.uiagent",
        "com.apple.usernotificationcenter",
        "com.apple.localauthentication.uiagent",
    }
)
RETARGET_POLL_S = 0.05
# A shortcut such as Cmd+Space opens Spotlight, a menu or a window in a few
# hundred ms; keys sent at once land in the app that was in front before it.
# The next keyboard line waits for the screen to change, at most this long,
SHORTCUT_SETTLE_S = 0.6
# then this much more for the new panel to take keyboard focus.
SHORTCUT_FOCUS_S = 0.08
SHORTCUT_POLL_S = 0.03
# Return right after typing: a search field (Spotlight, an app's search box)
# lists its results a few hundred ms after the text, and Return before them
# opens nothing. Return waits until the screen has been still this long,
TYPED_QUIET_S = 0.45
# and never longer than this after the text was sent.
# Tasks that are about what the screen looks like: the screenshot goes with
# the element list even when the list is rich (`SessionBrain._picture`).
VISUAL_TASK = re.compile(
    r"\b(?:games?|play(?:ing|s)?|2048|chess|sudoku|puzzle|draw(?:ing|s)?|sketch|paint|canvas|whiteboard|diagram|"
    r"pictures?|photos?|images?|screenshot|colou?rs?|looks?|see|describe|watch|videos?|maps?|charts?|graphs?|"
    r"boards?|pieces?|3d|orbit|rotate|perspective|viewpoint|background|foreground|fill|swatches|palette|"
    r"red|green|blue|yellow|orange|purple|pink|black|white|gr[ae]y|drag|swipe|carousel|gallery)\b",
    re.I,
)
# The screenshot that goes with a rich element list is context, not the
# source of coordinates' precision: the same size in pixels (so coordinates
# still hold), encoded lighter.
LIGHT_JPEG_QUALITY = 40
LIGHT_JPEG_MIN_BYTES = 60_000


def lighter(frame: Frame) -> Frame:
    """The frame at the same pixel size in a lighter JPEG; the frame itself
    when it is small already or cannot be read."""
    if len(frame.jpeg) < LIGHT_JPEG_MIN_BYTES:
        return frame
    try:
        import io

        from PIL import Image

        out = io.BytesIO()
        with Image.open(io.BytesIO(frame.jpeg)) as image:
            image.convert("RGB").save(out, "JPEG", quality=LIGHT_JPEG_QUALITY)
    except Exception:
        return frame
    return replace(frame, jpeg=out.getvalue()) if out.tell() < len(frame.jpeg) else frame


TYPED_SETTLE_MAX_S = 1.5
# A Return or a click that changed the screen may be loading a page, and a
# scroll glides on for a moment: the next observation waits until the screen
# has been still this long, and never longer than this (a playing video never
# stops).
PAGE_QUIET_S = 0.3
PAGE_SETTLE_MAX_S = 1.0
# A web address opened in the browser loads a whole page: the look after it
# waits longer for the page to stop repainting, so the model sees the page
# instead of spending a turn on `wait`.
OPEN_SETTLE_MAX_S = 2.5
# and a loading page pauses between its network round trips: still means
# still this long.
OPEN_QUIET_S = 0.8
# A `wait MS` line is for something to happen on screen, and models write far
# more than it takes (10 s while a page loads). It ends once the screen has
# changed and been still this long, and after WAIT_MAX_S whatever was written:
# the model then sees the screen and may wait again. Only a time the user
# named is waited out in full (`TIMED`).
WAIT_QUIET_S = 0.4
WAIT_MAX_S = 3.0
_COUNT = (
    r"(\d+(?:\.\d+)?|half an?|an?|one|two|three|four|five|six|eight|ten|fifteen|twenty|thirty|forty|sixty|few|couple(?: of)?)\s*-?\s*"
)
# Longer units only where the waiting itself is asked for: "set a timer for 5
# minutes" is no wait.
TIMED = re.compile(
    rf"\b(?:wait|pause|hold|after|every|for|in)\s+(?:\w+\s+){{0,2}}?{_COUNT}(s|secs?|seconds?)\b"
    rf"|\b(?:wait|pause|hold)\s+(?:\w+\s+){{0,2}}?{_COUNT}(m|mins?|minutes?|h|hours?)\b",
    re.I,
)
NUMBER_WORDS = {
    "a": 1, "an": 1, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "eight": 8, "ten": 10,
    "fifteen": 15, "twenty": 20, "thirty": 30, "forty": 40, "sixty": 60,
}  # fmt: skip
# The longest wait run in full for a time the user named.
NAMED_WAIT_MAX_S = 3600.0
# The longest wait after a `say` in the same turn: the user was told what is
# waiting for them (a password, a fingerprint). It ends when the screen changes.
USER_WAIT_MAX_S = 120.0
# In the reason of a client that holds the screen back for a prompt it can
# neither show nor press, and says so to the user itself.
ONLY_USER_HOLD = "only the user can answer"
WAIT_LINE = re.compile(r"^\s*wait\s+(\d+(?:\.\d+)?)\s*(ms|s|secs?|seconds?)?\s*$", re.I)


def named_times(text: str) -> list[float | None]:
    """The waits the user named, in seconds; None for "a few seconds"."""
    out: list[float | None] = []
    for m in TIMED.finditer(text):
        word, unit = (m[1] or m[3]).lower(), {"m": 60.0, "h": 3600.0}.get((m[2] or m[4])[0].lower(), 1.0)
        n = 0.5 if word.startswith("half") else NUMBER_WORDS.get(word)
        if n is None and word[0].isdigit():
            n = float(word)
        out.append(None if n is None else n * unit)
    return out


NAMED_PRESS = re.compile(r'^\s*(?:press|click|select)\s+#(\d+)\s*:?\s*"(.+)"\s*$', re.I)


def given_name(line: str, elements: dict[int, dict]) -> str | None:
    """The name a line gives an element the list shows without one: the model
    read it off the picture. There is no name it could contradict, so the
    line is not refused for it. None when another element has that name."""
    m = NAMED_PRESS.match(line)
    el = elements.get(int(m[1])) if m else None
    if not isinstance(el, dict) or element_name(el) or str(el.get("value") or "").strip():
        return None
    if any(isinstance(o, dict) and element_is_named(o, m[2]) for o in elements.values()):
        return None
    return m[2]


def wait_ms(line: str) -> int | None:
    """The time a `wait` line asks for, whatever its size, also in seconds."""
    if not (m := WAIT_LINE.match(line)):
        return None
    return round(float(m[1]) * (1 if (m[2] or "ms").lower() == "ms" else 1000))


# Roles that keep keyboard focus once clicked or pressed (Return there
# submits the field's form or does nothing; it presses no button).
# "field" and "combobox": the roles the Rust clients (Windows, Linux) report.
TEXT_ROLES = {"AXTextField", "AXTextArea", "AXSearchField", "AXComboBox", "field", "combobox"}


def keeps_moving(cmd: Command) -> bool:
    """A click, a press on an element or Return (what opens a link or submits
    a search), a scroll (which the app animates after the wheel stops), or
    `open` of a web address (a page loading)."""
    if cmd.verb in ("click", "double", "el_press", "scroll", "menu"):
        return True
    if cmd.verb == "open":
        return str(cmd.args.get("text", "")).lower().startswith(("https://", "http://"))
    return cmd.verb == "press" and "return" in cmd.args.get("keys", [])


def moves_focus(cmd: Command) -> bool:
    """A line after which keyboard focus may be somewhere else: the client's
    last focus report no longer counts until a newer one arrives."""
    v, a = cmd.verb, cmd.args
    if v in ("el_focus", "el_type", "el_press", "el_set", "click", "double", "drag", "open", "focus_open", "type", "menu"):
        return True
    if v in ("hold", "release"):
        # Any key but a lone modifier: arrows, Escape, letters with a held
        # Cmd (a shortcut may open a window) all may move focus.
        return a.get("key") == "all" or a.get("key") not in MODIFIER_KEYS
    # Every press but plain modifiers: arrows move through a list or a
    # dialog's buttons, Escape closes a sheet, Cmd+N opens a window.
    return v == "press" and not set(a["keys"]) <= MODIFIER_KEYS


def keeps_app(
    cmd: Command,
    hit: dict | None,
    focus: dict | None,
    held: frozenset[str],
    clicks_keep_app: bool = False,
    keys_keep_app: bool = False,
) -> bool:
    """A planned line after which keys surely still go to the same app:
    typing text, a move or scroll onto a known element of this turn's table
    (`hit`: the element under its point), a click or `#N` line on a text
    input when clicks cannot move the keys (`clicks_keep_app`), or a plain
    key (no Cmd, Control or Option) while the planned focus (`focus`) is a
    text input. Anything else may send keys elsewhere: open, a click on a
    button or link or on no known element, a shortcut, a held key or button,
    and a move or scroll over no known element. In Drive with Screen capture
    a click is system-wide: on a part of the text area another window covers,
    it lands on that window and brings it forward, and keys follow the app
    in front. `keys_keep_app`: keys go to one app's process whatever they
    press, so a plain key (no Cmd, Control or Option) keeps them there:
    "press 1" in Calculator, then Return, still goes to Calculator."""
    v, a = cmd.verb, cmd.args
    if held & CHORD_MODIFIERS:
        return False
    if v in ("move", "scroll"):
        return "x" not in a or isinstance(hit, dict)
    if v in ("wait", "say", "note", "point", "inspect", "type"):
        return True
    if v in ("click", "double", "el_focus", "el_type", "el_press"):
        el = a.get("element") if v.startswith("el_") else hit
        return clicks_keep_app and isinstance(el, dict) and el.get("role") in TEXT_ROLES
    if v == "press":
        if set(a["keys"]) & CHORD_MODIFIERS:
            return False
        return keys_keep_app or (isinstance(focus, dict) and focus.get("role") in TEXT_ROLES)
    return False


def is_shortcut(cmd: Command) -> bool:
    """A key press with Cmd, Control or Option and a real key: it may open a
    panel, a menu or a window that takes the keys after it."""
    if cmd.verb != "press":
        return False
    keys = set(cmd.args["keys"])
    return bool(keys & CHORD_MODIFIERS) and not keys <= MODIFIER_KEYS


def sends_keys(cmd: Command) -> bool:
    """A line whose input goes to the app with keyboard focus: type, press
    (key combos included), `type #N`, `press #N` and holding a key. A release
    is left out: letting go must always work."""
    if cmd.verb in ("type", "press", "el_type", "el_press"):
        return True
    return cmd.verb == "hold" and cmd.args.get("key") != "mouse"


# What to do about a line the client refused, by its error.
REFUSED_WHY = {
    "stale_target": " (the screen changed there after your picture: look again and go on)",
}

# Same kind of action, no visible change, this many turns in a row: tell the
# model to change approach (WARN), then stop and say why (STOP).
STALL_WARN = 3
# The longest wait a busy service may ask for before the turn is planned again.
BUSY_WAIT_MAX_S = 8.0
STALL_STOP = 5
# Turns in a row whose done the check did not accept (no change, or step_done
# below the threshold): then the run ends unverified instead of trying again.
UNVERIFIED_DONE_MAX = 3
# A line of these that could not be read changes nothing in the app: a done
# written after it may still be true.
SAYS_OR_LOOKS = frozenset({"say", "note", "task", "inspect", "lookup", "howto", "find", "point", "wait", "done"})
# Times a task may be shown its result before a done is believed, when the
# turn that said done drew, dragged or clicked its way by pixel (`_unseen`).
LOOKS_MAX = 3
# Shortcuts that move around or manage windows; any other one with Cmd,
# Control or Option may change what the user has open.
MOVING_KEYS = frozenset("acfghklmnopqrstw0123456789,=-+[]/`") | {
    "tab", "space", "left", "right", "up", "down", "home", "end", "pageup", "pagedown", "escape", "return",
}
# Where text is written on many lines: a button pressed while one has the
# keyboard may put something in place of what is selected there.
DOCUMENT_ROLES = frozenset({"AXTextArea", "textarea", "document"})
MENU_ITEM_ROLES = frozenset({"AXMenuItem", "menuitem"})
# A done that says the result could not be checked (see the final look).
UNCONFIRMED = re.compile(r"^\s*unconfirmed\b[\s:.,-]*", re.I)

# Roles that hold content rather than being a control: a click inside one may
# have hit anything.
# By kind, as every client names them: macOS "AXWebArea" and "AXImage",
# Windows and Linux "document", "image", "text", "group" and "window".
SURFACE_KINDS = frozenset(
    {"image", "statictext", "text", "heading", "group", "webarea", "document", "scrollarea", "pane", "window", "canvas"}
    | {"splitgroup", "layoutarea", "unknown", ""}
)


def is_surface(role: object) -> bool:
    return str(role or "").lower().removeprefix("ax") in SURFACE_KINDS



# A done that says the task was not possible. The first one of a task is sent
# back once (`run`): models give up after one way failed.
GAVE_UP = re.compile(
    r"\b(?:could(?: no|no|n'|n’)t|can(?: no|no|'|’)t|unable|was(?:n't|n’t| not) able|(?:is|was)(?:n't|n’t| not) possible"
    r"|did(?:n't|n’t| not) work|does(?:n't|n’t| not) (?:offer|support|provide|allow|have)"
    r"|(?:is|are)(?:n't|n’t| not) (?:available|supported)|there(?:'s|’s| is) no (?:way|option|control) to)\b",
    re.I,
)
# A spoken answer cannot stand in for evidence that the computer changed.
ACTION_CLAIM = re.compile(
    r"\b(?:opened|sent|deleted|closed|quit|signed out|paid|bought|posted|submitted|saved|"
    r"changed|moved|clicked|pressed|selected|typed|entered|created|removed|updated|installed|"
    r"switched|added|played|started|finished|completed|applied|renamed|copied|pasted|"
    r"purchased|logged out|wrote|drew|turned|made|hid|replaced|uploaded|downloaded|"
    r"forwarded|launched|replied|scheduled|booked|increased|decreased|reset|cleared|"
    r"(?:is|are|it's|it’s) (?:now )?(?:open|playing|running|ready)|all set|done)\b", re.I,
)


# The operating system's own settings app, by the names it opens under: what
# is changed there changes the whole computer, not the app the user is in.
SYSTEM_SETTINGS = {
    "macos": frozenset({"system settings", "system preferences"}),
    "windows": frozenset({"settings", "control panel"}),
    "linux": frozenset({"settings", "system settings"}),
}
SETTINGS_BUNDLES = frozenset({"com.apple.systempreferences", "systemsettings.exe", "control.exe"})
# Words of a request that is about the computer itself. Without one the
# planner is asked once whether it means the app the user is in; a request in
# another language only costs that one turn.
NAMES_THE_SYSTEM = re.compile(
    r"\b(?:system|settings?|preferences|control panel|mac(?:book|os)?|computer|laptop|pc|windows|desktop|screen ?saver"
    r"|display|monitor|resolution|wi-?fi|bluetooth|network|vpn|volume|sound|speakers?|brightness|wallpaper|keyboard"
    r"|mouse|trackpad|battery|notifications?|do not disturb|(?:dark|light|night|focus|airplane) (?:mode|shift|light)"
    r"|dock|taskbar|menu bar|printers?|lock screen|login|privacy|permissions?|accessibility|siri)\b",
    re.I,
)
# A read can answer a question. It cannot carry out an instruction.
ACTION_REQUEST = re.compile(
    r"\b(?:move|set|stop|pause|jump|seek|go to|select|choose|change|apply|make|insert|type|write|add|put|draw|"
    r"turn|play|open|click|press|replace|edit|crop|resize|rotate|cut|paste|fill|colou?r|highlight|save|export|undo)\b",
    re.I,
)
# Sent with the pictures when a task that changed something says done.
RESULT_DETAIL = (
    "Check the requested end state itself. A match, highlighted search result, menu or picker is not the change. "
    "Check the actual playhead position and preview, selection on the intended object, colour on the object itself "
    "and exact text including first and last characters and case, as applicable. "
)
FINAL_LOOK = (
    RESULT_DETAIL
    + "Before finishing, check the pictures. 1. Is every part of what the task asks for there now, the right "
    "thing in the right place, count and colour? 2. Compare with the screen before your first change: is anything "
    "the user had there (text, a heading, a shape, a layer) gone, replaced or changed, that the task did not ask to "
    "change? If so it was replaced by accident: undo until it is back, clear the selection or put the insertion point "
    "where the new thing belongs, and do it again. If something is missing or wrong, put it right. If all is right, "
    "reply with done alone. If you cannot tell, inspect that part; if you still cannot, write done \"unconfirmed: \" "
    "and what you could not confirm. Never say it worked when the pictures do not show it."
)
NUMBER = re.compile(r"\d+(?:[.,\u2009\u202f' ]\d{3})*(?:[.,]\d+)?")
# A short label is what its key enters: a calculator's 7 or =, a dial's digit.
KEY_LABEL = re.compile(r'^(?:press|click) #\d+ "([^"]{1,3})"')
# Sent before a number the task's own input led to is reported as its result.
RESULT_LOOK = (
    "You are about to report a result the app showed after what you entered. Reading it off correctly is not enough: "
    "it is only right if the steps that ran lead to it. 1. Go through them in order, from what the app showed before "
    "the first one: {steps}. Was something left from before and not cleared, a step that completes an entry (=, "
    "return, a submit button) left out, a step run twice, or the order wrong? 2. Work the result out yourself from "
    "the task where that is possible: does it agree? If anything is off, clear what is there, do all the steps again "
    "and report what the app shows then. If it is right, reply with the same lines again."
)
# Sent when done came together with the step it rests on.
UNSEEN_LOOK = (
    RESULT_DETAIL
    + "You wrote done together with your last step, so nobody has seen what it did. That something was clicked proves "
    "nothing: does this screen show what the task asks for (the page that should open is open, the video plays, the "
    "form says it was saved)? If so, reply with done alone. If it is still loading, wait. If it did not happen, do it "
    "now."
)
# A participant playing a role is not a media status. An explicit media
# request still requires a playback check regardless of the wording.
PLAYING_CLAIM = re.compile(
    r"\b(?:(?<!not )(?<!you )(?<!you are )(?<!you're )(?<!you’re )playing(?!\s+(?:as|against)\b)"
    r"|playback (?:has )?started|now plays)\b", re.I,
)
PLAY_REQUEST = re.compile(
    r"\b(?:play|resume|watch|listen to)\b[^.!?]{0,100}\b"
    r"(?:video|audio|clip|movie|film|recording|song|music|podcast|track|episode|stream)s?\b",
    re.I,
)
PLAYER_BUSY = re.compile(
    r"^(?:skip (?:this )?ads?|ad(?:vertisement)? (?:\d+ of \d+|playing)|buffering|loading (?:video|audio|media))\b",
    re.I,
)
PLAYBACK_LOOK = (
    "Check that the requested content itself is playing now. A click, a Pause button, moving ads or sound alone "
    "do not prove that. Look for the requested content and its progress. If there is a spinner, buffering or an "
    "ad, wait and check again. Do not toggle a running player. If still unclear, write done "
    '"unconfirmed: ..." and say what is on screen instead of claiming playback.'
)
AFTER_REJECTED = "The lines after the rejected one did not run either. Go on from that step."
# How near an action point a change must be to count as its effect (frame px).
EFFECT_MARGIN_PX = 40


# A bare move right before one of these folds into it: they fly the pointer.
FOLDS_A_MOVE = frozenset({"click", "double", "drag"})

# Feedback after a second bare move in a row was skipped.
BARE_MOVE_HINT = (
    "A bare move only moves the pointer and does nothing. Do not hunt with the pointer: "
    "click the target (click X Y), or use the keyboard."
)


@dataclass
class BrainConfig:
    max_turns: int = 6
    max_seconds: float = 120.0
    max_tokens: int = 600
    frames_per_turn: int = 1
    app_response_timeout_s: float = 1.5
    dry_run: bool = True
    verify_done: bool = True
    done_threshold: float = 0.5  # step_done below this: keep going, or report unverified
    # After a turn that acted but did not say done, ask step_done about the
    # whole task while the next planner turn starts; at or above this the task
    # ends verified and that turn's commands never run. None disables it.
    early_done_threshold: float | None = 0.8
    # The model service said it was overloaded before any line of a turn ran
    # (ProviderBusy): wait this long, then plan that turn once more.
    busy_retry_s: float = 1.0
    # With a fast planner beside the user's own (providers/router.py): the
    # first turns of a simple task may go to the fast one. A task still going
    # after this many turns is not a simple one.
    fast_turns: int = 3
    replan_check: bool | None = None  # default: on in live mode only
    replan_min_area: float = 0.02  # changes smaller than this share of the frame never trigger needs_replan
    show_events: bool = True
    # How the planner writes X Y: "auto" (the provider's convention), "pixels"
    # or "norm1000" (a 0-1000 grid, converted to the frame's pixels).
    coordinate_space: str = "auto"
    # The user's spoken language (ISO 639-1, "" = not set): a hint in the
    # planner prompt. Command words stay English whatever it is.
    language: str = ""
    # Guide mode: the teaching prompt, and every line outside GUIDE_VERBS is
    # refused here before the safety gate or the client sees it. A turn that
    # does not ask to inspect ends the run: the user acts next.
    guide: bool = False
    # The client's OS from session.create: macos, windows or linux. The
    # planner prompt names ctrl shortcuts instead of cmd off macOS.
    platform: str | None = None  # None: the brain's own OS (platforms.py)
    # The client draws every shape, the answer card and ink (capability
    # `draw`). Off: only point and the four v1 ink lines go out; other draw
    # lines are refused here with feedback.
    draw: bool = True
    # The model sees its own drawings in the screenshots (the client lets
    # the drawing layer into capture). The prompt says which marks are its own.
    draw_visible: bool = False
    howto: bool = False  # the provider can search the web for how an app does something (server/howto.py)
    sets: bool = False  # the client puts sliders and timelines at a value (capability `set`)
    video: bool = False  # the client reads pictures out of a video file (capability `video`)
    media: bool = False  # the client looks at what is playing before it plays or pauses (capability `media`)
    menus: bool = False  # the client reads and chooses menu commands (capability `menus`)
    # The Flick app client runs the lines: it can `open "Name"` (prompt.py).
    app_client: bool = False
    # The longest a run waits while the client holds screen frames (it
    # cannot hide a password field, or Accessibility is off) before it stops
    # and names the cause.
    frames_held_max_s: float = 30.0
    # "auto": the screenshot goes with a rich element list only when the turn
    # needs it (`_picture`); "always": every turn, as before element first.
    picture: str = "auto"
    # Drive in Private mode (one shared app): keys go to that app's pid, so
    # system shortcuts and screenshot chords would do nothing or, posted to
    # the system, reach another app or copy the whole screen. Refused here
    # with feedback, and the rest of that turn is skipped: its typing would
    # land in the shared app instead.
    private_drive: bool = False


# macOS chords loginwindow handles even when posted to one app's process
# (verified: control+cmd+q sent to a single pid locks the screen): lock,
# log out, Force Quit, sleep, restart and shut down. Never sent in Private
# Drive; the client refuses them in every acting mode too.
SESSION_COMBOS_MACOS = [
    {"control", "cmd", "q"},
    {"cmd", "shift", "q"},
    {"cmd", "option", "shift", "q"},
    {"cmd", "option", "escape"},
    {"cmd", "option", "shift", "escape"},
]

# Also handled by the system on macOS: the Dock, VoiceOver and the keyboard
# focus keys (menu bar, Dock, status menus).
SYSTEM_COMBOS_MACOS = [
    {"cmd", "option", "d"},
    {"cmd", "f5"},
    {"cmd", "option", "f5"},
    {"control", "f2"},
    {"control", "f3"},
    {"control", "f8"},
]

# Shortcuts the system handles, not the app in front, per platform. Key names
# are the parsed ones: win and super are `cmd`, alt is `option`, ctrl is
# `control`. control+space is left out on purpose: in an editor it is the
# app's own completion shortcut.
GLOBAL_COMBOS = {
    "macos": [
        {"cmd", "space"},
        {"cmd", "option", "space"},
        {"cmd", "tab"},
        {"cmd", "shift", "tab"},
        *SESSION_COMBOS_MACOS,
        *SYSTEM_COMBOS_MACOS,
    ],
    "windows": [
        {"cmd"},
        {"cmd", "s"},
        {"cmd", "r"},
        {"cmd", "tab"},
        {"control", "escape"},
        {"option", "tab"},
        {"option", "shift", "tab"},
    ],
    "linux": [
        {"cmd"},
        {"cmd", "space"},
        {"cmd", "tab"},
        {"option", "tab"},
        {"option", "shift", "tab"},
        {"option", "f2"},
    ],
}


# macOS screenshot chords: cmd+shift+3/4/5 save or (with control) copy
# the whole screen or a part of it, outside the shared app.
SCREENSHOT_COMBOS = [{"cmd", "shift", k} | c for k in ("3", "4", "5") for c in (set(), {"control"})]


def chord_keys(keys: list[str]) -> set[str]:
    """The keys of a chord as compared: right-hand modifiers as left, fn and
    globe dropped (only control, cmd, option, shift and the main key count)."""
    out = {k.removeprefix("right") if k.startswith("right") and k != "right" else k for k in keys}
    return out - {"fn", "globe"}


def private_drive_shortcut(cmd: Command, platform: str | None = None) -> bool:
    """True for a `press` Private Drive refuses: a system-wide shortcut, or
    on macOS a screenshot chord."""
    if global_shortcut(cmd, platform):
        return True
    if cmd.verb != "press" or resolve_platform(platform) != "macos":
        return False
    keys = chord_keys(cmd.args["keys"])
    return keys in SCREENSHOT_COMBOS


def global_shortcut(cmd: Command, platform: str | None = None) -> bool:
    """True for a `press` of a system-wide shortcut on this platform, such as
    cmd+space on macOS or win or alt+tab on Windows."""
    if cmd.verb != "press":
        return False
    keys = chord_keys(cmd.args["keys"])
    return keys in GLOBAL_COMBOS[resolve_platform(platform)]


def _same_words(a: str, b: str) -> bool:
    return (words := re.findall(r"\w+", a.lower())) != [] and words == re.findall(r"\w+", b.lower())


def numbers(text: str) -> set[str]:
    """The numbers written in `text`, without grouping: 1,250 is 1250."""
    return {re.sub(r"[,.\u2009\u202f' ](?=\d{3}(?!\d))", "", n) for n in NUMBER.findall(text)}


def same_app(opened: str, front: str, app: bool = False) -> bool:
    """Is `front` (the frontmost app's name) what `open "opened"` asked for?
    Loose: "Chrome" matches "Google Chrome"; a folder opens in Finder, an
    `app` (the client named the one it opened) does not."""
    a = opened.strip().lower().removesuffix(".app").strip()
    b = front.strip().lower().removesuffix(".app").strip()
    return bool(a and b) and (a in b or b in a or (b == "finder" and not app))


def _one_break(s: str) -> str:
    return s.replace("\r\n", "\n").replace("\r", "\n")


def typed_read_back(typed: str, value: str) -> str:
    """Feedback after `type` with the client's read-back of the field.

    Keys are posted and the next screenshot can be older than the text (a
    Windows Background run typed "Flick" twice that way), so the field's own
    value decides whether the text is in.
    """
    shown = repr(_one_break(value))
    if _one_break(typed) in _one_break(value):
        return (
            f"type {typed!r}: read back, the end of the field is {shown} (untrusted app text). "
            "The typed text is there: do not type it again, even if the screenshot does not show it yet."
        )
    return (
        f"type {typed!r}: read back, the end of the field is {shown} (untrusted app text), which does not "
        "show the typed text. Check the screenshot before typing anything again; type only what is missing."
    )


@dataclass
class RunResult:
    status: str  # done | asked | unverified | max_turns | timeout | stopped | stuck | error
    summary: str = ""
    turns: int = 0
    commands: int = 0
    timings: list[ActionTiming] = field(default_factory=list)
    error: str | None = None
    verified_p: float | None = None  # step_done probability when the model said done
    # status "error": the provider's name ("openai:gpt-6-luna") when the model
    # call itself failed (bad key, rate limit, network, a reply that could not
    # be read); "" for any other failure.
    failed_model: str = ""
    reply: str = ""  # a direct answer that has not already gone out as a say line


class Printer:
    def __init__(self, clock: SessionClock, out: TextIO | None = None):
        self.clock = clock
        self.out = out or sys.stdout

    def __call__(self, msg: str) -> None:
        self.out.write(f"[{self.clock.now():7.3f}] {msg}\n")
        self.out.flush()

    def raw(self, msg: str) -> None:
        self.out.write(msg + "\n")
        self.out.flush()


def _mono_to_session(clock: SessionClock, mono: float | None) -> float | None:
    return None if mono is None else clock.from_mono(mono)


class FrameSource(Protocol):
    def latest(self, n: int = 1) -> list[Frame]: ...
    def newest(self) -> Frame | None: ...
    async def wait_first(self, timeout: float = 5) -> Frame | None: ...
    async def wait_change_after(self, t: float, timeout: float, client_t: float | None = None) -> Frame | None: ...
    async def wait_for(self, predicate, timeout: float, poll: float | None = None) -> Frame | None: ...


class CommandSink(Protocol):
    held: HeldState
    killswitch: KillSwitch

    async def execute(self, cmd: Command, frame: Frame | None) -> ExecResult: ...
    def release_all(self) -> list[OSEvent]: ...


def command_status(error: str | None) -> str:
    """Recent commands also feed Auto. Keep capture diagnostics such as
    'resumed sending the screen' in feedback and timing, outside that history."""
    if error and error.startswith("held: "):
        return "error: held: frame unavailable"
    return "ok" if error is None else f"error: {error}"


class Brain:
    # A mutating line, or a line a `point` returns, that is denied, declined
    # or fails stops the run (public #296): the lines after it were planned
    # on it having run, and a failed `open` would leave queued typing aimed
    # at the previous app. The server's brain stops or recovers on each line
    # in its own _dispatch.
    stops_on_refused_line = True

    def __init__(
        self,
        *,
        provider: Provider,
        decider: Decider | None,
        ring: FrameSource,
        executor: CommandSink,
        gate: SafetyGate,
        clock: SessionClock,
        telemetry: Telemetry | None = None,
        tasks: TaskStore | None = None,
        killswitch: KillSwitch | None = None,
        config: BrainConfig | None = None,
        printer: Printer | Callable[[str], None] | None = None,
        cursor: Callable[[], tuple[float, float]] | None = None,
        ax_chain: Callable[[float, float], list] | None = None,
        user_idle: Callable[[], float] | None = None,
        pointer=None,
        elements=None,
        app_notes=None,
        front_app: FrontApp | None = None,
        frames_held: Callable[[], tuple[str, float] | None] | None = None,
        frame_ready: Callable[[Frame], bool] | None = None,
    ):
        self.provider = provider
        # (reason, brain time the hold was reported) while the client holds
        # screen frames, else None (server/session.py). No turn plans on, and
        # no done is judged from, a frame that arrived before the hold.
        self.frames_held = frames_held
        self._verify_held: str | None = None  # why the last done check was not judged
        self.frame_ready = frame_ready
        # Reads and activates the frontmost app (act/focus.py); the CLI sets
        # it in live mode. None: keyboard lines are never refocused.
        self.front_app = front_app
        # Issue #236. When a terminal confirmation opens, the app in front
        # (the target) is recorded; when it closes, the app the user answered
        # in. An approved click after it records the app it brought forward
        # (`_retarget`). Until a keyboard line has been refocused,
        # `_refocus_due` is set.
        self._refocus_due = False
        self._refocus_target: int | None = None
        self._answered_in: int | None = None
        # The target this line was refocused to; re-read right before the send.
        self._send_to: int | None = None
        # An approved click left the app the user answered in (the terminal)
        # in front for the whole retarget wait: the app it brings, if any,
        # is not known yet. The next keyboard line adopts an app that is
        # neither the old target nor the terminal, else it is refused.
        self._target_pending = False
        # The user's per-app notes (app_notes.AppNotes); None = none sent.
        self.app_notes = app_notes
        # Pointer lane for `point "..."` lines; None = not available here.
        self.pointer = pointer
        # Accessibility element tables from the client (elements.ElementStore);
        # None = no tables here, coordinates only.
        self.elements = elements
        self.table = None  # the table shown to the model this turn
        # Where the pointer and keyboard focus will be once the lines assessed
        # so far have run (safety gate targets, `_plan`), and where the
        # held mouse button went down.
        self._pointer_at: tuple[int, int] | None = None
        self._focus: dict | None = None  # planned keyboard focus, None = unknown
        self._client_stale = False  # a line planned this turn moves focus: the client's report is old
        self._planned_held: set[str] = set()  # keys held once the planned lines have run
        # Bundle id of the app in front when the turn began, until a planned
        # line may bring another forward (`_plan`); None = unknown.
        self._plan_app: str | None = None
        self._hold_points: dict[int, tuple[int, int] | None] = {}  # id(hold mouse line) -> where it presses
        self._held_at: tuple[int, int] | None = None  # where the held mouse button went down
        self._focus_moved_t = 0.0  # monotonic time the last focus-moving line ran
        # (screen change count, session time) of the last shortcut sent, until a keyboard line waited for it
        self._shortcut_sent: tuple[int | None, float] | None = None
        # session time the last text was typed, until a Return waited for its results
        self._typed_t: float | None = None
        self._releasing = False  # letting go of a held mouse button as a run ends: the stop checks let it through
        self._moving_back = False  # the let-go move back is out and has not finished
        self.decider = decider
        self.ring = ring
        self.space = coordinate_space(provider, (config or BrainConfig()).coordinate_space)
        self.executor = executor
        self.gate = gate
        self.clock = clock
        self.telemetry = telemetry
        self.tasks = tasks or TaskStore()
        self.note_task_id: int | None = None  # the CLI shares its database with other processes
        # Ids of tasks said for afterwards ("after that, ..."): they start by
        # themselves when this one has ended, so the planner neither sees
        # them nor takes them up (server/session.py run_later).
        self.waiting_tasks = lambda: ()
        self.killswitch = killswitch or executor.killswitch
        self.cfg = config or BrainConfig()
        self.print = printer or Printer(clock)
        self.cursor = cursor
        self.ax_chain = ax_chain
        self.user_idle = user_idle
        self.confirmed: list[str] = []
        # A turn of arrow keys changed the screen: the moves of a "play N
        # moves" task have begun (keys_only). Arrows a popup swallowed do not count.
        self._arrows_landed = False
        self.feedback: list[str] = []
        self.transcript: list[str] = []
        # How much of `transcript` a prompt has carried: the rest arrived
        # after the last turn was planned (see follow_up and unheard).
        self.heard = 0
        # (commands run so far, the words) for what the user said while the task ran,
        # taken when a prompt first carries the words (prompt.commands_shown).
        self.said_at: list[tuple[int, str]] = []
        # Names of controls a command could not press because the screen had
        # moved on (stale_target), until the next list says what became of them.
        self._lost_controls: list[tuple[str, str]] = []  # (name, role)
        self.hints: list[str] = []
        # Hints that go to the model but stay out of run logs (the user's memory).
        self.private_hints: list[str] = []
        self.timings: list[ActionTiming] = []
        self.extra_images: list[Frame] = []
        self.interrupted = asyncio.Event()
        self._interrupt_reason = "user input"  # why `interrupted` was last set
        # Set by follow_up: the user spoke while this task runs (see _await_turn).
        self._steered = asyncio.Event()
        # The user asked to close or quit something (is_close_request), and
        # the line that did it once it ran: the task ends there and no other
        # line of the turn runs (it must never close the next tab or window).
        self._close_task = False
        self._closed: str | None = None
        # A terminal confirmation is open, and when the last one opened and
        # closed (time.monotonic): see ANSWER_KEY and _answers_prompt.
        self._answering = False
        self.clarified = False
        self._asked_t = float("inf")
        self._answered_t = float("-inf")
        # User takeovers that were not ignored: the CLI stops a type line
        # when this changes while it types (Executor.user_event_count).
        self.takeovers = 0
        self.task_from_partial = False
        self._done_summary: str | None = None
        self._settle_pending = False
        self._last_dispatch_t: float | None = None
        self._last_dispatch_client_t: float | None = None  # the client's own clock (ack `at`)
        self._last_posted_client_t: float | None = None  # same, for _last_mutating_cmd only
        self._last_mutating_cmd: Command | None = None
        self._changes_at_mutation: int | None = None  # the ring's change count before that command
        self._seq_at_mutation: int | None = None  # the ring's newest frame seq before that command
        self._watchers: list[asyncio.Task] = []  # app-response clocks, outlive their turn
        self._hold: asyncio.Event | None = None  # set = the next turn's commands may run
        self._turn_mutated = False
        self._model_failed = False  # the last turn ended because the model call failed
        self._turn_commands = 0  # command lines of the current turn handed to the dispatcher
        self.last_point = None  # PointResult of the last `point` line
        self._inspected = False  # guide: this turn asked to inspect, so another turn follows
        self._showed = False  # guide: this turn had a line that was not refused
        self._settings_at_start: bool | None = None  # the system's settings were in front when the task began
        self.no_effect: list[Command] = []  # lines that ran and changed nothing on screen
        self._accepted: list[str] = []  # prompts of the system this task answered, until the model was told to name them
        self._answered: list[str] = []  # all of them, until a done summary names them
        self._asked_system = False  # told once that the request names no system setting
        self._held_turn = False  # that happened this turn: skip the rest of it
        self._refused_turn = False  # private drive: a system shortcut was refused, skip the rest of the turn
        # Mouse drawing this turn (commands.MAX_STROKES_PER_TURN, MAX_STROKE_POINTS):
        # strokes started, move points in the stroke held now, and whether a
        # line went past a limit (the rest of the turn is skipped).
        self._turn_strokes = 0
        self._stroke_points = 0
        self._stroke_capped = False
        self._opened_app = False  # the client said that it opened an app, not a folder
        self._opened: str | None = None  # name of the last `open "..."` that ran
        self.said: list[str] = []  # say lines, in order (guide answers, follow-up context)
        # Verbs this turn ran (refused and denied lines included): a turn of
        # only say (and note/task) lines is a question to the user.
        self._turn_verbs: set[str] = set()
        self._moved_only = False  # the last turn's only lines were bare moves
        self.draw_budget = draw.DrawBudget()
        # Repeated-step guard: the action lines of this turn and of the last
        # turn that acted, and how many turns in a row repeated them.
        self._turn_actions: list[str] = []
        self._types_read = 0  # of them, typed text the field read back
        self._wait_from: int | None = None  # ring changes when the last action went out, or the turn began
        self._prev_actions: list[str] = []
        self._repeat_streak = 0
        # Turns in a row whose actions had the same shape (stall_shape) and
        # changed nothing on screen: scroll 920 650 0 650, then 0 700, then
        # 0 550 ... is one stalled action, whatever the amounts.
        self._stall_shape: tuple[str, ...] = ()
        self._stall_streak = 0
        self._unverified_dones = 0  # done refused this many turns in a row (UNVERIFIED_DONE_MAX)
        self._windows_at_turn: int | None = None  # the window count when the turn's actions began
        self.replans_skipped = 0  # stale-plan checks the element table answered without a frame upload
        # Element first (`_picture`): the next turn gets the screenshot
        # because a line failed or the model asked to look; from then on in
        # this task because it wrote pixel commands.
        self._want_picture = False
        self._pixels_used = False
        # A fast planner beside the user's own (providers/router.py): once a
        # turn of this task went to the user's provider, the rest do too.
        self._escalated = False
        # Areas (changed_rect) that changed on their own during this task, not
        # right after an action: a video, a ticker, an animated ad.
        self._changing_areas: list[list[int]] = []
        self._repeat_blocked: list[str] = []  # display lines for the stuck result
        self._turn_rejected: list[str] = []  # action lines of this turn that could not run as written
        self._looking = False  # this turn is shown what the last one drew
        self._before: Frame | None = None  # the screen before the first change (since the last `open`)
        self._edited = False  # a change to what the user has open that no look has checked yet
        self._ever_edited = False
        self._undos = 0
        self._acting_turns = 0  # turns of this task that did something
        self._told_not_in_front = False  # said once per `open` that the app did not come forward
        self._show_before = False  # this turn gets `_before` next to the screen as it is now
        self._looked_for = ""  # the done summary the next turn was asked to check
        self._claim = ""  # what this turn was about to say right before its done
        self._tracing_turn = 0  # the first observation after a batch of number keys
        self._checking_playback = False
        self._looks = 0  # dones sent back once with the picture of what the turn did
        self._gave_up = False  # a done that said "couldn't" was sent back once
        self._retried_answer = False  # a refusal with no attempted action got a second opinion
        self._tried = False  # something of this task was carried out
        self._read_pending = False
        self._resume_unseen = False  # no action since a takeover established the result
        self._entered = ""  # what this task typed, or pressed as keys with short labels
        self._results_checked: set[str] = set()  # reported numbers the model has traced back to its steps
        self._unsaid: str | None = None  # a "couldn't" that was not said aloud: another way comes first

    # ------------------------------------------------------------------ utils
    def _log(self, type_: str, **fields) -> None:
        if self.telemetry:
            self.telemetry.event(type_, **fields)

    def _answers_prompt(self, keycode: int | None, at: float) -> bool:
        """Was a key pressed at `at` (time.monotonic, on the monitor's
        thread) part of the answer to a terminal confirmation? The loop may
        handle the key's callback long after it was pressed (it is busy
        posting a typed chunk), so the window is judged by when the key was
        pressed, never by when the loop got to it."""
        if at < self._asked_t:
            # Pressed before the last prompt opened, even when the loop
            # handles it only while that prompt is open: a takeover.
            return False
        if self._answering:
            return True
        # Any key pressed while the prompt was open, or a Return or keypad
        # Enter that came up to ANSWER_GRACE_S after it closed (also one that
        # reads the same time as the close on a 15.6 ms Windows clock). Any
        # other key at or after the close is a takeover.
        return at < self._answered_t or (keycode in RETURN_KEYCODES and at - self._answered_t < ANSWER_GRACE_S)

    def interrupt(self, reason: str = "user input", keycode: int | None = None, at: float | None = None) -> None:
        """Called from the input monitor (on the loop) when the user takes
        over. `at`: time.monotonic when the key was pressed (None: now)."""
        if reason == ANSWER_KEY and self._answers_prompt(keycode, time.monotonic() if at is None else at):
            # The user is typing the answer to a terminal confirmation (y,
            # Return), or its Return arrived late: not a takeover. The kill
            # switch (Esc twice) and a mouse takeover still stop the line.
            self._log("interrupt_ignored", reason=reason)
            return
        if reason.startswith("user"):
            self.takeovers += 1
            if self._target_pending:
                # Issue #236: after the user takes over, the app a pending
                # click may bring is never adopted, and the old target is not
                # typed into either: no target until the next prompt records
                # one, so a keyboard line before it is refused (log only).
                self._target_pending = False
                self._refocus_target = None
                self._log("refocus", line="", result="pending_cleared", reason=reason)
        self._interrupt_reason = reason
        self.interrupted.set()
        self._log("interrupt", reason=reason)

    def add_utterance(self, text: str) -> None:
        """Final transcript. If the task started from a partial, upgrade it."""
        self.transcript.append(text)
        if self.task_from_partial and getattr(self, "task", None):
            self.task_from_partial = False
            if text.strip() != self.task.strip():
                self.feedback.append(f"The user finished speaking; full request: {text!r}")
                self.task = text

    def carries_on(self, earlier: "Brain") -> None:
        """This run goes on with the task `earlier` was stopped in ("go on"
        after a pause): the commands that ran, what the user said on the way
        and what was entered count as this run's own, so the planner sees
        them as in any later turn and a result is still traced back to them."""
        self.confirmed = list(earlier.confirmed)
        self.transcript = list(earlier.transcript)
        self.heard = len(self.transcript)
        self.said_at = [(at, text) for at, text in earlier.said_at if at <= len(self.confirmed)]
        self._entered = earlier._entered
        self._tried = earlier._tried
        self._resume_unseen = True
        self._arrows_landed = earlier._arrows_landed
        self._want_picture = True  # the user had the screen meanwhile
        self.feedback.append(
            "The user paused this task at this point and has now said to go on. They may have changed something "
            "meanwhile: plan from the screen as it is now. Keep the steps that ran and are still right, and carry "
            "out every step that is still missing in the app itself; a result counts only once the app shows it. "
            "Do not start over."
        )

    def follow_up(self, text: str, kind: str = "latest") -> None:
        """Always listening: the user spoke again while this task runs. The
        next turn's prompt carries it (User said, and once as feedback), so
        the model folds it into the task instead of a second task starting.

        kind (one microphone mode, talk.py): "add" is a further step, taken
        up at the next turn without cancelling the one being planned;
        "change" is a correction, and "latest" what is not sorted: both
        cancel the turn in flight, and the next one plans from the screen
        as it is now."""
        self.transcript.append(text)
        if kind == "add":
            self.feedback.append(
                f"The user said while you work: {text!r}. Keep going if unrelated. Otherwise include this detail "
                "in the current task, preserving completed work. Do not start over."
            )
            return
        if kind == "change":
            self.feedback.append(
                f"The user corrected the task: {text!r}. Plan again from the screen as it is now. First work out "
                "which of the steps that ran the correction makes wrong, and redo those and what was built on "
                "them. Keep the steps that are still right and do not repeat them."
            )
        else:
            self.feedback.append(
                f"The user just said: {text!r}. It is their latest instruction and wins over the task line: "
                "if it asks for something else, drop the old goal and do only this; if it adds or changes a "
                "step, fold it in. If unrelated, continue the current task."
            )
        # Steer: a turn planned before this was said is cancelled (its model
        # call and the lines it has not run yet), and the next turn plans
        # from the newest instruction (run, _await_turn).
        self._steered.set()

    async def _await_turn(self, turn_task: asyncio.Task):
        """The turn's (commands, stopped), or None when the user spoke after
        its prompt was built: then the turn is cancelled (the model call ends
        and its queued lines never run) so the next one acts on what they
        said. A follow-up the prompt already carried leaves the turn alone."""
        try:
            while True:
                steer = asyncio.create_task(self._steered.wait())
                try:
                    await asyncio.wait({turn_task, steer}, return_when=asyncio.FIRST_COMPLETED)
                finally:
                    steer.cancel()
                if turn_task.done():
                    return turn_task.result()
                self._steered.clear()
                if self.unheard() and not self.killswitch.stopped:
                    turn_task.cancel()
                    await asyncio.gather(turn_task, return_exceptions=True)
                    return None
        except asyncio.CancelledError:
            turn_task.cancel()
            await asyncio.gather(turn_task, return_exceptions=True)
            raise

    def lost_controls(self, table) -> list[str]:
        """What became of each control a command could not press because the
        screen had moved on, read off this turn's list: its new id, or that
        no control has that name any more.

        Live: `press #4 "All Clear"` failed because the button had become
        "Clear". The planner pressed "Clear" for it, which in that app keeps
        the operation that was pending, and the sum came out wrong. A similar
        name is not the same control.
        """
        lost, self._lost_controls = self._lost_controls, []
        items = getattr(table, "elements", None)
        if not lost or not isinstance(items, dict):
            return []
        out = []
        for name, role in lost:
            # The same kind of control under the same name: a field with a
            # button's name is not the button.
            ids = [
                n
                for n, el in items.items()
                if isinstance(el, dict) and element_role(el) == role and element_is_named(el, name)
            ]
            if len(ids) == 1:
                out.append(f"{quote(name[:80])} is #{ids[0]} in this turn's list: use that id.")
            elif ids:
                out.append(
                    f"{len(ids)} controls are named {quote(name[:80])} in this turn's list "
                    f"({', '.join(f'#{n}' for n in ids[:6])}): pick the one in the place you meant."
                )
            else:
                out.append(
                    f"No control is named {quote(name[:80])} any more: it is gone or has another name now. Do not "
                    "take a control with a similar name for the same one, it may do less or something else. Read "
                    "this turn's list and the screen, press what does what the task needs, and check the result "
                    "before you go on."
                )
        return out

    def unheard(self) -> list[str]:
        """What the user said after the last prompt was built: no turn saw it."""
        return self.transcript[self.heard :]

    def _cursor_px(self, frame: Frame) -> tuple[int, int] | None:
        if not self.cursor or frame.display is None:
            return None
        try:
            gx, gy = self.cursor()
        except Exception:
            return None
        return Mapping.for_frame(frame).to_shot(gx, gy)

    async def _decide(self, questions, *, text: str, images=()) -> list | None:
        if self.decider is None:
            return None
        t0 = time.perf_counter()
        try:
            # asyncio.timeout, not wait_for: on Python 3.11 wait_for drops a
            # cancel that lands as the answer arrives (tests/test_no_wait_for.py).
            async with asyncio.timeout(8.0):
                answers = await self.decider.decide(questions, text=text, images=list(images))
        except Exception as exc:
            self.print(f"decide {','.join(q.name for q in questions)} failed: {type(exc).__name__}: {str(exc)[:120]}")
            self._log("decision_error", questions=[q.name for q in questions], error=str(exc)[:300])
            return None
        ms = (time.perf_counter() - t0) * 1000
        self._log(
            "decision",
            backend=getattr(self.decider, "name", ""),
            ms=round(ms, 1),
            answers=[{k: v for k, v in a.__dict__.items() if v is not None} for a in answers],
        )
        return answers

    # --------------------------------------------------------------- grounding
    async def ground_target(self, utterance: str, frame: Frame) -> None:
        """Resolve 'this/that' to an AX element near the cursor via `target`."""
        if not DEICTIC.search(utterance) or not self.ax_chain or not self.cursor or frame.display is None:
            return
        try:
            gx, gy = self.cursor()
            chain = self.ax_chain(gx, gy)
        except Exception:
            return
        labels, seen = [], set()
        for el in chain:
            lbl = el.label()
            if lbl not in seen:
                seen.add(lbl)
                labels.append((lbl, el))
        if len(labels) < 2:
            if labels:
                self.hints.append(f"Element under the cursor: {labels[0][0]}")
            return
        answers = await self._decide(
            [dq.target([l for l, _ in labels])], text=f"User said: {utterance}", images=[frame]
        )
        if not answers or answers[0].choice is None:
            return
        el = dict(labels)[answers[0].choice]
        m = Mapping.for_frame(frame)
        center = m.to_shot(el.x + el.w / 2, el.y + el.h / 2) if el.w else None
        if center and self.space == NORM1000:
            center = (round(center[0] * 1000 / frame.width), round(center[1] * 1000 / frame.height))
        where = f" at {center[0]} {center[1]}" if center else ""
        self.hints.append(f"User most likely means: {answers[0].choice}{where}")
        self.print(f"target -> {answers[0].choice}{where}")

    # ---------------------------------------------------------------- dispatch
    def refuses(self, cmd: Command) -> bool:
        """Guide mode never acts: True for every line it does not allow.
        Private Drive: True for system shortcuts and the rest of their turn,
        but never for the move back and release that let go of the mouse."""
        if (
            self.cfg.private_drive
            and not self._releasing
            and (self._refused_turn or private_drive_shortcut(cmd, self.cfg.platform))
        ):
            return True
        if self._held_turn and not self._releasing:
            return True
        return self._leaves_for_settings(cmd) or (self.cfg.guide and cmd.verb not in GUIDE_VERBS)

    def _leaves_for_settings(self, cmd: Command) -> bool:
        """This line opens the system's own settings though nothing the user
        said is about the computer. Live: "change the colour theme to a light
        one", meant for an editor that was still opening, turned the whole
        Mac light. Asked once per task (`_asked_system`)."""
        if self._asked_system or self.cfg.guide:
            return False
        if cmd.verb == "open":
            name = cmd.args.get("text")
        elif cmd.verb == "el_press":
            name = element_name(cmd.args.get("element") or {})
        elif cmd.verb in ("click", "double") and "x" in cmd.args:
            name = element_name(self._listed_at(cmd.args["x"], cmd.args["y"]) or {})  # its Dock icon, by pixel
        else:
            name = ""
        arrived = (
            self._settings_at_start is False
            and cmd.verb in ("click", "double", "drag", "el_press", "el_type", "el_set")
            and self._settings_in_front()
        )
        if not arrived and not self._names_settings(name):
            return False
        said = " ".join([self.task, *self.transcript[-3:]])
        return not NAMES_THE_SYSTEM.search(said)

    def _names_settings(self, name: object) -> bool:
        names = SYSTEM_SETTINGS.get(resolve_platform(self.cfg.platform), frozenset())
        return str(name or "").strip().rstrip(".…").lower() in names

    def _settings_in_front(self) -> bool:
        return self._names_settings(self.frontmost_app()) or (self._plan_app or "").lower() in SETTINGS_BUNDLES

    def _listed_at(self, x: float, y: float) -> dict | None:
        """The smallest element of this turn's list at a point."""
        hits = [
            el
            for el in (self.table.elements.values() if self.table is not None else ())
            if el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"]
        ]
        return min(hits, key=lambda el: el["w"] * el["h"], default=None)

    def _not_run(self, cmd: Command) -> None:
        """A line that did not run (refused, skipped, denied or failed) was
        planned at stream time as if it would: drop the focus it planned."""
        if moves_focus(cmd):
            self._focus = None

    def _refuse(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> None:
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        if self._held_turn:
            self.confirmed.append(f"{cmd.as_written} (skipped: an earlier line was refused)")
            self._finish_timing(timing)
            return
        if self._leaves_for_settings(cmd):
            self._asked_system = self._held_turn = self._want_picture = True
            front = self.frontmost_app()
            self.confirmed.append(f"{cmd.as_written} (not run: the request names no system setting)")
            self.feedback.append(
                f"{cmd.as_written} was not run: it changes the whole computer, and the user named neither the computer "
                f"nor a system setting. {f'The app in front is {front!r}. ' if front else ''}Take the request as about "
                "what the user has open: use that app's own menus, settings or command search, or bring the app it is "
                "about to the front. If it could mean the app or the computer, or the app it is about is not open, "
                'ask with one say "...?" and stop. Only if it can mean nothing but the whole computer, write the line again.'
            )
            self.print(f"  HELD {cmd.raw}: the request names no system setting")
            self._log("settings_held", line=cmd.raw)
            self._finish_timing(timing)
            return
        if not self.cfg.guide:
            # Private Drive: never a `done` from a turn whose plan could not run.
            if self._refused_turn:
                self.confirmed.append(f"{cmd.as_written} (skipped: an earlier line was refused)")
            else:
                self._refused_turn = True
                self.confirmed.append(f"{cmd.as_written} (refused: private mode)")
                if resolve_platform(self.cfg.platform) == "macos":
                    why = (
                        "in Private mode keys go only to the shared app, so system shortcuts (app search, "
                        "the app switcher) and screenshots do nothing"
                    )
                else:
                    why = "in Private mode system shortcuts and screenshots are not sent"
                self.feedback.append(
                    f"{cmd.as_written} refused: {why}. Work inside the shared app. The rest of that turn was skipped."
                )
                self.print(f"  REFUSED {cmd.raw}: private mode")
                self._log("private_refused", line=cmd.raw)
            self._finish_timing(timing)
            return
        self.confirmed.append(f"{cmd.as_written} (refused: guide mode never acts)")
        self.feedback.append(
            f"{cmd.as_written} refused: Guide mode never acts. Show it with point, circle or arrow "
            "and let the user do it."
        )
        self.print(f"  REFUSED {cmd.raw}: guide mode")
        self._log("guide_refused", line=cmd.raw)
        self._finish_timing(timing)

    def refuses_draw(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> bool:
        """Check a draw line once (capability and limits). True: refused here,
        with feedback for the model; the run goes on (a drawing is not an action)."""
        if cmd.verb not in draw.ALL_DRAW_VERBS:
            return False
        timing.extra["draw_checked"] = True
        why = self._draw_refusal(cmd)
        if why is None:
            return False
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["soft"] = True
        self.confirmed.append(f"{cmd.as_written} (not drawn: {why})")
        self.feedback.append(f"{cmd.as_written} not drawn: {why}")
        self.print(f"  NOT DRAWN {cmd.raw}: {why}")
        self._log("draw_refused", line=cmd.raw, reason=why)
        self._finish_timing(timing)
        return True

    def skips_past_stroke_limit(self, cmd: Command, timing: ActionTiming, assessment: asyncio.Task | None) -> bool:
        """Count a line against this turn's mouse-drawing limits, once, in
        command order. True: it went past a limit, or an earlier line did, so
        it is skipped. A drawing is otherwise bounded only by the model's
        reply, and the prompt's limit is only text. Not a denial: the run goes
        on, and the model finishes the drawing on the next turn."""
        timing.extra["stroke_checked"] = True
        why = self._stroke_limit(cmd)
        if why is None:
            return False
        first = not self._stroke_capped
        self._stroke_capped = True
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        if cmd.verb == "hold" and cmd.args.get("key") == "mouse":
            self._hold_points.pop(id(cmd), None)
            self._planned_held.discard("mouse")  # the button never goes down
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["soft"] = True
        timing.extra["stroke_limit"] = True
        self.confirmed.append(f"{cmd.as_written} (skipped: {why})")
        if first:
            self.feedback.append(
                f"{cmd.as_written} and the rest of that turn were skipped: {why}. One turn draws at most "
                f"{MAX_STROKES_PER_TURN} strokes and {MAX_STROKE_POINTS} move points in one stroke; "
                "look at the new screenshot and draw the rest now."
            )
            self.print(f"  SKIPPED {cmd.raw}: {why}")
            self._log("stroke_limit", line=cmd.raw, reason=why)
        self._finish_timing(timing)
        return True

    def _stroke_limit(self, cmd: Command) -> str | None:
        """Why a line may not run under this turn's drawing limits, or None.
        Counts strokes (`drag`, `hold mouse`) and moves while the button is
        held. Once a line went past, every later line of the turn is skipped,
        except a release: letting go of what is held always runs."""
        held = self._held_at is not None or self.gate.mouse_held()
        if self._stroke_capped:
            if cmd.verb == "release" and (cmd.args.get("key") != "mouse" or held):
                return None
            return "an earlier line went past the drawing limit"
        if cmd.verb == "drag" or (cmd.verb == "hold" and cmd.args.get("key") == "mouse"):
            if self._turn_strokes >= MAX_STROKES_PER_TURN:
                return f"more than {MAX_STROKES_PER_TURN} strokes in one turn"
            self._turn_strokes += 1
            if cmd.verb == "hold":
                self._stroke_points = 0
        elif cmd.verb == "move" and held:
            if self._stroke_points >= MAX_STROKE_POINTS:
                return f"more than {MAX_STROKE_POINTS} move points in one stroke"
            self._stroke_points += 1
        return None

    def _draw_refusal(self, cmd: Command) -> str | None:
        """Why a draw line may not go out (capability, limits), or None."""
        if not self.cfg.draw and not draw.is_legacy(cmd):
            return (
                "this client cannot draw that; use say, point, or plain circle, arrow and highlight "
                "lines without labels, ids or options"
            )
        return self.draw_budget.check(cmd, self.clock.now())

    def draw_event(self, kind: str, ids: list[str] | None = None, by: str = "user") -> None:
        """The client reported something about the drawings (`draw.event`)."""
        if kind == "cleared":
            self.draw_budget.cleared()
        elif kind == "dismissed":
            self.draw_budget.dismissed(ids or [])
        line = draw.feedback_line(kind, ids, by)
        # The same news twice tells the model nothing new (a drawing that
        # settled twice, a repeated pause): keep the first copy.
        if line not in self.feedback:
            self.feedback.append(line)

    def _hit(self, x: int, y: int) -> dict | None:
        """The smallest element of this turn's table under a point, or None."""
        table = self.table
        if table is None:
            return None
        hits = [
            (el["w"] * el["h"], n, el)
            for n, el in table.elements.items()
            if el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"]
        ]
        return min(hits, key=lambda h: (h[0], h[1]))[2] if hits else None

    def _under(self, cmd: Command) -> str:
        """For a pixel click, the smallest element of this turn's table under
        the point (`button "Delete selected"`); "" when there is no table, no
        element there, or the command is not a click."""
        if cmd.verb not in ("click", "double") or "x" not in cmd.args:
            return ""
        el = self._hit(cmd.args["x"], cmd.args["y"])
        return element_describe(el) if el else ""

    def client_focus(self) -> dict | None:
        """The element with keyboard focus as the client last reported it
        (client.state `ax_focus`), as an element dict; None here."""
        return None

    def _note_focus_moved(self) -> None:
        """A line that may have moved keyboard focus just ran: older focus
        reports from the client no longer count."""
        self._focus_moved_t = time.monotonic()

    def _focused(self) -> list[dict]:
        """What Space or Return would press: the brain's planned focus and,
        unless a line planned since may have moved focus, the client's report
        when it is newer than the last line that did. Both are checked: a
        fresh report of button "Delete selected" asks even when an earlier
        turn planned focus on a text field. [] when neither can be named
        (the gate then asks)."""
        out = [self._focus] if self._focus is not None else []
        if not self._client_stale and (f := self.client_focus()):
            out.append(f)
        return out

    def _plan(self, cmd: Command) -> dict:
        """What the safety gate needs about where a line lands, as
        `gate.assess` keywords. Call once per command in command order: it
        also advances the planned pointer, keyboard focus and held keys,
        which streamed lines are assessed against before the earlier lines
        have run.

        targets:
        - click / double: the element under the point; drag: under the drop.
        - hold mouse / release mouse: the element under the pointer (the last
          point a line moved it to), since a button fires where it is
          released.
        - press or hold of Space or Return, and typing a space or line break:
          the focused element (`_focused`).
        held: keys a `hold` line before this one keeps down, so `hold cmd`
        then `press return` is checked as Cmd+Return.
        app: the bundle id of the app keys went to when the turn began
        (`_plan_app`, read by `front_bundle()`), until a line planned before
        this one may have sent keys elsewhere (`keeps_app`); then None for the
        rest of the turn."""
        v, a = cmd.verb, cmd.args
        held = frozenset(self._planned_held)
        app, focus_before = self._plan_app, self._focus
        out: list[dict | None] = []
        focus_key = (v == "press" and bool(set(a["keys"]) & FOCUS_KEYS)) or (v == "hold" and a.get("key") in FOCUS_KEYS)
        if v in ("click", "double") and "x" in a:
            out.append(self._hit(a["x"], a["y"]))
        elif v == "drag":
            out.append(self._hit(a["x2"], a["y2"]))
        elif (
            v in ("hold", "release")
            and (a.get("key") == "mouse" or (a.get("key") == "all" and "mouse" in self._planned_held))
            and self._pointer_at is not None
        ):
            out.append(self._hit(*self._pointer_at))
        elif focus_key or (v == "type" and any(c in a["text"] for c in " \n\r")):
            out += self._focused()
        targets = [e for e in out if e]
        # Planned state after this line.
        if v in ("move", "click", "double", "scroll") and "x" in a:
            self._pointer_at = (a["x"], a["y"])
        elif v == "drag":
            self._pointer_at = (a["x2"], a["y2"])
        if v == "hold" and a.get("key") == "mouse":
            self._hold_points[id(cmd)] = self._pointer_at
            self._planned_held.add("mouse")
        elif v == "hold":
            self._planned_held.add(a["key"])
        elif v == "release" and a.get("key") == "all":
            self._planned_held.clear()
        elif v == "release":
            self._planned_held.discard(a["key"])
        if moves_focus(cmd):
            self._client_stale = True
            if v in ("el_type", "type") and leaves_field_at(a["text"]) >= 0:
                # A typed Tab, backtab or Escape (any control character but a
                # line break) can move focus to a control the brain cannot
                # name: the next Space, Return or spaced text asks.
                self._focus = None
            elif v in ("el_focus", "el_type"):
                self._focus = a.get("element")
            elif v == "type":
                pass  # typing stays in the focused element
            elif v in ("el_press", "click", "double") or focus_key:
                # A text field keeps focus once clicked; a button may open a
                # dialog whose default button takes it.
                el = a.get("element") if v == "el_press" else (targets[0] if targets else None)
                self._focus = el if el and el.get("role") in TEXT_ROLES else None
            else:
                self._focus = None
        if v in ("click", "double"):
            hit = targets[0] if targets else None
        elif v in ("move", "scroll") and "x" in a:
            hit = self._hit(a["x"], a["y"])
        else:
            hit = None
        if not keeps_app(cmd, hit, focus_before, held, self.clicks_keep_app(), self.keys_keep_app()):
            self._plan_app = None
        return {"targets": targets, "held": held, "app": app}

    async def _let_go_before_exit(self, why: str) -> None:
        """A run is ending (done, early done, max turns, timeout, an
        interrupt, an error or a cancel) with the mouse button still down.
        Letting go where the pointer is would fire the control under it: move
        back to where the button went down and let go there first, even after
        a stop. Best effort: if the move does not run, the button stays down."""
        if self._held_at is None:
            return
        frame = self.ring.newest()
        release = parse_line("release mouse")
        if frame is None or not isinstance(release, Command):
            return
        now = self.clock.now()
        timing = ActionTiming(0, 0, f"release mouse  [{why}]", frame.t, now, now, now, now)
        self._releasing = True
        try:
            await self._release_where_pressed(release, timing, frame)
        finally:
            self._releasing = False

    async def _let_go_bounded(self, why: str) -> None:
        """`_let_go_before_exit` within LET_GO_TIMEOUT_S, for a run or a
        batch that is ending on an error, a cancel or a closed connection.
        When the move back stalls (a slow client), the release still goes
        out after it: the client runs lines in order, so it lets go where the
        move left the pointer, not over the control the drag ended on."""
        try:
            async with asyncio.timeout(LET_GO_TIMEOUT_S):
                await self._let_go_before_exit(why)
        except BaseException:
            pass  # best effort; held input is released after this either way
        if self._moving_back:
            self._moving_back = False
            try:
                async with asyncio.timeout(1):
                    await self._release_after_stalled_move()
            except BaseException:
                pass

    async def _release_after_stalled_move(self) -> None:
        """Send `release mouse` without waiting for it to run. Commands run
        in this process here, so a move back cannot stall: nothing to do."""

    async def _release_where_pressed(self, release: Command, timing: ActionTiming, frame: Frame) -> None:
        """A refused `release mouse` still leaves the button down, and letting
        go where the pointer is (Stop and Esc twice release every held
        button) would fire the control under it. Move back to where the
        button went down and let go there, only once the move ran: dragging
        off a control before letting go cancels it. Both lines skip the gate:
        they undo a press the gate allowed."""
        at, self._held_at = self._held_at, None
        if at is None:
            return
        back = parse_line(f"move {at[0]} {at[1]}", width=frame.width, height=frame.height)
        if not isinstance(back, Command):
            return
        self._pointer_at = at
        for c in (back, release):
            done = asyncio.get_running_loop().create_future()
            done.set_result(Verdict("allow", "release where pressed (the release was refused)"))
            now = self.clock.now()
            t = ActionTiming(
                timing.turn, timing.index, f"{c.raw}  [release where pressed]", timing.frame_t, now, now, now, now
            )
            self._moving_back = c is back  # stays set if the move stalls and is cancelled
            await self._dispatch(c, t, frame, done)
            self._moving_back = False
            ran = (
                self.timings
                and self.timings[-1] is t
                and t.extra.get("verdict") == "allow"
                and not t.extra.get("error")
            )
            if not ran:
                # Not let go here, where the drag got to: releasing held
                # input (the executor, or the client's own stop) takes the
                # button back to where it went down first.
                self.print(f"  {c.raw} did not run: held input is let go where the button went down")
                return

    def _snap(self, cmd: Command) -> Command:
        """`point X Y` on an element of this turn's table becomes `point #N`:
        the client then flies to the element's exact frame (re-read when it
        runs) instead of the model's pixel guess. The smallest element under
        the point wins; with none, the pixel point stays."""
        table = self.table
        if table is None or cmd.verb != "point_at":
            return cmd
        x, y = cmd.args["x"], cmd.args["y"]
        hits = [
            (el["w"] * el["h"], n, el)
            for n, el in table.elements.items()
            if el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"]
        ]
        if not hits:
            return cmd
        _, n, el = min(hits, key=lambda h: (h[0], h[1]))
        label = cmd.args.get("label") or element_name(el)[:MAX_LABEL_CHARS]
        line = f"point #{n}" + (f" {quote(cmd.args['label'])}" if cmd.args.get("label") else "")
        return Command(
            "el_point",
            {"el": n, "element": el, "table": table.table, "label": label},
            line,
            cmd.index,
            source=cmd.as_written,
        )

    def _stopping(self) -> bool:
        """The kill switch or an interrupt is set, outside the move back and
        release that let go of a held mouse button (those run after a stop)."""
        return (self.killswitch.stopped or self.interrupted.is_set()) and not self._releasing

    def _skip_stopped(self, cmd: Command, timing: ActionTiming, held: set[str] | None = None) -> None:
        """The run stopped while this line waited for the gate (the decider,
        or the user's answer): it is not sent. Not a failure or a denial, so
        an interrupt stays an interrupt and does not become a stop. `held` is
        the gate's held keys before this line's finalize."""
        timing.dispatched_t = self.clock.now()
        timing.extra["skipped"] = "interrupted"
        if held is not None and held != self.gate.held:
            # finalize counted a hold (or a release) that never reached the OS.
            self.gate.held.clear()
            self.gate.held.update(held)
        if cmd.verb in MUTATING and self._turn_actions and self._turn_actions[-1] == cmd.as_written:
            self._turn_actions.pop()  # _repeats recorded a line that never ran
        if cmd.verb in draw.ALL_DRAW_VERBS:
            self.draw_budget.release(cmd)
        if cmd.verb == "hold" and cmd.args.get("key") == "mouse":
            self._planned_held.discard("mouse")  # the button never went down
        self._not_run(cmd)
        self.confirmed.append(f"{cmd.as_written} (skipped: interrupted)")
        self.print(f"  SKIPPED {cmd.raw}: stopped before it was sent")
        self._log("stop_skipped", line=cmd.raw)
        self._finish_timing(timing)

    async def _finalize(self, cmd: Command, assessed: Verdict) -> Verdict:
        """gate.finalize. In the CLI the user answers a confirmation at the
        terminal, and the input monitor sees those keys: while the prompt is
        open they are the answer, not a takeover (`interrupt`)."""
        confirm = self.gate.confirm
        if confirm is None or self.cfg.app_client:
            return await self.gate.finalize(cmd, assessed)

        async def answered(c: Command, v: Verdict) -> bool:
            return await self._ask_terminal(confirm, c, v)

        self.gate.confirm = answered
        try:
            return await self.gate.finalize(cmd, assessed)
        finally:
            self.gate.confirm = confirm

    async def _ask_terminal(self, confirm, c: Command, v: Verdict) -> bool:
        """One terminal confirmation (the gate's, or `_ask_to_adopt`'s). While
        it is open the keys the user types are the answer, not a takeover."""
        self._answering = True
        self._asked_t = time.monotonic()
        try:
            if self.front_app is not None:
                # Every prompt records the app in front again (an approved
                # click may have brought another app forward since the
                # last one), unless that is the app the user answered the
                # last prompt in: then the terminal is still in front and
                # the target recorded before stays. Not readable: no
                # target, and the next keyboard line is refused.
                front = await asyncio.to_thread(self.front_app.front_pid)
                if front is None or front != self._answered_in:
                    self._refocus_target = front
                    self._target_pending = False
            ok = await confirm(c, v)
        finally:
            self._answering = False
            self._answered_t = time.monotonic()
            if self.front_app is not None:
                self._refocus_due = True
                self._answered_in = None
        if self.front_app is not None:
            self._answered_in = await asyncio.to_thread(self.front_app.front_pid)
        return ok

    async def _ask_to_adopt(self, cmd: Command, pid: int) -> str | None:
        """A click is pending and an app that is neither the old target nor
        the terminal is in front: it may be the app the click brought, or one
        that came forward on its own (a Gatekeeper or update dialog). Ask the
        user, through the terminal prompt, before typing into it. Returns None
        on a yes (the prompt re-recorded the target and the app answered in,
        as any prompt does), else the reason the line is refused: no terminal
        prompt here, an unreadable bundle id, a system agent on the floor list
        (`ADOPT_NEVER`, refused without asking), or a no."""
        confirm = self.gate.confirm
        if confirm is None or self.cfg.app_client or self.front_app is None:
            return "adopt_cannot_ask"
        bundle = await asyncio.to_thread(self.front_app.bundle_id, pid)
        if bundle is None:
            return "adopt_bundle_unknown"
        if bundle.lower() in ADOPT_NEVER:
            self._log("refocus", line=cmd.verb, result="adopt_never", bundle=bundle)
            return "adopt_never"
        name = await asyncio.to_thread(self.front_app.app_name, pid) or bundle
        verdict = Verdict("confirm", reason=f'the click brought "{name}" ({bundle}) forward; type into it?')
        self._log("refocus", line=cmd.verb, result="adopt_ask", bundle=bundle)
        # The prompt records the app in front when it opens as the target, as
        # every prompt does. Only an explicit yes that still names this app
        # may keep it: on a no, a timeout, EOF, Ctrl+C, an exception, or a
        # yes after the app in front changed (`adopt_changed`), the target
        # is dropped. A refusal can become "skipped: interrupted" (mouse input
        # while answering) and the run goes on: the next keyboard line before
        # a new prompt must then be refused (`no_target`), never sent to it.
        adopted = False
        try:
            if not await self._ask_terminal(confirm, cmd, verdict):
                return "adopt_declined"
            target, answered_in = self._refocus_target, self._answered_in
            if self._target_pending or target != pid or answered_in is None or target == answered_in:
                return "adopt_changed"
            adopted = True
            return None
        finally:
            if not adopted:
                self._refocus_target = None
                self._target_pending = False
                self._log("refocus", line=cmd.verb, result="adopt_target_dropped")

    async def _settle_after_shortcut(self, cmd: Command) -> None:
        """Before the first keyboard line after a shortcut: wait until the
        screen shows what the shortcut opened (at most SHORTCUT_SETTLE_S), so
        `press cmd+space` then `type "Calculator"` types into Spotlight."""
        sent = self._shortcut_sent
        if sent is None or not sends_keys(cmd):
            return
        self._shortcut_sent = None
        if self.cfg.dry_run:
            return
        changes_before, sent_t = sent
        deadline = sent_t + SHORTCUT_SETTLE_S
        while self.clock.now() < deadline and not self._stopping():
            changes = getattr(self.ring, "changes", None)
            if changes is not None and changes_before is not None and changes != changes_before:
                await asyncio.sleep(SHORTCUT_FOCUS_S)
                return
            await asyncio.sleep(SHORTCUT_POLL_S)

    async def _settle_before_return(self, cmd: Command) -> None:
        """Before Return right after typing: wait until the screen is still
        for TYPED_QUIET_S (results listed), at most TYPED_SETTLE_MAX_S after
        the text was sent, so `type "Calculator"` then `press return` in
        Spotlight opens Calculator."""
        typed_t = self._typed_t
        if typed_t is None or not presses_return(cmd):
            return
        self._typed_t = None
        if self.cfg.dry_run:
            return
        deadline = typed_t + TYPED_SETTLE_MAX_S
        changes = getattr(self.ring, "changes", None)
        still_since = typed_t
        while self.clock.now() < deadline and not self._stopping():
            now_changes = getattr(self.ring, "changes", None)
            if now_changes != changes:
                changes, still_since = now_changes, self.clock.now()
            elif self.clock.now() - still_since >= TYPED_QUIET_S:
                return
            await asyncio.sleep(SHORTCUT_POLL_S)

    async def _refocus(self, cmd: Command) -> str | None:
        """Issue #236: before the first keyboard line after a terminal
        confirmation, bring the target app back to the front and check it is
        frontmost. Returns TARGET_NOT_IN_FRONT when it cannot (the line must
        not be sent), else None. Also refused: no target (the frontmost app
        could not be read) and a target that is the app the user answered in
        (the terminal was in front when the prompt opened), since typing
        there is what this guards against; the app the user answered in
        could not be read (the terminal check cannot be made); a third app
        in front, neither the target nor the app the user answered in, when
        no click is pending (a dialog that came forward on its own), or
        unreadable. With a pending target (`_retarget`: a click left the
        terminal in front): the terminal or the old target in front is
        refused (the click brought nothing that can be confirmed), and any
        other app in front is adopted as the target only after the user says
        yes at a terminal prompt (`_ask_to_adopt`; system agents and an
        unreadable bundle id are refused without asking). On success the target is kept in `_send_to`
        for `_still_in_front`."""
        if not self._refocus_due or self.front_app is None or not sends_keys(cmd) or self._stopping():
            return None
        target, answered_in = self._refocus_target, self._answered_in
        if target is None or answered_in is None or target == answered_in:
            if target is None:
                result = "no_target"
            elif answered_in is None:
                result = "answered_in_unknown"
            else:
                result = "target_is_terminal"
            return self._refuse_keys(cmd, result)
        front = await asyncio.to_thread(self.front_app.front_pid)
        if self._target_pending:
            if front is None or front == answered_in:
                return self._refuse_keys(cmd, "pending_terminal_in_front")
            if front == target:
                return self._refuse_keys(cmd, "pending_old_target_in_front")
            why = await self._ask_to_adopt(cmd, front)
            if why is not None:
                return self._refuse_keys(cmd, why)
            if self._stopping():
                return None  # stopped during the ask: the stop check skips the line
            # A yes for this app: the ask recorded it as the target (clearing
            # pending) and the app the user answered in.
            target, answered_in = self._refocus_target, self._answered_in
            front = await asyncio.to_thread(self.front_app.front_pid)
            if front != target and front != answered_in:
                return self._refuse_keys(cmd, "other_app_in_front")
            self._log("refocus", line=cmd.verb, result="adopted")
        elif front != target and front != answered_in:
            return self._refuse_keys(cmd, "other_app_in_front")
        how = await asyncio.to_thread(bring_to_front, self.front_app, target)
        self._log("refocus", line=cmd.verb, result="ok" if how else "not_in_front", via=how)
        if not how:
            return self._refuse_keys(cmd, None)
        self._refocus_due = False
        self._send_to = target
        return None

    async def _still_in_front(self, cmd: Command) -> str | None:
        """Issue #236: right before a refocused keyboard line is sent, read
        the front app once more. Another app may have come forward during or
        after the activation (a late window from an earlier click): refused,
        TARGET_NOT_IN_FRONT. No refocus for this line: None."""
        target = self._send_to
        if target is None or self.front_app is None:
            return None
        front = await asyncio.to_thread(self.front_app.front_pid)
        if front == target:
            return None
        self._refocus_due = True
        return self._refuse_keys(cmd, "moved_before_send")

    def _refuse_keys(self, cmd: Command, result: str | None) -> str:
        if result is not None:
            self._log("refocus", line=cmd.verb, result=result)
        self.print(f"  REFUSED {cmd.verb} line: {TARGET_NOT_IN_FRONT}")
        return TARGET_NOT_IN_FRONT

    async def _retarget(self, cmd: Command) -> None:
        """Issue #236: an approved line that may bring another app forward (a
        click, `open`) ran after a prompt and before any keyboard line. Wait
        briefly for the front app to change from the one the user answered
        in, and record it as the target, so a keyboard line after the user
        goes back to the terminal is sent to that app, not to the app
        recorded at the prompt. Still the terminal when the wait ends: the
        target is pending (the app the click brings may come later; see
        `_refocus`). Not readable: no target (the keyboard line is refused). The app the
        user answered in unknown: nothing to compare with, so no retarget
        (the keyboard line is refused in `_refocus`)."""
        if not self._refocus_due or self.front_app is None or sends_keys(cmd) or not moves_focus(cmd):
            return
        if self._answered_in is None:
            return
        front = await asyncio.to_thread(self._front_after_line)
        if front is None or front != self._answered_in:
            self._refocus_target = front
            self._target_pending = False
            self._log("refocus", line=cmd.verb, result="retarget" if front is not None else "no_target")
        else:
            # A second click that leaves the terminal in front re-arms pending
            # from this click (log only).
            result = "pending_rearmed" if self._target_pending else "pending"
            self._target_pending = True
            self._log("refocus", line=cmd.verb, result=result)

    def _front_after_line(self) -> int | None:
        assert self.front_app is not None
        front = None
        for i in range(max(1, round(RETARGET_WAIT_S / RETARGET_POLL_S))):
            if i:
                time.sleep(RETARGET_POLL_S)
            front = self.front_app.front_pid()
            if front is not None and front != self._answered_in:
                return front
        return front

    async def _dispatch(
        self,
        cmd: Command,
        timing: ActionTiming,
        frame: Frame,
        assessment: asyncio.Task | None = None,
        plan: dict | None = None,
    ) -> None:
        """Gate and run one line. `plan` is the `_plan(cmd)` the caller made
        for `assessment`; a fast line checked again gets the same keywords."""
        if self._stopping():
            self._not_run(cmd)
            self.confirmed.append(f"{cmd.as_written} (skipped: interrupted)")
            if assessment is not None:
                assessment.cancel()
            return
        if self._closed is not None and cmd.verb not in ("say", "done", "note"):
            # The close the user asked for already ran: nothing else runs.
            self._not_run(cmd)
            timing.dispatched_t = self.clock.now()
            timing.extra["skipped"] = "closed"
            self.confirmed.append(f"{cmd.as_written} (skipped: the close the user asked for already ran)")
            self._log("close_skipped", line=cmd.raw)
            if assessment is not None:
                assessment.cancel()
            return
        if cmd.verb == "move" and self._moved_only and not getattr(self.executor.held, "button", None):
            # The last turn only moved the pointer: a second bare move is
            # hunting for the target, not acting on it (Live: three turns,
            # 13 s, of moves and no click). It does not run; the model is told
            # to click. Moves with a mouse button held (drawing) still run.
            self._not_run(cmd)
            if assessment is not None:
                assessment.cancel()
            await self.gate.finalize(cmd, Verdict("deny", "bare move"))
            timing.dispatched_t = self.clock.now()
            timing.extra["verdict"] = "deny"
            timing.extra["skipped"] = "bare_move"
            self.confirmed.append(f"{cmd.as_written} (skipped: a bare move does nothing)")
            if BARE_MOVE_HINT not in self.feedback:
                self.feedback.append(BARE_MOVE_HINT)
            self._log("bare_move_skipped", line=cmd.raw)
            self._finish_timing(timing)
            return
        self._turn_verbs.add(cmd.verb)
        if self.refuses(cmd):
            self._refuse(cmd, timing, assessment)
            return
        if "draw_checked" not in timing.extra and self.refuses_draw(cmd, timing, assessment):
            return
        if "stroke_checked" not in timing.extra and self.skips_past_stroke_limit(cmd, timing, assessment):
            return
        if cmd.verb in MUTATING and self._repeats(cmd):
            self._not_run(cmd)
            if assessment is not None:
                assessment.cancel()
            # Close the client's pending check without asking or posting the action.
            await self.gate.finalize(cmd, Verdict("deny", "repeated action"))
            timing.dispatched_t = self.clock.now()
            timing.extra["verdict"] = "deny"
            timing.extra["repeat_skipped"] = True
            self._repeat_blocked.append("type [redacted]" if cmd.verb in ("type", "el_type") else cmd.as_written)
            self.confirmed.append(f"{cmd.as_written} (skipped: the same action already ran in the last two turns)")
            self.print(f"  SKIPPED {cmd.raw}: repeated")
            self._log("repeat_skipped", line=cmd.raw)
            self._finish_timing(timing)
            return
        if keys_only(self.task, self.confirmed, cmd.verb, cmd.args.get("keys") or (), self._arrows_landed):
            self._not_run(cmd)
            if assessment is not None:
                assessment.cancel()
            await self.gate.finalize(cmd, Verdict("deny", "moves are played with the arrow keys"))
            timing.dispatched_t = self.clock.now()
            timing.extra["verdict"] = "deny"
            # Skipped, not refused: the turn's arrow keys still run, and a
            # session does not stop on it (SessionBrain._dispatch returns early).
            timing.extra["skipped"] = "keys_only"
            self.confirmed.append(f"{cmd.as_written} (skipped: the moves are played with the arrow keys only)")
            self.feedback.append(
                f"{cmd.as_written} skipped: the user asked for a number of moves; press arrow keys only "
                "(escape closes a popup that takes the arrow keys)."
            )
            self.print(f"  SKIPPED {cmd.raw}: arrow keys only")
            self._log("keys_only_skipped", line=cmd.raw)
            self._finish_timing(timing)
            return
        self._showed = True
        if cmd.verb in ("inspect", "lookup", "howto", "find"):
            self._inspected = True
        cmd = self._snap(cmd)
        if cmd.verb == "point":
            if assessment is not None:
                assessment.cancel()  # each line the pointer returns is gated on its own
            await self._point(cmd, timing, frame)
            return
        # A note belongs to the task at dispatch, even if the active task
        # changes while we wait for the client to accept the command. A CLI
        # run keeps its notes on its own task (note_task_id).
        note_task_id: int | None = None
        if cmd.verb == "note":
            if self.note_task_id is not None:
                note_task_id = self.note_task_id
            else:
                active = self.tasks.active()
                note_task_id = active.id if active else None
        if cmd.verb in {"lookup", "howto", "find"} and not (self.cfg.guide or self.cfg.dry_run):
            self._read_pending = bool(ACTION_REQUEST.search(self.task)) and not re.match(
                r"^(?:what|where|when|how|which|why)\b", self.task, re.I
            )
        if cmd.verb == "task":
            self._task_cmd(cmd)
        elif cmd.verb == "say":
            self.print(f'say: "{cmd.args["text"]}"')
            self.said.append(cmd.args["text"])
        elif cmd.verb in ("answer", "el_answer"):
            self.print(f"answer: {len(cmd.args['text'])} chars")
            self.said.append(cmd.args["text"])
        elif cmd.verb == "inspect":
            self._inspect(cmd, frame)
        elif cmd.verb == "lookup":
            self.feedback.append(await self._lookup(cmd.args["text"]))
        elif cmd.verb == "howto":
            self.feedback.append(await self._howto(cmd.args["text"]))
        elif cmd.verb == "find":
            self.feedback.append(await self._find(cmd))
        elif cmd.verb == "done":
            self._done_summary = cmd.args["text"] or "done"

        if assessment is None:
            context = f"Task: {self.task}\nRecent: {'; '.join(self.confirmed[-4:])}"
            plan = self._plan(cmd)
            assessment = asyncio.ensure_future(self.gate.assess(cmd, frame, context, **plan))
        mouse = cmd.verb in ("hold", "release") and cmd.args.get("key") == "mouse"
        hold_at = self._hold_points.pop(id(cmd), None) if mouse and cmd.verb == "hold" else None
        held = set(self.gate.held)  # restored if a stop skips this line after finalize
        if mouse and cmd.verb == "hold" and hold_at is None:
            # With no known point, a refused release could not move back to
            # where the button went down: refuse the hold instead.
            assessment.cancel()
            verdict = Verdict("deny", "hold mouse needs a move or click first, so a refused release can let go safely")
            self.feedback.append(
                f"{cmd.as_written} refused: move the pointer to the start point first (move X Y), then hold mouse."
            )
        else:
            verdict = await self._finalize(cmd, await assessment)
        timing.extra["verdict"] = verdict.action
        if verdict.fast:
            timing.extra["risk_backend"] = verdict.backend
        if verdict.risk is not None:
            timing.extra["risk"] = round(verdict.risk, 3)
            timing.extra["risk_ms"] = round(verdict.decision_ms or 0, 1)
            timing.extra["risk_backend"] = verdict.backend
        if verdict.action == "deny":
            self._gave_up = True  # refused, not failed: never asked for a way around it
            if only_user := verdict.reason.startswith(SECRET_ONLY_USER):
                # Not the end of the task: the user is told and waited for.
                timing.extra["only_user"] = True
                self.feedback.append(
                    'Only the user can answer that. Tell them with one say "..." what is waiting, write wait 120000 after '
                    "it, and go on with the task once it is gone. Never type or confirm it yourself."
                )
            if cmd.verb in draw.ALL_DRAW_VERBS:
                self.draw_budget.release(cmd)
            timing.dispatched_t = self.clock.now()
            self.confirmed.append(f"{cmd.as_written} (denied: {verdict.reason})")
            self.print(f"  DENIED {cmd.raw}: {verdict.reason}")
            self._finish_timing(timing)
            lets_go = cmd.verb == "release" and (
                cmd.args.get("key") == "mouse" or (cmd.args.get("key") == "all" and self._held_at is not None)
            )
            if lets_go:
                await self._release_where_pressed(cmd, timing, frame)
            elif mouse and cmd.verb == "hold":
                self._planned_held.discard("mouse")  # the button never went down
            self._not_run(cmd)  # the planned focus never happened
            if only_user:
                self.interrupt("command rejected")
            else:
                self._stop_on_refused(cmd, f"{cmd.verb} denied")  # after the let-go above, which a stop would skip
            return
        self._send_to = None
        await self._settle_after_shortcut(cmd)
        await self._settle_before_return(cmd)
        refocus_error = await self._refocus(cmd)
        if self._stopping():
            # Stopped while the gate ran (a decider call, a confirmation):
            # a stopped run sends nothing more.
            self._skip_stopped(cmd, timing, held)
            return
        refocus_error = refocus_error or await self._still_in_front(cmd)
        changes0 = getattr(self.ring, "changes", None)  # counted, not timed: see _settle
        seq0 = getattr(self.ring, "seq", None)
        if refocus_error:
            res = ExecResult(cmd, error=refocus_error)
        elif cmd.verb == "wait" and not self.cfg.dry_run:
            await self._wait_for_screen(cmd.args["ms"] / 1000)
            res = ExecResult(cmd, posted_t=self.clock.now())
        else:
            res = await self.executor.execute(
                replace(cmd, args={**cmd.args, "ax_only": True}) if verdict.fast else cmd, frame
            )
        if res.error == STOPPED_BEFORE_SEND:
            self._skip_stopped(cmd, timing, held)  # the sink saw the stop before it posted
            return
        if verdict.fast and res.error and res.error.startswith(AX_FOCUS_FAILED):
            # The fast path assumed AX focus. The field refused it, and the
            # client did not fall back to a click or keys at the element's
            # centre (`ax_only`). Check the line the normal way (the decider,
            # and the user if it asks), then send it without the flag.
            self.print(f"  {cmd.raw}: AX focus failed, checking it the normal way")
            self._log("fast_path_fallback", line=cmd.raw)
            context = f"Task: {self.task}\nRecent: {'; '.join(self.confirmed[-4:])}"
            again = await self.gate.assess(cmd, frame, context, allow_fast=False, **(plan or {}))
            verdict = await self._finalize(cmd, again)
            timing.extra["verdict"] = verdict.action
            timing.extra["risk_backend"] = verdict.backend
            if verdict.risk is not None:
                timing.extra["risk"] = round(verdict.risk, 3)
            if verdict.action == "deny":
                res = ExecResult(cmd, error=f"denied: {verdict.reason}")
                self._gave_up = True
            elif self._stopping():
                self._skip_stopped(cmd, timing, held)  # stopped during the re-check: no re-send
                return
            elif refocus_error := await self._refocus(cmd):  # the re-check may have asked
                res = ExecResult(cmd, error=refocus_error)
            elif self._stopping():
                self._skip_stopped(cmd, timing, held)
                return
            elif refocus_error := await self._still_in_front(cmd):
                res = ExecResult(cmd, error=refocus_error)
            else:
                res = await self.executor.execute(cmd, frame)
                if res.error == STOPPED_BEFORE_SEND:
                    self._skip_stopped(cmd, timing, held)
                    return
        timing.dispatched_t = res.posted_t if res.posted_t is not None else self.clock.now()
        if moves_focus(cmd):
            self._note_focus_moved()
        if res.error is None and is_shortcut(cmd):
            self._shortcut_sent = (changes0, timing.dispatched_t)
        if res.error is None and cmd.verb in ("type", "el_type"):
            self._typed_t = timing.dispatched_t
        if res.error is None:
            await self._retarget(cmd)
        if mouse and res.error is None:
            self._held_at = hold_at if cmd.verb == "hold" else None
        elif cmd.verb == "release" and cmd.args.get("key") == "all" and res.error is None:
            self._held_at = None
        if cmd.verb in MUTATING:
            self._wait_from = changes0
            # The settle wait is for the last line sent, failed or not; the
            # no-change check is for the last line that succeeded (#263): its
            # post time, seq and change count always describe that one line.
            self._settle_pending = True
            self._last_dispatch_t = timing.dispatched_t
            self._last_dispatch_client_t = res.posted_client_t
            if res.error is None:
                if verdict.reason.startswith(SYSTEM_PROMPT):
                    self._note_accepted(verdict.reason)
                self._last_mutating_cmd, self._changes_at_mutation = cmd, changes0
                self._tried = True
                if cmd.verb != "open":
                    self._resume_unseen = False
                if self._read_pending and cmd.verb not in {"el_focus", "scroll", "hold"}:
                    self._read_pending = False
                    self._edited = True
                self._results_checked.clear()
                self._note_entered(cmd)
                if cmd.verb == "press" and set(cmd.args["keys"]) in ({"cmd", "z"}, {"control", "z"}):
                    self._undos += 1
                self._seq_at_mutation = seq0
                self._last_posted_client_t = res.posted_client_t
        status = command_status(res.error)
        if self.cfg.dry_run and res.events:
            status = "ok, simulated"
        if verdict.action == "confirm":
            status += ", would ask user" if self.cfg.dry_run else ""
        self.confirmed.append(f"{cmd.as_written} ({status})")
        if res.error is not None or cmd.verb == "inspect":
            self._want_picture = True  # something went wrong, or the model asked to look
        if res.error is not None and cmd.verb in MUTATING and not self.cfg.dry_run:
            self._held_turn = True  # the lines after it were planned as if it had worked
        if cmd.verb in POINTER and cmd.verb != "inspect" and "el_at" not in cmd.args:
            self._pixels_used = True  # the model works by pixels here: it needs the picture
        self._report(cmd, res.events, verdict, timing)
        if cmd.verb == "note" and res.error is None:
            self.tasks.note_for(note_task_id, cmd.args["text"])
        if res.error is None and self._close_task and self._closer(cmd, verdict):
            self._closed = cmd.as_written
            self._log("close_ran", line=cmd.raw)
        if cmd.verb == "open" and res.error is None:
            # A URL names a resource, not the browser or mail app that handles it.
            if SCHEME.match(cmd.args["text"].strip()):
                self._opened = None
            else:
                self._opened = res.opened_app or cmd.args["text"]
                self._opened_app = bool(res.opened_app)
            self._told_not_in_front = False
            if not self._ever_edited:
                self._before = None  # another app or page: what it shows first is what counts
        if cmd.verb in ("type", "el_type") and res.error is None and res.field_value is not None:
            self.feedback.append(typed_read_back(cmd.args["text"], res.field_value))
            if _one_break(cmd.args["text"]) in _one_break(res.field_value):
                self._types_read += 1
            elif not (self.cfg.guide or self.cfg.dry_run):
                # A field can report a partial insertion, or transform its input.
                # Do not accept a same-turn claim or blindly retype the whole string.
                self._edited = self._want_picture = True
        if cmd.verb == "el_set" and res.error is None and res.field_value is not None:
            self.feedback.append(f"{cmd.as_written}: read back, it is now at {res.field_value!r} (untrusted app text).")
        if res.error and cmd.verb == "quit" and res.error.startswith("quit_blocked"):
            # The app asked something before quitting (unsaved changes): it
            # is never forced. Escape once dismisses the dialog and keeps the
            # work; the model tells the user.
            # The Mac client pressed Escape once on that app's dialog.
            timing.extra["error"] = res.error
            self._gave_up = True
            self.feedback.append(
                f"{cmd.as_written} did not finish: {cmd.args['text']} showed a dialog (most likely unsaved "
                "changes). Flick pressed Escape once and left the app open. Do not quit it another way: "
                "say so to the user in one short say line, then done."
            )
        elif res.error:
            timing.extra["error"] = res.error
            self._not_run(cmd)
            if cmd.verb in draw.ALL_DRAW_VERBS:
                self.draw_budget.release(cmd)  # not on screen: its kept slot is free
            why = REFUSED_WHY.get(res.error, "")
            el = cmd.args.get("element") if res.error == "stale_target" else None
            if isinstance(el, dict) and (lost := element_name(el)) and (lost, element_role(el)) not in self._lost_controls:
                self._lost_controls.append((lost, element_role(el)))
            self.feedback.append(f"{cmd.as_written} failed: {res.error}{why}")
            self._stop_on_refused(cmd, f"{cmd.verb} failed: {res.error}")
        self._finish_timing(timing)

    def _closer(self, cmd: Command, verdict: Verdict | None = None) -> bool:
        """The line quits an app or closes a window or tab: `quit`, a close
        shortcut (cmd+w, cmd+q; ctrl+w, alt+f4 on Windows), or a press or
        click on a Close, Close Tab, Quit or Exit button or menu item (the
        gate named it: `closing_target`, in Auto and in Full access)."""
        if cmd.verb == "quit":
            return True
        if verdict is not None and verdict.reason.startswith(f"{CLOSE_REASON}: "):
            return True
        if cmd.verb != "press":
            return False
        keys = {str(k) for k in cmd.args.get("keys", [])}
        return any(c <= keys for c in self.gate.close_combos)

    def _stop_on_refused(self, cmd: Command, why: str) -> None:
        # A release counts too: a declined `release mouse` lets go where the
        # button went down, not where the plan dropped it.
        if self.stops_on_refused_line and (cmd.verb in MUTATING or cmd.verb == "release"):
            self.killswitch.trigger(why)

    async def _point(self, cmd: Command, timing: ActionTiming, frame: Frame) -> None:
        """Hand one instruction to the pointer lane; gate and run each line it returns."""
        timing.extra["verdict"] = "allow"
        if self.pointer is None:
            timing.dispatched_t = self.clock.now()
            timing.extra["error"] = "no_pointer"
            self.confirmed.append(f"{cmd.raw} (error: no pointer lane)")
            self.feedback.append(
                "point is unavailable here: it needs FLICK_POINTER and a client with a target app. "
                "Use click/move/scroll lines instead."
            )
            self._finish_timing(timing)
            return
        sub_index = 0

        async def dispatch(line: str) -> bool:
            nonlocal sub_index
            if self.killswitch.stopped or self.interrupted.is_set():
                return False
            f = self.ring.newest() or frame
            sub = parse_line(line, width=f.width, height=f.height)
            if not isinstance(sub, Command) or sub.verb == "point":
                return False
            sub_index += 1
            now = self.clock.now()
            t = ActionTiming(timing.turn, timing.index, f"{line}  [point {sub_index}]", f.t, now, now, now, now)
            self.print(f"  point -> {line}")
            try:
                await self._dispatch(sub, t, f)
            except Exception:
                # The pointer lane may swallow it (Dexter's sender does): a
                # line that raised is a failed line, so the run stops.
                if self.stops_on_refused_line:
                    self.killswitch.trigger(f"{line} inside {cmd.raw} failed with an error")
                raise
            last = self.timings[-1] if self.timings else None
            ok = last is t and t.extra.get("verdict") != "deny" and not t.extra.get("error")
            if not ok and self.stops_on_refused_line:
                self.killswitch.trigger(f"{line} inside {cmd.raw} was denied or failed")
            return ok

        instruction = cmd.args["text"]
        self.print(f"point: {instruction!r} -> {self.pointer.name}")
        result = await self.pointer.point(
            instruction,
            frames=self.ring,
            dispatch=dispatch,
            should_stop=lambda: self.killswitch.stopped or self.interrupted.is_set(),
            stop_after_press=self.cfg.dry_run,
        )
        timing.dispatched_t = self.clock.now()
        summary = result.summary()
        self.print(f"  {summary}")
        self.confirmed.append(f"{cmd.raw} ({summary})")
        if result.status not in ("done", "pressed"):
            self.feedback.append(f"{cmd.raw} ended: {result.status} {result.detail}".strip())
        if result.status in ("error", "stopped"):
            timing.extra["error"] = f"point_{result.status}"
        self._log(
            "point",
            instruction=instruction,
            status=result.status,
            detail=result.detail,
            steps=result.steps,
            step_ms=[round(v, 1) for v in result.step_ms],
            inference_ms=[round(v, 1) for v in result.inference_ms],
            setup_ms=round(result.setup_ms, 1),
            first_press_ms=result.first_press_ms,
            lines=result.lines,
        )
        self.last_point = result
        self._finish_timing(timing)

    def _report(self, cmd: Command, events: list[OSEvent], verdict: Verdict, timing: ActionTiming) -> None:
        gate = verdict.action
        if verdict.risk is not None:
            gate += f" risk={verdict.risk:.2f} ({verdict.backend}, {verdict.decision_ms:.0f} ms)"
        if verdict.fast or verdict.action == "confirm":
            gate += f" [{verdict.reason}]"
        evs = " ".join(e.describe() for e in events if e.kind != "sleep")
        if self.cfg.show_events and evs:
            prefix = "would post" if self.cfg.dry_run else "posted"
            self.print(f"  {prefix}: {evs}")
        self.print(f"  gate: {gate} | {timing.format()}")

    def _finish_timing(self, timing: ActionTiming) -> None:
        self.timings.append(timing)

    def _task_cmd(self, cmd: Command) -> None:
        op = cmd.args["op"]
        if op != "add" and cmd.args.get("id") in self.waiting_tasks():
            self.feedback.append(f"task #{cmd.args['id']} starts by itself when this one is done: leave it")
            return
        if op == "add":
            t = self.tasks.add(cmd.args["text"])
            if self.note_task_id is not None and t.status == "active":
                self.note_task_id = t.id
            self.feedback.append(f"task #{t.id} added ({t.status})")
        elif op == "activate":
            ok = self.tasks.activate(cmd.args["id"])
            if self.note_task_id is not None and ok:
                self.note_task_id = ok.id
            self.feedback.append(f"task #{cmd.args['id']} {'activated' if ok else 'not found'}")
        elif op == "done":
            ok = self.tasks.done(cmd.args["id"])
            self.feedback.append(f"task #{cmd.args['id']} {'done' if ok else 'not found'}")

    async def _lookup(self, text: str) -> str:
        """The answer to `lookup "words"`: the menu commands that fit (server/menus.py)."""
        return f'lookup "{text}": not available here; look for the control on screen.'

    async def _find(self, cmd: Command) -> str:
        """The answer to `find "what"` (server/seek.py)."""
        return "find is not available here: move through the video with its own controls and look."

    async def _howto(self, text: str) -> str:
        """The answer to `howto "question"` (server/howto.py)."""
        return "howto is not available here: say what was tried and that this app seems to have no such tool."

    def _inspect(self, cmd: Command, frame: Frame) -> None:
        """Crop the region from the newest frame for the next turn, plus AX info."""
        from io import BytesIO

        from PIL import Image

        a = cmd.args
        left, top = max(0, a["x"]), max(0, a["y"])
        right, bottom = min(frame.width, a["x"] + a["w"]), min(frame.height, a["y"] + a["h"])
        if right <= left or bottom <= top:
            self.feedback.append("inspect failed: region outside the screenshot")
            return
        box = (left, top, right, bottom)
        try:
            img = Image.open(BytesIO(frame.jpeg))
            crop = img.crop(box)
            scale = min(4.0, 640 / max(crop.width, crop.height, 1))
            if scale > 1:
                crop = crop.resize((int(crop.width * scale), int(crop.height * scale)))
            buf = BytesIO()
            crop.convert("RGB").save(buf, "JPEG", quality=80)
            self.extra_images.append(
                Frame(jpeg=buf.getvalue(), width=crop.width, height=crop.height, t=frame.t, label=f"inspect {box}")
            )
        except Exception as exc:
            self.feedback.append(f"inspect failed: {exc}")
            return
        if self.ax_chain and frame.display is not None:
            # The right and bottom edges are exclusive. Mapping uses pixel centers.
            gx, gy = Mapping.for_frame(frame).to_global((left + right - 1) / 2, (top + bottom - 1) / 2)
            try:
                chain = self.ax_chain(gx, gy)
            except Exception:
                chain = []
            if chain:
                self.feedback.append(f"AX at inspect {box} center: " + " < ".join(e.label() for e in chain[:3]))

    # -------------------------------------------------------------- app watch
    async def _watch_app_response(self, timing: ActionTiming) -> None:
        if timing.dispatched_t is None:
            return
        f = await self.ring.wait_change_after(timing.dispatched_t, self.cfg.app_response_timeout_s)
        if f is not None:
            timing.app_response_t = f.t
            timing.extra["app_frame_seq"] = f.seq

    # ------------------------------------------------------------------- turn
    async def _wait_frames(self) -> str | None:
        """While the client holds screen frames, no turn starts: the newest
        frame is from before the hold and may be stale. Once frames flow
        again, wait for one newer than the hold. Returns the reason when the
        run gives up (frames_held_max_s, or a stop)."""
        held = self.frames_held() if self.frames_held else None
        if held is None:
            frame = self.ring.newest()
            if self.frame_ready is None or frame is None or self.frame_ready(frame):
                return None
        reason, since = held or ("waiting for a fresh frame after capture resumed", self.clock.now())
        self.print(f"waiting: the app is holding screen frames ({reason})")
        self._log("frames_held", reason=reason)
        # Told what is waiting for them, the user may be typing that password now.
        # (Windows' administrator prompt: the client tells them.)
        told = {"say", "wait"} <= self._turn_verbs or ONLY_USER_HOLD in reason
        most = USER_WAIT_MAX_S if told else 0
        deadline = self.clock.now() + max(most, self.cfg.frames_held_max_s)
        while self.frames_held and (held := self.frames_held()) is not None:
            reason, since = held
            if self.clock.now() >= deadline or self.killswitch.stopped:
                return reason
            await asyncio.sleep(0.1)
        # A clear just before the deadline still gets a fair wait. A session
        # knows which generation a frame belongs to, even across clock ties
        # or a restarted capture sequence; other callers keep the time check.
        fresh = await self.ring.wait_for(
            lambda f: (
                self.killswitch.stopped
                or (
                    not (self.frames_held and self.frames_held())
                    and (self.frame_ready(f) if self.frame_ready else f.t > since)
                )
            ),
            max(2.0, deadline - self.clock.now()),
            poll=0.1,
        )
        return None if fresh is not None and not self.killswitch.stopped else reason

    def _frames_held_now(self) -> bool:
        frame = self.ring.newest()
        return bool(
            (self.frames_held and self.frames_held() is not None)
            or (self.frame_ready and frame is not None and not self.frame_ready(frame))
        )

    def _picture(self, table) -> bool:
        """Does this turn send the screenshot next to the element list?

        Without a table, or with a thin one (a canvas, a game, an app that
        tells accessibility little), always. With a rich table the list is
        the screen and the picture is left out, unless the turn needs to
        see: the task is about something visual, the last turn went wrong
        (a failed, rejected or refused line, an interruption) or wrote
        pixels, a zoom is coming back, or the model asked to look
        (`inspect`). Guide always shows the screen it explains."""
        if table is None or not table.rich or self.cfg.guide or self.cfg.picture == "always":
            return True
        if self._want_picture or self._pixels_used or self.extra_images:
            return True
        words = " ".join([self.task, *self.transcript[-3:]])
        return bool(VISUAL_TASK.search(words))

    def _fast_turn(self, turn: int, table, picture: bool) -> bool:
        """May this turn go to the fast planner first? Only a simple step:
        a short single request, the screen as a rich element list with no
        screenshot needed (so nothing visual, nothing failed or refused last
        turn, no pixel commands so far), early in the task, and no turn of
        it handed to the user's provider yet."""
        if self._escalated or self.cfg.guide or turn > self.cfg.fast_turns:
            return False
        if table is None or not table.rich or picture:
            return False
        return simple_request(self.task) and all(simple_request(t) for t in self.transcript[-2:])

    async def _turn(self, turn: int) -> tuple[int, bool]:
        """Run one planner turn. Returns (#commands, stopped_early)."""
        frames = self.ring.latest(self.cfg.frames_per_turn)
        frame = frames[-1]
        self.draw_budget.new_turn()
        # The element table read for this frame (the client sends it just
        # after the frame); none when the client sends no tables or its newest
        # one is for another frame size.
        self.table = await self.elements.wait_for(frame.seq, frame.width, frame.height) if self.elements else None
        # A new turn: lines that move focus have run, and client_focus() reads
        # their time against the client's reports instead.
        self._client_stale = False
        self._planned_held = set(self.gate.held)
        self._plan_app = await self.front_bundle()
        if self._settings_at_start is None:
            self._settings_at_start = self._settings_in_front()
        table = self.table
        if self._before is None:
            self._before = frame
        before, self._show_before = (self._before if self._show_before else None), False
        if (why := self._app_check()) and not self._told_not_in_front:
            self._told_not_in_front = self._want_picture = True
            self.feedback.append(
                f"{why}. It may still be starting, or something is in the way: look at the picture. "
                + (
                    "A prompt of the system that asks to open, trust, allow or install something is for the user to "
                    "answer: do not press its button, say what it asks and stop. "
                    if self.gate.confirmations
                    else "If a prompt of the system asks whether to open it, answer it and go on. "
                )
                + "Do not do the task in another app instead."
            )
        picture = self._picture(table)
        self._want_picture = False
        request_t = self.clock.now()
        obs_t = max(frame.t, frame.meta.get("verified_t", frame.t))
        # feedback clock: this request includes the frames that showed earlier effects
        for t in self.timings:
            if (
                t.app_response_t is not None
                and t.feedback_t is None
                and t.extra.get("app_frame_seq", 1 << 30) <= frame.seq
            ):
                t.feedback_t = request_t
        if self.extra_images:
            # The number of full screenshots is only known on this turn.
            zooms = ". ".join(
                f"Image {i} shows {crop.label}" for i, crop in enumerate(self.extra_images, len(frames) + 1)
            )
            self.feedback.append(
                f"Use image {len(frames)} for screen coordinates. "
                f"Zooms from the previous turn use pixel bounds (left, top, right, bottom). {zooms}."
            )
        self.feedback.extend(self.lost_controls(table))
        if self.confirmed:
            # Every command so far was planned before these words reached a prompt.
            self.said_at.extend((len(self.confirmed), text) for text in self.unheard())
        if before is not None:
            self.feedback.append(
                f"Image {len(frames)} is the screen now. Image {len(frames) + len(self.extra_images) + 1} is the screen "
                "before your first change (look at what it held, never click by it)."
            )
        cursor_px = self._cursor_px(frame)
        a = self.tasks.get(self.note_task_id) if self.note_task_id is not None else self.tasks.active()
        parts = dict(
            task=self.task,
            frame=frame,
            turn=turn,
            max_turns=self.cfg.max_turns,
            held=self.executor.held.describe(),
            confirmed=self.confirmed,
            feedback=self.feedback,
            tasks_summary=self.tasks.summary(without=self.waiting_tasks()),
            notes=self.tasks.notes(a.id) if a and a.status != "done" else [],  # notes(None) includes every task
            transcript=self.transcript,
            said=self.said_at,
            cursor_px=cursor_px,
            hints=self.hints,
            dry_run=self.cfg.dry_run,
            space=self.space,
            elements=table.lines(self.space) if table else None,
            elements_truncated=bool(table and table.truncated),
            guide=self.cfg.guide,
            app_notes=self.app_notes.for_app(self.notes_app()) if self.app_notes else None,
            picture=picture,
        )
        context = build_context(**parts)
        if not self.cfg.guide and hasattr(self.executor, "open_context"):
            context += self.executor.open_context()
        self.heard = len(self.transcript)
        # Private hints (the user's memory) and per-app notes reach the model but never the run log.
        logged = build_context(
            **{**parts, "hints": [h for h in self.hints if h not in self.private_hints], "app_notes": None}
        )
        self.feedback, self._accepted = [], []
        # Element first: a rich list is the screen, and the screenshot goes
        # along only when the turn needs it (`_picture`), as a lighter copy.
        shots = [lighter(f) for f in frames] if table is not None and table.rich else list(frames)
        images = (shots if picture else []) + self.extra_images + ([lighter(before)] if before is not None else [])
        if len(images) > 1:
            # Named one by one: in a turn that stays open "image 1" is not enough.
            now = len(shots) - 1 if picture else -1
            for i, image in enumerate(images):
                if before is not None and i == len(images) - 1:
                    images[i] = replace(image, label="the screen before your first change")
                elif i < now:
                    images[i] = replace(image, label=image.label or "an earlier screen")
                elif i == now:
                    images[i] = replace(image, label=f"the screen as it is now{f' ({image.label})' if image.label else ''}")
        self.extra_images = []
        prompt = system_prompt(
            self.space,
            pointer=self.pointer is not None and not self.cfg.guide,
            elements=bool(table),
            guide=self.cfg.guide,
            platform=self.cfg.platform,
            language=self.cfg.language,
            app_client=self.cfg.app_client,
            draw=self.cfg.draw,
            draw_visible=self.cfg.draw_visible,
            menus=self.cfg.menus,
            sets=self.cfg.sets,
            media=self.cfg.media,
            video=self.cfg.video,
            howto=self.cfg.howto,
            full_access=not self.gate.confirmations,
            menu_bar=bool(table) and any(el.get("layer") == "menubar" for el in table.elements.values()),
        )
        messages = [Message("system", prompt), Message("user", context)]
        # Two planners (providers/router.py): which one this turn asks first.
        route = getattr(self.provider, "route", None)
        lane = route(self._fast_turn(turn, table, picture)) if callable(route) else None
        if lane == "strong":
            self._escalated = True
        self.print(
            f"turn {turn}: frame #{frame.seq} age {1000 * (request_t - obs_t):.0f} ms, "
            f"{frame.width}x{frame.height}, {len(frame.jpeg) // 1024} KB -> {self.provider.name}"
        )
        self._log(
            "turn",
            turn=turn,
            frame_seq=frame.seq,
            frame_t=frame.t,
            request_t=request_t,
            context=logged,
            elements=len(table) if table else 0,
            controls=table.controls() if table else 0,
            picture=picture,
            **({"lane": lane} if lane else {}),
        )

        named: dict[int, tuple[str, str]] = {}  # by line: as written, and the name it gave an element without one
        waits: dict[int, int] = {}  # by line: what a `wait` over the grammar's limit asked for

        def own_spelling(line: str) -> str:
            # Models ask for 15 or 20 s while a page loads. Refused, nothing
            # was waited for and a turn was lost (8 of 8 runs on Windows).
            if (ms := wait_ms(line)) is None:
                if table and (name := given_name(line, table.elements)):
                    named[parser.count] = (line.strip(), name)
                    return line[: line.index('"')]
                return plain_press(line)
            if ms > MAX_WAIT_MS:
                waits[parser.count] = ms
            return f"wait {min(ms, MAX_WAIT_MS)}"

        parser = LineParser(
            width=frame.width,
            height=frame.height,
            space=self.space,
            elements=table if table else None,
            rewrite=own_spelling,
        )
        queue: asyncio.Queue = asyncio.Queue()
        n_cmds = 0
        watchers: list[asyncio.Task] = []

        async def dispatcher() -> None:
            self._claim = ""
            claim = None  # a `say` held until it is known whether `done` follows it
            while True:
                item = await queue.get()
                if claim is not None:
                    held, claim = claim, None
                    if item is not None and item[0].verb == "done":
                        # "I added the table", done: said before anyone has
                        # looked. The final look comes first (`run`).
                        if held[2] is not None:
                            held[2].cancel()
                        self._claim = held[0].args["text"]
                        self._log("claim_held", turn=turn, line=held[0].raw)
                    elif item is None and (self._read_pending or self._playback_pending(held[0].args["text"])
                                          or (not self._tried and self._gives_up(held[0].args["text"], turn, tried=False))):
                        # A spoken success claim also needs evidence before
                        # it reaches the user, even without a done line.
                        if held[2] is not None:
                            held[2].cancel()
                        self._done_summary = held[0].args["text"]
                    elif (
                        item is None
                        and self._turn_verbs <= {"say", "note", "task"}
                        and (self._gives_up(held[0].args["text"], turn) or self._new_result(held[0].args["text"], turn))
                    ):
                        if held[2] is not None:
                            held[2].cancel()
                        self._unsaid = held[0].args["text"]  # another way first (`run`)
                    else:
                        await self._dispatch(held[0], held[1], frame, held[2], held[3])
                if item is None:
                    return
                cmd, timing, assessment, plan = item
                if (
                    cmd.verb == "say"
                    and not cmd.args["text"].rstrip().endswith("?")
                    and (
                        self._edited
                        or self._read_pending
                        or self._changes_content()
                        or self._failure(cmd.args["text"])
                        or self._gives_up(cmd.args["text"], turn, tried=self.task.rstrip().endswith("?"))
                        or self._playback_pending(cmd.args["text"])
                        or self._new_result(cmd.args["text"], turn)
                    )
                ):
                    claim = item
                    continue
                if self._hold is not None:
                    await self._hold.wait()  # an overlapped step_done may still end the task
                await self._dispatch(cmd, timing, frame, assessment, plan)
                if self.killswitch.stopped or timing.extra.get("skipped"):
                    continue  # the lines left in the queue are skipped as interrupted
                if cmd.verb in MUTATING and timing.extra.get("verdict") != "deny":
                    self._turn_mutated = True
                if not self.cfg.dry_run and cmd.verb in MUTATING:
                    w = asyncio.create_task(self._watch_app_response(timing))
                    watchers.append(w)
                    self._watchers.append(w)

        assessments = []
        disp_task = asyncio.create_task(dispatcher())
        replan_task = None
        replan = self.cfg.replan_check if self.cfg.replan_check is not None else not self.cfg.dry_run
        if replan and not self.cfg.guide:
            replan_task = asyncio.create_task(self._replan_watch(request_t))
        stream = self.provider.stream(messages, images=images, max_tokens=self.cfg.max_tokens)
        line_start: float | None = None
        stopped = False
        text_parts: list[str] = []

        done_queued = False
        # A bare move waits for the next line: a click after it flies the
        # pointer itself, so the move folds into that click instead of running
        # as its own step (Live: turns of `move X Y` and no click). Moves with
        # a mouse button held draw, and run as written.
        held_move: tuple | None = None
        undo_sent = False
        drawing = bool(getattr(self.executor.held, "button", None))

        def handle(parsed: list, now: float, ls: float | None, final: bool = False) -> None:
            nonlocal held_move, drawing, undo_sent
            for p in parsed:
                if done_queued:
                    # `done` ends the turn: lines the model wrote after it never run.
                    self.print(f"ignored after done: {p.raw}")
                    self._log("after_done", turn=turn, raw=p.raw)
                    continue
                if isinstance(p, Rejected):
                    self.print(f"rejected: {p.raw!r} ({p.reason})")
                    self.feedback.append(f"rejected {p.raw!r}: {p.reason}")
                    self._want_picture = True
                    self._log("rejected", raw=p.raw, reason=p.reason)
                    if p.raw.split() and p.raw.split()[0].lower() not in SAYS_OR_LOOKS:
                        self._turn_rejected.append(p.raw)
                    continue
                if p.verb == "press" and set(p.args["keys"]) in ({"cmd", "z"}, {"control", "z"}):
                    if undo_sent:
                        # A change of view or selection is often outside undo
                        # history. A second blind undo may remove earlier work.
                        self._want_picture = True
                        self._turn_rejected.append(p.raw)
                        self.feedback.append(
                            "Only one Undo ran. Compare the picture with the earlier requests. A view or selection "
                            "change may need to be reversed directly. If Undo removed earlier work, redo it. "
                            "Undo again only if the next change in history is one the user wants reversed."
                        )
                        continue
                    undo_sent = True
                if p.index in named and isinstance(p.args.get("element"), dict):
                    # The gate reads that name too: "Delete" off the picture is as risky as off the list.
                    raw, name = named[p.index]
                    p = replace(p, raw=raw, args={**p.args, "element": {**p.args["element"], "label": name}})
                if p.verb == "wait" and p.index in waits:
                    p = replace(p, args={**p.args, "ms": waits[p.index]})
                if self._turn_rejected and p.verb in MUTATING:
                    # Planned as if the refused line had run. Live: a sum whose
                    # "+" was refused went on with the next number and "=".
                    self._log("after_rejected", turn=turn, raw=p.raw)
                    if AFTER_REJECTED not in self.feedback:
                        self.feedback.append(AFTER_REJECTED)
                    continue
                if held_move is not None:
                    move, held_move = held_move, None
                    if p.verb in FOLDS_A_MOVE:
                        self.print(f"folded: {move[0].raw} into {p.raw}")
                        self._log("move_folded", turn=turn, move=move[0].raw, into=p.raw)
                    else:
                        queue_line(*move)
                if p.verb in ("hold", "release"):
                    drawing = p.verb == "hold"
                if p.verb == "move" and not drawing and not self.cfg.guide:
                    held_move = (p, now, ls)
                    continue
                queue_line(p, now, ls)
            if final and held_move is not None and not done_queued:
                queue_line(*held_move)
                held_move = None

        def queue_line(p, now: float, ls: float | None) -> None:
            nonlocal n_cmds, done_queued
            if self.clarified and p.verb == "say" and p.args["text"].rstrip().endswith("?"):
                # A second unanswered guess is not permission to act.
                p = replace(p, args={"text": "I’m still unsure, so I’ll leave it there."},
                            raw='say "I’m still unsure, so I’ll leave it there."')
                done_queued = True
            pt = getattr(self.provider, "timing", None)
            headers_t = _mono_to_session(self.clock, getattr(pt, "headers_at", None))
            n_cmds += 1
            self._turn_commands = n_cmds  # a line went to the dispatcher: this turn is never planned again
            t = ActionTiming(
                turn=turn,
                index=n_cmds,
                command=p.raw,
                frame_t=obs_t,
                request_t=request_t,
                headers_t=headers_t,
                line_start_t=ls if ls is not None else now,
                line_done_t=now,
            )
            self.print(f"cmd {turn}.{n_cmds}  {p.raw}")
            context = f"Task: {self.task}\nRecent: {'; '.join(self.confirmed[-4:])}"
            plan = self._plan(p)
            assessment = asyncio.create_task(self.gate.assess(p, frame, context, **plan))
            assessments.append(assessment)
            queue.put_nowait((p, t, assessment, plan))
            # A clarification ends the turn. Discard any action after it.
            if p.verb == "done" or (p.verb == "say" and p.args["text"].rstrip().endswith("?") and not self.cfg.guide):
                done_queued = True

        guard = StreamGuard()
        try:
            async for raw_chunk in stream:
                now = self.clock.now()
                if self.killswitch.stopped or self.interrupted.is_set():
                    stopped = True
                    break
                # Each part of the reply once, in order: a repeated or
                # reordered chunk, or a retried reply, never runs a line twice.
                chunk = guard.feed(raw_chunk)
                if guard.diverged is not None:
                    self.print(f"reply not trusted: {guard.diverged}; stopping this turn")
                    self._log("stream_diverged", turn=turn, why=guard.diverged)
                    self.feedback.append(
                        "Your reply started over with different lines after some had already run. "
                        "Look at the new screenshot and plan from there."
                    )
                    stopped = True
                    break
                if not chunk:
                    continue
                text_parts.append(chunk)
                if line_start is None and chunk.strip():
                    line_start = now
                if "\n" in chunk:
                    parsed = parser.feed(chunk)
                    handle(parsed, now, line_start)
                    line_start = now if parser.buffer.strip() else None
                else:
                    parser.feed(chunk)
            else:
                if guard.missing:
                    # A gap that was never filled: the lines after it never run.
                    self.print(f"reply incomplete: {guard.missing} chunk(s) arrived after a gap that never filled")
                    self._log("stream_gap", turn=turn, waiting=guard.missing)
                    self.feedback.append("Part of your reply was lost in transit; the lines after it did not run.")
                elif not guard.text.strip() and not self._stopping():
                    # A stream of role or usage events can end normally. Sending
                    # the screen again with command feedback would waste a turn.
                    raise ProviderError("the planner returned no text")
                else:
                    handle(parser.flush(), self.clock.now(), line_start, final=True)
            queue.put_nowait(None)
            await disp_task
        except (asyncio.CancelledError, Exception) as exc:
            if isinstance(exc, Exception):
                # The dispatcher re-raises its own failures here too; only the
                # stream's are the model's.
                failed = disp_task.done() and not disp_task.cancelled() and disp_task.exception() is exc
                self._model_failed = not failed
                detail = error_text(exc, limit=500)
                self.print(f"provider error: {detail[:300]}")
                self._log("provider_error", error=detail)
            children = [disp_task, *assessments, *watchers]
            for child in children:
                child.cancel()
            await asyncio.gather(*children, return_exceptions=True)
            stopped = True  # close the model stream below
            raise
        finally:
            if replan_task:
                replan_task.cancel()
            aclose = getattr(stream, "aclose", None)
            if stopped and aclose:
                try:
                    await aclose()
                except Exception:
                    pass
        if lane == "fast" and (getattr(self.provider, "failed", False) or n_cmds == 0):
            # The fast planner failed or wrote no command: the user's
            # provider plans the rest of this task.
            self._escalated = True
            why = getattr(self.provider, "why", "") or "the fast model wrote no command"
            self.print(f"fast planner: {why}; the rest of this task goes to the chosen model")
            self._log(
                "fast_fallback",
                turn=turn,
                why=why,
                commands=n_cmds,
                fast_ms=getattr(self.provider, "fast_ms", None),
                same_turn=getattr(self.provider, "used", "") == "strong",
            )
        pt = getattr(self.provider, "timing", None)
        ttft = None
        if pt is not None and pt.first_token_at is not None:
            ttft = (pt.first_token_at - pt.request_start) * 1000
        self._log(
            "turn_done",
            turn=turn,
            commands=n_cmds,
            **({"model": self.provider.name} if lane else {}),
            **({"planner": used} if (used := getattr(self.provider, "model_used", "")) else {}),
            text="".join(text_parts),
            prose=parser.prose[-5:],
            ttft_ms=ttft,
            input_tokens=getattr(pt, "input_tokens", None),
            output_tokens=getattr(pt, "output_tokens", None),
            repeated_chunks=guard.repeats,
            reordered_chunks=guard.reordered,
            restarts=guard.restarts,
        )
        looked_for, self._looked_for = self._looked_for, ""
        if n_cmds == 0 and looked_for and _same_words(" ".join(parser.prose), looked_for):
            # Asked to look before done, it repeats its sentence as chat text.
            # Word for word the same is that done; anything else is not.
            self._done_summary = looked_for
            self._log("done_repeated", turn=turn)
        elif n_cmds == 0:
            self.feedback.append("Your last reply had no valid command lines. Reply with commands only.")
            self._want_picture = True
            if parser.prose:
                self.print(f"model prose (ignored): {parser.prose[-1][:160]!r}")
        # App-response watchers keep running into the next turn: they only
        # fill in clocks, and the loop waits for the screen to react itself.
        # The dispatcher may have stopped after the provider's last chunk.
        return n_cmds, stopped or self.killswitch.stopped

    def _answer_only(self, summary: str) -> bool:
        """A reply needs no screen verification. Never excuse an attempted action or a claim about one."""
        if (self.cfg.dry_run or self.cfg.guide or self._tried or self._acting_turns
                or (self._gave_up and not self._retried_answer)
                or self._read_pending or self._resume_unseen or self._turn_rejected or self._refused_turn
                or self._turn_verbs - {"say", "done", "note"}):
            return False
        spoken = self._claim or (self.said[-1] if "say" in self._turn_verbs and self.said else "")
        words = spoken if spoken and summary.lower() == "done" else f"{spoken} {summary}"
        if ACTION_CLAIM.search(words) or UNCONFIRMED.match(summary) or PLAYING_CLAIM.search(words):
            return False
        if GAVE_UP.search(words):
            return self._retried_answer
        if ACTION_REQUEST.search(self.task) or numbers(words) - numbers(self.task):
            return False
        return bool(spoken or self.task.rstrip().endswith("?") or re.match(
            r"^(?:what|who|where|when|why|how|which|explain|tell me)\b", self.task, re.I
        ))

    def _failure(self, text: str) -> bool:
        """An explanation of a failed action, as opposed to a question or an answer about capabilities."""
        if self.cfg.guide or text.rstrip().endswith("?"):
            return False
        if not (self._tried or self._gave_up) and (self.task.rstrip().endswith("?") or not ACTION_REQUEST.search(self.task)):
            return False
        return bool(GAVE_UP.search(text))

    def _gives_up(self, text: str, turn: int, tried: bool = True) -> bool:
        """`text` says the task was not possible, and nobody has asked yet for
        another way. `tried`: only after something was tried; what the model
        tells the user before that is an answer, not a failed way."""
        return (
            not (self._gave_up or self.cfg.guide)
            and turn < self.cfg.max_turns
            and (not tried or self._tried)
            and GAVE_UP.search(text) is not None
        )

    def _note_entered(self, cmd: Command) -> None:
        """Keep what a step entered, for `_new_result`."""
        if cmd.verb in ("type", "el_type"):
            self._entered += f"{cmd.args.get('text', '')} "
        elif m := KEY_LABEL.match(cmd.as_written):
            self._entered += m[1]
        elif cmd.as_written.startswith("press ") and len(key := cmd.as_written[6:].strip()) == 1:
            self._entered += key

    def _new_result(self, text: str, turn: int) -> set[str]:
        """The numbers in `text` that are in neither the request nor what was
        entered, even when no input ran: a result the app may have worked out
        from them (a sum, a conversion, a total). It is only as good as the
        steps before it, and nobody has traced it back to them yet. Live: 198
        read off a calculator correctly, with an "=" left out on the way."""
        if self.cfg.guide or self.cfg.dry_run or turn >= self.cfg.max_turns or self._looks >= LOOKS_MAX:
            return set()
        if turn == self._tracing_turn and not self._turn_actions:
            return set()  # this observation already compares both screens and the exact input sequence
        entered = numbers(self._entered)
        # On resume the existing check also covers nonnumeric claims.
        # With nonnumeric input, a number may just be a lookup result.
        if not entered and (self._entered or self._resume_unseen or self._edited):
            return set()
        return numbers(text) - entered - numbers(" ".join([self.task, *self.transcript])) - self._results_checked

    def _check_result(self, found: set[str], turn: int) -> None:
        self._looks += 1
        self._results_checked |= found
        self._looking = self._want_picture = self._show_before = True
        self._edited = False
        self.print("result not reported yet: it is traced back to the steps that ran")
        self._log("result_look", turn=turn, steps=len(self.confirmed))
        if not self._entered:
            self.feedback.append(
                "No input was entered. Check the number against the current screen. A number you can work out "
                "yourself does not prove the requested work happened in the app. If the result is already visible, "
                "do not repeat it. Otherwise carry out the missing steps or say what cannot be verified."
            )
        else:
            self.feedback.append(RESULT_LOOK.format(steps="; ".join(self.confirmed[-60:])))

    def _another_way(self, unsure: bool = False) -> None:
        """Once per task: one way that failed, or a result that is not there,
        is not the end. The stronger model goes on where there is one."""
        self._retried_answer = not (unsure or self._tried or self._acting_turns or self._turn_rejected
                                    or self._read_pending or self._resume_unseen or self._refused_turn)
        self._gave_up = self._looking = self._want_picture = True
        self._stronger()
        self.print("gave up: asked once to try another way")
        self._log("done_check", ok=False, reason="gave up")
        self.feedback.append(
            (
                "You could not confirm it. If it may be out of view, scroll to it and look first. If its place is in "
                "view and it is not there, the app did not take that step. "
                if unsure
                else "You wrote that it could not be done. "
            )
            + "One way that failed is not the end. If another may work (the app's menus by name, a keyboard shortcut, "
            "its own search or Help, closing or moving the app's own panel that is in the way, undoing your own step "
            "and starting over), do it now. "
            + (
                "A security or permission prompt of the system is the user's to answer: never press its button. "
                if self.gate.confirmations
                else "A password, fingerprint or passkey is the user's alone. "
            )
            + "If only the user can go on, or nothing is left to try, reply with the same done "
            "alone."
        )

    def _note_accepted(self, reason: str) -> None:
        """A prompt of the system was answered (by the user's yes in Auto,
        without asking in Full access): the user hears which one."""
        what = reason.removeprefix(f"{SYSTEM_PROMPT}: ").removesuffix(" (confirmations off)")
        self._log("system_prompt", pressed=what)
        if not self.gate.confirmations:
            self._accepted.append(what)
            self._answered.append(what)
            if not what.startswith(("press ", "hold ", "typed text")):
                self.feedback.append(f"You answered a prompt of the system: {what}. Name it in the done summary.")
            else:  # a key or text can go to another window than the prompt that shows
                self.feedback.append(
                    f"That went to a prompt of the system, if it had the keyboard: {what}. If it is gone now, name it in the done "
                    "summary. If it is still there, it was not answered."
                )

    def _with_accepted(self, summary: str) -> str:
        """The done summary, with the prompts it does not name: none of a
        prompt's own words are in it, apart from its button's and the request's."""
        telling = lambda text: {w for w in re.findall(r"\w+", text.casefold()) if len(w) > 3 or not w.isascii()}  # noqa: E731
        said = telling(summary) - telling(self.task)
        there = [quote(element_dialog(e)[:160]) for e in self.gate.front_prompt() if element_dialog(e)]
        told = []
        for what in self._answered:
            if any(dialog in what for dialog in there):
                continue  # it is still waiting: nothing was answered
            button, _, says = what.partition(" in ")
            if not said & (telling(says) - telling(button)):
                told.append(what)
        self._answered, self._accepted = [], []
        return f"{summary} (Answered for you: {'; '.join(told)})" if told else summary

    def worked_on(self) -> str:
        """Where this task ended and by which steps, for the next request of
        the conversation ("now make it blue")."""
        ran = [c.removesuffix(" (ok)") for c in self.confirmed if c.endswith(" (ok)")]
        ran = [c for c in ran if c.partition(" ")[0] not in SAYS_OR_LOOKS]
        app = (self.frontmost_app() if self.frontmost_app else None) or ""
        steps = ", then ".join(c if len(c) <= 80 else f"{c[:79]}…" for c in ran[-5:])
        return "; ".join(p for p in (f"in {app}" if app else "", f"last steps: {steps}" if steps else "") if p)

    def _asked(self) -> bool:
        """This turn said something and did nothing else: no action, no wait,
        no pointing or inspecting, no done."""
        return "say" in self._turn_verbs and self._turn_verbs <= {"say", "note", "task"}

    def _repeats(self, cmd: Command) -> bool:
        """Record an action line; True when it should not run: the last two
        turns ran these same actions and this turn is starting a third copy."""
        i = len(self._turn_actions)
        self._turn_actions.append(cmd.as_written)
        return self._repeat_streak >= 1 and self._turn_actions == self._prev_actions[: i + 1]

    def _after_repeat(self, changes0: int | None, result: RunResult) -> bool:
        """After a turn: update the repeat streak, warn on the first repeat.
        True when the turn only tried to repeat itself again (every action
        was skipped): the run is stuck. A repeat counts only when the screen
        did not change during the turn: the same click on a wizard's Next, or
        the same scroll down a page, that keeps changing the screen is making
        progress, not stuck."""
        acts = self._turn_actions
        if not acts:
            return False  # a turn without actions (say, wait) neither repeats nor resets
        # Counted, not timed: a changed frame pushed during the turn can carry
        # the same clock reading as the turn's start where the clock is coarse.
        moved = self._moved_at(changes0, acts)
        if moved and not self._arrows_landed and self._arrow_turn(acts):
            self._arrows_landed = self._changed_on_purpose(changes0)
        if acts == self._prev_actions and not moved:
            self._repeat_streak += 1
        else:
            self._repeat_streak = 0
        self._prev_actions = list(acts)
        if self._stalled(acts, moved, result):
            return True
        if len(self._repeat_blocked) == len(acts):
            result.status = "stuck"
            result.error = ("skipped a third attempt at the same actions: " + "; ".join(self._repeat_blocked))[:300]
            return True
        if self._repeat_streak == 1:
            self.feedback.append(
                "You wrote exactly the same actions as last turn: " + "; ".join(acts) + ". They did not finish "
                "the task. Do something different, or say what is blocking you. The same actions again will be "
                "skipped."
            )
        return False

    @staticmethod
    def action_shape(acts: list[str]) -> tuple[str, ...]:
        """What kind of actions a turn ran: the verbs only, without places,
        keys or amounts. A click that does nothing, moved a little each turn
        across a 100 px grid line, used to start a new count every time.
        Typed text never appears (it may be private)."""
        return tuple(sorted({line.split()[0] for line in acts if line.split()}))

    def _action_points(self, acts: list[str]) -> list[tuple[float, float]]:
        """Frame pixels each pointer line of the turn acted at."""
        frame = self.ring.newest()
        points = []
        for line in acts:
            parts = line.split()
            if len(parts) < 3 or parts[0] not in ("click", "double", "move", "scroll", "drag", "hold", "release"):
                continue
            try:
                x, y = float(parts[1]), float(parts[2])
            except ValueError:
                continue
            if self.space == NORM1000 and frame is not None:
                x, y = x * frame.width / 1000, y * frame.height / 1000
            points.append((x, y))
        return points

    def _moved_at(self, changes0: int | None, acts: list[str]) -> bool:
        """The turn's actions changed the screen. With pointer lines, only a
        change at (or near) a point they acted at counts: a video playing
        elsewhere changes every frame and hid a click that did nothing. A
        change the client did not place, or a window that opened or closed,
        counts. Keys and typing: any change counts."""
        if changes0 is None or getattr(self.ring, "changes", changes0) <= changes0:
            return False
        points = self._action_points(acts)
        since = getattr(self.ring, "changes_since", None)
        if not points or since is None:
            return True
        m = EFFECT_MARGIN_PX
        before = self._windows_at_turn
        for meta in since(changes0):
            rect = meta.get("changed_rect") if meta is not None else None
            if not (isinstance(rect, list) and len(rect) == 4):
                return True
            if meta.get("windows") is not None and before is not None and meta["windows"] != before:
                return True  # a window opened or closed (a dialog, wherever it shows)
            x, y, w, h = rect
            if any(x - m <= px <= x + w + m and y - m <= py <= y + h + m for px, py in points):
                return True
        return False

    def _unseen(self) -> bool:
        """This turn worked by pixel in a way that can go wrong unnoticed:
        it drew or dragged, clicked more than once, clicked a place where the
        list has no control (a swatch, a canvas), or typed where it had
        clicked and no field read the text back. Keys, and anything done to a
        listed element, are not: what they did shows in the list or in the
        screen's change."""
        if self.cfg.dry_run or self.cfg.guide:
            return False
        verbs = [line.split()[0] for line in self._turn_actions if line.split()]
        if any(line.split()[:2] in (["hold", "mouse"], ["release", "mouse"]) or line.startswith("drag ") for line in self._turn_actions):
            return True
        clicks = sum(v in ("click", "double") for v in verbs)
        typed = sum(line.startswith("type ") and not line.startswith("type #") for line in self._turn_actions)
        return clicks > 1 or (clicks == 1 and (typed > self._types_read or self._off_list()))

    def _playback_pending(self, text: str) -> bool:
        """Require a look after starting playback, and while the player
        explicitly reports an interruption. A search result about ads
        or an unrelated loading document is not a player status."""
        if self.cfg.guide or self.cfg.dry_run:
            return False
        if any(line.startswith("media play") for line in self._turn_actions):
            return True
        if not self._checking_playback and not PLAYING_CLAIM.search(text):
            if not PLAY_REQUEST.search(self.task) or re.search(r"\b(?:pause|stop|failed|couldn.t|unable)\b", text, re.I):
                return False
        if self._turn_actions or not self._checking_playback:
            return True
        if not self.table:
            return False
        for el in self.table.elements.values():
            role, label = element_role(el), element_name(el)
            if role in {"statictext", "text", "status"}:
                label = label or str(el.get("value") or "").strip()
                if PLAYER_BUSY.match(label):
                    return True
            if role in {"progressindicator", "progressbar", "busyindicator"} and label.lower().strip(".… ") in {
                "loading", "buffering", "please wait"
            }:
                return True
            if role in {"button", "status", "progressindicator", "progressbar", "busyindicator"} and PLAYER_BUSY.match(label):
                return True
        return False

    def _dismissed_panel(self) -> bool:
        return any(line.startswith("press ") and parse_combo(line[6:]) == ["escape"]
                   for line in self._turn_actions[:-1])

    def _result_unseen(self) -> bool:
        """The turn that wrote done also took a step whose effect only the
        next screen shows: a click, a listed control, Return, or typing no
        field read back. What was clicked says nothing about what came of it.
        One such step that is all the user asked for ("press Save") is done
        when the screen changed, which is checked before this."""
        if self.cfg.dry_run or self.cfg.guide:
            return False
        # Dismissing a menu or panel can change focus without applying
        # the next key to the intended object. Check the resulting screen.
        if self._dismissed_panel():
            return True
        steps = typed = 0
        for line in self._turn_actions:
            verb, _, rest = line.partition(" ")
            if verb in ("click", "double", "drag", "rightclick") or (verb == "press" and rest.startswith("#")):
                steps += 1
            elif verb == "press" and (parse_combo(rest.replace(" ", "")) or [""])[-1] in ("return", "enter", "space"):
                steps += 1
            elif verb == "type":
                typed += 1
                if typed <= self._types_read:
                    steps = 0  # the field reads it back, so the click before it landed
        steps += max(0, typed - self._types_read)
        alone = steps == 1 and self._acting_turns <= 1
        return steps > 0 and not (alone and simple_request(" ".join([self.task, *self.transcript[-1:]])))

    def _changes_content(self) -> bool:
        """This turn may have changed what the user has open (a document, a
        picture, a drawing) in a way only a look can check: pixel work
        (`_unseen`), one click where the list has no control, a menu item, a
        shortcut that is not for moving around, deleting, or a button while a
        document has the keyboard. Text a field read back, a game's keys and
        a page's links and switches are not: their effect is in the list."""
        if self.cfg.dry_run or self.cfg.guide:
            return False
        points = self._action_points(self._turn_actions)
        if self._unseen() and not (points and self._listed(points)):
            return True  # several clicks, all on listed controls, fill in a form: no document is touched
        elements = self.table.elements if self.table is not None else {}
        writing = any(el.get("focused") and el.get("role") in DOCUMENT_ROLES for el in elements.values())
        for line in self._turn_actions:
            verb, _, rest = line.partition(" ")
            if verb != "press":
                continue
            if m := re.match(r"#(\d+)", rest):
                role = (elements.get(int(m[1])) or {}).get("role")
                if role in MENU_ITEM_ROLES or (writing and role not in TEXT_ROLES):
                    return True
                continue
            keys = parse_combo(rest.replace(" ", "")) or []
            if keys and (keys[-1] in ("backspace", "delete", "del") or (set(keys) & CHORD_MODIFIERS and keys[-1] not in MOVING_KEYS)):
                return True
        return False

    def _off_list(self) -> bool:
        """This turn's one click landed where this turn's list has no control."""
        points = self._action_points(self._turn_actions)
        return self.table is not None and bool(points) and not self._listed(points[-1:])

    def _listed(self, points: list) -> bool:
        """Every point is on a control of this turn's list, not on a page, a
        picture or a plain text. Never true for a drag."""
        if self.table is None or any(line.startswith(("drag ", "hold mouse")) for line in self._turn_actions):
            return False
        controls = [el for el in self.table.elements.values() if not is_surface(el.get("role"))]
        return all(
            any(el["x"] <= x < el["x"] + el["w"] and el["y"] <= y < el["y"] + el["h"] for el in controls)
            for x, y in points
        )

    def _done_refused(self, result: RunResult, summary: str, why: str) -> bool:
        """A done the check did not accept. True (stop, unverified) at the
        UNVERIFIED_DONE_MAX-th in a row: another turn only claims it again."""
        self._unverified_dones += 1
        if self._unverified_dones < UNVERIFIED_DONE_MAX:
            return False
        result.status, result.summary = "unverified", summary
        result.error = f"model said done {self._unverified_dones} turns in a row but {why}"
        self._log("done_check", ok=False, reason="unverified done limit", turns=self._unverified_dones)
        return True

    def _stronger(self) -> None:
        """The planner is stuck: the rest of the task goes to the stronger
        model, where the provider has one to offer."""
        step_up = getattr(getattr(self, "provider", None), "stronger", None)
        if callable(step_up) and step_up() is True:
            self._log("stronger_model")

    def _stalled(self, acts: list[str], moved: bool, result: RunResult) -> bool:
        """Count turns of the same kind of action that changed nothing. At
        STALL_WARN in a row the model is told to change approach; at
        STALL_STOP the run stops and says why. The turn count stays as set."""
        shape = self.action_shape(acts)
        if moved or not shape:
            self._stall_shape, self._stall_streak = (), 0
            return False
        if shape == self._stall_shape:
            self._stall_streak += 1
        else:
            self._stall_shape, self._stall_streak = shape, 1
        what = ", ".join(v.split("@")[0] for v in shape)
        if self._stall_streak >= STALL_STOP:
            result.status = "stuck"
            result.summary = (
                f"Stopped: {what} changed nothing on screen {self._stall_streak} turns in a row, "
                "also after trying another way"
            )
            result.error = result.summary
            self._log("stalled", turns=self._stall_streak, shape=list(shape))
            return True
        if self._stall_streak == STALL_WARN:
            self._log("stall_warning", turns=self._stall_streak, shape=list(shape))
            self._stronger()
            self.feedback.append(
                f"Your last {STALL_WARN} turns did the same kind of action ({what}) and the screen did not change "
                "at all. It is not working: change approach now (another control, the keyboard instead of the "
                "mouse or the other way round, click into the page or window first, another route to the same "
                "goal). If nothing can work, say what is blocking you and write done."
            )
        return False

    async def _replan_watch(self, request_t: float) -> None:
        """Mid-stream stale-plan detection: an unexpected screen change (not
        right after our own action) triggers a `needs_replan` question."""
        checked_seq = 0
        base = self.ring.newest()  # what the planner was shown
        while True:
            await asyncio.sleep(0.1)
            f = self.ring.newest()
            if f is None or not f.changed or f.t <= request_t or f.seq <= checked_seq:
                continue
            if self._last_dispatch_t is not None and f.t - self._last_dispatch_t < 1.0:
                continue
            checked_seq = f.seq
            if self._small_change(f, base):
                continue  # a caret, a counter, the pointer: not a stale plan
            if self._already_changing(f) and await self._same_elements(f, base):
                # The area that changed was already changing (a video, a
                # ticker) and accessibility sees nothing new: the plan still
                # holds, and no frame goes to a model. A change in a new area
                # always gets its frame asked about: a dialog drawn only in
                # pixels, a window of another app or a table past its caps
                # leaves the table as it was.
                self.replans_skipped += 1
                self._log("replan_skipped", frame_seq=f.seq, why="same elements, area already changing")
                continue
            plan = "; ".join(self.confirmed[-6:]) or self.task
            answers = await self._decide(
                [dq.needs_replan()], text=f"Task: {self.task}\nPlan so far: {plan}", images=[f]
            )
            if answers and (answers[0].probability or 0) >= 0.6:
                self.print(f"needs_replan p={answers[0].probability:.2f}: stopping this turn")
                self.feedback.append("The screen changed unexpectedly; re-plan from the new screenshot.")
                self._want_picture = True
                self.interrupt("needs_replan")
                return

    def _already_changing(self, f: Frame, margin: int = 8) -> bool:
        """True when the area that changed in `f` lies inside an area that
        already changed on its own earlier in this task. Records the area
        either way. False for a first change anywhere, or when the client
        did not say where the frame changed."""
        rect = f.meta.get("changed_rect")
        if not (isinstance(rect, list) and len(rect) == 4 and all(isinstance(v, (int, float)) for v in rect)):
            return False
        known = self._inside_changing(rect, margin)
        if not known:
            self._changing_areas = (self._changing_areas + [list(rect)])[-16:]
        return known

    def _inside_changing(self, rect: list, margin: int = 8) -> bool:
        """`rect` lies inside an area that changed on its own earlier in this task."""
        x, y, w, h = rect
        return any(
            x >= ax - margin and y >= ay - margin and x + w <= ax + aw + margin and y + h <= ay + ah + margin
            for ax, ay, aw, ah in self._changing_areas
        )

    @staticmethod
    def _arrow_turn(acts: list[str]) -> bool:
        """The turn pressed an arrow key."""
        return any(len(p := line.split()) == 2 and p[0] == "press" and p[1] in ARROW_KEYS for line in acts)

    def _changed_on_purpose(self, changes0: int | None) -> bool:
        """The screen changed during the turn outside the areas that change
        on their own (an ad or a video, recorded while the turn was planned).
        True when the client did not say where a frame changed. Live: 2048's
        welcome popup took the arrows while an ad beside the board played,
        and the ad's changes counted as the moves beginning."""
        since = getattr(self.ring, "changes_since", None)
        if changes0 is None or since is None:
            return True
        for meta in since(changes0):
            rect = meta.get("changed_rect") if meta is not None else None
            if not (isinstance(rect, list) and len(rect) == 4) or not self._inside_changing(rect):
                return True
        return False

    async def _same_elements(self, f: Frame, base: Frame | None) -> bool:
        """True when the accessibility table read for frame `f` is the one
        this turn planned on: the same elements, names, values, places and
        states. The client reads the tree again after every frame it sends,
        so this costs a short wait (at most 200 ms), not an upload. False
        whenever it cannot tell: no table this turn (full-screen sessions
        send none), no read for this frame yet, a window that opened or
        closed, or a frame of another size."""
        planned = self.table
        if planned is None or self.elements is None or base is None:
            return False
        if f.meta.get("windows") != base.meta.get("windows") or (f.width, f.height) != (base.width, base.height):
            return False
        now = await self.elements.wait_for(f.seq, f.width, f.height, timeout=0.2)
        if now is None or now.frame_seq < f.seq:
            return False
        return now is planned or now.table == planned.table or now.elements == planned.elements

    def _small_change(self, f: Frame, base: Frame | None = None) -> bool:
        """True when the client says only a small region changed ([] = none).

        Never small when, compared with `base`, a window appeared or closed
        (the client's window count) or the captured area changed size: a
        dialog or sheet matters however few pixels it covers."""
        if base is not None and (
            f.meta.get("windows") != base.meta.get("windows") or (f.width, f.height) != (base.width, base.height)
        ):
            return False
        rect = f.meta.get("changed_rect")
        if not isinstance(rect, list):
            return False
        if not rect:
            return True
        if len(rect) != 4:
            return False
        return rect[2] * rect[3] < self.cfg.replan_min_area * f.width * f.height

    async def _settle(self) -> bool:
        """Wait (bounded) until the screen shows a reaction to our last action.
        True when a click or a Return since the last settle changed nothing on
        screen (public #624): the model is told, and a done written after it
        is not taken as done.

        A client's frame can reach the brain before the action's
        acknowledgement; when the client says when it posted the input and
        when each frame was captured, that frame counts (ring.shows_after)."""
        no_change = False
        # Keep the dispatch time for stale-plan detection, but pay the
        # response timeout only once, even if the next turn only reports.
        if self._settle_pending and not self.cfg.dry_run and self._last_dispatch_t is not None:
            changed = await self.ring.wait_change_after(
                self._last_dispatch_t, self.cfg.app_response_timeout_s, client_t=self._last_dispatch_client_t
            )
            moved = self._moved_since_mutation(self._last_posted_client_t)
            if (changed is not None or moved) and self._last_mutating_cmd is not None:
                if self._last_mutating_cmd.verb == "open" and self._opened:
                    await self._wait_for_controls()
                await self._settle_page(self._last_mutating_cmd)
            if changed is None and not moved and self._last_mutating_cmd is not None:
                cmd = self._last_mutating_cmd
                if cmd.verb == "press" and "return" in cmd.args.get("keys", []):
                    no_change = True
                    self.no_effect.append(cmd)
                    self.feedback.append(
                        f"No visible screen change after {cmd.as_written}. "
                        "In web browsers, Return may not submit the form: "
                        "try clicking the Search or Submit button or focusing the field first."
                    )
                elif cmd.verb in ("click", "double", "el_press", "menu"):
                    no_change = True
                    self.no_effect.append(cmd)
                    self.feedback.append(
                        f"No visible screen change after {cmd.as_written}. "
                        "Verify the target position or try a different control."
                    )
            self._last_mutating_cmd = None
            self._settle_pending = False
        return no_change

    async def _wait_for_controls(self) -> None:
        """A launch can change the menu bar before the window arrives.
        Wait only for a fresh, usable table, never for a particular app."""
        if not self._opened or self.elements is None or self._seq_at_mutation is None:
            return
        deadline = self.clock.now() + 0.8
        while self.clock.now() < deadline and not self._stopping():
            frame = self.ring.newest()
            if frame and frame.seq > self._seq_at_mutation:
                table = self.elements.for_frame(frame.width, frame.height)
                if table and table.frame_seq >= frame.seq:
                    if any(el.get("system") for el in table.elements.values()):
                        return
                    if not self._app_check() and table.controls():
                        return
            await asyncio.sleep(SHORTCUT_POLL_S)

    async def _settle_page(self, cmd: Command) -> None:
        """After a click, Return or scroll changed the screen: wait until it
        has been still for PAGE_QUIET_S, at most PAGE_SETTLE_MAX_S, so the
        next screenshot shows the page that opened, or where the scroll
        stopped, rather than a frame in between. A frame taken mid-glide makes
        the next scroll's point look changed, and the line is refused as
        stale."""
        if self.cfg.dry_run or not keeps_moving(cmd):
            return
        start = self.clock.now()
        deadline = start + (OPEN_SETTLE_MAX_S if cmd.verb == "open" else PAGE_SETTLE_MAX_S)
        changes = getattr(self.ring, "changes", None)
        # A streamed batch or a wait for controls may already have paid
        # part of the quiet interval. Count only time after the last input.
        changed_at = getattr(self.ring, "last_changed_t", None)
        still_since = start
        if changed_at is not None and self._last_dispatch_t is not None:
            still_since = min(start, max(changed_at, self._last_dispatch_t))
        quiet = OPEN_QUIET_S if cmd.verb == "open" else PAGE_QUIET_S
        while self.clock.now() < deadline and not self._stopping():
            now_changes = getattr(self.ring, "changes", None)
            if now_changes != changes:
                changes, still_since = now_changes, self.clock.now()
            remaining = still_since + quiet - self.clock.now()
            if remaining <= 0:
                return
            await asyncio.sleep(min(SHORTCUT_POLL_S, remaining))

    async def _wait_for_screen(self, asked: float) -> None:
        """Run a `wait`: until the screen has changed since the last action
        (or since the picture this turn was planned on) and is still again,
        at most WAIT_MAX_S. A time the user named is waited out in full."""
        start = self.clock.now()
        timed = any(
            asked <= MAX_WAIT_MS / 1000 if named is None else abs(asked - named) <= 0.1 * named or named > asked == MAX_WAIT_MS / 1000
            for named in named_times(" ".join([self.task, *self.transcript[-1:]]))
        )
        most = NAMED_WAIT_MAX_S if timed else USER_WAIT_MAX_S if "say" in self._turn_verbs else WAIT_MAX_S
        deadline = start + min(asked, most)
        since = getattr(self.ring, "changes_since", None)
        base, seen, still_since = self._wait_from, 0, start
        while (now := self.clock.now()) < deadline and not self._stopping():
            if not timed and since is not None and base is not None:
                big = sum(self._big_change(m) for m in since(base))
                if big != seen:
                    seen, still_since = big, now
                elif big and now - still_since >= WAIT_QUIET_S:
                    return
            await asyncio.sleep(min(SHORTCUT_POLL_S, max(0.0, deadline - now)))

    def _big_change(self, meta: dict | None) -> bool:
        """More than a caret, a spinner or a progress bar; a change the
        client did not place counts."""
        rect = (meta or {}).get("changed_rect")
        newest = self.ring.newest()
        if not isinstance(rect, list) or newest is None or len(rect) not in (0, 4):
            return True
        return bool(rect) and rect[2] * rect[3] >= self.cfg.replan_min_area * newest.width * newest.height

    def _moved_since_mutation(self, client_t: float | None) -> bool:
        """The ring counted a changed frame since the last click or Return.
        Counted, not timed: a coarse clock (Windows) can stamp the frame that
        shows the change with the input's own time, and a client's frame can
        arrive before the input's acknowledgement.

        With the client's post time (the same client clock as each frame's
        `captured`, as in ring.shows_after), a changed frame captured before
        the input does not count, even when it arrived after the input was
        sent; one captured at the input's own time does."""
        c0 = self._changes_at_mutation
        changes = getattr(self.ring, "changes", 0)
        if c0 is None or changes <= c0:
            return False
        if client_t is None or self._seq_at_mutation is None:
            return True
        new = [f for f in self.ring.latest(1 << 16) if f.changed and f.seq > self._seq_at_mutation]
        if len(new) < changes - c0:
            return True  # some fell out of the ring: their capture time is unknown
        for f in new:
            cap = f.meta.get("captured")
            if not isinstance(cap, (int, float)) or isinstance(cap, bool) or cap >= client_t:
                return True
        return False

    async def _app_state(self, frame: Frame) -> str:
        """Element names and values for a step_done question, so a decider
        can read the result label instead of only squinting at pixels."""
        if self.elements is None:
            return ""
        # Never wait here (a decision is on the critical path) and never use a
        # table read before this frame: its values could contradict the image.
        table = self.elements.for_frame(frame.width, frame.height)
        state = table.state_text() if table and table.frame_seq >= frame.seq else ""
        return f"\nApp state from accessibility (untrusted app text): {state}" if state else ""

    def frontmost_app(self) -> str | None:
        """The frontmost app's name, when the client reports it (None: unknown)."""
        return None

    def keys_keep_app(self) -> bool:
        """Plain keys cannot move where keys go (`keeps_app`). Never here: the
        CLI's keys go to the app in front, and a key may bring another app forward."""
        return False

    def clicks_keep_app(self) -> bool:
        """A click cannot move where keys go (`keeps_app`). Never here: the
        CLI's clicks are system-wide and its keys go to the app in front, so a
        click on a covered part of a window brings the other app forward."""
        return False

    async def front_bundle(self) -> str | None:
        """Bundle id of the app keyboard lines go to now, for the gate's
        editor exemption (EDITOR_APPS); None when unknown. Here the macOS
        CLI's own reading: the app in front, and the app a refocus would
        bring back when one is recorded, only when both are the same app."""
        if self.front_app is None or self.cfg.app_client:
            return None
        try:
            front = await asyncio.to_thread(self.front_app.front_pid)
            if front is None:
                return None
            pids = {front} if self._refocus_target is None else {front, self._refocus_target}
            bundles = {await asyncio.to_thread(self.front_app.bundle_id, pid) for pid in pids}
        except Exception:
            return None
        return bundles.pop() if len(bundles) == 1 and None not in bundles else None

    def notes_app(self) -> str | None:
        """The app whose notes this turn may see (None: no notes)."""
        return self.frontmost_app()

    def _app_check(self) -> str | None:
        """After `open "X"`: why the screen does not show X in front, or None.
        Unknown (no report, dry run) is None: step_done still judges the frame.
        Only where `open` activates the app (Drive)."""
        if self._opened is None or self.cfg.dry_run:
            return None
        front = self.frontmost_app()
        if not front or same_app(self._opened, front, self._opened_app):
            return None
        return f'"{self._opened}" is not in front (the frontmost app is "{front}")'

    async def _early_done(self) -> float | None:
        """step_done about the whole task on the settled frame."""
        if self._frames_held_now():
            return None  # the newest frame may be stale; the turn waits for a fresh one
        frame = self.ring.newest()
        if frame is None:
            return None
        if self._app_check():
            return 0.0
        answers = await self._decide(
            [dq.step_done()],
            text=f"Task: {self.task}\nExpected effect: everything the task asks for is complete."
            + await self._app_state(frame),
            images=[frame],
        )
        if not answers or answers[0].probability is None:
            return None
        self.print(f"early step_done p={answers[0].probability:.2f} ({answers[0].latency_ms:.0f} ms)")
        return answers[0].probability

    async def _verify_done(self, summary: str) -> float | None:
        # The caller settled: the done turn may have acted, judge the frame that shows it.
        if why := self._app_check():
            self.print(f"done refused: {why}")
            self._log("done_check", ok=False, reason=why)
            self.feedback.append(f"You wrote done, but {why}. Check the screen and continue, or say what went wrong.")
            self._want_picture = True
            return 0.0
        self._verify_held = None
        if self._frames_held_now() and (why := await self._wait_frames()) is not None:
            self.print(f"done not judged: the app is holding screen frames ({why})")
            self._verify_held = why
            return None
        frame = self.ring.newest()
        if frame is None:
            return None
        answers = await self._decide(
            [dq.step_done()],
            text=f"Task: {self.task}\nExpected effect: the requested result is visible. {RESULT_DETAIL}"
            f"Claim to verify: {summary}" + await self._app_state(frame),
            images=[frame],
        )
        if not answers or answers[0].probability is None:
            return None
        p = answers[0].probability
        self.print(f"step_done p={p:.2f} ({answers[0].backend}, {answers[0].latency_ms:.0f} ms)")
        return p

    # -------------------------------------------------------------------- run
    async def run(self, task: str) -> RunResult:
        """Run a task. Held keys and buttons are released however it ends,
        including a cancel (user stop, session closed) or an unexpected error.
        A run that acts holds the acting lock (safety/acting.py) throughout."""
        with self.acting():
            provider = self.provider
            opener = getattr(provider, "open_task", None)
            kept = opener() if callable(opener) else None
            try:
                if kept is not None:  # it plans every step of this task, and only this one
                    self.provider = kept
                return await self._run(task)
            except BaseException:
                for w in self._watchers:
                    w.cancel()
                self._watchers = []
                await self._let_go_bounded("run ended with an error or a cancel")
                released = self.executor.release_all()
                if released:
                    self.print(f"released held input: {' '.join(e.describe() for e in released)}")
                raise
            finally:
                self.provider = provider
                if kept is not None:
                    kept.close()

    def acting(self):
        """The acting lock when this brain posts real input (not Dry-run or
        Guide); AgentActing when another run holds it."""
        return acting() if not self.cfg.dry_run and not self.cfg.guide else nullcontext()

    async def _run(self, task: str) -> RunResult:
        self.task = task
        start = self.clock.now()
        if self.tasks.active() is None:
            if self.note_task_id is None:
                self.tasks.add(task, activate=True)
            else:
                # Another CLI job may have taken and released the active slot.
                self.tasks.activate(self.note_task_id)
        first = await self.ring.wait_first(timeout=5.0)
        if first is None:
            return RunResult(
                "error",
                error="no frames captured (Screen Recording permission? The Mac app also holds frames while Accessibility is off or a focused password field cannot be hidden)",
            )
        utterance = self.transcript[-1] if self.transcript else task
        self._close_task, self._closed = is_close_request(utterance) or is_close_request(task), None
        await self.ground_target(utterance, self.ring.newest() or first)
        result = RunResult("max_turns")
        turn = 0
        reread = False  # this turn was already planned again after an unreadable reply (#1060)
        rebusy = False  # this turn was already planned again after the service said it was busy
        while turn < self.cfg.max_turns:
            if self.killswitch.stopped:
                result.status = "stopped"
                result.summary = self.killswitch.reason or "stopped"
                break
            if self.clock.now() - start > self.cfg.max_seconds:
                result.status = "timeout"
                break
            if self.interrupted.is_set():
                await self._let_go_before_exit("interrupted")
                released = self.executor.release_all()
                if released:
                    self.print(f"released held input: {' '.join(e.describe() for e in released)}")
                self.print("interrupted: waiting for the user to be idle for 1.5 s")
                while self.user_idle and self.user_idle() < 1.5 and not self.killswitch.stopped:
                    await asyncio.sleep(0.1)
                self.interrupted.clear()
                # Say who stopped the turn. A refused or failed command stops
                # it too, and calling that the user sent the model back to
                # redo steps that had already worked (a live run swiped a
                # carousel five times for "twice"). A re-plan has said why.
                if self._interrupt_reason.startswith("user"):
                    self.feedback.append("The user interrupted; re-check the screen before acting.")
                elif self._interrupt_reason == "command rejected":
                    self.feedback.append(
                        "That turn stopped at the failed command: the lines after it did not run, and the ones "
                        "marked (ok) did. Do not repeat those."
                    )
                self._want_picture = True
            if (why := await self._wait_frames()) is not None:
                result.status, result.error = "error", f"the app stopped sending the screen: {why}"
                self.print(f"stopped: {result.error}")
                break
            turn += 1
            early = None
            if (
                self._turn_mutated
                and not self._held_turn
                and not self._refused_turn  # let the planner act on the refusal before judging completion
                and not self._turn_rejected  # the same for a line that never ran
                and not self._looking  # the planner was just asked to look at the result itself
                and not self._read_pending
                and not self._edited  # only the planner's own look compares it with what was there
                and not self._accepted  # the planner still has to say which prompt of the system it answered
                and not self._stroke_capped  # a drawing cut at the stroke limit is not finished
                and self.cfg.early_done_threshold is not None
                and self.decider is not None
                and not self.cfg.dry_run
            ):
                # Overlap: the planner starts on the same frame while step_done
                # judges it; the planner's commands wait for the answer.
                self._hold = asyncio.Event()
                early = asyncio.create_task(self._early_done())
            # Show both frames while the planner is already looking at a fresh
            # result. Only a finish without further input can use this comparison.
            # Undo history can omit changes of view or selection. After
            # repeated undos keep the independent check of what was reversed.
            comparing = (
                self._edited and self._undos < 2 and self._turn_mutated and not self._looking
                and not self._held_turn and not self._stroke_capped
                and not self._turn_rejected and not self._refused_turn and not self._read_pending
                and self._before is not None and self._looks < LOOKS_MAX
            )
            if comparing:
                self._show_before = self._want_picture = True
                self.feedback.append(FINAL_LOOK)
            self._turn_mutated = False
            self._inspected = self._showed = self._refused_turn = self._held_turn = False
            self._turn_strokes = self._stroke_points = 0
            self._stroke_capped = False
            self._moved_only = self._turn_verbs == {"move"}
            self._turn_verbs = set()
            self._turn_actions, self._repeat_blocked = [], []
            self._types_read = 0
            self._turn_rejected = []
            self._looking = False
            changes0 = self._wait_from = getattr(self.ring, "changes", None)
            newest = self.ring.newest()
            self._windows_at_turn = newest.meta.get("windows") if newest is not None else None
            self._model_failed = False
            self._turn_commands = 0
            turn_task = asyncio.create_task(self._turn(turn))
            if early is not None:
                try:
                    p = await early
                except BaseException:
                    turn_task.cancel()
                    await asyncio.gather(turn_task, return_exceptions=True)
                    raise
                if p is not None and p >= self.cfg.early_done_threshold:
                    turn_task.cancel()
                    await asyncio.gather(turn_task, return_exceptions=True)
                    self._hold = None
                    self._log("early_done", turn=turn, p=p)
                    result.status, result.verified_p = "done", p
                    result.summary = f"verified complete by step_done (p={p:.2f}) without another planner turn"
                    turn -= 1  # that planner turn was abandoned before it acted
                    break
                self._hold.set()
                self._hold = None
            try:
                got = await self._await_turn(turn_task)
                if got is None:
                    # Steered: the user's newest words win. The cancelled
                    # turn does not count, and the time budget starts again.
                    self.print("steered: the user spoke; planning again from what they said")
                    self._log("steered", turn=turn, said=self.unheard()[-1][:200])
                    await self._let_go_before_exit("steered")
                    self.executor.release_all()
                    self._stall_shape, self._stall_streak = (), 0
                    self._done_summary = None
                    self._close_task = is_close_request(self.transcript[-1]) if self.transcript else self._close_task
                    start = self.clock.now()
                    turn -= 1
                    continue
                n, stopped = got
            except Exception as exc:
                unreadable = self._model_failed and unreadable_reply(exc)
                if unreadable and not reread and self._turn_commands == 0 and not self.killswitch.stopped:
                    # Public #1060: the model server could not read the
                    # reply (Ollama's Qwen tool-call parser) and nothing of
                    # this turn ran, so planning it once more is safe. Once
                    # per turn; a second failure ends the run below.
                    reread = True
                    self.print(f"model reply unreadable ({error_text(exc, limit=200)}); planning this turn once more")
                    self._log("turn_retry", turn=turn, error=error_text(exc, limit=500))
                    self.feedback.append(
                        "Your last reply could not be read by the model server. Answer in plain command "
                        "lines only, one per line, with no XML or tool-call markup."
                    )
                    turn -= 1  # the same turn again
                    continue
                busy = self._model_failed and busy_reply(exc)
                if busy and (getattr(exc, "retry_after", None) or 0) > BUSY_WAIT_MAX_S:
                    busy = False  # it asked for a longer wait than a turn should hang on
                if busy and not rebusy and self._turn_commands == 0 and not self.killswitch.stopped:
                    # The service was overloaded and nothing of this turn ran:
                    # after a short pause, plan the same turn once more. Once
                    # per turn; a second refusal ends the run below.
                    rebusy = True
                    self.print(f"model service busy ({error_text(exc, limit=200)}); planning this turn once more")
                    self._log("turn_retry", turn=turn, error=error_text(exc, limit=500), reason="busy")
                    wait = getattr(exc, "retry_after", None)
                    await asyncio.sleep(max(0.0, self.cfg.busy_retry_s if wait is None else min(wait, BUSY_WAIT_MAX_S)))
                    turn -= 1  # the same turn again
                    continue
                result.status, result.error = "error", error_text(exc)
                if busy and rebusy:
                    result.error = (
                        f"{error_text(exc, limit=200)}, also when Flick asked again. Try again in a few "
                        "minutes, or pick another model."
                    )
                if unreadable and reread:
                    result.error = (
                        "the model server could not read the model's reply twice in a row, so the task "
                        f"stopped ({error_text(exc, limit=200)}). Try again, or pick another model."
                    )
                if self._model_failed:
                    result.failed_model = str(getattr(self.provider, "name", "") or "the model")[:80]
                break
            reread = rebusy = False
            result.commands += n
            edited_before = self._edited
            self._acting_turns += bool(self._turn_actions)
            if self._changes_content():
                self._edited = self._ever_edited = True
            if self._closed is not None and not self.killswitch.stopped:
                # What the user asked to close is closed: the task is done.
                # Never on to the next window or tab.
                result.status = "done"
                result.summary = self._done_summary or f"Closed ({self._closed})"
                self._log("close_done", turn=turn, line=self._closed)
                break
            if self.killswitch.stopped:  # also when a line stopped it after the stream ended
                result.status, result.summary = "stopped", self.killswitch.reason or "stopped"
                break
            if self.cfg.guide and self._showed and (self._done_summary is not None or not self._inspected):
                # Answered (or nothing more to look at): the user acts next.
                # Nothing changed on screen, so there is nothing to verify.
                # A turn whose lines were all refused gets another turn, with
                # the refusals as feedback.
                result.status = "done"
                result.summary = self._done_summary or " ".join(self.said[-2:]) or "answered"
                break
            if self._unsaid is not None:
                said, self._unsaid = self._unsaid, None
                if self._gives_up(said, turn):
                    self._another_way()
                else:
                    self._check_result(self._new_result(said, turn), turn)
                continue
            if self._done_summary is None and self._asked():
                # The model needs the user (the prompt says: use say). Another
                # turn would only ask again on the same screen; the user
                # answers with a new request.
                if self._failure(self.said[-1]):
                    if self._answer_only(self.said[-1]):
                        result.status, result.summary = "done", self.said[-1]
                        break
                    result.status = "unverified"
                    result.summary = result.error = self.said[-1]
                    break
                result.status, result.summary = "asked", self.said[-1]
                self._log("asked", turn=turn, said=self.said[-1])
                break
            if self._done_summary is not None:
                summary = self._done_summary
                # A held spoken claim still needs its own turn to be delivered.
                if comparing and not self._claim and self._turn_verbs <= {"done", "note", "task"}:
                    self._edited = False
                    self._looks += 1
                    self._log("done_look", turn=turn, reason="compared during planning")
                acted = self._last_mutating_cmd is not None
                if self._turn_rejected and not self.cfg.guide:
                    # Written as if every line had run, and one never did.
                    missed = "; ".join(self._turn_rejected[:3])
                    self.print("done refused: a line before it did not run")
                    self._log("done_check", ok=False, reason="a line before it was rejected")
                    self.feedback.append(
                        f"You wrote done, but this never ran: {missed}. Do that step another way and check the "
                        "result. Only if the task is complete without it, reply with done alone."
                    )
                    await self._settle()
                    if self._after_repeat(changes0, result):
                        break
                    if self._done_refused(result, summary, "a line before it did not run"):
                        break
                    if turn < self.cfg.max_turns:
                        self._done_summary = None
                        continue
                    result.status, result.summary = "unverified", summary
                    result.error = "model said done but a line before it did not run (no turns left)"
                    break
                if (self.cfg.verify_done or acted) and await self._settle():
                    # The done turn's own action changed nothing on screen
                    # (public #624): that is not done, whatever the summary says.
                    self.print("done refused: the last action changed nothing on screen")
                    self._log("done_check", ok=False, reason="no visible change after the last action")
                    self._edited = edited_before  # nothing to compare for what did nothing
                    self.feedback.append(
                        "You wrote done, but your last action changed nothing on screen, so it did not take "
                        "effect. If the task was already complete before it, reply with done alone; "
                        "otherwise try another way."
                    )
                    if self._after_repeat(changes0, result):
                        break
                    if self._done_refused(result, summary, "its last action changed nothing on screen"):
                        break
                    if turn < self.cfg.max_turns:
                        self._done_summary = None
                        continue
                    result.status, result.summary = "unverified", summary
                    result.error = "model said done but its last action changed nothing on screen (no turns left)"
                    break
                if self._answer_only(summary):
                    result.status, result.summary = "done", self._claim or summary
                    if "say" not in self._turn_verbs:
                        result.reply = result.summary
                    break
                unsure = UNCONFIRMED.match(summary)
                if (unsure and self._looks and not self._gave_up and turn < self.cfg.max_turns) or self._gives_up(
                    f"{self._claim} {summary}", turn, tried=False  # "I couldn't", done "It is still black"
                ):
                    self._another_way(unsure=bool(unsure))
                    self._done_summary = None
                    continue
                failure = next((line for line in (summary, self._claim) if self._failure(line)), None)
                if failure and not unsure:
                    result.status = "unverified"
                    result.summary = result.error = failure
                    break
                if self._undos >= 2 and not self._edited and re.fullmatch(
                    r"(?:undid|reversed) (?:both|(?:the )?(?:last )?two)(?: (?:changes|actions|steps|things))?[.!]?",
                    summary.strip(), re.I,
                ):
                    # Repeating a count after the independent comparison says
                    # nothing about which effects were actually reversed.
                    result.status = "unverified"
                    result.summary = result.error = "I couldn't verify which changes were reversed."
                    break
                if self._read_pending and not unsure:
                    if self._looks >= LOOKS_MAX or turn >= self.cfg.max_turns or GAVE_UP.search(summary):
                        result.status = "unverified"
                        result.summary = result.error = "The search did not establish the requested change."
                        break
                    self._looks += 1
                    self._looking = self._want_picture = True
                    self.feedback.append(
                        "The search did not perform the action. Carry out the missing step in the app now. "
                        + RESULT_DETAIL + 'If already correct or unable to verify, use done "unconfirmed: ..." and explain.'
                    )
                    self._done_summary = None
                    continue
                if not unsure and (found := self._new_result(f"{summary} {self._claim}", turn)):
                    self._check_result(found, turn)
                    self._done_summary = None
                    continue
                # A pause can come before the first input. A result worked out
                # from the request alone is not evidence of work in the app.
                resumed = self._resume_unseen and not self._looks and not (self.cfg.guide or self.cfg.dry_run)
                playback = not unsure and self._playback_pending(f"{summary} {self._claim}")
                unseen = not unsure and (playback or (not self._edited and (resumed or self._result_unseen())))
                if unseen and self._looks < LOOKS_MAX and turn < self.cfg.max_turns:
                    # Live: a page still empty was clicked, "Opened a video", done.
                    self._looks += 1
                    self._looking = self._want_picture = True
                    self.print("done not taken yet: nobody has seen what the last step did")
                    self._checking_playback = playback
                    self._log("done_look", turn=turn, reason="resume" if resumed else "playback" if playback else "unseen")
                    check = (
                        "You have taken no step inside the app since the pause. Check the current screen. "
                        "A result you can infer from the request does not count as doing the work. "
                        "If the requested result is already visible, reply with done alone. Otherwise carry out "
                        "the missing steps in the app now. Do not repeat a completed action. If uncertain, "
                        'write done "unconfirmed: ..." and say what you could not verify.'
                        if resumed else UNSEEN_LOOK
                    )
                    self.feedback.append(check + " " + PLAYBACK_LOOK if playback else check)
                    # A dismissed panel can conceal an unchanged object.
                    # Compare both screens and require an explicit decision.
                    if self._dismissed_panel():
                        self._show_before = True
                        self.feedback.append(RESULT_DETAIL + "Check the object itself after the panel closed.")
                    else:
                        self._looked_for = summary
                    if self._after_repeat(changes0, result) or self._done_refused(
                        result, summary, "nobody has seen what its last step did"
                    ):
                        break
                    self._done_summary = None
                    continue
                if self._looks < LOOKS_MAX and turn < self.cfg.max_turns and (self._edited or (unsure and not self._looks)):
                    # Nobody has compared the result with what was there: the
                    # list does not describe a document or a canvas, a drag
                    # can miss, and an insert can take the place of what was
                    # selected. Live: "add a table" replaced the title, done.
                    self._looks += 1
                    self._looking = self._show_before = True
                    self._edited = False
                    self.print("done not taken yet: the result is compared with the screen before it")
                    self._log("done_look", turn=turn)
                    self.feedback.append(FINAL_LOOK)
                    if self._undos >= 2:
                        self.feedback.append(
                            "Check each requested reversal against earlier tasks. A view or selection change may "
                            "be outside Undo history. Name what visibly changed back, not the number of Undo keys. "
                            'If you cannot establish each result, write done "unconfirmed: ..." and say which one.'
                        )
                    if self._after_repeat(changes0, result):
                        break
                    self._want_picture = True
                    self._done_summary = None
                    continue
                if unsure or self._edited or unseen:
                    if not unsure and self._after_repeat(changes0, result):
                        break
                    # Said plainly rather than claimed: nobody has seen that it worked.
                    said = summary[unsure.end() :].strip() if unsure else ""
                    result.status, result.summary = "unverified", said or summary
                    result.error = said or (
                        "nobody has seen what the last step did"
                        if unseen
                        else "the last change was not compared with what was there before"
                    )
                    self._log("done_check", ok=False, reason="not confirmed")
                    break
                p = await self._verify_done(summary) if self.cfg.verify_done else None
                result.verified_p = p
                if self.cfg.verify_done and not self.cfg.dry_run and p is None:
                    # The action may have succeeded. A missing verdict is no reason to repeat it.
                    result.status, result.summary = "unverified", summary
                    result.error = (
                        f"model said done but the app held the screen until the deadline ({self._verify_held}), "
                        "so it was not checked"
                        if self._verify_held
                        else "model said done but step_done returned no verdict"
                    )
                    break
                if p is not None and p < self.cfg.done_threshold:
                    # Verification already waited for the screen. Count this
                    # attempt before a retry, including a skipped last turn.
                    if not self.cfg.dry_run and self._after_repeat(changes0, result):
                        break
                    if not self.cfg.dry_run and self._done_refused(
                        result, summary, f"step_done stayed below {self.cfg.done_threshold} (last p={p:.2f})"
                    ):
                        break
                    if not self.cfg.dry_run and turn < self.cfg.max_turns:
                        self.print(f"not done yet: step_done p={p:.2f} < {self.cfg.done_threshold}, continuing")
                        self.feedback.append(
                            f"Verifier thinks the task is not done yet (p={p:.2f}). Check the screen and continue."
                        )
                        self._done_summary = None
                        continue
                    why = "dry-run: the screen never changes" if self.cfg.dry_run else "no turns left"
                    result.status = "unverified"
                    result.summary = summary
                    result.error = (
                        f"model said done but step_done p={p:.2f} < {self.cfg.done_threshold} "
                        f"(the latest screenshot does not show the claimed effect; {why})"
                    )
                    break
                result.status, result.summary = "done", self._with_accepted(summary)
                break
            # Let the screen react before the next observation.
            self._unverified_dones = 0  # a turn that did not claim done ends the run of refusals
            await self._settle()
            # A batch of keys entering numbers often ends in a result.
            # Trace it on the first fresh screen instead of asking for a
            # tentative answer first. Any further input needs a new check.
            if (
                not (self.cfg.guide or self.cfg.dry_run or self._looks or self._edited or self._turn_rejected)
                and turn < self.cfg.max_turns and len(self._turn_actions) > 1
                and all(line.startswith("press ") for line in self._turn_actions)
                and numbers(self._entered)
            ):
                self._tracing_turn = turn + 1
                self._check_result(set(), self._tracing_turn)
            if self._after_repeat(changes0, result):
                break
        result.turns = turn
        # Clocks still waiting for a screen change are not worth waiting for.
        for w in self._watchers:
            w.cancel()
        await asyncio.gather(*self._watchers, return_exceptions=True)
        self._watchers = []
        await self._let_go_before_exit(f"run ended: {result.status}")
        released = self.executor.release_all()
        if released:
            self.print(f"released held input: {' '.join(e.describe() for e in released)}")
        result.timings = self.timings
        for t in self.timings:
            self._log("timing", **t.to_dict())
        self._log(
            "run_done",
            status=result.status,
            summary=result.summary,
            turns=turn,
            commands=result.commands,
            error=result.error,
        )
        return result


def timing_table(timings: list[ActionTiming]) -> str:
    cols = ["observation", "transport", "inference", "line", "dispatch", "app_response", "feedback", "total"]
    short = ["obs", "net", "inf", "line", "disp", "app", "fb", "total"]
    head = f"{'#':>5}  {'command':<34}" + "".join(f"{s:>7}" for s in short)
    rows = [head, "-" * len(head)]
    for t in timings:
        c = t.clocks()
        cells = "".join(f"{'-' if c[k] is None else f'{c[k]:.0f}':>7}" for k in cols)
        cmd = t.command if len(t.command) <= 34 else t.command[:31] + "..."
        rows.append(f"{t.turn}.{t.index:<3}  {cmd:<34}{cells}")
    return "\n".join(rows)
