"""Per-run bridge from the streaming planner to an acknowledging client."""

import asyncio
import base64
import math
import uuid
from contextlib import suppress
from io import BytesIO

from PIL import Image
from .. import draw, ways
from ..act.quartz import DryRunBackend
from ..act.executor import Executor, ExecResult
from ..brain.loop import GAVE_UP, STOPPED_BEFORE_SEND, Brain
from ..clock import ActionTiming
from ..commands import COORD_VERBS, ELEMENT_REF_VERBS, GUIDE_VERBS, MUTATING, Command, describe_command, parse_line
from ..elements import _clean_text
from ..platforms import resolve_platform
from ..act.keys import normalize_key
from ..safety.gate import CLOSE_REASON, MODIFIER_KEYS, SafetyGate, _unside
from ..tasks.routines import Recording
from . import context, howto, moments, seek


def target(cmd, frame):
    if cmd.verb in ELEMENT_REF_VERBS:
        el = cmd.args["element"]
        return dict(x=el["x"] + el["w"] // 2, y=el["y"] + el["h"] // 2, display=frame.meta.get("display", 0))
    if cmd.verb not in COORD_VERBS:
        return None
    a = cmd.args
    return dict(
        x=a.get("x", a.get("x1")),
        y=a.get("y", a.get("y1")),
        display=frame.meta.get("display", 0),
    )


CLIPBOARD_NOTICE = "I copied a picture to your clipboard. It replaced what you had copied before."

# Windows Drive types one character per SendInput call with a 15 ms pause
# (keys.rs TYPE_GAP_MS, public #939, #1129): 1,000 characters take about 15 s,
# inside the 30 s the brain waits for a command. A longer line is refused here
# before it gets a command id, and the model is told to split it.
WINDOWS_DRIVE_TYPE_CHARS = 1_000


def type_too_long(cmd: Command, mode: str, platform: str | None) -> str | None:
    """The refusal for a Windows Drive `type` line over
    WINDOWS_DRIVE_TYPE_CHARS characters, else None."""
    if cmd.verb != "type" or mode != "drive" or resolve_platform(platform) != "windows":
        return None
    n = len(cmd.args.get("text", ""))
    if n <= WINDOWS_DRIVE_TYPE_CHARS:
        return None
    return (
        f"type of {n} characters refused: Windows Drive types at most {WINDOWS_DRIVE_TYPE_CHARS} "
        f"characters in one type line. Nothing was typed. Split the text into type lines of at most "
        f"{WINDOWS_DRIVE_TYPE_CHARS} characters each."
    )


def crop_png(frame, a):
    """`copy X Y W H`: that region of `frame` as a base64 PNG with its size,
    clipped to the frame, or None when nothing of it is inside."""
    try:
        img = Image.open(BytesIO(frame.jpeg))
        box = (max(0, a["x"]), max(0, a["y"]), min(img.width, a["x"] + a["w"]), min(img.height, a["y"] + a["h"]))
        if box[2] - box[0] < 2 or box[3] - box[1] < 2:
            return None
        crop = img.crop(box).convert("RGB")
        buf = BytesIO()
        crop.save(buf, "PNG")
    except Exception:
        return None
    return dict(png=base64.b64encode(buf.getvalue()).decode("ascii"), width=crop.width, height=crop.height)


# Coordinate lines that post no input and read the turn's own frame (the
# brain crops inspect's zoom from it before the client runs the line): a
# screen that changed since cannot make them act on the wrong thing.
READS_ITS_FRAME = frozenset({"inspect"})


def changed_surface(cmd, frame, latest):
    """A panel opened or the shared region moved while the line was being planned.
    Keys may go to a different field even when the pointer has not moved.
    Listed elements are resolved again by the client. Always allow releases.
    """
    if cmd.verb not in {"type", "press", "click", "double", "drag", "scroll", "hold"}:
        return False
    if frame is None or latest is None or latest is frame:
        return False
    return (frame.width, frame.height, frame.meta.get("display")) != (
        latest.width, latest.height, latest.meta.get("display")
    )


def stale(cmd, frame, latest, now):
    if cmd.verb in ELEMENT_REF_VERBS:
        return False  # the client re-reads the element itself before acting
    if cmd.verb in READS_ITS_FRAME:
        return False  # posts no input; its zoom comes from the turn's own frame (public #938)
    point = target(cmd, frame)
    if not point or latest is frame or now - frame.t <= 1.5:
        return False
    if (frame.width, frame.height, frame.meta.get("display")) != (
        latest.width,
        latest.height,
        latest.meta.get("display"),
    ):
        return True
    if cmd.verb == "scroll":
        # A scroll moves whatever scrolls under its point, not the thing drawn
        # there: the page moving on under it (a scroll still gliding, a lazy
        # image) does not make it wrong. Refusing it cost a turn each time.
        return False
    if frame.jpeg == latest.jpeg:
        return False
    x, y = point["x"], point["y"]
    u, v = cmd.args.get("x2", x), cmd.args.get("y2", y)
    box = (min(x, u) - 8, min(y, v) - 8, max(x, u) + 9, max(y, v) + 9)

    def pixels(f):
        with Image.open(BytesIO(f.jpeg)) as im:
            return im.crop(box).tobytes()

    return pixels(frame) != pixels(latest)


def _reported_name(name: str) -> str:
    """A client's held-key name as the gate names it: mouse_left -> mouse,
    ctrl -> control, alt -> option, win -> cmd, rightctrl -> control. A name
    normalize_key does not know stays as sent, lowercased."""
    k = name.strip().lower()
    if k.startswith("mouse"):
        return "mouse"
    return _unside(normalize_key(k) or k)


# How long the gate waits for the client to say what is under a pixel click.
HIT_TIMEOUT_S = 1.0


class WireGate(SafetyGate):
    def __init__(self, session, decider):
        self.s = session
        cfg = session.cfg
        live = session.mode != "dry-run"
        super().__init__(
            decider,
            live=live,
            confirm=self.ask,
            threshold=cfg.risk_threshold,
            timeout_s=cfg.risk_timeout_s,
            # risk_check = "off" only applies to dry runs. In drive mode,
            # sends, deletes, purchases, payments and credentials
            # are always risk-checked, whatever the config file says; they ask
            # first unless the user turned confirmations off in the app.
            mode=cfg.risk_check if not live else "mutating",
            confirmations=getattr(session, "confirmations", True),
            platform=getattr(session, "platform", None),
            fast_path=cfg.risk_fast_path,
        )

        self.held = session.held
        self.line = session.typed_line

    def reported_held(self) -> set[str]:
        """Keys the client says are down (client.state `held`), named as the
        gate names them (mouse_left is the mouse). The Windows and Linux
        clients send ctrl, alt and win, the gate's rules say control, option
        and cmd, so each name goes through normalize_key and loses its side
        (rightctrl is control). A report the gate cannot read counts as every
        modifier held."""
        names = self.s.state.get("held") or []
        if not isinstance(names, list) or not all(isinstance(k, str) for k in names):
            return set(MODIFIER_KEYS)
        return {_reported_name(k) for k in names}

    # The gate's own held set holds only keys it approved; the client
    # reports what is really down. After a desync (a reconnect with cmd
    # still down, the set cleared on Paused or Listening) either can miss a
    # key, so a key either one holds counts: `press delete` under a reported
    # cmd asks like `press cmd+delete`.
    def held_keys(self, held=()):
        return super().held_keys(set(held) | self.reported_held())

    def mouse_held(self, held=()):
        return super().mouse_held(set(held) | self.reported_held())

    async def target_at(self, x, y):
        """What a click at frame point (x, y) presses, from a client with the
        ax.hit capability (ax.query with `at`): its one element, or None (no
        such client, no answer within HIT_TIMEOUT_S, nothing nameable there:
        the click is then checked as before)."""
        s = self.s
        if "ax.hit" not in getattr(s, "capabilities", ()):
            return None
        key = "hit_" + uuid.uuid4().hex
        reply = await s.request(key, "ax.query", HIT_TIMEOUT_S, query_id=key, at=[int(x), int(y)])
        found = reply.get("elements") if isinstance(reply, dict) else None
        return next((e for e in found if isinstance(e, dict)), None) if isinstance(found, list) else None

    def front_prompt(self):
        table = self.s.elements.latest
        return [e for e in table.elements.values() if e.get("system") is True] if table is not None else []

    async def ask(self, cmd, verdict):
        s = self.s
        key = uuid.uuid4().hex
        await s.label("Waiting for you")
        # A floor on the target names what the line lands on: `press space
        # (button "Delete selected")`, `press #2 (button "OK" in dialog ...)`.
        target = (
            verdict.reason.removeprefix("target is ")
            if verdict.reason.startswith("target is ")
            else (verdict.reason if verdict.reason.startswith("the focused element") else "")
        )
        if cmd.verb != "el_press" and verdict.reason.startswith(f"{CLOSE_REASON}: ") and not self.closes(cmd):
            # A click or focus key on a Close, Quit or Exit button: name the
            # button (`click 1280 45 (button "Close")`), not just the line.
            target = verdict.reason.removeprefix(f"{CLOSE_REASON}: ")
        what = f"{cmd.raw} ({target})" if target else describe_command(cmd)
        approved = await s.request(
            key,
            "confirm.request",
            60,
            confirm_id=key,
            cmd_id=s.cmd_id,
            summary=what + (" (held: " + ", ".join(sorted(self.held)) + ")" if self.held else ""),
            countdown_s=60,
        )
        await s.label("Working")
        return approved is True

    async def finalize(self, cmd, v):
        v = self.ordered_verdict(cmd, v)
        s = self.s
        await s.emit(
            "computer.safety.finished",
            cmd_id=s.cmd_id,
            outcome="block" if v.action == "deny" else v.action,
            risk=v.risk,
            reason=v.reason,
        )
        result = await super().finalize(cmd, v)
        if result.action == "deny" and getattr(s, "telemetry", None):
            # Reasons can contain the user's text, a control title or a dialog.
            # Only fixed categories go into the run log.
            reason = result.reason.removesuffix(" (not confirmed)")
            if reason == "the focused element is unknown":
                check = "unknown_focus"
            elif reason.startswith("the focused element is "):
                check = "focused_control"
            elif reason.startswith("target is "):
                check = "target"
            elif reason.startswith("no usable risk score"):
                check = "risk_unavailable"
            elif reason.startswith("risk "):
                check = "risk_threshold"
            elif reason.startswith(CLOSE_REASON):
                check = "close"
            else:
                check = "safety_rule"
            s.telemetry.event("command_denied", check=check, not_confirmed=reason != result.reason)
        return result


class DryRunOnly(ValueError):
    """A scripted (fake:) planner asked to act outside dry-run."""

    MESSAGE = (
        "The Demo model is scripted and runs in dry-run only. "
        "Switch to Dry-run, or pick a real model for Drive."
    )

    def __init__(self, message: str = MESSAGE):
        super().__init__(message)


# How the apps name each keyed vendor (Settings > Agent).
VENDOR_NAMES = {
    "openrouter": "OpenRouter",
    "openai": "OpenAI",
    "anthropic": "Anthropic",
    "gemini": "Gemini",
    "deepseek": "DeepSeek",
    "vercel": "Vercel AI Gateway",
    "typesafe": "Typesafe",
}


class MissingKey(ValueError):
    """The chosen model needs an API key that is not set (code `missing_key`).

    The message leads with "No key for <provider>." so it survives the Mac
    overlay's 40 characters."""

    def __init__(self, vendor: str, env: str):
        self.vendor, self.env = vendor, env
        name = VENDOR_NAMES.get(vendor, vendor)
        super().__init__(f"No key for {name}. Add it in Settings > Agent, or set {env}.")


SCRIPTED_VENDORS = {"fake"}


def scripted(spec: str | None) -> bool:
    """True for providers that replay a fixed script instead of looking at the screen."""
    return (spec or "").partition(":")[0].strip().lower() in SCRIPTED_VENDORS


class WireSink(Executor):
    def __init__(self, session, scripted=False):
        super().__init__(DryRunBackend(), session.clock)
        self.s = session
        # Set when a scripted planner drives this sink: its lines never leave dry-run.
        self.scripted = scripted
        self.clipboard_said = False
        # The brain's stop check (SessionBrain sets it): asked again after the
        # last await before a line is posted.
        self.stopping = lambda: False
        self.releasing = lambda: False
        # Set for an instant command: its lines read no pixels, so a frame
        # hold (a field that may be a password) does not make them stale.
        self.frame_free = False

    chosen = (None, frozenset())

    def open_context(self):
        snapshot = self.s.open_items
        self.chosen = (snapshot.revision, {i["n"] for i in snapshot.projection()})
        return snapshot.prompt()

    async def execute(self, cmd, frame):
        s = self.s
        if self.scripted and not s.scripted_ok(s.mode):
            return ExecResult(cmd, error="dry_run_only")
        if s.mode == "guide" and cmd.verb not in GUIDE_VERBS:
            # The brain refuses these first; this holds even if a caller skips it.
            return ExecResult(cmd, error="guide_mode: Guide never acts")
        if cmd.verb in ("lookup", "howto", "find"):
            return ExecResult(cmd)  # answered here (SessionBrain); no client knows the line
        if cmd.verb == "say":
            await s.emit("say", text=cmd.args["text"])
        if cmd.verb == "task":
            await s.publish_tasks()
        if cmd.verb == "focus_open":
            revision, shown = self.chosen
            if revision is None or s.local or revision != s.open_items.revision or cmd.args["n"] not in shown:
                return ExecResult(cmd, error="stale_target")
        if s.local:
            s.sent_cmd_id = s.cmd_id  # runs here, in the brain: not withdrawn
            res = await super().execute(cmd, frame)
            if cmd.verb == "scroll" and res.error is None:
                s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
            return res
        s.validate_mode(s.mode)
        if stale(cmd, frame, s.ring.newest(), s.clock.now()):
            return ExecResult(cmd, error="stale_target")
        if cmd.verb == "inspect":
            await s.emit("ink.draw", shape="rect", params=cmd.args, color="#4285ff", ttl_ms=1200)
        item = dict(
            cmd_id=s.cmd_id,
            line=cmd.raw,
            seq=frame.seq,
            frame_seq=frame.seq,
            mode=s.mode,
        )
        if cmd.verb == "focus_open":
            item["revision"] = revision
        if cmd.args.get("typed_focus"):
            item["typed_focus"] = cmd.args["typed_focus"]
        if point := target(cmd, frame):
            item["target"] = point
        if cmd.verb == "copy":
            # The picture is cut from the frame the model looked at, so it is
            # exactly what it asked for and nothing the client did not send.
            image = crop_png(frame, cmd.args)
            if image is None:
                return ExecResult(cmd, error="bad_command: nothing to copy in that region")
            item["image"] = image
        if cmd.verb in ELEMENT_REF_VERBS:
            if cmd.args.get("table") is None:
                return ExecResult(cmd, error="no element table")
            # The client resolves #N in this table and re-reads the element.
            item["element"] = dict(table=cmd.args["table"], n=cmd.args["el"])
            if cmd.args.get("ax_only"):
                # The line took the gate's fast path: no click or keys at the
                # element's centre if AX focus fails (ax_focus_failed).
                item["ax_only"] = True
        decided = s.clock.now()
        await s.label("Working")
        if self.stopping():
            # A stop or interrupt landed while the label went out: post nothing.
            return ExecResult(cmd, error=STOPPED_BEFORE_SEND)
        if cmd.verb != "release" and not self.releasing() and not self.frame_free and s.frame_hold(frame) is not None:
            # A hold can arrive during the gate, confirmation or label. Even
            # after recovery this line still belongs to its pre-hold frame.
            return ExecResult(cmd, error=s.held_message())
        s.sent_cmd_id = s.cmd_id
        reply = await s.request(s.cmd_id, "computer.commands", 30, cmds=[item])
        if not reply or reply.get("ok") is not True:
            return ExecResult(cmd, error=(reply or {}).get("error") or "no acknowledgement")
        if cmd.verb in MUTATING:
            acked = s.clock.now()
            s.acted.append((acked, cmd.verb, cmd.raw))
            s.action_times.append(
                dict(
                    line=cmd.raw,
                    frame_t=frame.t,
                    decided_t=decided,
                    posted_t=client_to_session(reply.get("at"), s.ring.newest()),
                    acked_t=acked,
                )
            )
        if cmd.verb == "copy" and s.mode != "dry-run" and not self.clipboard_said:
            # The picture replaced whatever the user had copied: say so, once per task.
            self.clipboard_said = True
            await s.emit("say", text=CLIPBOARD_NOTICE)
        if cmd.verb == "scroll":  # "again" / "a little more" repeat it (instant.py)
            s.last_scroll = (s.clock.now(), cmd.args["dx"], cmd.args["dy"])
        at = reply.get("at")
        client_t = (
            float(at) if isinstance(at, (int, float)) and not isinstance(at, bool) and math.isfinite(at) else None
        )
        result = ExecResult(cmd, posted_t=s.clock.now(), posted_client_t=client_t)
        observed = reply.get("observed")
        if cmd.verb == "open" and s.mode == "drive" and isinstance(observed, dict):
            display = observed.get("opened_app")
            if isinstance(display, str) and display.isprintable() and len(display) <= 256:
                result.opened_app = display
        if cmd.verb in ("type", "el_type", "el_set") and isinstance(observed, dict):
            value = observed.get("field_value")
            if isinstance(value, str) and len(value) <= MAX_FIELD_VALUE:
                result.field_value = value
        return result


# The longest field read-back taken from a client (it sends at most 2000
# characters: the typed text and 200 more).
MAX_FIELD_VALUE = 2000


# Client refusals the planner can work around. Nothing was posted for any of
# them, so another turn is safe. A safety denial, a failed post or anything
# unknown still stops the task, and so does every refusal in Drive mode, where
# the real pointer and keyboard are in play.
RECOVERY_HINTS = {
    "no_target_app": 'no app is receiving input yet. Write open "App name" for the app you need, or click '
    "inside one of its windows first; system-wide shortcuts such as Spotlight do not work here.",
    "open_not_found": "no app or folder has that name on this computer. Use the exact app name, or do the job "
    "in an app that is already open.",
    "off_target_app": "this session is limited to one app, so another app or a folder cannot be opened. Do the "
    "task inside the shared app, or tell the user with say what you need them to share.",
    "element_disabled": "that element is disabled right now. Look at the screenshot for what must happen first.",
    "off_target_element": "that element is not in the app you are working in. Use the elements listed this turn.",
    "off_target_window": "the point was blocked or outside the shared window. Nothing was clicked. "
    "Check the new picture and use a listed control or a visible point inside the target. Confirm focus before "
    "typing. If covered, ask the user to uncover it.",
    "covered_target": "another window covers that element, so nothing was clicked. Bring its app or window to the "
    "front first (press its Dock or taskbar item, or open it by name), then use the next list.",
    "menu_not_found": "the app in front has no such entry now. Lookup what the step does, and write the path as shown.",
    "set_no_range": "it has no value that can be set. Press it, drag it, or use the keyboard shortcuts of the app.",
    "set_out_of_range": "it does not reach that value. Write a percentage, or a value within its range.",
    "set_failed": "it did not move. Drag it, click at the place, or use the keyboard shortcuts of the app.",
    "no_player": "no control here says play or pause. Use the app's own play control or key, and check on the next screen.",
    "media_failed": "the player did not follow. Look at it, and use its own control.",
    "menu_disabled": "it is greyed out. Select the object it works on first, then choose it again.",
    # The one refusal after a key went out: cmd+l, which only moves focus.
    "address_bar_missed": "the page still has the keyboard, not the address bar, so nothing after it was typed. "
    'Click the address bar, or go straight to an address with open "https://...".',
}
MAX_RECOVERIES = 2  # refusals in a row before the task stops
# A second press of the same element straight after the first ("Next" twice,
# a stepper's plus): a page still animating the first press merges or drops
# it (a live carousel ended one slide short after two presses 0.1 s apart).
# A person waits to see it move: the second press waits this long after the
# first was acknowledged.
SAME_ELEMENT_GAP_S = 0.4
TYPED_IN = ("AXTextField", "AXSearchField", "AXTextArea")  # what a click puts the keyboard into
PAGE_ROLES = ("AXWebArea", "AXGroup", "AXScrollArea", "AXWindow")
FOCUS_REPORT_LAG_S = 1.2  # a client.state this long after a focus move reflects it
BUNDLE_WAIT_S = 0.4  # how long a turn waits for the focus read that follows the last command


def _cmd_serial(cmd_id) -> int:
    """c_000000000012 -> 12; 0 for anything else (no command run yet)."""
    if isinstance(cmd_id, str) and cmd_id.startswith("c_") and cmd_id[2:].isdigit() and len(cmd_id) <= 24:
        return int(cmd_id[2:])
    return 0


def recoverable(error, mode):
    """The planner hint for a client refusal it may recover from, else None."""
    if not isinstance(error, str) or mode not in ("drive", "dry-run"):
        return None
    return RECOVERY_HINTS.get(error.split(":")[0].strip())


def client_to_session(at, frame):
    """A client-clock time on the session clock, offset by the newest frame
    (its client timestamp vs when it reached the brain; on loopback the
    upload time, a few ms, is the error). None without both."""
    client_ts = frame.meta.get("client_ts") if frame is not None else None
    if not isinstance(at, (int, float)) or not isinstance(client_ts, (int, float)):
        return None
    return at + (frame.t - client_ts)


class SessionBrain(Brain):
    recording: Recording | None = None
    _last_question: str | None = None
    _recoveries = 0
    _refusals: frozenset = frozenset()  # (error code, line) refusals reported to the planner this task
    stops_on_refused_line = False  # _dispatch below stops or recovers on each line

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self._menus_shown: set[str] = set()
        self._searched_menus = False
        self._howtos = 0
        self._ran: list[tuple[str, Command]] = []  # (app in front, line) of every acting line that ran
        self._ways_shown: dict[str, list[dict]] = {}  # per app: the remembered ways this task was told
        if isinstance(self.executor, WireSink):
            self.executor.stopping = self._stopping
            self.executor.releasing = lambda: self._releasing

    def _plan(self, cmd):
        plan = super()._plan(cmd)
        previous = getattr(self, "_last_insert", None)
        self._last_insert = cmd if cmd.verb == "el_type" else None
        if (
            previous and cmd.verb == "press" and not plan["held"]
            and list(cmd.args["keys"]) == ["return"]
            and "ax.typed_focus" in getattr(self.executor.s, "capabilities", ())
            and previous.args.get("element") in plan["targets"]
        ):
            plan["list_entry"] = (self.task, previous.args["text"])
        return plan

    def frontmost_app(self):
        """The client's last report (client.state); None in Private mode when
        another app is in front, or before the first report."""
        name = self.executor.s.state.get("frontmost_app")
        return name if isinstance(name, str) else None

    def notes_app(self):
        """The target app when the session has one (input goes only there),
        else the app the client reports in front."""
        return self.executor.s.target_app or self.frontmost_app()

    def keys_keep_app(self):
        """Keys follow the app in front, and a key may bring another app forward."""
        return False

    def clicks_keep_app(self):
        """Keys go to the target's process whatever a click hits in Private
        capture (Drive posts keys to the target's pid there). With Screen
        capture, or without a target, keys follow the app in front, and a
        click on a covered part of a window moves them."""
        s = self.executor.s
        return bool(s.target_app) and bool(s.private_capture)

    async def front_bundle(self):
        """The bundle id the client reports for the app input goes to
        (client.state `frontmost_bundle`: in Private mode the target's, only
        while it is in front). Trusted
        only from a report whose focus was read after the last command this
        session sent finished (`after_cmd` is that command): an older one may
        name Notes while a scroll since sent keys to Slack (a move or scroll
        does not mark focus as moved). The read that follows a command can
        still be on its way when the next turn starts: wait for it briefly.
        No report that fresh: None, and Return asks. A report that found
        nothing focused (role "", as in Calculator) still names the app."""
        loop = asyncio.get_running_loop()
        deadline = loop.time() + BUNDLE_WAIT_S
        while True:
            bundle, pending = self._bundle_now()
            if bundle is not None or not pending or loop.time() >= deadline:
                return bundle
            await asyncio.sleep(0.05)

    def _bundle_now(self):
        """(bundle or None, whether a newer focus read may still arrive)."""
        s = self.executor.s
        bundle = s.state.get("frontmost_bundle")
        focus = s.state.get("ax_focus")
        if not isinstance(focus, dict):
            return None, False  # this client sends no focus reads: nothing to wait for
        after = _cmd_serial(focus.get("after_cmd"))
        if after > s.serial or after < getattr(s, "focus_moved_serial", 0):
            return None, after < s.serial
        if after != s.serial:
            return None, True
        if not isinstance(bundle, str) or not bundle or len(bundle) > 255:
            return None, False
        return bundle, False

    def _note_focus_moved(self):
        # Kept on the session, not this brain: each task (and each Insert)
        # gets a new brain, and the client's report may predate any of them.
        super()._note_focus_moved()
        s = self.executor.s
        s.focus_moved_t = self._focus_moved_t
        s.focus_moved_serial = s.serial

    def _fresh_focus_report(self):
        """The client's last `ax_focus` report when it is fresh enough to
        trust (see client_focus), whatever it names; else None. A report with
        role "" says the client read focus and nothing had it."""
        s = self.executor.s
        if getattr(s, "state_t", 0.0) < getattr(s, "focus_moved_t", 0.0) + FOCUS_REPORT_LAG_S:
            return None
        f = s.state.get("ax_focus")
        if not isinstance(f, dict):
            return None
        after = _cmd_serial(f.get("after_cmd"))
        if after < getattr(s, "focus_moved_serial", 0) or after > s.serial:
            # Older than the last focus move, or naming a command this
            # session never sent (c_999999999999): not a report to trust.
            return None
        return f

    def client_focus(self):
        """The focused element of the target app (the frontmost app without
        one) from the client's last client.state `ax_focus`: {role, title,
        context?}, where context is the title and text of the dialog around
        it. Untrusted app text, read only by the safety gate.

        None when the report may predate the last line that moved focus.
        `after_cmd` names the last command the client had run when it started
        reading focus; a focus-moving line with a later id makes the report
        stale however recently it arrived (a slow read reports old focus).
        A report without `after_cmd` counts only before any line moved focus.
        Also, a report counts only once it arrived FOCUS_REPORT_LAG_S after
        that line ran."""
        f = self._fresh_focus_report()
        if f is None:
            return None
        role, title, context = (_clean_text(f.get(k)) for k in ("role", "title", "context"))
        if not role:
            return None
        el = {"role": role[:64]}
        # Linux reserves this focus role for a system-registered document
        # editor. Never infer the exception from an untrusted element table.
        session = self.executor.s
        if role == "document" and session.platform == "linux" and session.owner:
            el["_editor_focus"] = True
        if title:
            el["title"] = title
        if context:
            el["dialog"] = context
        return el

    async def _post_click_field(self, click_id, x, y):
        """A click may have run after the next line was assessed. Never infer
        keyboard focus from coordinates alone, even over an editable field."""
        s = self.executor.s
        loop = asyncio.get_running_loop()
        ask_at, give_up = loop.time() + 0.25, loop.time() + 0.8
        while not self.interrupted.is_set() and not self.killswitch.stopped:
            if s.sent_cmd_id != click_id or s.serial != _cmd_serial(click_id) + 1:
                return None
            report = s.state.get("ax_focus")
            # A browser moves its focus a moment after the click: a read of
            # the page itself in between is not the answer yet.
            if (
                isinstance(report, dict) and report.get("after_cmd") == click_id
                and report.get("role") and report["role"] not in PAGE_ROLES
            ):
                return dict(report, dialog=report.get("context", ""))
            if loop.time() >= give_up:
                return None
            if loop.time() >= ask_at:
                try:
                    async with asyncio.timeout(0.15):
                        hit = await self.gate.target_at(x, y) or {}
                except TimeoutError:
                    hit = {}
                if hit.get("focused") is True:
                    return hit
                ask_at = loop.time() + 0.15
            else:
                await asyncio.sleep(0.02)
        return None

    async def _finalize(self, cmd, assessed):
        click, self._previous_click = getattr(self, "_previous_click", None), None
        plain = (
            cmd.verb == "type" and cmd.args["text"].isprintable()
            or cmd.verb == "press" and list(cmd.args["keys"]) == ["space"]
        )
        if (
            click and plain and assessed.action == "confirm"
            and assessed.reason == "the focused element is unknown"
            and not self.gate.held_keys() and not self.gate.mouse_held()
        ):
            click_id, x, y, frame, finished = click
            if asyncio.get_running_loop().time() - finished > FOCUS_REPORT_LAG_S:
                return await super()._finalize(cmd, assessed)
            field = await self._post_click_field(click_id, x, y)
            if (
                field and field.get("role") in TYPED_IN
                and not field.get("secret") and not field.get("system") and field.get("enabled") is not False
                and not changed_surface(cmd, frame, self.executor.s.ring.newest())
            ):
                context = f"Task: {self.task}\nRecent: {'; '.join(self.confirmed[-4:])}"
                state = self.executor.s.state
                before = (state.get("ax_focus"), state.get("frontmost_bundle"))
                checked = await self.gate.assess(cmd, frame, context, targets=[field], allow_fast=False)
                if checked.action != "allow" or before == (state.get("ax_focus"), state.get("frontmost_bundle")):
                    assessed = checked
        return await super()._finalize(cmd, assessed)

    async def _dispatch(self, cmd, timing, frame, assessment=None, plan=None):
        if cmd.verb == "point" or self.refuses(cmd):
            # Not sent to the client: the pointer lane returns lines, and each
            # one comes back through this method (cmd id, gate, client ack).
            # Guide mode refuses acting lines before they get a command id.
            return await Brain._dispatch(self, cmd, timing, frame, assessment, plan)
        s = self.executor.s
        if (self.interrupted.is_set() or self.killswitch.stopped) and not self._releasing:
            self._not_run(cmd)
            if assessment:
                assessment.cancel()
            return
        if not self._releasing and s.mode == "drive" and changed_surface(cmd, frame, s.ring.newest()):
            # An unknown-focus confirmation is too late to repair the plan.
            # Discard the rest of this turn before posting any of its keys.
            self._not_run(cmd)
            if assessment is not None:
                assessment.cancel()
            timing.dispatched_t = self.clock.now()
            timing.extra["skipped"] = "surface_changed"
            self._finish_timing(timing)
            self._done_summary = None
            self._refused_turn = self._want_picture = True
            self.interrupt("command rejected")
            self.feedback.append(
                "The window layout changed. The last line was not sent. Look at the new picture for a panel "
                "or dialog and its controls. Check focus before typing. Do not repeat the step that opened it."
            )
            if self._recoveries >= MAX_RECOVERIES:
                self.killswitch.trigger("window layout kept changing")
            self._recoveries += 1
            return
        if self.refuses_draw(cmd, timing, assessment):
            return  # over a limit or not drawable on this client: no command id, the run goes on
        if self.skips_past_stroke_limit(cmd, timing, assessment):
            return  # past this turn's mouse-drawing limit: no command id, the run goes on next turn
        if self.refuses_long_type(cmd, timing, assessment):
            return  # too long for Windows Drive: no command id, the model splits it next turn
        if not s.local:
            self.executor.held.keys = list(s.state.get("held", []))
        pressed = (cmd.args.get("table"), cmd.args.get("el")) if cmd.verb == "el_press" else None
        last, self._last_press = getattr(self, "_last_press", None), None
        if pressed is not None and last is not None and last[0] == pressed:
            await asyncio.sleep(max(0.0, last[1] + SAME_ELEMENT_GAP_S - asyncio.get_running_loop().time()))
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        # Where the line will act, so the overlay can fly there while the gate
        # decides (feedback only: nothing is posted before the gate allows it,
        # and a denied or stopped line never reaches the client).
        preview = target(cmd, frame) if cmd.verb in MUTATING and cmd.verb != "copy" and s.mode != "guide" else None
        cmd_id = s.cmd_id
        if preview:
            await s.emit("computer.safety.started", cmd_id=cmd_id, target=preview, frame_seq=frame.seq)
        else:
            await s.emit("computer.safety.started", cmd_id=cmd_id)
        try:
            await super()._dispatch(cmd, timing, frame, assessment, plan)
        finally:
            if preview and s.sent_cmd_id != cmd_id:
                # It showed where it would act but never went out (blocked,
                # declined, stale target, repeat guard, stopped): the client
                # takes the overlay back instead of leaving it on that target.
                with suppress(Exception):
                    await s.emit("computer.safety.finished", cmd_id=cmd_id, withdrawn=True)
        timing.extra["cmd_id"] = s.cmd_id
        if pressed is not None and not timing.extra.get("error"):
            self._last_press = (pressed, asyncio.get_running_loop().time())
        await self.report(timing)
        if timing.extra.get("repeat_skipped") or timing.extra.get("skipped"):
            # The repeat guard skipped it, or a stop landed while it was gated
            # and it was never sent: the stop or interrupt already in force
            # decides what happens next.
            return
        error = timing.extra.get("error")
        if (
            cmd.verb == "click" and not error and resolve_platform(s.platform) == "macos" and s.mode == "drive"
            and s.sent_cmd_id == cmd_id and timing.extra.get("verdict") == "allow"
        ):
            self._previous_click = (cmd_id, cmd.args["x"], cmd.args["y"], frame, asyncio.get_running_loop().time())
        if error and (cmd.verb in draw.ALL_DRAW_VERBS or cmd.verb in READS_ITS_FRAME):
            # A drawing the client could not show (over a password field, too
            # many on screen, drawing paused), or an inspect the client failed:
            # the model gets the feedback line, nothing was acted on, the run
            # goes on. Interrupting here dropped the turn's `done` (public #938).
            return
        if error and cmd.verb == "quit" and error.startswith("quit_blocked"):
            # The app asked about unsaved work and was left open (Escape
            # once): the model tells the user next turn (Brain._dispatch).
            return
        if error or timing.extra.get("verdict") == "deny":
            self._done_summary = None
            # A previous click may have succeeded. Its screen cannot verify the refused step.
            self._refused_turn = True
            self.interrupt("command rejected")
            if timing.extra.get("only_user") and self._recoveries < MAX_RECOVERIES:
                # A prompt for a password or a fingerprint (gate.system_prompt):
                # the model was told to leave it to the user and wait for them.
                self._recoveries += 1
            elif error == "stale_target":
                if not await s.ring.wait_for(lambda f: f.seq > frame.seq, 5):
                    self.killswitch.trigger("no fresh frame")
            elif error and error.startswith("held:") and self._recoveries < MAX_RECOVERIES:
                # The app held the screen back between this turn's frame and
                # this line (a field it could not check for a password), so
                # the line was never sent. That is not the task failing: the
                # next turn waits for frames to flow (Brain._wait_frames, up
                # to frames_held_max_s) and plans on a frame from after the
                # hold. Twice in a row at most, like any refusal.
                self._recoveries += 1
                self.feedback.append(
                    f"{cmd.raw} did not run: the app could not show the screen for a moment (it was checking a field "
                    "for a password). Read this turn's screen and act again."
                )
            elif error == "no_frame_mapping" and self._recoveries < MAX_RECOVERIES:
                # The answer took so long that the client no longer knows the
                # frame it was planned on (it keeps the last 64), so the point
                # has no meaning there and nothing was posted. Not the task
                # failing: the next turn plans on the newest frame, and a point
                # it writes belongs to that one. This one is never resent.
                self._recoveries += 1
                self.feedback.append(
                    f"{cmd.raw} did not run: the screen it was planned on is too old by now. "
                    "Read this turn's screen and act on that."
                )
            elif (
                (hint := recoverable(error, s.mode))
                and self._recoveries < MAX_RECOVERIES
                and (refusal := (error.split(":")[0].strip(), cmd.raw)) not in self._refusals
            ):
                # The client refused the line and posted nothing: tell the
                # planner why and let it try another way on the next turn.
                # The same line refused the same way again stops the task:
                # the planner did not take the hint.
                self._recoveries += 1
                self._refusals = self._refusals | {refusal}
                if refusal[0] == "menu_not_found" and self.menus is not None:
                    hint = self.menus.instead(self.notes_app() or "", cmd.args["text"]) or hint
                if refusal[0].startswith("set_") and (there := _clean_text(error.partition(":")[2].strip())):
                    hint = f"{there[:160]}. {hint}"
                self.feedback.append(f"{cmd.raw} did not run ({refusal[0]}): {hint}")
            else:
                self.killswitch.trigger("command failed or denied")
        elif cmd.verb == "note":
            await s.publish_tasks()
        elif cmd.verb in MUTATING:
            self._recoveries = 0
            app = self.notes_app() or ""
            self._ran.append((app, cmd))
            if cmd.verb == "press" and self.menus is not None and self._searched_menus:
                if told := self.menus.no_shortcut(app, cmd.args.get("keys") or []):
                    self.feedback.append(told)
            if self.recording is not None and timing.extra.get("verdict") in ("allow", "confirm"):
                hit = None
                if cmd.verb in COORD_VERBS:
                    x, y = ("x1", "y1") if cmd.verb == "drag" else ("x", "y")
                    hit = self._hit(cmd.args[x], cmd.args[y])
                self.recording.acknowledge(cmd, hit)

    def refuses_long_type(self, cmd, timing, assessment) -> bool:
        """A Windows Drive `type` line over WINDOWS_DRIVE_TYPE_CHARS is refused
        before it gets a command id or reaches the gate. The rest of the turn
        is skipped (a Return after it must not submit half a text) and the
        model is told to split the line; refused too often in a row, the task
        stops, as for a client refusal."""
        s = self.executor.s
        why = type_too_long(cmd, s.mode, s.platform)
        if why is None:
            return False
        self._not_run(cmd)
        if assessment is not None:
            assessment.cancel()
        timing.dispatched_t = self.clock.now()
        timing.extra["verdict"] = "deny"
        timing.extra["type_too_long"] = True
        self.confirmed.append(f"type ({len(cmd.args['text'])} characters) (refused: too long for Windows Drive)")
        self.print(f"  REFUSED type of {len(cmd.args['text'])} characters: over {WINDOWS_DRIVE_TYPE_CHARS}")
        self._log("type_too_long", chars=len(cmd.args["text"]))
        self._finish_timing(timing)
        self._done_summary = None
        self._refused_turn = True
        self.interrupt("command rejected")
        if self._recoveries < MAX_RECOVERIES:
            self._recoveries += 1
            self.feedback.append(why)
        else:
            self.killswitch.trigger("command failed or denied")
        return True

    async def report(self, timing):
        c = timing.clocks()
        await self.executor.s.emit(
            "clock.report",
            cmd_id=timing.extra["cmd_id"],
            obs=c["observation"],
            net=c["transport"],
            inf=c["inference"],
            line=c["line"],
            disp=c["dispatch"],
            app=c["app_response"],
            fb=c["feedback"],
        )

    async def report_updates(self):
        """Re-send clocks that gained app response or feedback since."""
        for t in self.timings:
            if t.app_response_t is not None and t.extra.get("reported") != (
                t.app_response_t,
                t.feedback_t,
            ):
                await self.report(t)
                t.extra["reported"] = (t.app_response_t, t.feedback_t)

    menus = None  # Menus of this session, with a client that reads them

    async def _lookup(self, text):
        if self.menus is None:
            return await super()._lookup(text)
        self._searched_menus = True
        return await self.menus.lookup(self.notes_app() or "", text, self.task)

    look_up = None  # async (question, instructions) -> str: the provider's web search, when it has one
    hand = None  # the client's context.result for this task, when it was asked

    async def _howto(self, text):
        """The web, last: after the menus, with a question that holds nothing of the user's."""
        if self.look_up is None:
            return await super()._howto(text)
        if self.menus is not None and not self._searched_menus:
            return 'Look in the app first: lookup "words". howto is for when its menus do not have it.'
        if self._howtos >= howto.MAX_PER_TASK:
            return "howto was used enough for this task: go on with what is known, or say that this app has no such tool."
        app = self.notes_app() or ""
        menus = self.menus.vocabulary(app) if self.menus is not None else ""
        version = self.menus.version(app) if self.menus is not None else ""
        typed = " ".join(str(c.args["text"]) for _, c in self._ran if c.verb in ("type", "el_type"))
        platform = resolve_platform(self.cfg.platform)
        system = {"macos": "Mac", "windows": "Windows"}.get(platform, platform)
        asked = howto.question(app, version, system, text, f"{context.own_words(self.hand)} {typed}", menus) if app else None
        if asked is None:
            return "howto needs a general question in plain words, without names, quotes or anything of the user's."
        if asked == self._last_question:
            return "That question was already answered. Check the hint on screen or try another route."
        self._howtos += 1
        await self.executor.s.emit("say", text="Looking up how to do this", ack=True)
        self._log("howto", question=asked)
        job = asyncio.ensure_future(self.look_up(asked, howto.INSTRUCTIONS))
        until = self.clock.now() + howto.TIMEOUT_S
        try:
            while not job.done() and self.clock.now() < until and not self._stopping():
                await asyncio.wait({job}, timeout=0.1)
            answer = job.result() if job.done() else ""
        except Exception as exc:  # a search that fails is no reason to fail the task
            self._log("howto_failed", error=type(exc).__name__)
            answer = ""
        finally:
            job.cancel()
        if not answer:
            return "The web search gave no answer. Go on without it, or say what was tried."
        self._last_question = asked
        return howto.answer_hint(asked, answer)

    video_file = None  # async () -> the path of the video file the request is about, or None
    read_video = None  # async (**fields) -> the client's video.result
    found_in_file = None  # what the last `find` looked for in the file

    async def _find(self, cmd):
        """A moment in a video by what can be seen in it (seek.py)."""
        if self.video_file is None:
            return await super()._find(cmd)
        await self.executor.s.emit("say", text="Looking through the video", ack=True)
        path = await self.video_file()
        job = asyncio.ensure_future(seek.find(self, cmd, path, self.read_video))
        until, t0 = self.clock.now() + moments.TIMEOUT_S, self.clock.now()
        try:
            while not job.done() and self.clock.now() < until and not self._stopping():
                await asyncio.wait({job}, timeout=0.1)
            answer = job.result() if job.done() else "Looking through the video took too long. Look for the place yourself, or say so."
        except Exception as exc:  # the model or the file: no reason to fail the task
            self._log("find_failed", error=type(exc).__name__)
            answer = f"Looking through the video failed ({type(exc).__name__}). Look for the place yourself, or say so."
        finally:
            job.cancel()
        self._log("find", ms=round((self.clock.now() - t0) * 1000), in_file=path is not None)
        return answer

    async def _fitting_commands(self):
        """Once for each app the task gets to: its menu commands that share words with the request."""
        app = self.notes_app()
        if self.ways is not None and app and app not in self._ways_shown:
            self._ways_shown[app] = known = self.ways.find(app, self.task) if self._remembers_in_front() else []
            if known:
                hint = ways.hint(app, known)
                self.hints.append(hint)
                self.private_hints.append(hint)  # in the prompt, never in the run log
        if self.menus is None or not app or app in self._menus_shown:
            return
        hint = await self.menus.fitting(app, self.task)
        if hint is not None:
            self._menus_shown.add(app)
            if hint:
                self.hints.append(hint)

    async def _turn(self, turn):
        await self._fitting_commands()
        result = await super()._turn(turn)
        await self.report_updates()
        return result

    ways = None  # Ways (ways.py), only while the user has Memory on

    def _remembers_in_front(self) -> bool:
        """Not in a web browser: its controls are the page's."""
        return self.executor.s.state.get("front_is_browser") is not True

    def learn(self, result) -> None:
        """After a task: keep the way that worked, drop one that did not."""
        if self.ways is None:
            return
        summary = result.summary or " ".join(self.said[-1:])
        failed = bool(GAVE_UP.search(summary)) or summary.casefold().startswith("unconfirmed")
        if result.status == "done" and not failed:
            apps = {app for app, cmd in self._ran if cmd.verb != "open"}
            if len(apps) != 1 or not (app := apps.pop()) or not self._remembers_in_front():
                return
            ran = [cmd for _, cmd in self._ran if cmd.verb != "open" and not any(cmd is c for c in self.no_effect)]
            if self.menus is not None and any(cmd.verb == "menu" and self.menus.is_data(app, cmd.args["path"]) for cmd in ran):
                return
            typed = " ".join(str(cmd.args["text"]) for cmd in ran if cmd.verb in ("type", "el_type"))
            version = self.menus.version(app) if self.menus is not None else ""
            self.ways.keep(app, version, self.task, ways.steps(ran, typed), typed)
        elif failed or result.status in ("unverified", "stuck", "max_turns"):
            for app, known in self._ways_shown.items():
                if known:
                    self.ways.drop(app, known)

    at_hand = None  # async (request) -> a hint with what is selected and at hand (Session.at_hand)

    async def run(self, task):
        if self.at_hand is not None and (hint := await self.at_hand(task)):
            self.hints.append(hint)
            self.private_hints.append(hint)  # in the prompt, never in the run log
        result = await super().run(task)
        await self.report_updates()
        return result

    async def raw(self, lines):
        frame = self.ring.newest()
        if not frame or not lines:
            raise ValueError("need a frame and at least one command")
        table = self.elements.for_frame(frame.width, frame.height) if self.elements else None
        commands = [parse_line(line, width=frame.width, height=frame.height, elements=table) for line in lines]
        if any(not isinstance(c, Command) or "\n" in line or "\r" in line for c, line in zip(commands, lines)):
            raise ValueError("invalid command batch")
        self.task = "Direct commands"
        with self.acting():
            try:
                for i, cmd in enumerate(commands, 1):
                    t = self.clock.now()
                    await self._dispatch(cmd, ActionTiming(1, i, cmd.raw, frame.t, t, t, t, t), frame)
                    last = self.timings[-1].extra
                    if self.interrupted.is_set() or last["verdict"] == "deny" and not last.get("soft"):
                        break
            finally:
                # MCP act, Live act and Insert end here, and the caller then goes
                # back to Listening: never leave the mouse button down.
                await self._let_go_bounded("direct commands ended")
        return self.confirmed

    async def _release_after_stalled_move(self):
        """The move back stalled: send `release mouse` without waiting for
        its acknowledgement. The client runs lines in order, so the button
        goes up after the move, where it went down."""
        s = self.executor.s
        frame = self.ring.newest()
        if s.local or frame is None:
            return
        s.serial += 1
        s.cmd_id = f"c_{s.serial:012d}"
        item = dict(cmd_id=s.cmd_id, line="release mouse", seq=frame.seq, frame_seq=frame.seq, mode=s.mode)
        await s.emit("computer.commands", cmds=[item])
