"""What the user pages tell people to say starts something.

A request said without the name is left alone when the sorting (flick/talk.py)
finds no command in it. A page that shows such a request as an example makes
Flick look deaf, so every quoted phrase on these pages goes through the
sorting here, the way a computer with a browser in front hears it.
"""

from __future__ import annotations

import asyncio
import re
from pathlib import Path

import pytest

from flick import talk
from flick.link import route
from test_hands_free_listening import make_session

ROOT = Path(__file__).resolve().parents[2]
README = (ROOT / "README.md").read_text(encoding="utf-8")
LINK = (ROOT / "docs" / "link.md").read_text(encoding="utf-8").split("## How it works\n")[0]
CARDS = (ROOT / "assets" / "source" / "cards.html").read_text(encoding="utf-8")

# In quotes on the page, and not a request to say.
NOT_SAID = {
    "Flick",  # Say "Flick" first
    "Not signed in",  # a message of the app
    "Sign emails with Best, Sam",  # typed in Settings
    "after that",  # the words that queue, explained
}


def quoted(text: str) -> list[str]:
    text = re.sub(r"^```.*?^```", "", text, flags=re.M | re.S)
    text = re.sub(r"<(?!/?b>|summary>)[^>]*>", "", text)  # attributes are no examples
    return [q for q in re.findall(r'"([^"\n]+)"', text) if q not in NOT_SAID]


def section(page: str, title: str) -> str:
    return re.search(rf"^### {re.escape(title)}\n(.*?)(?=^##)", page, re.M | re.S).group(1)


WHILE_IT_WORKS = section(README, "Talk while it works")
TAKE_OVER = section(README, "Stop it or take over")
WHEN_IDLE = quoted(README.replace(WHILE_IT_WORKS, "").replace(TAKE_OVER, "")) + quoted(LINK)


def test_the_examples_are_found():
    assert "Open Calculator and add 47 and 38" in WHEN_IDLE and "Scroll down" in WHEN_IDLE
    assert len(WHEN_IDLE) > 35 and len(quoted(WHILE_IT_WORKS)) == 5


@pytest.mark.parametrize("platform", ["macos", "windows"])
@pytest.mark.parametrize("words", WHEN_IDLE)
def test_an_example_starts_when_said(monkeypatch, words, platform):
    session, _ = make_session(monkeypatch, [])
    session.platform = platform
    monkeypatch.setattr(session, "in_browser", lambda: True)
    assert session.sorted_idle(words, playing=False).kind in ("start", "stop"), words


@pytest.mark.parametrize(
    "words, kind", list(zip(quoted(WHILE_IT_WORKS), ("stop", "change", "add", "later", "ask"), strict=True))
)
def test_an_example_for_a_running_task_does_what_the_page_says(words, kind):
    assert talk.sort_busy(words).kind == kind


def test_go_on_continues_after_the_user_took_over(monkeypatch):
    """For as long as the strip says Paused; with sound playing only by name."""
    words = quoted(TAKE_OVER)
    assert words == ["go on"]

    async def run():
        session, _ = make_session(monkeypatch, [])
        started = []

        async def start(text, **kw):
            started.append((text, kw.get("key")))

        session.start = start
        task = session.tasks.add("fill in the form", activate=True)
        try:
            session.paused = {"key": task.id, "mode": session.mode, "instant": False, "brain": None}
            session.status = "Paused"
            assert session.sorted_idle("go on", playing=False).kind == "resume"
            assert session.sorted_idle("go on", playing=True).kind == "ignore"
            assert session.sorted_idle("Flick, go on", playing=True).kind == "resume"
            await session.heard("go on")
            assert started == [("fill in the form", task.id)]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_the_words_on_the_pictures_would_be_heard_too():
    first = re.search(r"^const SAID = '([^']+)'", CARDS, re.M).group(1)
    assert talk.sort_idle(first).kind == "start"
    corrections = re.findall(r"heard\('([^']+)'", CARDS)
    assert corrections
    for words in corrections:
        assert talk.sort_busy(words).kind == "change", words


def test_the_link_examples_name_a_device_that_is_understood():
    kinds = [(w, "kind:" + k) for k, words in route.KIND_WORDS.items() for w in words]
    named = [q for q in quoted(LINK) if " on " in q]
    assert len(named) >= 3
    for words in named:
        assert route.split(words, kinds) is not None, words
