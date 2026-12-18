"""Instant commands: a small English grammar matched before any model call.

    open <app or folder>       -> open "<name>"
    go to | visit | navigate to <web address>
                               -> open "https://<address>"
    scroll up|down [N]         -> scroll X Y 0 DY   (N notches of 3 lines, default 3)
    scroll down a [full] page | page down | scroll up 2 pages | half a page
                               -> scroll X Y 0 DY   (a page is 85% of the frame height)
    scroll left|right [N]      -> scroll X Y DX 0   (N notches, default 3)
    swipe|slide left|right     -> scroll X Y DX 0   (half the frame width; swiping
                                  left brings in what is on the right, as on a phone)
    keep scrolling [up|down] | scroll down continuously | scroll down until the end
                               -> a page at a time until the page stops moving or
                                  the user says something else (stop, or a new
                                  instruction), within the task's time limit
    turn the volume down | lower the volume | volume up | louder | quieter
                               -> press volumedown|volumeup (twice; once for
                                  "a little", four times for "a lot")
    next tab | previous tab    -> press control+tab | press control+shift+tab
    zoom in | zoom out         -> press cmd+= | press cmd+-   (ctrl on Windows and Linux)
    find | open the find bar | go back | go forward | reload | new tab | undo
    (and Spanish: buscar en esta página, atrás, adelante, recargar, nueva pestaña, deshacer)
                               -> press cmd+f | cmd+[ | cmd+] | cmd+r | cmd+t | cmd+z
                                  (ctrl+f, alt+left, alt+right, ctrl+r, ctrl+t, ctrl+z off macOS)
                                  all but undo only in a known browser (is_browser)
    close tab | close this tab -> press cmd+w (ctrl+w), only in a known browser; the
                                  safety gate asks first in Auto, as for any close
    copy | paste | cut | select all | redo
                               -> press cmd+c | cmd+v | cmd+x | cmd+a | cmd+shift+z (ctrl off macOS)
    pause | play | resume      -> press playpause (the media key; macOS and Windows)
    search for <words> | google <words> | look up <words>
                               -> press cmd+l, type "<words>", press del, press return
                                  only in a known browser; "search for X on YouTube" or
                                  "in Notes" goes to the model
    click | press | tap | open | select <name> [button|link|tab|...]
                               -> press #N "<name>"   (element_line: only when exactly one
                                  enabled control in the element table has that name)
    press <key chord>          -> press <chord>
    click | double click | right click   -> at the pointer
    type <text>                -> type "<text>"
    again | a little more      -> within 15 s of a scroll: the same scroll
                                  (a little more: half of it)
    another page | one more page -> the same scroll again within 15 s, else one page down

A match becomes ordinary command lines. The session runs them through the
safety gate and its mode (dry-run, drive) exactly like lines a
model wrote. Anything else, including a phrase that only looks like one of
these ("open the settings and turn on dark mode", "type a reply to Anna"),
returns None and goes to the model as before. No model, network or key is
needed for a match.
"""

from __future__ import annotations

import math
import re
import unicodedata
from dataclasses import dataclass

from .act.keys import parse_combo
from .audio.spoken import addresses
from .platforms import resolve_platform
from .commands import MAX_TYPE_CHARS, quote
from .commands import MAX_OPEN_CHARS as MAX_LINK_CHARS
from .open_links import instant_link, link_error

REPEAT_WINDOW_S = 15.0
NOTCH_PX = 120  # one scroll notch: 3 lines of 40 px in screenshot space
DEFAULT_NOTCHES = 3
MAX_NOTCHES = 30
MAX_OPEN_CHARS = 60
PAGE_FRACTION = 0.85  # a page: this much of the frame height, so a little context stays
MAX_PAGES = 10
SWIPE_FRACTION = 0.5  # a swipe: half the frame width
VOLUME_PRESSES = 2  # one press is 1/16 of the range: two are a step the ear notices

# Words that make a phrase a task for the model rather than an instant command.
_TASKY = re.compile(
    r"\b(and|then|in|into|on|onto|to|with|for|from|at|about|after|before|until|so|that|which|if)\b|[,;:!?]", re.I
)
_ARTICLE = re.compile(r"^(a|an|the|my|some|this|that|new)\b", re.I)
_OPEN_NAME = re.compile(r"^[\w .'&+~/-]+$")
_POLITE = re.compile(
    r"^(?:please\s+|hey\s+flick[,\s]+|flick[,\s]+|can you\s+|could you\s+|let['’]?s\s+|let us\s+|go ahead and\s+)+", re.I
)
# Spoken filler around a request: "bro open Safari", "can you like search
# for shoes", "close Safari man", "open fucking Notes". Said fast, with
# filler and swearing, the request is still the same one (plain()).
_FILLER_WORDS = r"bro|bruh|brother|dude|man|yo|yaar|bhai|buddy|mate|boss|like|just|um+|uh+|er+|hmm*|so|ok|okay|alright"
_LEAD_FILL = re.compile(
    rf"^(?:(?:{_FILLER_WORDS}|hey|hi|now|please|kindly|listen|actually|basically|you\s+know"
    r"|(?:can|could|would|will)\s+you|(?:i\s+)?(?:want|need)\s+you\s+to|go\s+ahead\s+and|let['’]?s|let\s+us"
    r"|hey\s+flick|flick)[,.!]?\s+)+",
    re.I,
)
# Tags at the end, matched word by word from the end (never a regex over
# the whole request: pasted text can carry long runs of spaces).
_TRAIL_FILL = {
    tuple(p.split())
    for p in (
        "bro bruh brother dude man yo yaar bhai buddy mate boss like just um uh er hmm so ok okay alright please now "
        "quickly quick already yeah na dammit thanks"
    ).split()
} | {("right", "now"), ("for", "me"), ("real", "quick"), ("you", "know"), ("or", "something"), ("damn", "it"), ("thank", "you")}
_SWEARING = re.compile(r"\b(?:the\s+fuck|fucking|fuckin'?|freaking|frickin'?|effing|goddamn|goddamned|damn|bloody)\b\s*", re.I)
# Requests whose words are the text itself: nothing in them is filler.
_VERBATIM = re.compile(r"^(?:type|write|enter|dictate|say)\b", re.I)


_ONE_OF_KIND = re.compile(r"^an?\s+(?=.+\s(?:browser|app|application)$)", re.I)
# A name spelled out at the end of a request: "R double O", "R, O, O".
_LETTER = r"(?:(?:double|triple)[\s-]+)?[a-z]"
_SPELLED = re.compile(
    rf"^(?P<said>.*?)(?:^|[\s,.:;-]+)(?:(?:that['’]?s|spelled|spelt)[\s,:]+)?(?P<letters>{_LETTER}(?:[\s,.-]+{_LETTER})+)$",
    re.I,
)


def spelled_name(name: str) -> str | None:
    """The app name spelled out after (or instead of) the one heard: "a roue
    browser, R double O" is "roo". None when nothing is spelled."""
    m = _SPELLED.match(name.strip()) if len(name) <= MAX_OPEN_CHARS else None
    if not m or _TASKY.search(m["said"]) or len(m["said"].split()) > 4:
        return None
    letters = ""
    times = 1
    for part in re.findall(r"[a-z]+", m["letters"].lower()):
        if len(part) > 1:
            times = {"double": 2, "triple": 3}[part]
        else:
            letters += part * times
            times = 1
    return letters if len(letters) >= 3 else None


# What Flick says at once while it starts a request ("Opening Safari"), by
# the request's first verb. Verbs whose outcome needs a confirmation (send,
# delete, buy) get no early word: they may not happen.
_GERUNDS = {
    "open": "Opening", "launch": "Opening", "visit": "Opening", "close": "Closing", "quit": "Quitting",
    "search": "Searching", "find": "Finding", "look": "Looking", "play": "Playing", "type": "Typing",
    "write": "Writing", "go": "Going", "navigate": "Going", "start": "Starting", "show": "Showing",
    "turn": "Turning", "set": "Setting", "create": "Creating", "make": "Making", "check": "Checking",
    "scroll": "Scrolling", "switch": "Switching", "mute": "Muting", "unmute": "Unmuting", "pause": "Pausing",
}
_ACK_MAX = 48
# A question about what is on the screen: the model has to look, which takes
# a few seconds. Say so at once.
_SCREEN_QUESTION = re.compile(
    r"^(?:what(?:'s| is| am i| are we)|what do you see|describe|read|summari[sz]e|explain|tell me (?:about|what(?:'s| is)))\b"
    r".*\b(?:(?:my|the|this) (?:screen|page|window|tab)|on screen|(?:looking|look) at|this|here)\b",
    re.I,
)


def acknowledgement(text: str) -> str | None:
    """A short line to say at once for a request ("Searching for 23
    wallets"), or None when its first word is no known verb (a greeting, a
    question): the model answers those itself."""
    s = plain(text).rstrip(" .!?")
    words = s.split()
    if words and len(words) <= 12 and _SCREEN_QUESTION.match(s.replace("’", "'")):
        return "Looking at your screen"
    if not words or words[0].lower() not in _GERUNDS:
        return None
    rest = re.split(r"\s+(?:and|then)\s+|,", " ".join(words[1:]), maxsplit=1, flags=re.I)[0].strip()
    line = f"{_GERUNDS[words[0].lower()]} {rest}".strip()
    if len(line) > _ACK_MAX:
        line = line[:_ACK_MAX].rsplit(" ", 1)[0]
    return line


def verbatim(text: str) -> bool:
    """A request whose words are text to type or say ("type I'm in notes"): never corrected."""
    s = text or ""
    previous = None
    while s != previous:
        previous = s
        s = _LEAD_FILL.sub("", s).strip()
    return bool(_VERBATIM.match(s))


def plain(text: str) -> str:
    """`text` without spoken filler: lead-ins ("bro", "can you like"), tags
    at the end ("dude", "for me", "please") and swearing. A request to type
    or say something keeps its words."""
    s = (text or "").strip()
    previous = None
    while s != previous:
        previous = s
        s = _LEAD_FILL.sub("", s).strip()
    if _VERBATIM.match(s):
        return s
    s = _SWEARING.sub("", s).strip()
    while True:
        body = s.rstrip(".!?")
        for n in (2, 1):
            parts = body.rsplit(None, n)
            if len(parts) == n + 1 and tuple(w.strip(",").lower() for w in parts[1:]) in _TRAIL_FILL:
                break
        else:
            return s
        rest = parts[0].rstrip()
        s = rest[:-1].rstrip() if rest.endswith(",") else rest


# A greeting or a thank-you alone is answered at once: there is nothing to
# look at or plan. Anything after it ("hi, open Safari", "hey what's this")
# is a request and goes on as one.
_NAME = r"(?:\s+(?:there|flick|buddy|mate|man|bro|dude))?"
_SMALL_TALK = (
    (re.compile(rf"^(?:hi+|hello+|hey+|hiya|howdy|yo|sup|hola|namaste|good\s+(?:morning|afternoon|evening)){_NAME}$", re.I),
     "Hi! How can I help?"),
    (re.compile(rf"^(?:how\s+are\s+you|how'?s\s+it\s+going|what'?s\s+up|how\s+are\s+you\s+doing)(?:\s+today)?{_NAME}$", re.I),
     "Doing well. What can I do for you?"),
    (re.compile(rf"^(?:who\s+are\s+you|what\s+are\s+you|what'?s\s+your\s+name|what\s+is\s+your\s+name){_NAME}$", re.I),
     "I'm Flick. I use this computer for you: tell me what to do."),
    (re.compile(rf"^(?:what\s+can\s+you\s+do|what\s+do\s+you\s+do|how\s+can\s+you\s+help(?:\s+me)?){_NAME}$", re.I),
     "I can open apps and sites, click, type, scroll, search and answer questions about your screen."),
    (re.compile(rf"^(?:bye|goodbye|good\s+night|see\s+you(?:\s+later)?|that'?s\s+all|never\s*mind|nothing){_NAME}$", re.I),
     "Okay."),
    (re.compile(rf"^(?:thanks|thank\s+you|thanks\s+a\s+lot|thank\s+you\s+so\s+much|thank\s+you\s+very\s+much|cheers){_NAME}$", re.I),
     "You're welcome."),
)  # fmt: skip


def small_talk(text: str) -> str | None:
    """The reply to a greeting or a thank-you said alone, else None."""
    s = " ".join((text or "").replace("’", "'").replace(",", " ").split()).rstrip(" .!?")
    if not s or len(s) > 40:
        return None
    for pattern, reply in _SMALL_TALK:
        if pattern.match(s):
            return reply
    return None


# For trailing words (also app, folder and key below), match only the last
# separator and strip the rest. On a miss, \s+ retries at every space in a run.
_PLEASE_SUFFIX = re.compile(r"\splease[.!]*$", re.I)
_SCROLL = re.compile(
    r"^scroll\s+(up|down)(?:\s+(?:by\s+)?(\d{1,3})(?:\s+(?:times|notches|steps|lines))?|\s+(a\s+(?:little\s+)?bit|a\s+little|a\s+lot|more))?$",
    re.I,
)
_SIDE_SCROLL = re.compile(
    r"^(scroll|swipe|slide)\s+(?:to\s+the\s+)?(left|right)"
    r"(?:\s+(?:by\s+)?(\d{1,3})(?:\s+(?:times|notches|steps))?|\s+(a\s+(?:little\s+)?bit|a\s+little|a\s+lot|more))?$",
    re.I,
)
# Scrolling that goes on until the page ends or the user says something else.
_SCROLL_ON = re.compile(
    r"^(?:(?:scroll\s+(up|down)\s+and\s+)?keep\s+(?:on\s+)?scrolling(?:\s+(up|down))?"
    r"|scroll\s+(up|down)\s+(?:continuously|non-?stop|forever"
    r"|(?:all\s+the\s+way\s+)?(?:un)?till?\s+(?:the\s+)?(?:end|bottom|top)(?:\s+of\s+(?:the|this)\s+page)?))$",
    re.I,
)
_VOLUME = re.compile(
    r"^(?:(?:turn|put)\s+(?:the\s+)?(?:volume|sound)\s+(?P<a>down|up)"
    r"|(?:turn|put)\s+(?P<b>down|up)\s+(?:the\s+)?(?:volume|sound)"
    r"|(?P<c>lower|raise|reduce|decrease|increase)\s+(?:the\s+)?(?:volume|sound)"
    r"|(?:volume|sound)\s+(?P<d>down|up)"
    r"|(?:make\s+it\s+)?(?P<e>quieter|louder))"
    r"(?:\s+(?P<amount>a\s+(?:little\s+)?bit|a\s+little|a\s+lot))?$",
    re.I,
)
_NUM = {"a": 1, "one": 1, "1": 1, "two": 2, "three": 3, "four": 4, "five": 5}
_PAGE_SCROLL = re.compile(
    r"^(?:scroll|go|move)\s+(up|down)\s+(?:by\s+)?"
    r"(?:(half)\s+(?:a\s+|of\s+a\s+)?|(a|one|two|three|four|five|\d{1,2})\s+(?:full\s+|whole\s+|entire\s+)?)"
    r"(?:page|screen)s?$",
    re.I,
)
_PAGE_KEY = re.compile(r"^page\s+(up|down)$", re.I)
_ANOTHER_PAGE = re.compile(r"^(?:another|one\s+more|next)\s+(?:full\s+)?(?:page|screen)$|^another(?:\s+one)?$", re.I)
_TAB = re.compile(r"^(?:(?:go|switch)\s+to\s+)?(?:the\s+)?(next|previous|prev)\s+tab$", re.I)
_ZOOM = re.compile(r"^zoom\s+(in|out)$", re.I)
_CLICK = re.compile(r"^(?:(double|right)[\s-]+)?click(?:\s+(?:here|there|it|that))?$", re.I)
# Common app shortcuts, English and Spanish, by exact phrasing only: anything
# longer ("find Jev on this page", "go back to the inbox") goes to the model.
# Each is one key chord, so nothing is typed and no text field is involved.
_SHORTCUT_PHRASES = {
    "find": (
        r"find|find\s+(?:on|in)\s+(?:this\s+|the\s+)?page|(?:open|show)\s+(?:the\s+)?find(?:\s+bar)?"
        r"|search\s+(?:on\s+)?(?:this|the)\s+page"
        r"|abr[ea]\s+(?:la\s+)?barra\s+de\s+b[uú]squeda|buscar\s+en\s+(?:la|esta)\s+p[aá]gina"
    ),
    "back": r"(?:go\s+)?back|go\s+back\s+a\s+page|(?:ir\s+)?atr[aá]s|vuelve\s+atr[aá]s|volver(?:\s+atr[aá]s)?|regresar",
    "forward": r"go\s+forward|(?:ir\s+)?adelante|avanzar",  # a bare "forward" could mean an email
    "reload": (
        r"(?:reload|refresh)(?:\s+(?:the|this)\s+page)?"
        r"|(?:recarga|recargar|actualiza|actualizar)(?:\s+(?:la|esta)\s+p[aá]gina)?"
    ),
    "new_tab": r"(?:open\s+)?(?:a\s+)?new\s+tab|(?:abr[ea]\s+)?(?:una\s+)?nueva\s+pesta[nñ]a",
    "undo": r"undo(?:\s+(?:that|it|this))?|deshac(?:er|e)(?:\s+eso)?",
    "close_tab": r"close\s+(?:(?:this|the|the\s+current|current)\s+)?tab|cierra\s+(?:la|esta)\s+pesta[nñ]a",
    "redo": r"redo(?:\s+(?:that|it|this))?|rehacer",
    "copy": r"copy(?:\s+(?:that|it|this))?",
    "paste": r"paste(?:\s+(?:that|it|this|here))?",
    "cut": r"cut(?:\s+(?:that|it|this))?",
    "select_all": r"select\s+(?:all|everything)",
}
_SHORTCUT = re.compile("^(?:" + "|".join(f"(?P<{name}>{rx})" for name, rx in _SHORTCUT_PHRASES.items()) + ")$", re.I)
# These keys mean something else outside a browser: cmd+r is Run in Xcode and
# Reply in Mail, cmd+[ outdents in code editors, cmd+t opens the Fonts panel
# in Mail, cmd+f finds in the source, not on a page. They run locally only
# when the app input goes to is a known browser; anywhere else (or when the
# brain does not know the app) the phrase goes to the model. Undo is global.
BROWSER_ONLY = frozenset({"find", "back", "forward", "reload", "new_tab", "close_tab"})
# Play or pause whatever is playing, by the keyboard's own media key: only
# the bare words. "play the second video" or "play some jazz" is a task.
_MEDIA = re.compile(
    r"^(?:pause|unpause|resume|play|play\s*/?\s*pause|(?:pause|resume)\s+(?:it|that|this)"
    r"|(?:pause|resume|unpause)\s+(?:the\s+)?(?:video|music|song|playback|audio|podcast))$",
    re.I,
)
# A web search from the address bar of the browser in front. The words after
# it are the query, unless they name a place to search in ("on YouTube", "in
# my mail") or chain another step: those go to the model.
_SEARCH = re.compile(r"^(?:search\s+(?:the\s+web\s+|online\s+|google\s+)?for|google|look\s+up)\s+(.+)$", re.I | re.S)
_SEARCH_ELSEWHERE = re.compile(
    r"\b(?:on|in|inside|within|at|from|using|via|with)\s+(?:(?:my|the|this|that)\s+)?\S+(?:\s+\S+)?$"
    r"|\b(?:and|then)\b|[,;:\n]",
    re.I,
)
MAX_SEARCH_CHARS = 120
# Browser app names as the clients report them (macOS localizedName, the
# Windows and Linux target's name), lowercased, without ".exe".
_BROWSER_NAMES = frozenset(
    {
        "chrome",
        "msedge",
        "edge",
        "arc",
        "orion",
        "zen",
        "zen browser",
        "duckduckgo",
        "librewolf",
        "waterfox",
        "floorp",
        "vivaldi",
        "sigmaos",
        "dia",
        "comet",
        "roo",
        "roonav",
        "thorium",
        "yandex",
        "whale",
        "naver whale",
        "epiphany",
        "gnome web",
        "konqueror",
    }
)
# Families with channels and editions: "Google Chrome Canary", "Firefox
# Developer Edition", "Safari Technology Preview", "Microsoft Edge Beta".
_BROWSER_FAMILY = re.compile(
    r"^(?:google\s+chrome|chromium|microsoft\s+edge|mozilla\s+firefox|firefox|safari|brave(?:\s+browser)?|opera)"
    r"(?:\s.*)?$"
)


def is_browser(app: str | None) -> bool:
    """True when `app` (a reported or target app name) is a known web browser."""
    if not isinstance(app, str):
        return False
    name = re.sub(r"\.exe$", "", app.strip().lower()).strip()
    return name in _BROWSER_NAMES or bool(_BROWSER_FAMILY.match(name))


def _shortcut_keys(name: str, platform: str | None) -> tuple[str, ...]:
    mac = resolve_platform(platform) == "macos"
    if name == "back":
        return ("cmd", "[") if mac else ("alt", "left")
    if name == "forward":
        return ("cmd", "]") if mac else ("alt", "right")
    mod = "cmd" if mac else "control"
    if name == "redo":
        return (mod, "shift", "z") if mac else (mod, "y")
    key = {"find": "f", "reload": "r", "new_tab": "t", "undo": "z", "close_tab": "w", "copy": "c", "paste": "v",
           "cut": "x", "select_all": "a"}[name]  # fmt: skip
    return (mod, key)


_REPEAT = re.compile(
    r"^(?:(again|once\s+more|one\s+more\s+time|keep\s+going|scroll\s+more|more)"
    r"|((?:a\s+)?(?:little|tiny|bit|wee)(?:\s+bit)?\s+more))$",
    re.I,
)


class InstantError(ValueError):
    """A matched command that cannot run here; the message is for the user."""


@dataclass(frozen=True)
class Intent:
    kind: str  # open | scroll | scroll_on | press | click | type | repeat | search | element | say
    text: str = ""  # open: the name; type: the text; search: the query; element: the whole command line; say: the reply
    keys: tuple[str, ...] = ()
    dx: int = 0
    dy: int = 0
    button: str = "left"
    count: int = 1
    scale: float = 1.0  # repeat: 1 = again, 0.5 = a little more
    pages: float = 0.0  # scroll: signed pages (down > 0); plan() turns it into pixels of the frame
    hpages: float = 0.0  # scroll: signed frame widths (right > 0)


def _quoted(s: str) -> str | None:
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'“":
        return s[1:-1]
    if len(s) >= 2 and s[0] == "“" and s[-1] == "”":
        return s[1:-1]
    return None


def match(
    text: str,
    *,
    last_scroll: tuple[float, int, int] | None = None,
    now: float | None = None,
    platform: str | None = None,
    app: str | None = None,
) -> Intent | None:
    """The instant command `text` asks for, or None (send it to the model).

    `last_scroll` is (time, dx, dy) of the last scroll that ran in this
    session; "again" and "a little more" match only within 15 s of it.
    `platform` (session.create; None: the brain's own OS): zoom uses ctrl off macOS.
    `app` is the app input goes to (the target app, else the frontmost app
    the client reports; None: unknown). Find, back, forward, reload and new
    tab match only when it is a known browser (BROWSER_ONLY).
    """
    if not isinstance(text, str) or "\n" in text.strip() or len(text) > MAX_TYPE_CHARS + 16:
        return None
    if reply := small_talk(text):
        return Intent("say", text=reply)
    # Do this before stripping sentence punctuation: a final dot or ! may
    # belong to the address. Keep multi-part requests on the planner path.
    request = _POLITE.sub("", plain(text))
    if please := _PLEASE_SUFFIX.search(request):
        request = request[: please.start()].rstrip().removesuffix(",")
    # "go to", "visit" and the like open only a web address: "go to Settings"
    # or "go to the inbox" is a task for the model.
    if match_open := re.fullmatch(r"(open|go\s+to|visit|navigate\s+to|head\s+(?:over\s+)?to)\s+(.+)", request, re.I):
        web_only = not match_open[1].lower().startswith("open")
        # "wikipedia dot org", typed the way it is said, is the address.
        rest = addresses(match_open[2]) if _quoted(match_open[2]) is None else match_open[2]
        quoted = _quoted(rest)
        if quoted is not None or not any(c.isspace() for c in rest):
            link = instant_link(quoted or rest)
            # A dictated sentence ends in a full stop: "Open Amazon.com."
            # Retry an unquoted bare name without one trailing period, and
            # keep the result only when it is an https link to a host with a
            # real TLD. Quoted addresses and anything with a path, query or
            # fragment keep the period, which may belong to the address.
            # App names win: "Notes." and "Safari.app." are no host, so they
            # stay app names below. The retry runs before accepting a
            # scheme-like reading ("example.org:8443." reads as a scheme).
            if (
                quoted is None
                and rest.endswith(".")
                and not any(c in rest for c in "/#?")
                and (link is None or not link.startswith("https://"))
            ):
                retry = instant_link(rest[:-1])
                if retry is not None and retry.startswith("https://"):
                    link = retry
            if link and (not web_only or link.lower().startswith(("https://", "http://"))):
                return Intent("open", text=link)
    s = request.replace("’", "'").rstrip(" .!").strip()
    if not s:
        return None
    low = s.lower()
    # Split the verb on any whitespace run, not just a literal space: pasted
    # or dictated text may carry a tab or nonbreaking space after the verb
    # ("press\tcmd+t"), which must not send the command to the model (#422).
    verb_match = re.match(r"^(\S+)(?:\s+(.*))?$", s, re.S)
    if verb_match is None:
        return None
    verb = verb_match.group(1).lower()
    rest = (verb_match.group(2) or "").strip()

    # Quoted words are text to act on, never a shortcut ("search 'undo'").
    if not any(q in s for q in "\"'“”‘«»"):
        # Dictation and some keyboards send decomposed accents ("atra" plus a
        # combining acute), which the phrases below never match. Normalise
        # only this copy: the text that gets typed must stay as it was sent.
        m = _SHORTCUT.match(unicodedata.normalize("NFC", low).lstrip("¡¿").strip())
        if m and m.lastgroup:
            if m.lastgroup in BROWSER_ONLY and not is_browser(app):
                # Not here, and not as anything else either: "open the find
                # bar" must not become `open "find bar"`.
                return None
            return Intent("press", keys=_shortcut_keys(m.lastgroup, platform))

    if _MEDIA.match(low) and resolve_platform(platform) in ("macos", "windows"):
        # These clients post the media key; the Linux client does not have it yet.
        return Intent("press", keys=("playpause",))

    m = _SEARCH.match(s)
    if m and is_browser(app):
        query = (_quoted(m.group(1)) or m.group(1)).strip()
        if (
            query
            and len(query) <= MAX_SEARCH_CHARS
            and query.isprintable()
            and (_quoted(m.group(1)) is not None or not _SEARCH_ELSEWHERE.search(query))
        ):
            return Intent("search", text=query, keys=("cmd" if resolve_platform(platform) == "macos" else "control",))
        return None

    if verb == "type" and rest:
        q = _quoted(rest)
        if q is not None:
            body = q
        else:
            # Unquoted: literal text only when it does not read like a task
            # ("type a reply to Anna" goes to the model; quote it to type it).
            body = rest
            if _ARTICLE.match(body) or _TASKY.search(body):
                return None
        if not body or len(body) > MAX_TYPE_CHARS or "\n" in body or not body.isprintable():
            return None
        return Intent("type", text=body)

    if verb == "open" and rest:
        if name := spelled_name(rest):
            return Intent("open", text=name)
        # "a root browser", "a calculator app": one app, named with its kind.
        name = _ONE_OF_KIND.sub("", rest)
        name = re.sub(r"^(the|my)\s+", "", name, flags=re.I).strip()
        name = re.sub(r"\s(app|application)$", "", name, flags=re.I).strip()
        name = re.sub(r"\sfolder$", "", name, flags=re.I).strip()
        if (
            not name
            or len(name) > MAX_OPEN_CHARS
            or len(name.split()) > 4
            or not _OPEN_NAME.match(name)
            or _ARTICLE.match(name)
            or _TASKY.search(name)
            or name.lower() in {"tab", "window", "it", "this", "that", "up", "a new tab", "new tab"}
        ):
            return None
        return Intent("open", text=name)

    m = _SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        notches = DEFAULT_NOTCHES
        if m.group(2):
            notches = int(m.group(2))
            if not 1 <= notches <= MAX_NOTCHES:
                return None
        elif m.group(3):
            word = m.group(3)
            notches = 8 if "lot" in word else DEFAULT_NOTCHES if word == "more" else 1
        return Intent("scroll", dy=sign * notches * NOTCH_PX)

    m = _SIDE_SCROLL.match(low)
    if m:
        verb, side = m.group(1), m.group(2)
        if verb == "scroll":
            sign = 1 if side == "right" else -1
        else:
            # A swipe moves the content with the finger: swiping left brings
            # in what is on the right (the next photo, the next card).
            sign = 1 if side == "left" else -1
        if m.group(3):
            notches = int(m.group(3))
            if not 1 <= notches <= MAX_NOTCHES:
                return None
            return Intent("scroll", dx=sign * notches * NOTCH_PX)
        if verb != "scroll" and not m.group(4):
            return Intent("scroll", hpages=sign * SWIPE_FRACTION)
        word = m.group(4) or ""
        notches = 8 if "lot" in word else 1 if word.startswith("a") else DEFAULT_NOTCHES
        return Intent("scroll", dx=sign * notches * NOTCH_PX)

    m = _SCROLL_ON.match(low)
    if m:
        way = m.group(1) or m.group(2) or m.group(3)
        if way is None and last_scroll is not None and now is not None and 0 <= now - last_scroll[0] <= REPEAT_WINDOW_S:
            way = "up" if last_scroll[2] < 0 else "down"
        return Intent("scroll_on", pages=-1.0 if way == "up" else 1.0)

    m = _VOLUME.match(low)
    if m:  # the system volume keys: every client has them
        word = next(m.group(k) for k in "abcde" if m.group(k)).lower()
        up = word in ("up", "raise", "increase", "louder")
        amount = (m.group("amount") or "").lower()
        count = 4 if "lot" in amount else 1 if amount else VOLUME_PRESSES
        return Intent("press", keys=("volumeup" if up else "volumedown",), count=count)

    m = _PAGE_SCROLL.match(low)
    if m:
        sign = 1 if m.group(1) == "down" else -1
        if m.group(2):
            return Intent("scroll", pages=sign * 0.5)
        n = _NUM.get(m.group(3)) or int(m.group(3))
        if not 1 <= n <= MAX_PAGES:
            return None
        return Intent("scroll", pages=float(sign * n))

    m = _PAGE_KEY.match(low)
    if m:
        return Intent("scroll", pages=1.0 if m.group(1) == "down" else -1.0)

    if _ANOTHER_PAGE.match(low):
        if last_scroll is not None and now is not None:
            t, dx, dy = last_scroll
            if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
                return Intent("repeat", dx=dx, dy=dy)
        if low.startswith("another") and "page" not in low and "screen" not in low:
            return None  # a bare "another" means nothing without a scroll just before
        return Intent("scroll", pages=1.0)

    m = _TAB.match(low)
    if m:
        keys = ("control", "tab") if m.group(1) == "next" else ("control", "shift", "tab")
        return Intent("press", keys=keys)

    m = _ZOOM.match(low)
    if m:
        shortcut = "cmd" if resolve_platform(platform) == "macos" else "control"  # ctrl on Windows and Linux
        return Intent("press", keys=(shortcut, "=") if m.group(1) == "in" else (shortcut, "-"))

    if verb == "press" and rest:
        chord = re.sub(r"^(the\s+)", "", rest, flags=re.I)
        chord = re.sub(r"\s(key|keys)$", "", chord, flags=re.I).strip()
        words = chord.replace("+", " ").split()
        if not words or len(words) > 5:
            return None
        keys = parse_combo("+".join(words))
        if keys is None:
            return None
        return Intent("press", keys=tuple(keys))

    m = _CLICK.match(low)
    if m:
        modifier = m.group(1)
        if modifier == "double":
            return Intent("click", count=2)
        if modifier == "right":
            return Intent("click", button="right")
        return Intent("click")

    m = _REPEAT.match(low)
    if m and last_scroll is not None and now is not None:
        t, dx, dy = last_scroll
        if 0 <= now - t <= REPEAT_WINDOW_S and (dx or dy):
            return Intent("repeat", dx=dx, dy=dy, scale=0.5 if m.group(2) else 1.0)
    return None


def _scaled(v: int, k: float) -> int:
    """`v` times `k`, at least one 40 px line, same direction."""
    if not v:
        return 0
    return int(math.copysign(max(40, round(abs(v) * k)), v))


# Well-known sites by the name people say ("open YouTube"). The client looks
# for an app of that name first; only when there is none does the name open
# as this address. Any other name that is no app goes to the model.
KNOWN_SITES = {
    "youtube": "https://www.youtube.com",
    "google": "https://www.google.com",
    "gmail": "https://mail.google.com",
    "google maps": "https://maps.google.com",
    "google drive": "https://drive.google.com",
    "google docs": "https://docs.google.com",
    "wikipedia": "https://www.wikipedia.org",
    "github": "https://github.com",
    "reddit": "https://www.reddit.com",
    "amazon": "https://www.amazon.com",
    "netflix": "https://www.netflix.com",
    "facebook": "https://www.facebook.com",
    "instagram": "https://www.instagram.com",
    "linkedin": "https://www.linkedin.com",
    "twitter": "https://x.com",
    "twitch": "https://www.twitch.tv",
    "chatgpt": "https://chatgpt.com",
    "outlook": "https://outlook.live.com",
    "duckduckgo": "https://duckduckgo.com",
    "bing": "https://www.bing.com",
}


def known_site(name: str) -> str | None:
    """The address of a well-known site said by name, else None."""
    return KNOWN_SITES.get(" ".join(name.lower().replace(".", " ").split()))


def plan(intent: Intent, width: int, height: int, pointer: tuple[int, int] | None = None) -> list[str]:
    """Command lines for `intent` on a frame of `width` x `height` pixels.

    `pointer` is the user's pointer in that frame's pixels, or None when it
    is unknown or outside the frame. Scrolls land at the pointer when known
    (the pointer then does not jump), else at the frame centre. A click
    needs the pointer.
    """
    if width <= 0 or height <= 0:
        raise InstantError("no screen frame yet")
    if pointer is not None and not (0 <= pointer[0] < width and 0 <= pointer[1] < height):
        pointer = None
    x, y = pointer if pointer is not None else (width // 2, height // 2)
    k = intent.kind
    if k in ("scroll", "scroll_on"):
        dx, dy = intent.dx, intent.dy
        if intent.pages:
            dy = int(math.copysign(max(NOTCH_PX, round(abs(intent.pages) * height * PAGE_FRACTION)), intent.pages))
        if intent.hpages:
            dx = int(math.copysign(max(NOTCH_PX, round(abs(intent.hpages) * width)), intent.hpages))
        return [f"scroll {x} {y} {dx} {dy}"]
    if k == "repeat":
        return [f"scroll {x} {y} {_scaled(intent.dx, intent.scale)} {_scaled(intent.dy, intent.scale)}"]
    if k == "press":
        return ["press " + "+".join(intent.keys)] * max(1, intent.count)
    if k == "type":
        return ["type " + quote(intent.text)]
    if k == "search":
        # The address bar, the words, then Return. The forward delete in
        # between drops what the browser completed the words to (a site
        # visited before), so "search for amazon" searches instead of opening
        # amazon.com; with nothing completed it deletes nothing.
        return [f"press {intent.keys[0]}+l", "type " + quote(intent.text), "press del", "press return"]
    if k == "element":
        return [intent.text]
    if k == "say":
        return ["say " + quote(intent.text)]
    if k == "open":
        if error := link_error(intent.text):
            raise InstantError(error)
        if len(intent.text) > MAX_LINK_CHARS:
            raise InstantError(f"open address exceeds {MAX_LINK_CHARS} characters")
        return ["open " + quote(intent.text)]
    if k == "click":
        if pointer is None:
            raise InstantError(
                "Point at what to click, then hold the talk keys and say “click”: "
                "the pointer is not over the screen Flick sees."
            )
        if intent.count == 2:
            return [f"double {x} {y}"]
        return [f"click {x} {y}" + (" right" if intent.button == "right" else "")]
    raise InstantError(f"unknown instant command {k!r}")


def pointer_in_frame(gx: float, gy: float, frame, displays: dict) -> tuple[int, int] | None:
    """Global Quartz point -> pixels of `frame`, or None when outside it.

    A cropped frame (target-app capture) carries `region` [x, y, w, h] in
    global points; a whole-display frame maps through its display's origin
    and size from `session.create`.
    """
    if not (isinstance(gx, (int, float)) and isinstance(gy, (int, float)) and math.isfinite(gx) and math.isfinite(gy)):
        return None
    region = frame.meta.get("region")
    if isinstance(region, list) and len(region) == 4 and all(isinstance(v, (int, float)) for v in region):
        ox, oy, w_pt, h_pt = region
    else:
        d = displays.get(frame.meta.get("display"))
        if not d:
            return None
        try:
            ox, oy = float(d["origin"][0]), float(d["origin"][1])
            w_pt, h_pt = float(d["width_pt"]), float(d["height_pt"])
        except (KeyError, IndexError, TypeError, ValueError):
            return None
    if not (w_pt > 0 and h_pt > 0):
        return None
    lx, ly = gx - ox, gy - oy
    if not (0 <= lx < w_pt and 0 <= ly < h_pt):
        return None
    return int(lx * frame.width / w_pt), int(ly * frame.height / h_pt)


# ------------------------------------------------------------ a named element
# "click Sign in", "press the Send button", "open Downloads": one control of
# the element table, by its name. Roles a request can name, by the word said.
_ELEMENT_REQUEST = re.compile(
    r"^(?:click|press|tap|hit|push|select|choose|pick|open|go\s+to|switch\s+to)\s+(?:on\s+)?(?:the\s+)?(.+?)$", re.I
)
_ROLE_WORDS = {
    "button": ("button", "menubutton", "popupbutton", "disclosuretriangle"),
    "link": ("link",),
    "tab": ("tab", "radiobutton", "radio"),
    "menu": ("menubaritem", "menubutton", "menuitem", "popupbutton"),
    "checkbox": ("checkbox", "switch", "toggle"),
    "switch": ("checkbox", "switch", "toggle"),
    "option": ("menuitem", "radiobutton", "radio", "row", "cell"),
    "item": ("menuitem", "row", "cell", "dockitem"),
    "icon": ("button", "dockitem", "link"),
}
# What a click presses: never a text field (that is "type"), a slider or plain text.
_PRESSABLE = frozenset(
    {"button", "link", "tab", "checkbox", "radiobutton", "radio", "menuitem", "menubutton", "popupbutton",
     "menubaritem", "dockitem", "switch", "toggle", "disclosuretriangle", "row", "cell"}
)  # fmt: skip
MAX_ELEMENT_NAME_WORDS = 6


def _name_key(text: str) -> str:
    """A name as people say it: letters and digits only, lower case, one space."""
    return " ".join(re.sub(r"[^\w]+", " ", unicodedata.normalize("NFC", text or "").lower()).split())


def element_line(text: str, table) -> str | None:
    """The line that presses the one control `text` names, or None.

    `text` is a request like "click sign in" or "press the Send button";
    `table` the element table of the screen now (elements.ElementTable).
    A match needs exactly one enabled, pressable element whose name is the
    words said, letter case and punctuation aside; an element on top (an
    open menu, popover, sheet or dialog) wins over one behind it. Two
    elements with that name, none, or a name that is only part of what was
    said ("click send and close it"): None, and the model plans the request.
    The line carries the name, so the client checks it against the id, and
    it goes through the safety gate like a line a model wrote.
    """
    if table is None or not isinstance(text, str):
        return None
    request = _POLITE.sub("", plain(text)).replace("’", "'").rstrip(" .!").strip()
    m = _ELEMENT_REQUEST.match(request)
    if not m:
        return None
    said = m.group(1).strip()
    quoted = _quoted(said)
    roles: tuple[str, ...] | None = None
    if quoted is not None:
        said = quoted
    else:
        words = said.split()
        if len(words) > 1 and words[-1].lower() in _ROLE_WORDS:
            roles = _ROLE_WORDS[words[-1].lower()]
            said = " ".join(words[:-1])
    want = _name_key(said)
    if not want or len(want.split()) > MAX_ELEMENT_NAME_WORDS:
        return None
    from .commands import element_name, element_role
    from .elements import ON_TOP_LAYERS

    hits = []
    for n, el in table.elements.items():
        role = element_role(el)
        if el.get("enabled") is False or role not in _PRESSABLE or (roles and role not in roles):
            continue
        name = element_name(el)
        if name and _name_key(name) == want:
            hits.append((n, name, el.get("layer") in ON_TOP_LAYERS))
    on_top = [h for h in hits if h[2]]
    if len(on_top) == 1:
        hits = on_top
    if len(hits) != 1:
        return None
    n, name, _ = hits[0]
    if len(name) > 80 or not name.isprintable() or '"' in name or "\\" in name:
        return f"press #{n}"
    return f"press #{n} {quote(name)}"
