"""One microphone mode: what the words heard mean, by rule (docs/talk.md).

The microphone listens the whole time, also while a task runs, so every
utterance is sorted before anything is done with it. Nothing here waits,
calls a model or touches the session: server/session.py asks, and acts.

  first_clause(text)        ("open Safari", "search for keyboards") for "open
                            Safari, search for keyboards"; None for one clause
  early_clause(text)        the first clause of words still being said, when
                            what follows cannot change it
  rest_after(text, same)    the final words without the clause that already
                            ran (compared by what it does, not by its letters)
  corrected(clause, rest)   "open Chrome" for "open Safari" + "no, Chrome"
  resolve(text)             the request a sentence with a correction means
  sort_busy(text)           while a task runs: stop, change, add, later, ask
                            (a question about the task), command (a model
                            decides), unsure (a model decides, else ignored),
                            ignore
  sort_idle(text, ...)      while nothing runs: stop, start, ignore, wait

A wrong action costs more than a missed one (the user runs Full access), so
whatever is not clearly a request is `ignore`.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from .audio.repair import extended, repair, risky_opening
from .audio.utterance import (
    _ADDITIVE,
    _COMMAND_VERBS,
    _LEAD_FILLER,
    _norm,
    clean_transcript,
    confirm_answer,
    continues,
    is_fragment,
    is_stop,
    is_stray_word,
    task_stop,
)

# One utterance longer than this, not said to Flick by name: talk.
TALK_WORDS = 30
# A phrase that is no command, said over a task: this short it is a detail
# for the task ("the second one", "faster"); longer, a model reads it.
DETAIL_WORDS = 6
# After talk that was ignored, a command needs the name for this long: a
# video or a conversation goes on, and its next sentence is no request.
TALK_QUIET_S = 6.0
# An utterance of at least this many words that was ignored counts as talk.
TALK_MIN_WORDS = 8
# An answer is expected this long after Flick asked something.
ANSWER_S = 30.0

_NAME = re.compile(r"^(?:(?:hey|hi|ok|okay|yo)\s+)?flick\b[\s,.:!?-]*", re.I)
_ASKED = re.compile(
    r"^(?:please|(?:can|could|would|will) you|i (?:want|need|would like) you to|i'd like you to|go ahead and)\b"
)
_CORRECTION = re.compile(
    r"^(?:no(?:pe)?(?: wait| no| sorry)?|not (?:that|this)(?: one)?|actually|i meant?|i said|sorry|instead"
    r"|scratch that|wait no|rather|make (?:that|it))\b[\s,.:;!-]*",
    re.I,
)
_NOT_X = re.compile(r"^not\s+[\w'.-]+(?:\s+[\w'.-]+)?\s*[,;]\s*", re.I)  # "not Safari, Chrome"
_LATER = re.compile(
    r"^(?:(?:and|then|oh|also|so)\s+)*(?:after (?:that|this|it)|afterwards?|later(?: on)?"
    r"|when (?:you(?:'re| are)|that(?:'s| is)|it(?:'s| is)) (?:done|finished|through)(?: with (?:that|this|it))?"
    r"|once (?:you(?:'re| are)|that(?:'s| is)|it(?:'s| is)) (?:done|finished)(?: with (?:that|this|it))?"
    r"|when you finish(?: (?:that|this|it))?|next up)\b[\s,.:;-]*(?:(?:can|could|would|will) you\s+|please\s+)?",
    re.I,
)
_STATUS = re.compile(
    r"^(?:what(?:'s| is| are) (?:you doing|happening|going on|taking so long)"
    r"|(?:are|r) you (?:done|finished|still (?:working|there|on it)|there)"
    r"|how(?:'s| is) it going|how long\b.*|how much longer\b.*|where are you(?: at)?(?: now)?"
    r"|is it done|did (?:you|it) (?:finish|work)|what step\b.*)$"
)
_QUESTION = re.compile(r"^(?:what|why|how|where|when|who|which|is|are|do|does|did|can|could|will|would|should)\b")
_DONT = re.compile(r"^(?:don't|dont|do not|stop (?:doing|that|it)\b.+|go back)\b")
# Verb-led, and still talk: what a video or a person in the room says.
_IDIOM = re.compile(
    r"^(?:make sure|check (?:it )?out|take (?:a look|care|it easy|your time)|go (?:ahead|on|figure)\b(?! and)|tell me about it"
    r"|find out|show up|set up for|put it this way|call it|read the room|watch out|turn out|hold up)\b"
)
_GOOGLE_APP = re.compile(r"^google (?:chrome|docs|maps|sheets|slides|drive|calendar|meet|photos|earth|translate)\b")
# Where one clause ends and the next starts.
_BOUNDARY = re.compile(r"\s*[,.;!?]+\s+|\s+(?:and then|and|then)\s+", re.I)
_JOIN = re.compile(r"^(?:and then|and|then|also)\b[\s,]*", re.I)
# A first clause may run before the sentence ends only when the words after
# it are not about to take it back.
_TAKES_BACK = re.compile(r"^(?:no|nope|not|actually|i mean|i meant|sorry|wait|scratch|instead|rather|never|or)\b", re.I)


def said(text: str) -> str:
    """The words, lower case and without punctuation."""
    return _norm(clean_transcript(text or ""))


def addressed(text: str) -> bool:
    """Said to Flick by name: "Flick, ...", "hey Flick ..."."""
    return bool(_NAME.match(clean_transcript(text or "").strip()))


def without_name(text: str) -> str:
    return _NAME.sub("", clean_transcript(text or "").strip(), count=1).strip()


def is_command(text: str) -> bool:
    """Led by a verb Flick acts on, after the polite words: "open Mail",
    "can you close Safari", "okay now scroll down"."""
    rest = _LEAD_FILLER.sub("", said(text) + " ").strip()
    words = rest.split()
    return bool(words) and words[0] in _COMMAND_VERBS and not _IDIOM.match(rest)


def is_request(text: str) -> bool:
    """A command, or asked of someone: "can you ...", "please ...", "I want you to ..."."""
    s = said(text)
    if risky_opening(text):
        return False
    if is_command(text) or _ASKED.match(_LEAD_FILLER.sub("", s + " ").strip()) or _ASKED.match(s):
        return True
    return repair(text, auto=False).text != text or (not talk(text) and extended(text) is not None)


def bare(text: str) -> str:
    """Without the words in front that change nothing: "open Safari" for
    "Okay, now open Safari". The rest keeps its case and punctuation."""
    s = clean_transcript(text or "").strip()
    while True:
        m = re.match(r"^([\w']+(?:\s+[\w']+){0,4}?)[\s,.:!?-]+(?=\S)", s)
        if m is None or _LEAD_FILLER.sub("", said(m.group(1)) + " ").strip():
            return s
        s = s[m.end() :]


# ------------------------------------------------------------------ clauses
def first_clause(text: str) -> tuple[str, str] | None:
    """(the first clause, everything after it), or None when `text` is one
    clause. Cut at a comma, a sentence end, "and" or "then"; an address or a
    number keeps its dots ("open example.com, ...")."""
    s = clean_transcript(text or "").strip()
    for m in _BOUNDARY.finditer(s):
        head, tail = s[: m.start()].strip(), s[m.end() :].strip()
        if not head or not tail:
            continue
        if len(said(head).split()) < 2 and not _CORRECTION.match(head):
            continue  # "Okay, open Safari": the first word alone is no clause
        return head, tail
    return None


def early_clause(text: str) -> tuple[str, str] | None:
    """The first clause of words that are still being said, when it may run
    now: another clause has begun after it and does not take it back. The
    caller checks that the clause is instant and easy to undo, and that two
    transcripts in a row read it the same."""
    cut = first_clause(text)
    if cut is None:
        return None
    head, tail = cut
    rest = _JOIN.sub("", tail).strip()
    if not said(rest) or _TAKES_BACK.match(said(tail)) or _TAKES_BACK.match(said(rest)):
        return None
    # A second verb after an explicit command need not be a good wake
    # word on its own. Keep idle conversation and corrections out of this.
    if not is_command(rest) and not re.match(r"^(?:add|subtract|multiply|divide|enter|insert|draw|format|resize)\b", said(rest)):
        return None  # "open Safari and Chrome": what follows is no request by itself
    if is_stop(head) or continues(head):
        return None
    return head, tail


def rest_after(text: str, same) -> str | None:
    """`text` (the finished utterance) without the clause that already ran.

    `same(clause)` says whether a clause does what the one that ran did.
    None when the utterance does not begin with it (heard differently in
    the end): the caller then treats the whole of it as said for the first
    time. "" when nothing follows."""
    s = clean_transcript(text or "").strip()
    cut = first_clause(s)
    if cut is not None and same(cut[0]):
        return _JOIN.sub("", cut[1]).strip()
    if same(s):
        return ""
    # No comma in the final words ("Open Safari search for keyboards"): the
    # shortest run of first words that does the same thing.
    words = s.split()
    for n in range(1, min(len(words), 8)):
        if same(" ".join(words[:n])):
            return _JOIN.sub("", " ".join(words[n:]).lstrip(" ,.;!?")).strip()
    return None


def correction(text: str) -> str | None:
    """What a correction puts in place of what was said before: "Chrome" for
    "no, Chrome", "open Mail" for "actually open Mail". None: no correction.
    "" when it only takes back ("no", "not that")."""
    s = clean_transcript(text or "").strip()
    m = _NOT_X.match(s) or _CORRECTION.match(s)
    if m is None:
        return None
    return s[m.end() :].strip(" ,.;!?")


def corrected(clause: str, fix: str) -> str:
    """The request meant by `clause` once `fix` corrects it: a command of its
    own stands as it is ("no, close it" -> "close it"); a name takes the
    place of what the clause named ("open Safari" + "Chrome" -> "open Chrome")."""
    if not fix or (is_command(fix) and not _GOOGLE_APP.match(said(fix))):
        return fix
    plain = clean_transcript(clause).strip().rstrip(" .!?")
    lead = _LEAD_FILLER.match(said(plain) + " ")
    words = plain.split()
    skip = len(lead.group(0).split()) if lead else 0
    if len(words) <= skip + 1 or said(words[skip]) not in _COMMAND_VERBS:
        return fix
    return f"{' '.join(words[: skip + 1])} {fix}"


def resolve(text: str) -> str:
    """One utterance as the request it means: "open Safari, no, Chrome" is
    "open Chrome"; anything without a correction is returned as it is."""
    s = clean_transcript(text or "").strip()
    cut = first_clause(s)
    if cut is None:
        return s
    fix = correction(cut[1])
    if fix is None:
        return s
    return corrected(cut[0], fix) or s


# ------------------------------------------------------------------ sorting
@dataclass(frozen=True)
class Sorted:
    """kind: stop | start | resume | change | add | later | ask | command |
    unsure | ignore | wait. `text`: the request it carries, without the words that
    only said which kind it is ("after that, open Mail" -> "open Mail")."""

    kind: str
    text: str = ""
    why: str = ""


def talk(text: str) -> bool:
    """A long stretch of words not said to Flick by name."""
    return len(said(text).split()) > TALK_WORDS and not addressed(text)


def after_stop(text):
    """Only an explicit new command may follow a spoken interruption."""
    parts = re.split(r"\s+(?:and(?: then)?|then)\s+", text, maxsplit=1, flags=re.I)
    if len(parts) == 2 and task_stop(parts[0]) and is_command(parts[1]):
        return parts[1]
    return ""


def pace(text):
    return bool(re.fullmatch(
        r"(?:(?:go|move|work|play) )?(?:(?:a bit|a little|much) )?(?:faster|slower)|speed up|slow down",
        _LEAD_FILLER.sub("", said(text)).removesuffix(" please"),
    ))


def sort_busy(text: str) -> Sorted:
    """An utterance said while a task runs."""
    if task_stop(text):
        return Sorted("stop", why="stop word")
    if pace(text):
        return Sorted("add", text, "speed of the current task")
    if is_fragment(text):
        return Sorted("ignore", why="fragment")
    if talk(text):
        return Sorted("ignore", why="long talk")
    named = addressed(text)
    body = without_name(text) if named else clean_transcript(text).strip()
    if named and is_stop(body):
        return Sorted("stop", why="stop word")
    s = said(body)
    if (m := _LATER.match(body)) is not None:
        rest = body[m.end() :].strip(" ,.;")
        return Sorted("later", rest, "said for afterwards") if said(rest) else Sorted("wait", why="half a sentence")
    fix = correction(body)
    if fix is not None:
        # "no" alone takes back without saying what instead: the task hears it.
        return Sorted("change", body, "correction")
    if _STATUS.match(s):
        return Sorted("ask", body, "asks about the task")
    if _DONT.match(s):
        return Sorted("change", body, "takes a step back")
    if _ADDITIVE.match(s):
        return Sorted("add", body, "joins the task")
    if is_stray_word(body) and not named:
        return Sorted("ignore", why="lone word")
    if is_command(body):
        return Sorted("command", body, "a command of its own")
    n = len(s.split())
    if named or _ASKED.match(s):
        return Sorted("unsure", body, "said to Flick")
    if _QUESTION.match(s):
        return Sorted("ignore", why="a question not put to Flick")
    if n <= DETAIL_WORDS:
        return Sorted("add", body, "a detail for the task")
    return Sorted("unsure", body, "no command")


# Why words were left alone while the computer played sound.
SOUND_WHY = "the computer is playing sound"

# "Go on", said or typed while a task is paused (the strip says so): the task
# carries on. With nothing paused these words are ordinary talk.
_GO_ON = re.compile(
    r"^(?:(?:ok|okay|yes|yeah|yep|alright|all right|please|and|now|you can|you may) )*"
    r"(?:go on|go ahead|continue|carry on|keep going|resume)"
    r"(?: (?:please|now|then|thanks|thank you|with (?:it|that|the task)))*$"
)


def go_on(text: str) -> bool:
    """ "Go on", "continue", "carry on", "keep going", with or without the name."""
    return bool(_GO_ON.match(said(without_name(text) if addressed(text) else text)))


# Only a complete reference to a visible object, while following up on work.
_SCREEN_EDIT = re.compile(
    r"(?:add|insert|rotate|crop|duplicate|resize|align|group|flip|copy) "
    r"(?:this|that|these|those) (?:pictures?|images?|photos?|shapes?|layers?|objects?|box(?:es)?|text|slides?|clips?)"
)


def sort_idle(
    text: str,
    *,
    awaiting: bool = False,
    recent_task: bool = False,
    since_talk: float | None = None,
    knows=lambda text: False,
    playing: bool = False,
    paused: bool = False,
    shelved: bool = False,
    normalize=None,
    recover=extended,
) -> Sorted:
    """An utterance said while nothing runs.

    `awaiting`: Flick asked something in the last half minute. `since_talk`:
    seconds since talk that was ignored ended (None: none lately).
    `knows(text)`: Flick has an answer or an action for exactly these words
    without a model (a greeting, "scroll down", "what's on my screen").
    `playing`: the computer itself is playing sound, or just was (a video,
    music, a call): the microphone hears that too, so only "Flick, ..." and
    an answer to what Flick asked start anything. `paused`: a task is paused
    and the strip says "go on" continues it: those words do, for as long as
    it says so (kind "resume"); with sound playing, only with the name.
    `shelved`: a task was paused so long ago that the strip no longer says
    so: only "Flick, go on" still continues it."""
    if is_stop(text):
        return Sorted("stop", why="stop word")
    named = addressed(text)
    if go_on(text) and (paused or (shelved and named)):
        return Sorted("resume", why="go on after a pause") if named or not playing else Sorted("ignore", why=SOUND_WHY)
    if is_fragment(text):
        return Sorted("ignore", why="fragment")
    body = without_name(text) if named else clean_transcript(text).strip()
    if named:
        return Sorted("start", resolve(body), "said to Flick") if said(body) else Sorted("wait", why="only the name")
    if talk(text):
        return Sorted("ignore", why="long talk")
    if awaiting and (confirm_answer(body) is not None or len(said(body).split()) <= 12):
        return Sorted("start", body, "an answer to what Flick asked")
    if playing:
        return Sorted("ignore", why=SOUND_WHY)
    in_talk = since_talk is not None and since_talk < TALK_QUIET_S
    if in_talk:
        return Sorted("ignore", why="in the middle of talk")
    if (m := _LATER.match(body)) is not None and said(body[m.end() :]):
        # "After that, open Mail", said as the task ended: nothing to wait for.
        body = body[m.end() :].strip(" ,.;")
    if risky_opening(body):
        return Sorted("ignore", why="unclear opening for sensitive action")
    if (candidate := recover(body)) is not None:
        return Sorted("start", candidate, "possibly misheard")
    request = resolve(body)
    request = normalize(request) if normalize else repair(request, auto=False).text
    if recent_task and _SCREEN_EDIT.fullmatch(said(request)):
        return Sorted("start", request, "a follow-up about the screen")
    if knows(body) or knows(request) or is_request(request):
        return Sorted("start", request, "a request")
    return Sorted("ignore", why="no request")


def counts_as_talk(text: str) -> bool:
    """An ignored utterance long enough to be a conversation or a video."""
    return len(said(text).split()) >= TALK_MIN_WORDS


# ------------------------------------------------------------------ the model's part
DECIDE_PROMPT = (
    "You sort one thing a person said aloud while their computer assistant is busy with a task. "
    "The microphone is always on, so the words may not be meant for the assistant at all.\n"
    "Task running: {task}\n"
    "Last step: {step}\n"
    "Waiting after it: {queue}\n"
    "Heard: {heard}\n\n"
    "Answer with one word, then nothing else unless told:\n"
    "replace  - a new request that makes the running task pointless or contradicts it\n"
    "later    - a new, separate request that should run after the task is done\n"
    "add      - a further step or detail for the running task itself\n"
    "change   - corrects what the running task should do\n"
    "answer   - a question about the task or its progress; write the short answer after the word\n"
    "ignore   - not meant for the assistant (talk to someone else, a video, thinking aloud)\n"
    "When unsure between acting and ignoring, answer ignore."
)
_VERDICTS = ("replace", "later", "add", "change", "answer", "ignore")


def decide_prompt(heard: str, task: str, step: str = "", queue: tuple[str, ...] | list[str] = ()) -> str:
    def q(v):
        return repr(" ".join(str(v).split())[:300])

    return DECIDE_PROMPT.format(
        task=q(task), step=q(step) if step else "none yet", queue=", ".join(q(t) for t in queue) or "nothing", heard=q(heard)
    )


def verdict(reply: str) -> tuple[str, str] | None:
    """(the kind, the answer text if any) from the model's reply, or None
    when it is none of the kinds."""
    s = (reply or "").strip().strip("`*\"' ")
    # A planner model may wrap its word as one of its own lines: done "later".
    s = re.sub(r"^(?:done|say)\b[\s:]*[\"'“]?", "", s, flags=re.I).rstrip("\"'” ")
    m = re.match(r"([A-Za-z]+)\b[\s:.,-]*(.*)", s, re.S)
    if m is None or m.group(1).lower() not in _VERDICTS:
        return None
    return m.group(1).lower(), " ".join(m.group(2).split())[:300]
