"""What a push-to-talk recording asks for, before anything is planned.

  heard_speech(pcm, rate)   False for silence: nothing is transcribed (or sent
                            to a cloud speech service) for a recording without
                            a single loud enough moment
  clean_transcript(text)    drops the non-speech tags speech-to-text writes for
                            noise ("[BLANK_AUDIO]", "(coughing)", "[gunshot]", "♪")
  is_stop(text)             True when the whole utterance is a stop word
                            ("stop", "arrête", "توقف" ...): the session stops
                            the running task instead of starting a new one
  continues(text)           True when the words stop mid-sentence ("8 plus 7
                            plus", "open Notes and", "add 3,"): always listening
                            waits longer for the rest before acting
  HeldSpeech                always listening: the pieces of one sentence said
                            with pauses, held until the user is done
  is_fragment(text)         True for a lone letter or filler sound ("S.", "uh"):
                            not an instruction, never planned or folded in
  is_new_instruction(text)  True when an utterance said over a running task
                            is a command of its own ("close Safari", "open
                            Mail"): it replaces that task instead of being
                            folded into it ("and faster", "the second one")

With no running task, stop words stand alone. During a task, task_stop also hears informal interruptions.
"""

from __future__ import annotations

import re
import unicodedata

from .vad import rms_dbfs

# Quieter than this in every 30 ms window: digital or near silence. Far below
# speech from any microphone (about -40 to -15 dBFS), so a quiet speaker
# still gets through; a noisy room does too and is left to the transcript check.
SILENCE_DBFS = -55.0
_WINDOW_S = 0.03


def heard_speech(pcm: bytes, rate: int) -> bool:
    step = max(2, int(rate * _WINDOW_S) * 2)
    return any(rms_dbfs(pcm[i : i + step]) > SILENCE_DBFS for i in range(0, len(pcm), step))


# [BLANK_AUDIO], [ Silence ], (coughs), (music), *laughs*, ♪ ... ♪
_TAGS = re.compile(r"\[[^\]]*\]|\([^)]*\)|\*[^*]*\*|[♪♫]+")


def clean_transcript(text: str) -> str:
    """The spoken words only; "" when the transcript holds nothing but noise tags."""
    words = _TAGS.sub(" ", text or "")
    if not any(unicodedata.category(ch)[0] in "LN" for ch in words):
        return ""
    return " ".join(words.split())


def _norm(text: str) -> str:
    """Lower case, no punctuation except ' and -, no combining marks (Arabic
    short vowels, decomposed accents), single spaces."""
    s = unicodedata.normalize("NFD", text.replace("’", "'").lower())
    s = "".join(
        " " if unicodedata.category(ch)[0] == "P" and ch not in "'-" else ch
        for ch in s
        if unicodedata.category(ch) != "Mn"
    )
    return " ".join(s.split()).strip(" '-")


_STOP_WORDS = {
    # English
    "stop",
    "stop it",
    "stop now",
    "stop that",
    "stop stop",
    "cancel",
    "cancel that",
    "cancel it",
    "abort",
    "halt",
    "never mind",
    "forget that",
    "forget it",
    "nevermind",
    "freeze",
    # Always listening: said over a task to end it
    "wait",
    "wait a second",
    "wait a moment",
    "hold on",
    # French
    "arrête",
    "arrete",
    "arrêtez",
    "arretez",
    "arrête-toi",
    "arrête toi",
    "arrête ça",
    "stoppe",
    "annule",
    "annuler",
    # Spanish, Portuguese
    "para",
    "pare",
    "detente",
    "alto",
    "cancela",
    "basta",
    "parar",
    # German
    "stopp",
    "abbrechen",
    "aufhören",
    "hör auf",
    # Arabic (with and without the article and hamza forms)
    "توقف",
    "وقف",
    "قف",
    "أوقف",
    "اوقف",
    "كفى",
    "إلغاء",
    "الغاء",
    "ألغ",
    "الغ",
    # Hindi, Chinese, Japanese, Korean, Russian
    "रुको",
    "बंद करो",
    "रुक जाओ",
    "停",
    "停止",
    "停下",
    "别动",
    "取消",
    "止めて",
    "やめて",
    "ストップ",
    "止まれ",
    "멈춰",
    "그만",
    "정지",
    "стоп",
    "остановись",
    "хватит",
    "отмена",
}
_STOP_WORDS = {_norm(w) for w in _STOP_WORDS}
_POLITE = r"hey|ok|okay|please|flick|s'il te plait|por favor|bitte|من فضلك"
_LEAD = re.compile(rf"^(?:(?:{_POLITE})\s+)+")
_TRAIL = re.compile(rf"(?:\s+(?:{_POLITE}))+$")


def is_stop(text: str) -> bool:
    s = _norm(clean_transcript(text))
    s = _TRAIL.sub("", _LEAD.sub("", s)).strip()
    if s in _STOP_WORDS:
        return True
    # "stop, stop" / "arrête arrête"
    parts = s.split()
    return len(parts) in (2, 3) and len(set(parts)) == 1 and parts[0] in _STOP_WORDS


# A false interruption is reversible. Keep the wider boundary strictly
# inside a running task, especially for the clipped single syllable "top".
_NEGATED = re.compile(r"\b(?:don't|dont|do not|not|never|shouldn't|shouldnt|won't|wont|can't|cant|without)\b")
_STOP_CUE = re.compile(r"\b(?:stop+|stob|stahp|enough|cut it out|quit (?:it|playing))\b")
_STOP_NOUN = re.compile(
    r"\b(?:a|an|the|my|your|another|next|last|first|nearest|second|final|bus|truck|train|pit|rest|"
    r"word|non|sign|button|full|each|every|one) +$"
)
_MENTION = re.compile(
    r"^(?:type|write|say|spell|dictate|enter|search|find|look up|go to|select|click|press|read|"
    r"add|insert|mark|show|copy|paste|print|rename|what|where|is|are|does|did)\b"
)
_FILL = (
    r"alright|all right|okay|ok|well|then|now|hey|hi|yo|oh|no|right|actually|just|please|flick|"
    r"bro|dude|man|thanks|already|um+|uh+|can you|could you|would you|you can|i said"
)
_FILL_START = re.compile(rf"^(?:(?:{_FILL}) +)+")
_FILL_END = re.compile(rf"(?: +(?:{_FILL}))+$")


def task_stop(text: str) -> bool:
    """A direct interruption, including informal or clipped speech over a task."""
    if is_stop(text):
        return True
    s = _norm(clean_transcript(text))
    if s == "top":
        return True
    if len(s.split()) > 12:
        return False
    # Preserve complete stop phrases in any supported language before
    # interpreting English negation (notably "never mind").
    body = _FILL_END.sub("", _FILL_START.sub("", s))
    # Stop can lose its final consonant in recognition. Only accept the
    # ambiguous sounds as a complete interruption, never as an object.
    if is_stop(body) or body in {"stuff", "stap", "stup"}:
        return True
    cue = _STOP_CUE.search(s)
    if not cue or _NEGATED.search(s[:cue.start()]) or _MENTION.match(body):
        return False
    # A message, media title or setting can contain the same words.
    before = _FILL_START.sub("", s[:cue.start()]).strip()
    if re.match(r"^(?:tell|email|message|text|reply|play|set) +", before) and before != "tell it to":
        return False
    if _STOP_NOUN.search(s[:cue.start()]):
        return False
    if re.match(r" (?:by|motion|sign|button|menu|watch|word|light|station)\b", s[cue.end():]):
        return False
    if cue[0] == "enough":
        # Keep "now" with its preposition before removing trailing fillers.
        phrase = re.sub(r"\benough for (?:now|today|tonight)\b", "enough", s)
        return _FILL_END.sub("", _FILL_START.sub("", phrase)) in {"enough", "that's enough", "that is enough"}
    return True


# Always listening (the Mac's detector ends an utterance after 0.7 s of quiet):
# words that stop mid-sentence wait this much longer for the rest, about 1.8 s
# of quiet in all once the next words take time to arrive.
CONTINUE_HOLD_S = 1.1
# The next piece starts within this of the last one ending: one instruction.
MERGE_S = 2.0
# However the pieces keep coming, a held sentence is acted on after this.
HOLD_MAX_S = 30.0

_NUMBER_WORDS = (
    "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen "
    "sixteen seventeen eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety hundred "
    "thousand million billion point"
).split()
_GOES_ON = re.compile(
    r"(?:[+\-−–×*/÷,]|\d|"
    r"\b(?:plus|minus|times|multiplied by|divided by|and|then|"
    + "|".join(_NUMBER_WORDS)
    + r"))$",
    re.IGNORECASE,
)


_ON_A_NUMBER = re.compile(r"(?:\d|\b(?:" + "|".join(w for w in _NUMBER_WORDS if w != "point") + r"))$", re.IGNORECASE)


def ends_on_number(text: str) -> bool:
    """The words end on a number ("work out 478 plus 356"): held a little
    longer like any sum that may go on, but as likely the whole request."""
    return bool(_ON_A_NUMBER.search(clean_transcript(text).rstrip(" .!?…").strip()))


def continues(text: str) -> bool:
    """The words end on an operator, "and", "then", a comma or a number: the
    user is most likely pausing inside a sentence, not done."""
    s = clean_transcript(text).rstrip(" .!?…").strip()
    return bool(s) and bool(_GOES_ON.search(s))


class HeldSpeech:
    """Always listening: the pieces of one sentence, before a task starts.

    A short pause ends an utterance on the Mac, so "open Calculator and type
    8 + 7 +" [pause] "6 + 4" [pause] "+ 2 + one" arrives as three. Each piece
    is added here; the sentence is ready once the user has been quiet long
    enough for what the words so far say (longer after "plus" or "and") and no
    piece that started within MERGE_S of the last is still being heard or
    transcribed. Times are monotonic seconds from the caller."""

    def __init__(self):
        self.parts: list[str] = []
        self.first = 0.0
        self.ended = 0.0  # when the newest piece's audio ended

    def __bool__(self):
        return bool(self.parts)

    def add(self, text: str, ended: float) -> None:
        if not self.parts:
            self.first = ended
        self.parts.append(" ".join(text.split()))
        self.ended = max(self.ended, ended)

    @property
    def text(self) -> str:
        return " ".join(p for p in self.parts if p)

    def hold(self) -> float:
        """Quiet needed after the newest piece, beyond the Mac's own end of speech."""
        return CONTINUE_HOLD_S if continues(self.text) else 0.0

    def ready(self, now: float, speaking_since: float | None = None, pending: bool = False) -> bool:
        """`speaking_since`: when the utterance being heard now began (None:
        quiet). `pending`: a later utterance ended and is being transcribed."""
        if not self.parts:
            return False
        if now - self.first >= HOLD_MAX_S:
            return True
        if pending:
            return False  # it ended before this was acted on: it joins
        if speaking_since is not None and speaking_since - self.ended <= MERGE_S:
            return False
        return now >= self.ended + self.hold()

    def take(self) -> str:
        text = self.text
        self.clear()
        return text

    def clear(self) -> None:
        self.parts.clear()
        self.first = self.ended = 0.0


# Said over a running task: an utterance that starts with one of these verbs
# (after "hey Flick", "okay", "now" ...) is a new command that replaces the
# task. Anything else ("faster", "the second one", "and also Mail", "no, the
# blue one") still goes into the running task. English only: other languages
# keep folding, and the prompt tells the model that the latest instruction
# replaces the task where they differ (brain/loop.py follow_up).
_COMMAND_VERBS = set(
    "open close quit exit launch start go search find google play pause resume show hide "
    "type write send reply forward click press select scroll switch create make delete remove call "
    "read tell turn set put take copy paste save download upload check log sign buy order book "
    "navigate visit watch compose email text message mute unmute minimize maximize zoom shut lock".split()
)
# Leading words that do not change what is asked, polite ones included (the
# same as instant._POLITE): "can you close Safari" is "close Safari", and
# replaces the running task like it.
_LEAD_FILLER = re.compile(
    r"^(?:(?:hey|hi|ok|okay|now|please|flick|so|alright|right|actually|instead"
    r"|bro|bruh|dude|man|yo|yaar|bhai|buddy|like|just|um+|uh+"
    r"|(?:can|could|would|will)\s+you|i\s+want\s+you\s+to|let'?s|let\s+us|go\s+ahead\s+and)\s+)+"
)
_ADDITIVE = re.compile(r"^(?:and|also|then|too|plus|but|after that|or|no|not|don't|dont)\b")
_FILLER_SOUNDS = {"uh", "um", "hm", "hmm", "er", "ah", "oh", "mm", "huh"}


def is_fragment(text: str) -> bool:
    """A lone letter or a filler sound: "S.", "uh", "hm". Never an instruction."""
    s = _norm(clean_transcript(text))
    return len(s.replace(" ", "")) <= 1 or s in _FILLER_SOUNDS


def is_stray_word(text: str) -> bool:
    """One word on its own ("Click.", "Okay", "Safari"), not a stop word or a
    yes or no. Said while a task runs it is noise far more often than an
    instruction: the recognizer turns a click, a cough or a word from the
    speakers into one word, and folded into the task it made the model ask
    "What would you like me to click?". Polite lead words do not count."""
    if is_stop(text) or confirm_answer(text) is not None:
        return False
    s = _LEAD_FILLER.sub("", _norm(clean_transcript(text)) + " ").strip()
    return len(s.split()) <= 1 and not is_stop(s) and confirm_answer(s) is None


_CLOSE_VERBS = {"close", "quit", "exit", "shut"}


def is_close_request(text: str) -> bool:
    """The instruction is to close or quit something ("close Safari", "can
    you quit Calculator"). Such a task ends once that one close ran: it never
    goes on to close the next window or tab (brain/loop.py)."""
    s = _norm(clean_transcript(text or ""))
    s = _LEAD_FILLER.sub("", s)
    words = s.split()
    return bool(words) and words[0] in _CLOSE_VERBS


def is_new_instruction(text: str) -> bool:
    """A command of its own, said while a task runs ("close Safari", "now
    open Mail"): it replaces that task. Additions, corrections and anything
    that is not a verb-led command stay with the running task."""
    s = _norm(clean_transcript(text))
    if _ADDITIVE.match(s):
        return False
    words = _LEAD_FILLER.sub("", s).split()
    # "open" or "close" alone is too little to replace a task.
    return len(words) >= 2 and words[0] in _COMMAND_VERBS


# An answer to the confirmation on screen, said aloud (always listening): the
# whole utterance is a plain yes or no, optionally with "please" or naming
# the action ("yes, close it"). Anything longer is not an answer.
_YES = re.compile(
    r"^(?:yes|yeah|yep|yup|sure|ok|okay|confirm|confirmed|approve|approved|do it|go ahead|go for it)"
    r"(?:\s+(?:please|do it|go ahead|thanks|thank you|(?:close|quit|delete|send|remove|buy|pay|sign out of|do) (?:it|that|them)))*$"
)
_NO = re.compile(
    r"^(?:no|nope|nah|cancel|cancel it|cancel that|don't|dont|do not|don't do it|don't do that|do not do that"
    r"|never mind|nevermind|no thanks|no thank you|deny|denied)(?:\s+(?:please|thanks|thank you))*$"
)


def confirm_answer(text: str) -> bool | None:
    """True for a clear yes, False for a clear no, None for anything else."""
    said = _norm(clean_transcript(text or ""))
    for s in (said, _TRAIL.sub("", _LEAD.sub("", said))):  # "okay" alone, "hey Flick, yes please"
        if _YES.match(s):
            return True
        if _NO.match(s):
            return False
    return None
