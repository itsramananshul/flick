"""Conservative speech-only decoding. Match complete commands or recover an opening with independent device evidence."""
from __future__ import annotations

import re
from dataclasses import dataclass
from functools import lru_cache

from .. import instant
from .correct import _key, _similarity, vocabulary
from .utterance import _COMMAND_VERBS, is_stop

_PREFIX = re.compile(
    r"^(?:(?:hey|hi|okay|ok)[ ,]+)?(?:(?:(?:can|could|would|will|and|an|ould|ud|n) )?(?:you|ya|u)"
    r"|couldja|wouldja|canja|an|and|lick|flik|flic|flick|click|hey|please)[ ,]+", re.I
)
_LITERAL = re.compile(r"\b(?:type|write|dictate|spell|enter|say|search for|look up)\b", re.I)
_RISK = re.compile(
    r"\b(?:delete|erase|remove|trash|discard|send|submit|post|publish|buy|purchase|pay|order|checkout|"
    r"close|quit|exit|sign out|log out|logout|shut down|uninstall|confirm|approve)\b", re.I
)
_NAME = re.compile(r"(open|launch|start|go to|visit|switch to|click|press|select) (?:the )?(.+)", re.I)
# Slots in the instant grammar. Only complete, supported combinations are candidates.
_SLOTS = {
    "scroll page volume": "up|down",
    "zoom": "in|out",
    "go": "back|forward",
    "select": "all|everything",
    "new next previous": "tab",
    "close": "tab|this tab|the tab",
    "open": "a new tab|new tab",
    "switch": "to next tab|to previous tab",
    "copy undo redo": "that|this|it",
    "click paste": "here|there|that",
    "double right": "click",
    "refresh reload": "the page|this page",
}


@dataclass(frozen=True)
class Reading:
    text: str
    unsure: bool = False
    choices: tuple[str, ...] = ()


@lru_cache(maxsize=512)
def sound(word):
    """Consonant skeleton with common spelling variants and voiced pairs folded."""
    word = word.replace("ph", "f").replace("ck", "k").replace("sch", "sk")
    word = re.sub("c(?=[eiy])", "s", word).translate(str.maketrans("cqzvdtbg", "kksfttpk"))
    return re.sub(r"(.)\1+", r"\1", re.sub("[aeiouyhw]", "", word))


def score(a, b):
    if a == b:
        return 1.0
    if not a or not b or abs(len(a) - len(b)) > 3:
        return 0.0
    same = sound(a) == sound(b)
    spelling = _similarity(a, b)
    if same and (len(sound(a)) >= 2 or len(a) == len(b) == 4) and a[0] == b[0]:
        return max(spelling, 0.86)
    return spelling


@lru_cache(maxsize=1)
def phrases():
    return tuple(
        (verb, tail, verb + " " + tail)
        for verbs, tails in _SLOTS.items()
        for verb in verbs.split()
        for tail in tails.split("|")
        if instant.match(verb + " " + tail, browser=True)
    )


def command(body):
    first, _, rest = body.partition(" ")
    joined = body.replace(" ", "")
    for verb, tail, phrase in phrases():
        if joined == phrase.replace(" ", ""):
            return phrase
        if rest == tail:
            # The object must be exact for a damaged verb. Never infer a risky verb.
            if _RISK.match(verb) or first in _COMMAND_VERBS or len(first) < 3:
                continue
            if score(first, verb) >= 0.74 or (
                len(verb) >= 5 and len(first) >= 5 and first[-1] == verb[-1]
                and (sound(first).endswith(sound(verb)[-2:]) or _similarity(sound(first), sound(verb)) >= 0.75) and score(first, verb) >= 0.49
            ):
                return phrase
        if first == verb and rest and len(tail.split()) == len(rest.split()):
            if rest.split()[:-1] != tail.split()[:-1]:
                continue
            a, b = rest.split()[-1], tail.split()[-1]
            if score(a, b) >= 0.66 or (len(b) == 2 and sound(a) == sound(b) and len(a) <= 3):
                return phrase
    return None


def repair(text, apps=(), controls=(), *, auto=True):
    original = Reading(text)
    if not text or len(text) > 96 or risky_opening(text) or _LITERAL.search(text) or is_stop(text):
        return original
    if not auto and _RISK.search(text):
        return original
    raw = text.strip().rstrip(".!?,").strip()
    if not re.fullmatch(r"[a-zA-Z ,'-]+", raw) or len(raw.split()) > 8:
        return original
    prefix = _PREFIX.match(raw)
    body = raw[prefix.end():] if prefix else raw
    body = re.sub(r"[, ]+please$", "", body, flags=re.I).strip()
    if not body or is_stop(body):
        return original
    low = body.lower()
    if prefix and raw.lower().startswith("click ") and low.partition(" ")[0] not in _COMMAND_VERBS:
        low = raw.lower()
        prefix = None
    if phrase := command(low):
        if (not auto or damaged_prefix(raw)) and _RISK.search(phrase):
            return original
        return Reading(phrase) if prefix or low != phrase else original
    # A clipped or joined launch verb still needs an exact known object.
    first, _, target = low.partition(" ")
    if first not in _COMMAND_VERBS and target and len(first) >= 3:
        for verb in ("open", "launch", "visit", "select", "press"):
            if score(first, verb) >= 0.75 and _key(target) in vocabulary(apps):
                low = verb + " " + target
                prefix = True
                break
    if low.startswith("go ") and instant.known_site(target):
        low = "go to " + target
    match = _NAME.fullmatch(low)
    if not match:
        return original
    verb, words = match.groups()
    control = verb in {"press", "click", "select"}
    if control and prefix and not raw.lower().startswith(("flick ", "please ")):
        return original
    names = {_key(n): n for n in controls if n} if control else vocabulary(apps)
    if not control:
        for app in tuple(names.values()):
            if " " in app:
                short = app.rsplit(" ", 1)[1]
                if len(short) >= 6 and words == short.lower():
                    names.setdefault(_key(short), short)
    key = _key(words)
    if len(key) < 3 or len(key) > 32 or not names:
        return original
    if key in names:
        name = names[key]
    else:
        ranked = sorted(((score(key, k), v) for k, v in names.items() if k.startswith(key[0])), reverse=True)
        if not ranked or ranked[0][0] < 0.73 or len(key) < 4:
            return original
        best, name = ranked[0]
        if len(ranked) > 1 and best - ranked[1][0] < 0.08:
            if prefix or any(_RISK.search(v) for _, v in ranked[:2]):
                return original
            return Reading(text, True, tuple(verb + " " + v for _, v in ranked[:2]))
        if _RISK.search(name):
            return original
    if prefix and _RISK.search(name):
        return original
    if verb in ("go to", "visit") and (url := instant.known_site(name)):
        return Reading("open " + url)
    if not prefix and words == name.lower():
        return original
    return Reading(verb + " " + name)


def protected(text):
    return bool(_LITERAL.search(text) or _RISK.search(text))


def uncertain(text):
    """Only an actual command with a damaged, constrained argument may need context."""
    return bool(re.fullmatch(r"(?:scroll|zoom|volume|swipe|page) [a-z]{2,9}", text.lower().strip(" .!?"))
                and not instant.match(text, browser=True) and not protected(text))


# A longer, damaged request needs independent evidence in the object. Do not
# use arbitrary words from the screen as commands or as a fuzzy dictionary.
_DEVICE = re.compile(
    r"\b(?:tabs?|windows?|pages?|folders?|files?|videos?|songs?|playlists?|text|brightness|volume|settings|"
    r"emails?|screen|links?|buttons?|comments?|browser|web|documents?|slides?|sidebar|inbox|toolbars?|"
    r"menus?|icons?|cursor|desktop|downloads?|checkbox|pdf|paragraph|spreadsheet|columns?|cells?|"
    r"pictures?|images?|photos?|rows?|charts?|graphs?|titles?|headings?|headers?|footers?|"
    r"presentations?|workbooks?|worksheets?|notes?|reminders?|messages?|drafts?|attachments?|"
    r"bookmarks?|history|calculator|alarms?|timers?|meetings?|playback|subtitles?|captions?|audio|"
    r"recordings?|camera|microphone|wifi|bluetooth|passwords?|notifications?|display|resolution|"
    r"font|wallpaper|clipboard|application|apps?|zoom|address bar|dark mode|search box)\b", re.I
)
_CHAT = re.compile(
    r"\b(?:always|usually|often|sometimes|never|every(?:day|\s+\w+)|used to|really well|so well|"
    r"beautiful(?:ly)?|wonderful|nice|better than|at school|at home|with your|your (?:friends?|family)|"
    r"your|when|whenever|while|before|after|each|daily|weekly|regularly|all the time|"
    r"(?:mon|tues|wednes|thurs|fri|satur|sun)days|at night|in the morning|for hours|"
    r"all (?:day|night|morning|afternoon|evening|week|weekend|year)|"
    r"for (?:days|weeks|months|years)|day after day|night after night|"
    r"at work|kitchen|bedroom|living room|i|i'm|i'll|we|they|you|he|she)\b", re.I
)
# Only a damaged address belongs here. Clear polite requests keep their usual path.
_OPENING = re.compile(
    r"(?:(?:can|could|would|will) (?:ya|u)|(?:an|ould|ud|n|and) (?:you|u|ya)|"
    r"couldja|wouldja|canja|an|you|ya|u|and|lick|flik|flic|click)", re.I
)
_VERBS = _COMMAND_VERBS | set(
    "change move format resize sort add adjust highlight insert rename duplicate edit update "
    "expand collapse pin unpin refresh reload print export import crop rotate enlarge shrink "
    "increase decrease raise lower brighten darken skip rewind jump focus arrange drag toggle "
    "translate bookmark connect convert replace underline bold center mark organize split merge share".split()
)
_PHRASAL = re.compile(r"^(?:look (?:up|for|at)|bring up|fill (?:in|out)|pull up|fast forward)\b")
_POINTING = re.compile(
    r"\b(?:this|that|these|those|the|my|here|there|it|next|previous|last|first|selected|current|"
    r"new|another|all|a|an)\b"
)
_STATEMENT = re.compile(
    r"\b(?:too (?:many|much|few|little)|so (?:much|many|few|little)|a (?:lot|bunch|ton) of|lots of|"
    r"really|such|pretty|quite|very|best|worst|most|least|the (?!newest|oldest|latest|earliest|cheapest|lowest|highest|smallest|largest|biggest|closest|nearest)\w+est|"
    r"yesterday|ago|(?<!from )last (?:night|week|year|month|weekend)(?!\x27s)|earlier|back then|"
    r"was|were|did|had|got|saw|went|made|told|said|couldn't|didn't|"
    r"it(?:'s| is| was| gets)|that's|there's|because|but|though|until late|"
    r"his|her|their|our|someone|everyone|anyone|nobody|(?!year|month|week|today|tomorrow)\w+'s|"
    r"(?:from|with|for|to) (?:my |the )?(?:mom|mum|dad|mother|father|friends?|brother|sister|family|kids?|wife|husband|boss|neighbors?)"
    r")\b"
)
_QUERY = re.compile(
    r"\b(?:prices?|flights?|tickets?|weather|forecast|directions|trains?|hotels?|reservations?|"
    r"exchange rate|definition|recipes?|news|scores?|restaurants? near me)\b"
)


def damaged_prefix(text):
    match = _PREFIX.match(text)
    if match and _OPENING.fullmatch(match[0].strip(" ,")):
        # 'click Save' can itself be a literal command.
        if match[0].lower().startswith("click") and text[match.end():].lower().split(" ", 1)[0] not in _VERBS:
            return None
        return match
    return None


def risky_opening(text):
    return bool(_RISK.search(text) and damaged_prefix(text))


def statement(obj):
    if _CHAT.search(obj) or _STATEMENT.search(obj):
        return True
    # An instruction can continue with another imperative. A second subject
    # and predicate instead describe what happens when someone does it.
    for clause in re.split(r"\s+(?:and(?: then)?|then|so)\s+|[.!?;]+\s+", obj)[1:]:
        words = clause.split()
        if len(words) >= 2 and words[0] not in _VERBS and not _PHRASAL.match(clause):
            return True
    return False


# No destructive verb, including the first word of a multi-word one.
_RECOVER = ("open", "launch", "search", "find", "play", "scroll", "create", "select",
            "switch", "show", "press", "turn", "change", "move", "copy", "save", "read", "download")


@lru_cache(maxsize=256)
def recover_verb(word):
    if not 3 <= len(word) <= 10:
        return None

    def similarity(verb):
        # A weak initial h or a nasal ending can obscure a vowel onset.
        if word.endswith("ing") and word.lstrip("h").startswith(verb[0]) and sound(word[:-1]) == sound(verb):
            return .85
        if word == verb[1:] or word == verb[:-1]:
            return .9
        # A final affricate can sound voiced, and a vowel can pick up a stop.
        stem = re.sub(r"(?:ge|ch)$", "j", word)
        target = re.sub(r"(?:ge|ch)$", "j", verb)
        if sound(stem) == sound(target) and len(sound(target)) >= 2 and word[0] == verb[0]:
            return .87
        if verb.endswith("y") and word in (verb[:-1] + "te", verb[:-1] + "d"):
            return .8
        # A skeleton alone conflates distinct words such as stack and
        # switch. Require the spelling to agree as well.
        return _similarity(word, verb) if word[0] == verb[0] else 0

    best, second = sorted(((similarity(v), v) for v in _RECOVER), reverse=True)[:2]
    return best[1] if best[0] >= .75 and best[0] - second[0] >= .05 else None


def named_object(obj, apps):
    names = vocabulary(apps)
    parts = re.split(r"\b(?:in|on|to|and|then|using|with|please)\b", obj)
    return any(_key(re.sub(r"^(?:my|the) +", "", part.strip())) in names for part in parts if len(part.strip()) >= 3)


def extended(text, apps=(), controls=()):
    """Return only a corrected opening. The rest, including dictation, is literal."""
    prefix = damaged_prefix(text)
    body = text[prefix.end():] if prefix else text
    first, _, tail = body.partition(" ")
    word = first.lower()
    if not tail or len(text.split()) > 30 or _RISK.search(body):
        return None
    if word in _VERBS or _PHRASAL.match(body.lower()):
        if not prefix or is_stop(body):
            return None
        verb = word
    else:
        verb = recover_verb(word)
        if not verb:
            return None
    obj = tail.lower().strip(" .,!?").replace("’", "'")
    if statement(obj):
        return None
    pointing = (
        verb == "scroll" and re.match(r"(?:(?:up|down|left|right)\b|(?:back )?to (?:the )?(?:top|bottom)$)", obj)
        or verb == "zoom" and re.match(r"(?:in|out) (?:on |of )?(?:this|that|here|there)\b", obj)
    )
    query = verb in ("find", "search", "look", "show", "book", "check", "google") and _QUERY.search(obj)
    control = verb in ("click", "press", "select") and any(
        n and len(n) >= 3 and obj.removeprefix("the ") == n.lower() for n in controls
    )
    destination = obj.partition(" for ")[0] if verb == "search" else obj
    if not (pointing or control or query or named_object(obj, apps) or (destination != obj and named_object(destination, apps))):
        if not _DEVICE.search(obj):
            return None
        if prefix and prefix[0].strip(" ,").lower() in ("you", "ya", "u") and not _POINTING.search(obj):
            return None
    return verb + body[len(first):]
