"""One microphone mode (docs/talk.md): the first clause starts while the
user still speaks and never runs twice, every utterance is sorted,
and listening never waits for the planner."""

import asyncio
import json
import time
from types import SimpleNamespace

import pytest
from test_early_stt import quiet, voiced
from test_hands_free_listening import busy, make_session, settle
from test_server import client, send

from flick import talk
from flick.server import session as session_module
from flick.server.session import HEADER


# ------------------------------------------------------------------ clauses
@pytest.mark.parametrize(
    "text, head, tail",
    [
        ("open Safari, search for mechanical keyboards", "open Safari", "search for mechanical keyboards"),
        ("Open Safari. Search for mechanical keyboards.", "Open Safari", "Search for mechanical keyboards."),
        ("open Safari and search for cats", "open Safari", "search for cats"),
        ("open Safari then scroll down", "open Safari", "scroll down"),
        ("open example.com, then scroll down", "open example.com", "then scroll down"),
        ("Okay, open Safari and close it", "Okay, open Safari", "close it"),
        ("open Safari, no, Chrome", "open Safari", "no, Chrome"),
    ],
)
def test_the_first_clause_and_what_follows(text, head, tail):
    assert talk.first_clause(text) == (head, tail)


@pytest.mark.parametrize("text", ["open Safari", "search for mechanical keyboards", "Okay, open Safari", "3.5 plus 2"])
def test_one_clause_is_not_cut(text):
    assert talk.first_clause(text) is None


@pytest.mark.parametrize(
    "text",
    [
        "open Safari, search for",  # the next clause has begun
        "open Safari and search",
        "open Ledger and add 47 and 38",
        "open Canvas and draw a line",
        "Open Safari. Search for mechanical",
    ],
)
def test_a_first_clause_may_run_once_another_has_begun(text):
    assert talk.early_clause(text) is not None


@pytest.mark.parametrize(
    "text",
    [
        "open Safari",  # nothing after it yet: "open Safari settings" may follow
        "open Safari,",
        "open Safari, no",  # about to be taken back
        "open Safari, no, Chrome",
        "open Safari, actually",
        "open Safari, wait",
        "open Safari and Chrome",  # what follows is no request of its own
        "open Safari and",
        "stop, open Safari",
    ],
)
def test_a_first_clause_that_may_still_change_waits(text):
    assert talk.early_clause(text) is None


def same_as(words):
    return lambda clause: talk.said(clause) == words


@pytest.mark.parametrize(
    "final, rest",
    [
        ("open Safari, search for mechanical keyboards", "search for mechanical keyboards"),
        ("Open Safari. Search for mechanical keyboards.", "Search for mechanical keyboards."),
        ("Open Safari and then search for mechanical keyboards", "search for mechanical keyboards"),
        ("Open Safari search for mechanical keyboards", "search for mechanical keyboards"),  # no comma in the end
        ("Open Safari.", ""),
        ("open safari", ""),
    ],
)
def test_the_clause_that_ran_is_not_in_what_is_left(final, rest):
    assert talk.rest_after(final, same_as("open safari")) == rest


def test_final_words_that_do_not_begin_with_the_clause_are_new():
    assert talk.rest_after("hope and sorry, search for keyboards", same_as("open safari")) is None


@pytest.mark.parametrize(
    "clause, rest, meant",
    [
        ("open Safari", "no, Chrome", "open Chrome"),
        ("open Safari", "no wait, Chrome", "open Chrome"),
        ("open Safari", "actually Google Chrome", "open Google Chrome"),
        ("open Safari", "I meant Chrome", "open Chrome"),
        ("open Safari", "not Safari, Chrome", "open Chrome"),
        ("can you open Safari", "no, Chrome", "can you open Chrome"),
        ("open Safari", "no, close it", "close it"),  # a command of its own stands as it is
    ],
)
def test_a_correction_becomes_the_request_it_means(clause, rest, meant):
    assert talk.corrected(clause, talk.correction(rest)) == meant


def test_a_sentence_with_a_correction_in_it():
    assert talk.resolve("open Safari, no, Chrome") == "open Chrome"
    assert talk.resolve("open Safari, search for keyboards") == "open Safari, search for keyboards"
    assert talk.correction("search for keyboards") is None


# ------------------------------------------------------------------ sorting
@pytest.mark.parametrize(
    "text, kind, carries",
    [
        ("stop", "stop", ""),
        ("wait", "stop", ""),
        ("hold on", "stop", ""),
        ("Flick, stop", "stop", ""),
        ("no, the blue one", "change", "no, the blue one"),
        ("actually use Chrome", "change", "actually use Chrome"),
        ("not that one", "change", "not that one"),
        ("don't click that", "change", "don't click that"),
        ("and pick the lo-fi one", "add", "and pick the lo-fi one"),
        ("also the second tab", "add", "also the second tab"),
        ("the second one", "add", "the second one"),
        ("faster please", "add", "faster please"),
        ("after that, open Mail", "later", "open Mail"),
        ("when you're done can you close the tab", "later", "close the tab"),
        ("afterwards check my calendar", "later", "check my calendar"),
        ("and then after that open Notes", "later", "open Notes"),
        ("open Mail", "command", "open Mail"),
        ("can you close Safari", "command", "can you close Safari"),
        ("what are you doing", "ask", "what are you doing"),
        ("are you done", "ask", "are you done"),
        ("how long will this take", "ask", "how long will this take"),
        ("Click.", "add", "Click."),
        ("uh", "ignore", ""),
        ("is that what he said", "unsure", None),
        ("Flick, hurry up", "unsure", "hurry up"),
        ("I think the meeting went well and nobody complained about it", "unsure", None),
        (" ".join(["word"] * 40), "unsure", None),
    ],
)
def test_said_while_a_task_runs(text, kind, carries):
    s = talk.sort_busy(text)
    assert s.kind == kind
    if carries is not None:
        assert s.text == carries


@pytest.mark.parametrize(
    "text, carries",
    [
        ("open Safari", "open Safari"),
        ("can you open my downloads folder", "can you open my downloads folder"),
        ("okay now close this tab", "okay now close this tab"),
        ("please summarize this", "please summarize this"),
        ("hey Flick what time is it", "what time is it"),
        ("Flick, I need a table of these numbers", "I need a table of these numbers"),
        ("open Safari, no, Chrome", "open Chrome"),
    ],
)
def test_a_request_starts_when_nothing_runs(text, carries):
    s = talk.sort_idle(text)
    assert (s.kind, s.text) == ("start", carries)



def test_after_that_with_nothing_running_is_the_request():
    """Live: the task ended while "After that, open Chess." was being said."""
    assert talk.sort_idle("After that, open Chess.") == talk.Sorted("start", "open Chess", "a request")
    assert talk.sort_idle("After that we went home and nobody said a word.").kind == "start"


@pytest.mark.parametrize(
    "text",
    [
        "what time is it",  # not said to Flick
        "so I told him we would be there by nine",
        "yeah exactly",
        "that was a great game last night",
        "make sure you subscribe to the channel",
        "check out the link in the description",
        "take a look at what happened next",
        "I opened the door and he was gone",
        "S.",
        " ".join(["open"] + ["word"] * 40),  # a long stretch of talk, even verb first
    ],
)
def test_every_utterance_starts(text):
    assert talk.sort_idle(text).kind == "start"


@pytest.mark.parametrize("text", ["yeah", "Okay.", "thanks", "OK"])
def test_acknowledgment_only_counts_after_a_question(text):
    assert talk.sort_idle(text).kind == "ignore"
    assert talk.sort_idle(text, awaiting=True).kind == "start"


def test_the_name_alone_is_a_greeting():
    assert talk.sort_idle("hey Flick").kind == "start"
    assert talk.sort_busy("Flick").text == "Flick"


@pytest.mark.parametrize(
    "reply, kind, answer",
    [
        ("later", "later", ""),
        ("Replace.", "replace", ""),
        ("**add**", "add", ""),
        ('done "later"', "later", ""),  # wrapped as a planner line
        ('say "answer: still typing the query"', "answer", "still typing the query"),
        ("answer: on the second step, about a minute", "answer", "on the second step, about a minute"),
    ],
)
def test_the_model_verdict(reply, kind, answer):
    assert talk.verdict(reply) == (kind, answer)


def test_a_reply_that_is_no_verdict():
    assert talk.verdict("I think the user wants") is None and talk.verdict("") is None


# ------------------------------------------------------------------ the session
def talking(monkeypatch, heard=()):
    session, events = make_session(monkeypatch, heard)
    session.capabilities |= {"talk.transcript", "talk.continuous"}
    started = []

    async def start(text, **kw):
        started.append(text)

    session.start = start
    return session, events, started


def finals(events):
    return [(e["data"]["text"], e["data"].get("decision")) for e in events if e["type"] == "live.transcript"]


def run_task(session, title="search for X", **planning):
    """A planner task in flight (its turn takes 10 s)."""
    task = session.tasks.add(title, activate=True)
    session.current = task.id
    session.planning = SimpleNamespace(said=[], **planning)
    session.job = asyncio.create_task(asyncio.sleep(10))
    return task


def test_the_first_clause_starts_before_the_sentence_ends_and_never_twice(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        try:
            await session.on_words("open", None)
            await session.on_words("open Safari", None)
            assert started == [], "nothing after it yet: it may go on (open Safari settings)"
            await session.on_words("open Safari, search", None)
            assert started == ["open Safari"], "the same clause in two transcripts in a row, and another has begun"
            await session.on_words("open Safari, search for mechanical", None)
            await session.on_words("Open Safari. Search for mechanical keyboards", None)
            assert started == ["open Safari"]
            ran, session.early_run = session.early_run, None
            # The finished utterance, written a little differently.
            await session.heard("Open Safari. Search for mechanical keyboards.", ran=ran)
            await settle(session)
            assert started == ["open Safari", "Search for mechanical keyboards."]
            assert finals(events)[-1] == ("Open Safari. Search for mechanical keyboards.", "start")
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize(
    "final, then",
    [
        ("open safari search for mechanical keyboards", ["search for mechanical keyboards"]),
        ("Open Safari.", []),
        ("Open Safari, no, Chrome.", ["open Chrome"]),
        ("Open Safari and then scroll down", ["scroll down"]),
    ],
)
def test_what_is_left_of_the_sentence_follows_once(monkeypatch, final, then):
    async def run():
        session, _, started = talking(monkeypatch)
        try:
            await session.on_words("open Safari, search for", None, paused=True)
            assert started == ["open Safari"]
            ran, session.early_run = session.early_run, None
            await session.heard(final, ran=ran)
            await settle(session)
            assert started == ["open Safari", *then]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize(
    "words",
    [
        "close Safari, open Mail",  # hard to undo: waits for the end of the sentence
        "quit Mail and open Safari",
        "delete this file, open Safari",
        "search for mechanical, open Safari",  # its words can still change
        "send it, open Safari",
        "so yesterday I went, open Safari",  # not a request at its start
    ],
)
def test_only_an_instant_command_that_is_easy_to_undo_starts_early(monkeypatch, words):
    async def run():
        session, _, started = talking(monkeypatch)
        try:
            await session.on_words(words, None)
            await session.on_words(words, None, paused=True)
            assert started == []
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_clause_read_differently_each_time_does_not_start(monkeypatch):
    async def run():
        session, _, started = talking(monkeypatch)
        try:
            await session.on_words("open Safari", None)
            await session.on_words("open Safari settings, then scroll", None)
            assert started == [], "the first reading was of something else"
            await session.on_words("open Mail, search for", None)
            assert started == []
            await session.on_words("open Mail, search for invoices", None)
            assert started == ["open Mail"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_nothing_starts_early_over_a_running_task_or_for_an_older_client(monkeypatch):
    async def run():
        session, _, started = talking(monkeypatch)
        run_task(session)
        try:
            await session.on_words("open Safari, search for", None, paused=True)
            assert started == []
            session.job.cancel()
            session.job = None
            session.capabilities.discard("talk.continuous")
            await session.on_words("open Safari, search for", None, paused=True)
            assert started == []
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_even_a_minute_of_talk_reaches_the_planner(monkeypatch):
    talk_heard = [
        "so I was telling him about the game last night and he would not believe it",
        "yeah exactly that is what I said",
        "and then the second half started and everything changed",
        "make sure you subscribe to the channel and check out the link below",
        "open the window, it is hot in here",  # a command in form, in the middle of talk
        "what time is it over there right now",
        "I opened the door and nobody was there at all which was strange",
        "anyway call me when you land",
        "okay",
        " ".join(["and"] + ["word"] * 45),
    ]

    async def run():
        session, events, started = talking(monkeypatch)
        try:
            for text in talk_heard:
                await session.heard(text)
                await settle(session)
            assert started == [line for line in talk_heard if line != "okay"]
            assert [d for _, d in finals(events)].count("ignore") == 1
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_while_the_computer_plays_sound_only_the_name_starts_something():
    """A video says sentences too, and Flick cannot tell that voice from the
    user's: with sound playing, an idle Flick wants its name."""
    for words in ["open Safari", "Open the door.", "scroll down", "can you search for shoes", "hello"]:
        assert talk.sort_idle(words, playing=True).kind == "ignore", words
        assert talk.sort_idle(words).kind == "start", "without playback: " + words
    assert talk.sort_idle("Flick, open Safari", playing=True) == talk.Sorted("start", "open Safari", "said to Flick")
    assert talk.sort_idle("stop", playing=True).kind == "stop"
    assert talk.sort_idle("yes", playing=True, awaiting=True).kind == "start"


def test_a_video_playing_starts_nothing_and_stop_and_the_name_still_work(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        session.state["sound_playing"] = True
        try:
            assert session.early_candidate("open Safari, search for shoes") is None
            await session.heard("open Safari")
            await session.heard("Open the door, it is hot in here.")
            await settle(session)
            assert started == [] and [d for _, d in finals(events)] == ["ignore", "ignore"]
            await session.heard("Flick, open Safari")
            await settle(session)
            assert started == ["open Safari"]
            await session.heard("No, Chrome.")
            await settle(session)
            assert started == ["open Safari"], "the video may have said it"
            # Over a running task "stop" stops, whatever plays.
            run_task(session, follow_up=lambda text, kind: None)
            job = session.job
            await session.heard("stop")
            await asyncio.sleep(0.05)
            assert job.cancelled()
            # Quiet again: as before.
            session.state.pop("sound_playing")
            await session.heard("open Mail")
            await settle(session)
            assert started[-1] == "open Mail"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def hints(events):
    return [e["data"].get("hint") for e in events if e["type"] == "live.transcript" and e["data"].get("final")]


def test_a_clear_request_left_alone_for_sound_is_shown_with_how_to_say_it(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        session.state["sound_playing"] = True
        try:
            # A client that does not say it takes the hint gets none.
            await session.heard("Open Chess.")
            assert hints(events) == [None]
            events.clear()
            session.capabilities |= {"talk.hint"}
            await session.heard("Open Chess.")
            await session.heard("I told him we would come on Friday, and then it rained the whole day.")
            await session.heard("Okay.")
            await session.heard("Flick, open Chess.")
            await settle(session)
            assert started == ["open Chess."]
            # Both utterances would start in quiet surroundings.
            assert hints(events) == ["name", "name", None, None]
            assert [d for _, d in finals(events)][:3] == ["ignore"] * 3
            # With no sound nothing is left alone, so nothing is hinted.
            session.state.pop("sound_playing")
            await session.heard("Open Mail.")
            await session.heard("He never called back, did he, after all that talk about the house.")
            assert hints(events)[4:] == [None, None]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_sound_while_the_words_were_said_counts_though_it_has_stopped(monkeypatch):
    """A clip that says "open Safari" and ends: by the time the words are
    transcribed the client reports quiet again, and it still starts nothing."""

    async def run():
        session, events, started = talking(monkeypatch)
        try:
            now = time.monotonic()
            # Sound was reported in the middle of the utterance, quiet since.
            session.sound_at = now - 1.0
            assert session.sound_during(now - 2.0)
            session.capabilities |= {"talk.hint"}
            await session.heard("Open Safari.", sound=session.sound_during(now - 2.0))
            await settle(session)
            assert started == [] and hints(events) == ["name"]
            # An alert that ended well before he spoke holds nothing up.
            session.sound_at = now - 3.0
            assert not session.sound_during(now - 2.0)
            await session.heard("Open Safari.", sound=session.sound_during(now - 2.0))
            await settle(session)
            assert started == ["Open Safari."]
            # Never reported: quiet.
            session.sound_at = None
            assert not session.sound_during(now)
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_the_client_state_marks_when_sound_was_last_playing(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        try:
            await session.receive(json.dumps({"type": "client.state", "data": {"sound_playing": False}}))
            assert session.sound_at is None
            before = time.monotonic()
            await session.receive(json.dumps({"type": "client.state", "data": {"sound_playing": True}}))
            assert session.sound_at is not None and session.sound_at >= before
            at = session.sound_at
            await session.receive(json.dumps({"type": "client.state", "data": {"sound_playing": False}}))
            assert session.sound_at == at and not session.sound_playing()
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_flick_own_voice_starts_nothing_but_stop_still_stops(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        try:
            await session.heard("open Safari", echo=True)
            await settle(session)
            assert started == [] and finals(events)[-1] == ("open Safari", "ignore")
            run_task(session)
            job = session.job
            await session.heard("stop", echo=True)
            assert job.cancelled() or job.cancelling()
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_said_over_a_task_by_rule(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        joined, said = [], []
        task = run_task(session, follow_up=lambda text, kind: joined.append((kind, text)))
        job = session.job
        try:
            await session.heard("and pick the lo-fi one")
            await session.heard("no, the blue one")
            await session.heard("Click.")
            await session.heard("that is what I told her on the phone")
            await decided(session)  # no model answer defaults to add
            assert joined == [("add", "and pick the lo-fi one"), ("change", "no, the blue one"),
                              ("add", "Click."), ("add", "that is what I told her on the phone")]
            await session.heard("after that, open Mail")
            queued = [t for t in session.tasks.list() if t.status == "queued"]
            assert [t.title for t in queued] == ["open Mail"] and session.later == [queued[0].id]
            await session.heard("what are you doing")
            said = [e["data"]["text"] for e in events if e["type"] == "say"]
            assert said == ["Still working on: search for X."]
            assert not job.done() and session.current == task.id, "the task was never held up or replaced"
            assert started == []
            assert [d for _, d in finals(events)] == ["add", "change", "add", "add", "later", "answer"]
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_typed_after_that_joins_the_queue_like_the_spoken_one(monkeypatch):
    """Found on Windows: typed over a running task, "after that, open Mail"
    was folded into that task and never queued."""

    async def run(mic_on):
        session, events, started = talking(monkeypatch)
        if not mic_on:
            session.capabilities = set(session.capabilities) - {"talk.continuous"}
        joined = []
        task = run_task(session, follow_up=lambda text, kind="latest": joined.append(text))
        job = session.job
        try:
            await session.take_over("After that, open Mail.")
            queued = [t for t in session.tasks.list() if t.status == "queued"]
            assert [t.title for t in queued] == ["open Mail"] and session.later == [queued[0].id]
            assert joined == [] and not session.sentence, "not folded into the running task, not held as a new one"
            assert not job.done() and session.current == task.id and started == []
        finally:
            job.cancel()
            await session.close()

    async def idle():
        session, events, started = talking(monkeypatch)
        try:
            await session.take_over("After that, open Mail.")
            assert started == ["open Mail"] and session.later == [], "nothing runs: it is the request itself"
        finally:
            await session.close()

    for mic_on in (True, False):
        asyncio.run(asyncio.wait_for(run(mic_on), 5))
    asyncio.run(asyncio.wait_for(idle(), 5))


class Decider:
    """The model that sorts: answers `reply` after `delay` seconds."""

    def __init__(self, reply, delay=0.0):
        self.reply, self.delay, self.prompts = reply, delay, []

    async def stream(self, messages, **kw):
        self.prompts.append(messages[-1].content)
        await asyncio.sleep(self.delay)
        yield self.reply


async def decided(session):
    while session.deciding:
        await asyncio.sleep(0.01)


def test_a_command_over_a_task_is_sorted_by_a_model_beside_it(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        task = run_task(session, follow_up=lambda text, kind: None)
        job = session.job
        session.decider_model = Decider("later", delay=0.2)
        try:
            t0 = time.monotonic()
            await session.heard("open Mail")
            assert time.monotonic() - t0 < 0.1, "hearing does not wait for the model"
            assert session.deciding and not job.done()
            await decided(session)
            assert [t.title for t in session.tasks.list() if t.status == "queued"] == ["open Mail"]
            assert "'search for X'" in session.decider_model.prompts[0] and "'open Mail'" in session.decider_model.prompts[0]
            assert not job.done() and session.current == task.id
            assert finals(events)[-1] == ("open Mail", "later")
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_command_joins_the_task_when_the_model_does_not_answer(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "DECIDE_S", 0.1)
        session, events, started = talking(monkeypatch)
        run_task(session, follow_up=lambda text, kind: None)
        job = session.job
        session.planning_next = None
        session.decider_model = Decider("later", delay=5)
        try:
            await session.heard("open Mail")
            await decided(session)
            await settle(session)
            assert not job.done() and started == []
            assert finals(events)[-1] == ("open Mail", "add")
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_correction_is_of_the_utterance_still_being_sorted(monkeypatch):
    """ "Open example.com." "No, wikipedia.org." over a task, while the first
    is with the model: example.com never opens, and the task is not told."""

    async def run():
        session, events, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append((text, kind)))
        job = session.job
        session.planning_next = None
        session.decider_model = Decider("replace", delay=0.3)
        try:
            await session.heard("Open example.com.")
            first = session.undecided[0]
            await session.heard("No, wikipedia.org.")
            await asyncio.sleep(0)
            assert first.cancelled() or first.cancelling()
            await decided(session)
            await settle(session)
            assert joined == [], "the running task did not take the correction"
            assert started == ["Open wikipedia.org"]
            assert ("No, wikipedia.org.", "change") in finals(events)
            assert "'Open wikipedia.org'" in session.decider_model.prompts[-1]
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_taking_back_the_utterance_still_being_sorted_drops_it(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append(text))
        job = session.job
        session.decider_model = Decider("replace", delay=0.3)
        try:
            await session.heard("Open example.com.")
            await session.heard("No.")
            await decided(session)
            await asyncio.sleep(0.4)
            assert started == [] and joined == [] and not job.done()
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_command_over_an_instant_command_needs_no_model(monkeypatch):
    async def run():
        session, events, started = talking(monkeypatch)
        task = session.tasks.add("scroll down", activate=True)
        session.current = task.id
        session.job = asyncio.create_task(asyncio.sleep(0.2))  # no planner: an instant command
        session.decider_model = Decider("ignore")
        try:
            await session.heard("open Mail")
            assert not session.deciding and session.decider_model.prompts == []
            assert finals(events)[-1] == ("open Mail", "replace")
            await session.job
            await settle(session)
            assert started == ["open Mail"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_correction_just_after_the_request_ran(monkeypatch):
    """ "Open Safari." It opens. "No, Chrome.": open Chrome, not nothing."""

    async def run():
        session, events, started = talking(monkeypatch)
        try:
            await session.heard("open Safari")
            await settle(session)
            await session.heard("No, Chrome.")
            await settle(session)
            assert started == ["open Safari", "open Chrome"]
            monkeypatch.setattr(session_module, "CORRECT_S", 0.0)
            await session.heard("No, Firefox.")
            await settle(session)
            assert started == ["open Safari", "open Chrome", "No, Firefox."]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_what_was_said_for_afterwards_may_be_an_instant_command(monkeypatch):
    """ "After that, scroll down" took a model turn (8.7 s live): a queued
    task is tried as an instant command like any other request."""

    async def run():
        session, _ = make_session(monkeypatch, ())
        ran = []
        session.start_instant = lambda text, intent, mode=None, decider=None, user=False, key=None: ran.append(
            (text, intent.kind, key)
        )
        try:
            t = session.tasks.add("scroll down", activate=False)
            await session.start(t.title, key=t.id, user=True, queued=True)
            assert ran == [("scroll down", "scroll", t.id)]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_the_status_line_ends_in_one_full_stop(monkeypatch):
    async def run():
        session, _, _ = talking(monkeypatch)
        run_task(session, title="Open the calculator.")
        try:
            assert session.status_line() == "Still working on: Open the calculator."
        finally:
            session.job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_unresolved_speech_reaches_the_running_planner(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "DECIDE_S", 0.1)
        session, events, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append(text))
        job = session.job
        session.decider_model = Decider("add", delay=5)
        try:
            await session.heard("I think the meeting went well and nobody complained about it")
            await decided(session)
            assert not job.done() and joined == ["I think the meeting went well and nobody complained about it"] and not started
            assert finals(events)[-1][1] == "add"
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_what_was_said_for_afterwards_starts_when_the_task_ends(monkeypatch):
    async def run():
        session, _, _ = talking(monkeypatch)
        started = []

        async def start(text, **kw):
            started.append((text, kw.get("key")))

        session.start = start
        task = session.tasks.add("search for X", activate=True)
        session.current = task.id
        session.planning = SimpleNamespace(said=[], follow_up=lambda text, kind: None)

        async def work():
            await asyncio.sleep(0.2)
            session.tasks.done(task.id)
            session.current = session.planning = None

        session.job = asyncio.create_task(work())
        session.watch_job()
        try:
            await session.heard("after that, open Mail")
            assert started == []
            queued = session.later[0]
            await session.job
            while busy(session.later_job) or not started:
                await asyncio.sleep(0.01)
            assert started == [("open Mail", queued)] and session.later == []
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("words", ["stop", "never mind", "forget that", "Forget it."])
def test_the_words_that_stop_and_drop_the_queue(words):
    assert talk.sort_busy(words).kind == "stop" and talk.sort_idle(words).kind == "stop"


def test_a_correction_keeps_what_was_queued_for_afterwards(monkeypatch):
    async def run():
        session, _, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append((text, kind)))
        job = session.job
        try:
            await session.heard("after that, open Mail")
            queued = list(session.later)
            await session.heard("no, open wikipedia instead")
            assert joined == [("no, open wikipedia instead", "change")]
            assert session.later == queued and session.tasks.get(queued[0]).status == "queued"
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_name_just_after_queueing_corrects_what_was_queued(monkeypatch):
    """Live: "Open Dictionary." was queued by the model a moment before "No,
    Chess." arrived, and the correction went to the running task instead."""

    async def run():
        session, events, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append((text, kind)))
        job = session.job
        try:
            await session.heard("after that, open Dictionary")
            first = session.later[0]
            await session.heard("No, Chess.")
            assert joined == [], "the running task is left alone"
            assert [session.tasks.get(k).title for k in session.later] == ["open Chess"]
            assert first in session.stopped and finals(events)[-1] == ("No, Chess.", "later")
            # A correction that is a command of its own is for the running task.
            await session.heard("no, make the first number twenty")
            assert joined == [("no, make the first number twenty", "change")]
            assert [session.tasks.get(k).title for k in session.later] == ["open Chess"]
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_the_planner_neither_sees_nor_takes_up_what_waits_for_afterwards(monkeypatch):
    """Live: the planner activated the queued task itself and opened the app
    twice. A task said for afterwards starts by itself (run_later)."""

    async def run():
        session, _, _ = talking(monkeypatch)
        run_task(session, follow_up=lambda text, kind: None)
        job = session.job
        try:
            await session.heard("after that, open Chess")
            queued = session.later[0]
            b = session.brain(planning=False)
            assert "open Chess" not in b.tasks.summary(without=b.waiting_tasks())
            assert "open Chess" in b.tasks.summary()
            b._task_cmd(SimpleNamespace(args={"op": "activate", "id": queued}))
            assert session.tasks.get(queued).status == "queued" and "starts by itself" in b.feedback[-1]
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_stop_drops_what_was_queued_for_afterwards(monkeypatch):
    async def run():
        session, _, started = talking(monkeypatch)
        run_task(session, follow_up=lambda text, kind: None)
        job = session.job
        session.watch_job()
        try:
            await session.heard("after that, open Mail")
            assert session.later
            was = session.later[0]
            await session.heard("stop")
            await asyncio.sleep(0.1)
            assert job.cancelled() and session.later == [] and started == []
            # Shown as stopped: "queued" always means it will still run.
            assert not [t for t in session.tasks.list() if t.status == "queued"]
            assert was in session.stopped
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_an_older_client_is_sorted_as_before(monkeypatch):
    async def run():
        session, events = make_session(monkeypatch, ["so I told him we would be there by nine"])
        started = []

        async def start(text, **kw):
            started.append(text)

        session.start = start
        session.capabilities.add("talk.transcript")
        try:
            await session.receive(HEADER.pack(2, 0.6, 1) + b"\x00\x20" * 2400)
            await session.receive(json.dumps({"type": "input.audio.end", "data": {"hands_free": True}}))
            await settle(session)
            assert started == ["so I told him we would be there by nine"]
            assert all("decision" not in e["data"] for e in events if e["type"] == "live.transcript")
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


# ------------------------------------------------------------------ three loops
class SlowPlanner:
    """A planner whose every call takes five seconds."""

    name = "fake:slow"
    supports_images = True
    supports_audio_in = False

    def __init__(self):
        self.calls = 0
        self.cancelled = 0

    async def stream(self, messages, **kw):
        self.calls += 1
        try:
            await asyncio.sleep(5)
        except asyncio.CancelledError:
            self.cancelled += 1
            raise
        yield "done"


class WordsSTT:
    """Speech to text that hears one more word of `words` per 0.4 s of sound."""

    def __init__(self):
        self.words = "and also pick the second result in the list please".split()

    async def transcribe(self, pcm, rate):
        n = max(1, round(len(pcm) / rate / 2 / 0.4))
        return " ".join(self.words[:n])


def test_words_keep_appearing_and_stop_acts_at_once_while_the_planner_is_slow(monkeypatch):
    stt = WordsSTT()
    planner = SlowPlanner()
    monkeypatch.setattr("flick.server.session.make_stt", lambda *a, **kw: stt)
    monkeypatch.setattr("flick.server.session.get_provider", lambda *a, **kw: planner)

    async def speak(ws, *chunks, seq=1):
        for chunk in chunks:
            for i in range(0, len(chunk), 960):
                await ws.send(HEADER.pack(2, 0, seq) + chunk[i : i + 960])
                seq += 1
            await asyncio.sleep(0.02)
        return seq

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            s.capabilities |= {"talk.transcript", "talk.continuous"}
            got, stopped_at = [], []

            async def read():
                while True:
                    e = json.loads(await ws.recv())
                    got.append((time.monotonic(), e))
                    if e["type"] == "computer.label.updated" and e["data"]["label"] == "Paused":
                        stopped_at.append(time.monotonic())

            reader = asyncio.create_task(read())
            try:
                await send(ws, "input.text.append", text="tidy up the page I am looking at")
                while planner.calls == 0:
                    await asyncio.sleep(0.01)
                job = s.job
                # He speaks for three seconds while the planner is still in its call.
                t0 = time.monotonic()
                seq = await speak(ws, *[voiced(200) for _ in range(15)])
                partials = [
                    (t - t0, e["data"]["text"])
                    for t, e in got
                    if e["type"] == "live.transcript" and not e["data"].get("final")
                ]
                assert len(partials) >= 3, partials
                assert len({text for _, text in partials}) >= 3, "the words grow while the planner is busy"
                assert planner.calls == 1 and not job.done(), "the planner is still in the same call"
                await send(ws, "input.audio.end", hands_free=True)
                await asyncio.sleep(0.1)

                # "stop", while the same call is still in flight.
                stt.words = ["stop"]
                recognised = []
                transcribe = stt.transcribe

                async def timed(pcm, rate):
                    text = await transcribe(pcm, rate)
                    recognised.append(time.monotonic())
                    return text

                stt.transcribe = timed
                await speak(ws, voiced(400), quiet(400), seq=seq)
                async with asyncio.timeout(2):
                    while not stopped_at:
                        await asyncio.sleep(0.005)
                return recognised[0], stopped_at[0], job, planner, s.turn_busy()
            finally:
                reader.cancel()

    recognised, stopped, job, planner, still_busy = asyncio.run(asyncio.wait_for(run(), 20))
    assert stopped - recognised < 0.3, f"stop took {stopped - recognised:.3f} s after it was recognised"
    assert job.cancelled() and planner.cancelled == 1, "the planning call in flight was cancelled"
    assert not still_busy


# ------------------------------------------- what ran before and after the user's words
def test_the_planner_sees_which_commands_ran_before_and_after_a_correction():
    """Live: "No, make the first number twenty" came after 16 presses. The
    planner saw the last 12 commands, so not the digits typed first, and
    nothing said where the correction fell: it finished the old sum, redid
    it with 20, and then did all of it once more (51 commands for 19)."""
    from flick.brain.prompt import build_context
    from flick.types import Frame

    frame = Frame(b"\xff\xd8jpeg", 1280, 800, 0.0)
    before = [f'press #{i} "b{i}" (ok)' for i in range(16)]
    after = [f'press #{i} "a{i}" (ok)' for i in range(22)]
    said = [(16, "No, make the first number 20.")]

    def ctx(confirmed, said=None):
        return build_context(
            task="t", frame=frame, turn=3, max_turns=40, held="none", confirmed=confirmed, feedback=[], said=said
        )

    c = ctx(before + after, said)
    mark = "[here the user said: 'No, make the first number 20.']"
    assert 'press #0 "b0" (ok)' in c, "the first steps of the task are shown, not only the last 12"
    assert c.index('press #15 "b15" (ok)') < c.index(mark) < c.index('press #0 "a0" (ok)')
    assert c.index(mark) < c.index('press #21 "a21" (ok)')
    assert "Commands after the words were planned with them and have run: never run those again." in c
    # Right after the words, with nothing run since: everything shown ran before them.
    c = ctx(before, said)
    assert c.index('press #0 "b0" (ok)') < c.index(mark) and c.rstrip().count(mark) == 1
    # Nobody spoke: the list is as short as before.
    quiet = ctx(before + after)
    assert 'press #0 "b0" (ok)' not in quiet and "the user said" not in quiet
    assert "Confirmed commands: " + "; ".join((before + after)[-12:]) in quiet
    # A very long task: the newest commands, and how many are left out.
    long = ctx(before * 5 + after, [(80, "and one more")])
    assert "(42 earlier commands of this task ran and are not shown)" in long
    assert "[here the user said: 'and one more']" in long


def test_words_said_more_than_sixty_commands_ago_stay_in_the_prompt():
    """A long task: the place of the words has scrolled out of the list.
    The words stay, in front of the commands shown, which all ran after
    them, and the planner is told that earlier commands are not shown."""
    from flick.brain.prompt import SAID_COMMANDS, build_context
    from flick.types import Frame

    frame = Frame(b"\xff\xd8jpeg", 1280, 800, 0.0)
    before = [f'press #{i} "b{i}" (ok)' for i in range(10)]
    after = [f'press #{i} "a{i}" (ok)' for i in range(SAID_COMMANDS + 15)]
    c = build_context(
        task="t", frame=frame, turn=9, max_turns=40, held="none", confirmed=before + after, feedback=[],
        said=[(10, "No, make the first number 20."), (40, "and add 100 at the end")],
    )
    line = next(l for l in c.splitlines() if l.startswith("Confirmed commands, in order"))
    assert "(25 earlier commands of this task ran and are not shown)" in line
    first = "[before the commands shown here the user said: 'No, make the first number 20.']"
    assert first in line and line.index(first) < line.index('press #15 "a15" (ok)')
    assert 'press #14 "a14" (ok)' not in line and '"b9"' not in line
    # Words whose place is still in the list are marked there.
    here = "[here the user said: 'and add 100 at the end']"
    assert line.index('press #29 "a29" (ok)') < line.index(here) < line.index('press #30 "a30" (ok)')
    assert line.count("the user said") == 2 and line.rstrip().endswith(f'press #{SAID_COMMANDS + 14} "a{SAID_COMMANDS + 14}" (ok)')
    assert "never run those again" in c


def test_a_correction_said_mid_task_is_marked_in_the_next_prompt_after_what_ran_before_it():
    """Through the loop: the turn after a correction shows the command that
    ran before the words, then the words; the turn after that also shows
    what ran since, after the mark."""
    import asyncio

    from test_brain import _clicks
    from test_steer import _brain, _prompt

    brain, backend = _brain(["click 100 200\n", 30.0, "click 300 400\n"], "click 500 600\n", 'done "ok"\n')

    async def main():
        async def speak():
            while _clicks(backend) < 1:
                await asyncio.sleep(0.01)
            brain.follow_up("no, the other one", "change")

        speaker = asyncio.create_task(speak())
        result = await brain.run("press the button")
        await speaker
        return result

    result = asyncio.run(main())
    assert result.status != "error", result.error
    calls = [_prompt(c) for c in brain.provider.calls]
    mark = "[here the user said: 'no, the other one']"
    assert mark not in calls[0]
    assert calls[1].index("click 100 200") < calls[1].index(mark)
    assert "click 500 600" not in calls[1]
    assert calls[2].index("click 100 200") < calls[2].index(mark) < calls[2].index("click 500 600")
    assert brain.said_at == [(1, "no, the other one")], "one command had run when the words reached a prompt"


def test_the_run_log_says_why_idle_words_were_left_alone(monkeypatch):
    """Two live runs left "Open Chess." alone and the log could not say
    whether another app's sound was the reason."""

    async def run():
        session, events, started = talking(monkeypatch)
        logged = []

        class Log:
            def event(self, name, **kw):
                logged.append((name, kw))

            def close(self):
                pass

        session.telemetry = Log()
        session.state["sound_playing"] = True
        try:
            await session.heard("Open Chess.")
            await session.heard("Flick, open Chess.")
        finally:
            await session.close()
        sorts = [kw for name, kw in logged if name == "talk_sorted"]
        assert (sorts[0]["kind"], sorts[0]["why"]) == ("ignore", "the computer is playing sound")
        assert sorts[1]["kind"] == "start"

    asyncio.run(asyncio.wait_for(run(), 5))


# ---------------------------------------------------------- go on after a pause
def pausing(monkeypatch):
    """A session whose user task is in flight, and the starts that follow."""
    session, events, _ = talking(monkeypatch)
    started = []

    async def start(text, **kw):
        started.append((text, kw))
        await session.label("Thinking")

    session.start = start
    task = run_task(session, "add 47 and 38 in Calculator", confirmed=["open Calculator (ok)", 'press #4 "4" (ok)'])
    session.user_tasks.add(task.id)
    return session, events, started, task


@pytest.mark.parametrize("words", ["go on", "Go on.", "Continue.", "carry on", "Keep going.", "Okay, go on.", "Flick, go on"])
def test_go_on_continues_the_task_the_user_paused(monkeypatch, words):
    async def run():
        session, events, started, task = pausing(monkeypatch)
        try:
            await session.stop()  # the user's mouse or a key: the strip says "Paused. Say or type go on"
            assert session.status == "Paused" and session.resumable()["key"] == task.id
            # Much later than an answer counts (ANSWER_S): the strip still says it.
            monkeypatch.setattr(time, "monotonic", lambda at=time.monotonic(): at + 90)
            await session.heard(words)
            assert finals(events)[-1][1] == "start"
            (text, kw), = started
            assert text == "add 47 and 38 in Calculator" and kw["key"] == task.id and kw["user"] is True
            assert kw["resume"].confirmed == ["open Calculator (ok)", 'press #4 "4" (ok)'], "the paused run itself"
            assert session.paused is None
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_the_run_that_goes_on_takes_over_what_the_paused_one_ran():
    """Live: told only in a hint that Calculator had been opened, the model
    wrote done "478 + 356 = 834." without pressing a key, and nothing traced
    the number back, because the new run had entered nothing."""
    from flick.brain.loop import Brain

    old = SimpleNamespace(
        confirmed=['open "Calculator" (ok)', 'press #11 "4" (ok)'],
        transcript=["No, make the first number 20."],
        said_at=[(1, "No, make the first number 20.")],
        _entered="4",
        _tried=True,
        _arrows_landed=False,
    )
    new = SimpleNamespace(feedback=[], confirmed=[], transcript=[], heard=0, said_at=[], _entered="", _tried=False)
    Brain.carries_on(new, old)
    assert new.confirmed == old.confirmed and new.confirmed is not old.confirmed
    assert new.transcript == old.transcript and new.heard == 1 and new.said_at == old.said_at
    assert new._entered == "4" and new._tried and new._want_picture
    assert "said to go on" in new.feedback[0] and "Do not start over" in new.feedback[0]


def test_typed_go_on_continues_too(monkeypatch):
    async def run():
        session, _, started, task = pausing(monkeypatch)
        try:
            await session.stop()
            await session.take_over("go on")
            assert [(t, kw.get("key")) for t, kw in started] == [("add 47 and 38 in Calculator", task.id)]
            # With nothing paused it is typed text like any other.
            session.job = None
            await session.label("Listening")
            await session.take_over("go on")
            assert started[-1] == ("go on", {"user": True})
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("words", ["stop", "Never mind."])
def test_stop_or_never_mind_ends_a_paused_task(monkeypatch, words):
    async def run():
        session, events, started, _ = pausing(monkeypatch)
        try:
            await session.stop()
            await session.heard(words)
            assert session.paused is None and session.status == "Listening"
            await session.heard("go on")
            await settle(session)
            assert started == [("go on", {"user": True, "spoken": True})]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_new_request_after_a_pause_starts_as_usual_and_go_on_starts_a_new_request_after_it(monkeypatch):
    async def run():
        session, events, started, _ = pausing(monkeypatch)
        try:
            await session.stop()
            await session.heard("open Mail")
            await settle(session)
            assert [(t, kw.get("key")) for t, kw in started] == [("open Mail", None)]
            assert session.paused is None  # the strip moved on
            session.job = None
            await session.label("Listening")
            await session.heard("go on")
            await settle(session)
            assert started[-1] == ("go on", {"user": True, "spoken": True})
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_go_on_without_a_pause_is_a_request_but_sound_still_needs_the_name(monkeypatch):
    async def run():
        session, events, started, task = pausing(monkeypatch)
        session.capabilities |= {"talk.hint"}
        try:
            # Nothing was ever paused.
            assert talk.sort_idle("go on").kind == "start"
            await session.stop()
            # While the computer plays sound a video may have said it: only with the name.
            session.state["sound_playing"] = True
            await session.heard("go on")
            assert started == [] and finals(events)[-1][1] == "ignore" and hints(events)[-1] == "name"
            assert session.resumable() is not None, "still paused"
            await session.heard("Flick, go on")
            assert [kw.get("key") for _, kw in started] == [task.id]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_only_a_task_the_user_started_is_continued(monkeypatch):
    async def run():
        session, events, started, task = pausing(monkeypatch)
        session.user_tasks.discard(task.id)  # a model-made or delegated task
        try:
            await session.stop()
            assert session.resumable() is None
            await session.heard("go on")
            await settle(session)
            assert started == [("go on", {"user": True, "spoken": True})]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_after_ten_minutes_the_line_goes_and_only_the_name_or_typing_continues(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "PAUSED_S", 0.05)
        session, events, started, task = pausing(monkeypatch)
        try:
            await session.stop()
            assert session.status == "Paused"
            await asyncio.sleep(0.15)
            assert session.status == "Listening" and session.paused is None
            assert [e["data"]["label"] for e in events if e["type"] == "computer.label.updated"][-1] == "Listening"
            assert session.sorted_idle("go on").kind == "start"  # never resumes the old task
            await session.heard("Flick, go on")
            assert [(t, kw["key"]) for t, kw in started] == [("add 47 and 38 in Calculator", task.id)]
            assert session.shelved is None
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_after_the_line_has_gone_typed_go_on_continues_and_a_new_task_or_stop_ends_it(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "PAUSED_S", 0.05)
        session, _, started, task = pausing(monkeypatch)
        try:
            await session.stop()
            await asyncio.sleep(0.15)
            await session.take_over("go on")
            assert [kw.get("key") for _, kw in started] == [task.id]
            # Paused again, the line gone again, then "never mind": over for good.
            session.job = None
            run_task(session, "add 47 and 38 in Calculator", confirmed=[])
            session.user_tasks.add(session.current)
            await session.stop()
            await asyncio.sleep(0.15)
            assert session.shelved is not None
            await session.heard("Never mind.")
            assert session.shelved is None
            await session.heard("Flick, go on")
            await settle(session)
            assert started[-1] == ("go on", {"user": True, "spoken": True}), "nothing to continue: the words themselves"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_a_pause_that_was_gone_on_with_keeps_its_line_no_timer_left(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "PAUSED_S", 0.2)
        session, _, started, task = pausing(monkeypatch)
        try:
            await session.stop()
            await session.heard("go on")
            assert len(started) == 1 and session.pause_timer is None
            await asyncio.sleep(0.3)
            assert session.status == "Thinking", "the old timer must not put the label back"
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


@pytest.mark.parametrize("words", [
    "Pass me the salt.", "Stack the files for tomorrow", "Increase the counter twice and then decrease it once.",
    "We should scroll down later", "Was that the last one?", "Unbelievable", "close this tap",
    "Select the whole paragraph and make it bold", "you set the table", "Tonight " + "I kept thinking " * 15 + "about it.",
])
def test_finished_speech_keeps_the_actual_words(monkeypatch, words):
    session, _, _ = talking(monkeypatch)
    result = session.sorted_idle(session.as_request(words))
    assert (result.kind, result.text) == ("start", words)


@pytest.mark.parametrize("response, answered", [('done "I cannot hand you physical objects."', True),
                                                ("SCREEN", False), ('click "Salt"', False)])
def test_answer_without_screen_or_fall_back_to_planning(monkeypatch, response, answered):
    async def run():
        session, events, started = talking(monkeypatch)
        session.decider_model = Decider(response)
        try:
            await session.heard("Pass me the salt.")
            await settle(session)
            assert started == ([] if answered else ["Pass me the salt."])
            assert len(session.decider_model.prompts) == 1
            assert "Pass me the salt." in session.decider_model.prompts[0]
            assert [e["data"]["text"] for e in events if e["type"] == "say"] == (
                ["I cannot hand you physical objects."] if answered else []
            )
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))


def test_text_reply_timeout_is_separate_and_logs_no_transcript(monkeypatch):
    async def run():
        session, _, _ = talking(monkeypatch)
        session.decider_model = Decider("SCREEN", delay=1)
        assert session_module.QUICK_REPLY_S == 7 and session_module.DECIDE_S == 4
        monkeypatch.setattr(session_module, "QUICK_REPLY_S", 0.01)
        messages = []
        monkeypatch.setattr(session_module, "log", messages.append)
        try:
            assert not await session.quick_reply("Pass me a private note.")
            assert len(messages) == 1 and "timed out" in messages[0] and "private" not in messages[0]
        finally:
            await session.close()
    asyncio.run(run())
