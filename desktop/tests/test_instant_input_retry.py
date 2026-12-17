"""The user's own mouse or keys interrupting an instant command (a hand still
on the trackpad after speaking) no longer ends it silently. Live, "open
Safari" had to be said twice: the client nacked it as user input. Now the
line runs once more when the user is still; a second interrupt stops it with
a message."""

import asyncio

from test_instant import NoNetwork, ack, as_brain_host, client, send, until


def test_an_interrupted_instant_open_runs_once_more(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="open Safari")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "Safari"'
            await send(ws, "computer.input.nack", scope="user-input", cmd_ids=[c["cmd_id"]], released=[])
            # The client is told it may take commands again, then the line comes back.
            await until(ws, "computer.label.updated", label="Listening")
            again = (await until(ws, "computer.commands"))["cmds"][0]
            assert again["line"] == 'open "Safari"'
            await ack(ws, again)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 3)
            assert not s.stopped

    asyncio.run(asyncio.wait_for(run(), 10))


def test_a_second_interrupt_stops_it_and_says_why(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)

    async def run():
        async with client("drive", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="open Safari")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            await send(ws, "computer.input.nack", scope="user-input", cmd_ids=[c["cmd_id"]], released=[])
            again = (await until(ws, "computer.commands"))["cmds"][0]
            await send(ws, "computer.input.nack", scope="user-input", cmd_ids=[again["cmd_id"]], released=[])
            err = await until(ws, "error", code="instant")
            assert "moved the pointer or pressed a key" in err["message"]

    asyncio.run(asyncio.wait_for(run(), 10))
