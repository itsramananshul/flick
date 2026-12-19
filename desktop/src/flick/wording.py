"""The telling words of a request or a name, to compare the two."""

from __future__ import annotations

import re

_WORD = re.compile(r"[^\W_]+")
_STOP = frozenset(
    "a an the this that these those it its them my your our me you i we of to in on at as is are be do does with for and or "
    "from into by please can could would want now then some any one all make let get put go here there so just up out".split()
)


def stem(word: str) -> str:
    w = word.casefold()
    for end in ("ing", "ies", "es", "s", "ed"):
        if len(w) > len(end) + 3 and w.endswith(end) and not w.endswith("ss"):
            return w[: -len(end)] + ("y" if end == "ies" else "")
    return w[:-1] if len(w) > 4 and w.endswith("e") else w


def words(text: str) -> list[str]:
    """The telling words of `text`, shortened so "sharing" finds "Share"."""
    out: list[str] = []
    for w in _WORD.findall(text):
        if w.casefold() not in _STOP and (s := stem(w)) not in out:
            out.append(s)
    return out


MAX_ANSWER = 8000


def display_answer(text: str) -> str:
    """Keep paragraphs and indentation. Omit a word that crosses the limit."""
    if len(text) <= MAX_ANSWER:
        return text
    prefix = text[:MAX_ANSWER - 1]
    if not text[len(prefix)].isspace():
        prefix = re.sub(r"\S+$", "", prefix)
    return prefix.rstrip() + "…"
