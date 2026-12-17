"""Always listening: a new command said over a running task replaces it.

Live on the Mac the owner said "Scroll down and keep scrolling", then "Close
Safari". The second utterance was folded into the scroll task as a follow-up;
the model ran `open "Safari"` and went back to scrolling. Now a verb-led
command of its own stops the running task and starts as a new one, while
additions ("and also ...", "the second one") still go into the running task,
and a lone letter ("S.") is dropped.
"""

import asyncio
from types import SimpleNamespace

import pytest

from flick.audio.utterance import is_fragment, is_new_instruction, is_stray_word
from flick.server.session import failure_message
from test_hands_free_listening import errors, make_session, settle, utterance


@pytest.mark.parametrize(
    "text",
    ["Close Safari.", "close safari", "Hey Flick, close Safari.", "now open Mail please", "quit Notes", "search for 23 wallets"],
)
def test_commands_of_their_own(text):
    assert is_new_instruction(text)


@pytest.mark.parametrize(
    "text",
    ["and also open Mail", "no, the second one", "faster", "the blue one", "It was the party.", "Thank you.", "open", "S."],
)
def test_additions_and_chatter_are_not_new_commands(text):
    assert not is_new_instruction(text)


@pytest.mark.parametrize("text", ["S.", "uh", "  hm ", "k"])
def test_fragments(text):
    assert is_fragment(text)


@pytest.mark.parametrize("text", ["Hi flick", "open", "ok", "停止"])
def test_not_fragments(text):
    assert not is_fragment(text)


def _running(session, title):
    """A planner task that runs until cancelled, like a scroll loop."""
    folded = []
    task = session.tasks.add(title, activate=True)
    session.current = task.id
    session.planning = SimpleNamespace(follow_up=folded.append)
    session.job = asyncio.create_task(asyncio.sleep(30))
    return task, folded


def test_close_safari_over_a_scroll_task_stops_it_and_starts_anew(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["Close Safari."])
        started = []

        async def start(text, **kw):
            assert not session.turn_busy(), "the old task is stopped first"
            started.append(text)

        session.start = start
        task, folded = _running(session, "Scroll down and keep scrolling")
        old_job = session.job
        try:
            await utterance(session)
            await settle(session)
            assert folded == [], "never folded into the scroll task"
            assert old_job.cancelled()
            assert started == ["Close Safari."]
            assert "Replaced by: Close Safari." in session.tasks.notes(task.id)
            assert not errors(events)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_an_addition_still_joins_the_running_task(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["and also the second page"])
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        _, folded = _running(session, "Scroll down and keep scrolling")
        try:
            await utterance(session)
            await settle(session)
            assert folded == ["and also the second page"]
            assert not started and not session.job.done()
        finally:
            session.job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_a_lone_letter_is_neither_folded_nor_planned(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["S.", "S."])
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        _, folded = _running(session, "Scroll down")
        try:
            await utterance(session)
            await settle(session)
            assert folded == [] and not started
            session.job.cancel()
            await asyncio.sleep(0)
            await utterance(session, seq=2)
            await settle(session)
            assert not started, "no task asks 'What would you like?' for a lone letter"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_a_stalled_run_says_why_it_stopped():
    result = SimpleNamespace(
        status="stuck",
        summary="Stopped: scroll changed nothing on screen 5 turns in a row, also after trying another way",
        error="x",
        turns=5,
    )
    assert failure_message(result).startswith("Stopped: scroll changed nothing")
    other = SimpleNamespace(status="stuck", summary="", error='typed "secret"', turns=3)
    assert "secret" not in failure_message(other)


@pytest.mark.parametrize(
    "text",
    ["Can you close Safari?", "could you please open Mail", "Let's open YouTube.", "let us quit Notes",
     "go ahead and search for shoes", "I want you to open Notes", "please, can you scroll down"],
)
def test_polite_commands_replace_the_task_like_plain_ones(text):
    # Live: "Can you close Safari?" over a scroll task was folded into it.
    assert is_new_instruction(text)


@pytest.mark.parametrize("text", ["can you", "let's", "could you please"])
def test_polite_words_alone_are_not_a_new_command(text):
    assert not is_new_instruction(text)


def test_a_replaced_task_halts_the_client_before_the_new_one_starts(monkeypatch):
    # Review: replace_task stopped without telling the client, so keys the old
    # task held and lines it had queued could reach the new task.
    async def run():
        session, events = make_session(monkeypatch, ["Close Safari."])
        seen = []

        async def start(text, **kw):
            seen.append((set(session.held), [e["data"].get("label") for e in events if e["type"] == "computer.label.updated"]))

        session.start = start
        _running(session, "Scroll down and keep scrolling")
        session.held = {"shift"}
        try:
            await utterance(session)
            await settle(session)
            held, labels = seen[0]
            assert held == set(), "the brain forgets what the old task held"
            assert labels and labels[-1] == "Listening", "the client is told to let go and drop its queue"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


@pytest.mark.parametrize("text", ["Click.", "Safari", "please click", "Hey, down.", "dude"])
def test_stray_words(text):
    assert is_stray_word(text)


@pytest.mark.parametrize("text", ["stop", "yes", "okay", "no", "close Safari", "and the next one"])
def test_not_stray_words(text):
    assert not is_stray_word(text)


def test_a_stray_word_over_a_running_task_is_dropped(monkeypatch):
    # Live: "Click." heard twice while Safari opened was folded into the task,
    # and the model asked "What would you like me to click?".
    async def run():
        session, events = make_session(monkeypatch, ["Click."])
        started = []
        session.start = lambda text, **kw: started.append(text) or asyncio.sleep(0)
        _, folded = _running(session, "Open Safari")
        try:
            await utterance(session)
            await settle(session)
            assert folded == [] and not started
            assert not session.job.done()
        finally:
            session.job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_a_lone_word_with_nothing_running_still_starts_a_task(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["Click."])
        started = []

        async def start(text, **kw):
            started.append(text)

        session.start = start
        try:
            await utterance(session)
            await settle(session)
            assert started == ["Click."]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))
