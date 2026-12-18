"""One microphone mode (docs/talk.md): the first clause starts while the
user still speaks and never runs twice, every utterance is sorted, talk that
is not for Flick starts nothing, and listening never waits for the planner."""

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
        ("Click.", "ignore", ""),
        ("uh", "ignore", ""),
        ("is that what he said", "ignore", ""),
        ("Flick, hurry up", "unsure", "hurry up"),
        ("I think the meeting went well and nobody complained about it", "unsure", None),
        (" ".join(["word"] * 40), "ignore", ""),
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
    assert talk.sort_idle("After that we went home and nobody said a word.").kind == "ignore"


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
def test_talk_starts_nothing(text):
    assert talk.sort_idle(text).kind == "ignore"


def test_a_command_in_the_middle_of_talk_needs_the_name():
    assert talk.sort_idle("open the door", since_talk=2.0).kind == "ignore"
    assert talk.sort_idle("Flick, open Safari", since_talk=2.0).kind == "start"
    assert talk.sort_idle("open Safari", since_talk=talk.TALK_QUIET_S + 1).kind == "start"


def test_an_answer_counts_after_flick_asked():
    assert talk.sort_idle("the second one").kind == "ignore"
    assert talk.sort_idle("the second one", awaiting=True).kind == "start"


def test_what_flick_knows_without_a_model_starts():
    assert talk.sort_idle("good morning", knows=lambda t: True).kind == "start"
    assert talk.sort_idle("good morning").kind == "ignore"


def test_the_name_alone_waits():
    assert talk.sort_idle("hey Flick").kind == "wait"


@pytest.mark.parametrize(
    "reply, kind, answer",
    [
        ("later", "later", ""),
        ("Replace.", "replace", ""),
        ("**ignore**", "ignore", ""),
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


def test_a_minute_of_talk_starts_nothing(monkeypatch):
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
            assert started == []
            assert not session.sentence and not session.tasks.list()
            assert {d for _, d in finals(events)} == {"ignore"}
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


def test_while_the_computer_plays_sound_only_the_name_starts_something():
    """A video says sentences too, and Flick cannot tell that voice from the
    user's: with sound playing, an idle Flick wants its name."""
    for words in ["open Safari", "Open the door.", "scroll down", "can you search for shoes", "hello"]:
        assert talk.sort_idle(words, playing=True, knows=lambda t: True).kind == "ignore", words
        assert talk.sort_idle(words, knows=lambda t: True).kind == "start", "a quiet room is as before: " + words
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
            session.talk_ended = None  # and long enough after the talk that was ignored
            await session.heard("open Mail")
            await settle(session)
            assert started[-1] == "open Mail"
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
            await decided(session)  # no rule settles it and no model answers: ignored
            assert joined == [("add", "and pick the lo-fi one"), ("change", "no, the blue one")]
            await session.heard("after that, open Mail")
            queued = [t for t in session.tasks.list() if t.status == "queued"]
            assert [t.title for t in queued] == ["open Mail"] and session.later == [queued[0].id]
            await session.heard("what are you doing")
            said = [e["data"]["text"] for e in events if e["type"] == "say"]
            assert said == ["Still working on: search for X."]
            assert not job.done() and session.current == task.id, "the task was never held up or replaced"
            assert started == []
            assert [d for _, d in finals(events)] == ["add", "change", "ignore", "ignore", "later", "answer"]
        finally:
            job.cancel()
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 5))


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


def test_a_command_replaces_the_task_when_the_model_does_not_answer(monkeypatch):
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
            assert job.cancelled()
            assert started == ["open Mail"]
            assert finals(events)[-1] == ("open Mail", "replace")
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
            assert started == ["open Safari", "open Chrome"], "long after, it corrects nothing"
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


def test_talk_the_model_cannot_place_is_ignored(monkeypatch):
    async def run():
        monkeypatch.setattr(session_module, "DECIDE_S", 0.1)
        session, events, started = talking(monkeypatch)
        joined = []
        run_task(session, follow_up=lambda text, kind: joined.append(text))
        job = session.job
        session.decider_model = Decider("add", delay=5)  # too slow: the default for talk is to ignore it
        try:
            await session.heard("I think the meeting went well and nobody complained about it")
            await decided(session)
            assert not job.done() and joined == [] and started == []
            assert finals(events)[-1][1] == "ignore"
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
