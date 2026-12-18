"""One Codex turn per task (chatgpt.PlanTask): each tool call is answered with
the next screen, a new picture is steered into the running turn, and anything
out of the ordinary starts over with the whole screen. No network, no Codex."""

import asyncio

import pytest

from flick.brain.prompt import build_context
from flick.providers import chatgpt
from flick.providers.base import Message, ProviderError
from flick.types import Frame
from test_chatgpt_provider import MemoryTransport

FRAME = Frame(b"\xff\xd8jpeg", 64, 40, 0.0)


class Codex:
    """Answers requests; every turn/start and every answered call brings the
    next reply of `script` (a list of lines, or a list of raw messages)."""

    def __init__(self, t, script, refuse=()):
        self.t, self.script, self.refuse = t, list(script), set(refuse)
        self.threads = self.calls = 0

    async def play(self):
        if not self.script:
            return
        step = self.script.pop(0)
        if step and isinstance(step[0], dict):
            for m in step:
                await self.t.from_codex.put(m)
            return
        self.calls += 1
        await self.t.from_codex.put(call(900 + self.calls, f"c{self.calls}", step, self.thread))

    @property
    def thread(self):
        return f"T{self.threads}"

    async def run(self):
        while True:
            msg = await self.t.to_codex.get()
            m, rid = msg.get("method"), msg.get("id")
            if m is None:
                await self.play()  # a tool call was answered
                continue
            if rid is None:
                continue
            if m in self.refuse:
                await self.t.from_codex.put({"id": rid, "error": {"code": -32600, "message": "no active turn"}})
                continue
            if m == "thread/start":
                self.threads += 1
            result = {
                "account/read": {"account": {"type": "chatgpt", "planType": "plus"}},
                "mcpServerStatus/list": {"data": [], "nextCursor": None},
                "model/list": {"data": [], "nextCursor": None},
                "thread/start": {"thread": {"id": self.thread}},
                "turn/start": {"turn": {"id": f"U{self.threads}", "status": "inProgress", "items": []}},
            }.get(m, {})
            await self.t.from_codex.put({"id": rid, "result": result})
            if m == "turn/start":
                await self.play()


def note(method, thread="T1", **params):
    return {"method": method, "params": {"threadId": thread, "turnId": "U1", **params}}


def call(rid, call_id, lines, thread="T1"):
    return {"id": rid, **note("item/tool/call", thread, callId=call_id, tool="flick_commands", arguments={"lines": lines})}


def screen(turn, elements=("#1 button \"Go\" @5,5 4x4",), system="RULES"):
    text = build_context(
        task="do it", frame=FRAME, turn=turn, max_turns=9, held="none", confirmed=[], feedback=[], elements=list(elements)
    )
    return [Message("system", system), Message("user", text)]


def play(script, steps, refuse=()):
    """`steps(task, read)` runs against a provider whose Codex follows `script`."""

    async def go():
        t = MemoryTransport()
        codex = Codex(t, script, refuse)
        peer = asyncio.create_task(codex.run())
        p = chatgpt.ChatGPTProvider(
            "", argv=["codex"], transport_factory=lambda argv, cwd: t, end_after_call=True, keep_turn=True
        )

        async def read(messages, images=()):
            async with asyncio.timeout(5):
                return [str(c) async for c in task.stream(messages, images=images)]

        task = p.open_task()
        try:
            await steps(task, read)
            task.close()
            for _ in range(5):
                await asyncio.sleep(0)
            return t.sent, codex
        finally:
            peer.cancel()
            await chatgpt.close_all()

    return asyncio.run(go())


def methods(sent):
    return [m["method"] for m in sent if m.get("method", "").startswith(("thread/", "turn/"))]


def test_the_next_screen_answers_the_call_and_the_picture_is_steered_in():
    async def steps(task, read):
        assert await read(screen(1)) == ["press #1\n"]
        assert await read(screen(2, ['#1 button "Stop" @5,5 4x4']), [FRAME]) == ["press tab\n", "wait 100\n"]
        assert await read(screen(3, ['#1 button "Stop" @5,5 4x4'])) == ['done "ok"\n']

    sent, codex = play([["press #1"], ["press tab", "wait 100"], ['done "ok"']], steps)
    assert methods(sent) == ["thread/start", "turn/start", "turn/steer", "turn/interrupt"]
    steer = next(m for m in sent if m.get("method") == "turn/steer")["params"]
    assert steer["threadId"] == "T1" and steer["expectedTurnId"] == "U1"
    assert steer["input"][0] == {"type": "image", "url": FRAME.data_url()}
    answers = [m["result"]["contentItems"] for m in sent if "result" in m]
    assert len(answers) == 2 and all([i["type"] for i in a] == ["inputText"] for a in answers)
    assert '"Stop"' in answers[0][0]["text"]
    # The same list is named, not sent again; the rest of the turn still is.
    assert '"Stop"' not in answers[1][0]["text"] and "same list" in answers[1][0]["text"]
    assert "Turn 3 of 9" in answers[1][0]["text"]


def test_a_stopped_step_starts_over_with_the_whole_screen():
    async def steps(task, read):
        await read(screen(1))
        stream = task.stream(screen(2))
        assert str(await anext(stream)) == "press a\n"
        await stream.aclose()  # the user spoke, or stopped it, with a line still to come
        assert await read(screen(3)) == ["press c\n"]

    sent, codex = play([["press #1"], ["press a", "press b"], ["press c"]], steps)
    assert codex.threads == 2
    stopped = [m["params"]["threadId"] for m in sent if m.get("method") == "turn/interrupt"]
    assert stopped == ["T1", "T2"]
    again = [m for m in sent if m.get("method") == "turn/start"][1]["params"]
    assert again["threadId"] == "T2" and '"Go"' in again["input"][-1]["text"]


@pytest.mark.parametrize("second", [dict(system="OTHER RULES"), {}])
def test_other_rules_or_a_refused_picture_start_a_new_thread(second):
    async def steps(task, read):
        await read(screen(1))
        assert await read(screen(2, **second), [FRAME]) == ["press b\n"]

    sent, codex = play([["press a"], ["press b"]], steps, refuse=() if second else ("turn/steer",))
    assert codex.threads == 2
    again = [m for m in sent if m.get("method") == "turn/start"][1]["params"]
    assert [i["type"] for i in again["input"]] == ["image", "text"] and '"Go"' in again["input"][1]["text"]


def test_a_turn_the_model_closed_goes_on_in_the_same_thread():
    closed = [note("item/agentMessage/delta", itemId="a", delta="press a"), note("turn/completed", turn={"status": "completed"})]

    async def steps(task, read):
        assert await read(screen(1)) == ["press a\n"]
        assert await read(screen(2)) == ["press b\n"]

    sent, codex = play([closed, ["press b"]], steps)
    assert methods(sent) == ["thread/start", "turn/start", "turn/start", "turn/interrupt"]


def test_a_model_that_thinks_it_is_finished_is_shown_the_screen_again():
    """It wrote done, was sent the result to look at, and closed its turn
    without a word: the step is planned on a new thread, not failed."""

    async def steps(task, read):
        await read(screen(1))
        assert await read(screen(2), [FRAME]) == ['done "seen"\n']

    nothing = [note("turn/completed", turn={"status": "completed"})]
    sent, codex = play([['done "x"'], nothing, ['done "seen"']], steps)
    assert codex.threads == 2
    again = [m for m in sent if m.get("method") == "turn/start"][1]["params"]
    assert [i["type"] for i in again["input"]] == ["image", "text"]


def test_a_long_thread_starts_over(monkeypatch):
    monkeypatch.setattr(chatgpt, "KEEP_TURNS", 2)

    async def steps(task, read):
        for i in range(1, 5):
            await read(screen(i))

    sent, codex = play([["press a"]] * 4, steps)
    assert codex.threads == 2


@pytest.mark.parametrize(
    "asked",
    [
        note("item/started", item={"type": "commandExecution", "id": "x"}),
        {"id": 77, **note("item/commandExecution/requestApproval", itemId="x")},
    ],
)
def test_a_step_flick_does_not_allow_stops_the_task(asked):
    async def steps(task, read):
        await read(screen(1))
        await task.client.t.from_codex.put(asked)
        await asyncio.sleep(0.01)
        with pytest.raises(ProviderError, match="does not allow"):
            await read(screen(2))

    sent, codex = play([["press a"], ["press b"]], steps)
    assert methods(sent) == ["thread/start", "turn/start", "turn/interrupt"]
    assert [m["result"] for m in sent if "result" in m] == ([{"decision": "cancel"}] if "id" in asked else [])


def test_an_error_in_the_open_turn_is_reported_and_drops_it():
    failed = [note("turn/completed", turn={"status": "failed", "error": {"message": "boom"}})]

    async def steps(task, read):
        await read(screen(1))
        with pytest.raises(ProviderError, match="boom"):
            await read(screen(2))
        assert task.thread_id == ""

    play([["press a"], failed], steps)


def test_without_it_every_step_is_its_own_thread():
    assert chatgpt.ChatGPTProvider("", argv=["codex"]).open_task() is None
    on = chatgpt.create("", type("C", (), {"data_dir": "/tmp/x", "codex_bin": ""})())
    off = chatgpt.create("", type("C", (), {"data_dir": "/tmp/x", "codex_bin": "", "codex_keep_turn": False})())
    assert on.open_task() is not None and off.open_task() is None


@pytest.mark.parametrize("picked", ["", "gpt-x"])
def test_a_stuck_fast_model_hands_the_task_to_the_plans_default(picked):
    async def steps(task, read):
        await read(screen(1))
        task._provider._ask_model = picked or "gpt-fast"  # what the plan's list settled on
        task._provider._ask_tier = "priority"
        task._provider.model = picked
        assert task.stronger() is not bool(picked)
        assert not task.stronger(), "once"
        await read(screen(2))

    sent, codex = play([["press #1"], ['done "ok"']], steps)
    starts = [m["params"] for m in sent if m.get("method") == "thread/start"]
    if picked:
        assert len(starts) == 1, "a model the user picked stays"
    else:
        assert len(starts) == 2 and "model" not in starts[1] and "serviceTier" not in starts[1]
