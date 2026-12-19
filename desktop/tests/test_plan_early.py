"""Planning a spoken request before its recording has ended (plan_early).

The model is asked as soon as the early transcript is ready; its reply is
held until the finished recording says the same words. No TCP, model or OS
input.
"""

import asyncio
import json

import pytest

from test_early_stt import CountingSTT, quiet, voiced
from test_server import HEADER, client, send, until

from flick.providers.fake import FakeProvider
from flick.providers.held import HeldProvider
from flick.tasks import TaskStore


class Asked(FakeProvider):
    """Counts the requests it gets and when; answers each with one `done`."""

    def __init__(self, delay=0.0):
        super().__init__(script='done "ok"\n')
        self.asked_at, self.delay, self.closed = [], delay, 0

    async def stream(self, messages, **kw):
        self.asked_at.append(asyncio.get_running_loop().time())
        try:
            await asyncio.sleep(self.delay)
            async for chunk in super().stream(messages, **kw):
                yield chunk
        finally:
            self.closed += 1


class Changing(CountingSTT):
    """Hears more each time it is asked, like a recording that went on."""

    def __init__(self, *texts):
        super().__init__()
        self.texts = list(texts)

    async def transcribe(self, pcm, rate):
        self.calls.append(len(pcm))
        return self.texts[min(len(self.calls), len(self.texts)) - 1]


def setup(monkeypatch, stt, provider):
    monkeypatch.setattr("flick.server.session.make_stt", lambda *a, **kw: stt)
    monkeypatch.setattr("flick.server.session.get_provider", lambda *a, **kw: provider)


async def speak(ws, *chunks, seq=1):
    for chunk in chunks:
        for i in range(0, len(chunk), 960):
            await ws.send(HEADER.pack(2, 0, seq) + chunk[i : i + 960])
            seq += 1
    return seq


async def quiet_client(ws, wait=0.2):
    seen = []
    while True:
        try:
            seen.append(json.loads(await asyncio.wait_for(ws.recv(), wait))["type"])
        except TimeoutError:
            return seen


async def settled(model, closed=1):
    """Until `model` has finished its `closed`-th reply."""
    async with asyncio.timeout(3):
        while model.closed < closed:
            await asyncio.sleep(0.01)


ACTING = {"task.updated", "computer.commands", "confirm.request", "computer.label.updated", "say"}


def test_the_model_is_asked_before_the_recording_ends_and_nothing_shows_until_it_does(monkeypatch):
    stt, model = CountingSTT(text="tidy up this page for me"), Asked()
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            seen = await quiet_client(ws)
            # Asked already, with the reply held: no task, label, line or word.
            spec = s.spec
            assert len(model.asked_at) == 1 and spec is not None and spec.provider.asked
            assert not ACTING & set(seen), seen
            assert s.job is None and not s.tasks.list() and s.current is None
            released = asyncio.get_running_loop().time()
            await send(ws, "input.audio.end")
            await until(ws, "task.updated", title="tidy up this page for me")
            await settled(model)
            # That one request was the plan, and its reply came through.
            assert model.asked_at[0] < released and len(model.asked_at) == 1 and model.closed == 1
            assert s.spec is None and len(stt.calls) == 1 and spec.used
            assert [t.id for t in s.tasks.list()] == [spec.task_id]
            await s.stop()

    asyncio.run(run())


def test_going_on_talking_drops_the_early_plan_unseen(monkeypatch):
    stt = Changing("delete this", "delete this word from the title")
    model = Asked(delay=5)
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            seq = await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.1)
            assert len(model.asked_at) == 1 and s.spec is not None
            await speak(ws, voiced(400), seq=seq)
            await asyncio.sleep(0.1)
            assert s.spec is None and model.closed == 1  # the request was cancelled
            assert not ACTING & set(await quiet_client(ws)) and not s.tasks.list()
            model.delay = 0
            await send(ws, "input.audio.end")
            await until(ws, "task.updated", title="delete this word from the title")
            await settled(model, 2)
            assert len(model.asked_at) == 2
            await s.stop()

    asyncio.run(run())


def test_other_words_at_the_end_are_planned_afresh(monkeypatch):
    """The early transcript stood, but what start() gets is not those words
    (typed meanwhile): the early plan is dropped, never reused."""
    stt, model = CountingSTT(text="tidy up this page for me"), Asked()
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.1)
            spec = s.spec
            assert spec is not None
            await s.start("summarize this page", user=True)
            await settled(model, 2)
            assert spec.task.cancelled() and not spec.used and len(model.asked_at) == 2
            assert [t.title for t in s.tasks.list()] == ["summarize this page"]
            await s.stop()

    asyncio.run(run())


def test_stop_drops_the_early_plan(monkeypatch):
    stt, model = CountingSTT(text="tidy up this page for me"), Asked(delay=5)
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.1)
            spec = s.spec
            assert spec is not None
            await s.stop()
            assert s.spec is None and spec.task.done() and model.closed == 1 and not s.tasks.list()

    asyncio.run(run())


@pytest.mark.parametrize(
    "heard",
    [
        "scroll down",  # an instant command runs at once anyway
        "stop",  # never a request
        "open the settings and",  # half a sentence: more is coming
        "um",  # a filler sound
    ],
)
def test_only_a_whole_request_for_the_model_is_planned_early(monkeypatch, heard):
    stt, model = CountingSTT(text=heard), Asked()
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.15)
            assert s.spec is None and not model.asked_at

    asyncio.run(run())


def test_plan_early_off_waits_for_the_end(monkeypatch):
    stt, model = CountingSTT(text="tidy up this page for me"), Asked()
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early, s.cfg.plan_early = "on", "off"
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.15)
            assert s.spec is None and not model.asked_at
            await send(ws, "input.audio.end")
            await until(ws, "task.updated", title="tidy up this page for me")
            await settled(model)
            assert len(model.asked_at) == 1
            await s.stop()

    asyncio.run(run())


def test_nothing_is_planned_early_while_a_task_runs(monkeypatch):
    stt, model = CountingSTT(text="tidy up this page for me"), Asked(delay=1)
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await s.start("summarize this page", user=True)
            await asyncio.sleep(0.05)
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.15)
            assert s.spec is None and len(model.asked_at) == 1
            await s.stop()

    asyncio.run(run())


def test_an_unclaimed_early_plan_is_dropped_after_a_while(monkeypatch):
    stt, model = CountingSTT(text="tidy up this page for me"), Asked(delay=5)
    setup(monkeypatch, stt, model)
    monkeypatch.setattr("flick.server.session.SPECULATION_MAX_S", 0.1)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            await asyncio.sleep(0.4)
            assert s.spec is None and model.closed == 1

    asyncio.run(run())


# ------------------------------------------------------------------ the parts
def test_a_held_reply_comes_out_only_after_commit():
    async def run():
        held = HeldProvider(FakeProvider(script='say "hi"\ndone "ok"\n'))
        got = []

        async def read():
            async for chunk in held.stream([]):
                got.append(str(chunk))

        job = asyncio.create_task(read())
        await asyncio.sleep(0.1)
        assert held.asked and got == []
        held.commit.set()
        await job
        assert "".join(got) == 'say "hi"\ndone "ok"\n'
        assert held.name == held.inner.name  # everything else is the wrapped provider's

    asyncio.run(run())


def test_a_held_error_is_raised_after_commit_like_any_other():
    class Broken(FakeProvider):
        async def stream(self, messages, **kw):
            raise RuntimeError("HTTP 500")
            yield ""

    async def run():
        held = HeldProvider(Broken())
        held.commit.set()
        with pytest.raises(RuntimeError):
            async for _ in held.stream([]):
                pass
        held = HeldProvider(Broken())
        loop = asyncio.get_running_loop()
        loop.call_later(0.05, held.commit.set)
        with pytest.raises(RuntimeError):
            async for _ in held.stream([]):
                pass

    asyncio.run(run())


def test_a_preview_of_the_task_list_has_the_new_task_under_its_coming_id():
    store = TaskStore()
    store.add("first", activate=True)
    store.note("a note")
    task_id = store.reserve_id()
    copy = store.preview("second", task_id)
    assert copy.summary() == f"#1 [queued] first\n#{task_id} [active] second"
    assert store.summary() == "#1 [active] first"  # the copy is its own
    assert store.add("second", activate=True, task_id=task_id).id == task_id
    assert store.summary() == copy.summary()

    ids = iter(range(40, 50))
    shared = TaskStore(next_id=lambda: next(ids))
    assert shared.reserve_id() == 40 and shared.add("x").id == 41  # a reserved id is never given out again


def test_a_request_that_ends_on_a_number_is_planned_while_it_is_held_for_more(monkeypatch):
    """ "Add 47 and 38" may go on ("... and 12"), so it is held a little
    longer; the model is asked meanwhile and the reply kept back."""
    stt, model = CountingSTT(text="tidy this up and work out 478 plus 356"), Asked()
    setup(monkeypatch, stt, model)

    async def run():
        async with client() as (ws, s):
            s.cfg.stt_early = "on"
            await speak(ws, voiced(600), quiet(400))
            seen = await quiet_client(ws)
            assert s.spec is not None and len(model.asked_at) == 1
            assert not ACTING & set(seen), seen
            await s.stop()

    asyncio.run(run())


def test_early_open_plans_only_the_rest_and_drops_it_on_correction(monkeypatch):
    model = Asked()
    setup(monkeypatch, CountingSTT(), model)

    async def run():
        async with client(capabilities=["talk.continuous"]) as (ws, s):
            s.early_run = (s.clause_key("open Ledger"), "open Ledger")
            s.early_ready("Open Ledger and add 47 and 38")
            await asyncio.sleep(0.1)
            assert s.spec is not None and s.spec.text == "add 47 and 38"
            assert len(model.asked_at) == 1 and not ACTING.intersection(await quiet_client(ws))
            assert await s.claim_spec("add 47 and 39", True) is None
            s.early_ready("Open Calendar and add a meeting")
            assert s.spec is None
            s.early_ready("Open Ledger, no, Calendar")
            assert s.spec is None

    asyncio.run(run())


@pytest.mark.parametrize("changed", [False, True])
def test_continuous_final_speech_reuses_only_an_unchanged_scene(monkeypatch, changed):
    from test_server import frame

    model = Asked()
    setup(monkeypatch, CountingSTT(), model)

    async def run():
        async with client() as (ws, s):
            s.capabilities.add("talk.continuous")
            task = "tidy up this page for me"
            s.early_ready(task)
            await settled(model)
            spec = s.spec
            if changed:
                await ws.send(frame(seq=18, color="black"))
                await s.ring.wait_for(lambda f: f.seq == 18, 1)
            await s.heard(task)
            await until(ws, "task.updated", title=task)
            await settled(model, 2 if changed else 1)
            assert spec.used is (not changed)
            assert len(model.asked_at) == (2 if changed else 1)
            await s.stop()

    asyncio.run(run())
