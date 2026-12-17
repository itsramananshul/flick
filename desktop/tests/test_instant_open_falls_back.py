""""Open YouTube" with no app of that name failed with open_not_found. The
client still looks for an app first; when there is none, a well-known site
opens at its address at once, and any other name goes to the model as an
ordinary task (which can find it on the web or ask)."""

import asyncio

import pytest

from flick import instant
from test_instant import NoNetwork, ack, as_brain_host, client, send, until


@pytest.mark.parametrize(
    "name, site",
    [("YouTube", "https://www.youtube.com"), ("youtube", "https://www.youtube.com"), ("Gmail", "https://mail.google.com"),
     ("google maps", "https://maps.google.com"), ("Google  Maps", "https://maps.google.com"), ("Notes", None), ("Safari", None)],
)
def test_known_sites(name, site):
    assert instant.known_site(name) == site


def test_open_youtube_without_an_app_opens_the_site(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    net = NoNetwork(monkeypatch)

    async def run():
        async with client("drive", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="Let's open YouTube")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "YouTube"', "an app of that name wins"
            await ack(ws, c, ok=False, error="open_not_found")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "https://www.youtube.com"'
            await ack(ws, c)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 3)
            assert not s.stopped

    asyncio.run(run())
    assert net.calls == []


def test_any_other_name_that_is_no_app_goes_to_the_model(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)
    planned = []

    class Planner:
        name = "fake:test"
        timing = None

        async def stream(self, *a, **kw):
            planned.append(1)
            yield 'done "ok"\n'

    monkeypatch.setattr("flick.server.session.get_provider", lambda *a, **k: Planner())
    monkeypatch.setenv("OPENAI_API_KEY", "test-key")

    async def run():
        async with client("drive", decider="fake") as (ws, s):
            await send(ws, "input.text.append", text="open Nonexistent App")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == 'open "Nonexistent"'
            await ack(ws, c, ok=False, error="open_not_found")
            await until(ws, "computer.label.updated", label="Thinking")  # the model plans it
            await ack(ws, (await until(ws, "computer.commands"))["cmds"][0])  # its done line
            await until(ws, "task.updated", title="open Nonexistent App", state="done")
            while s.job is None or not s.job.done() or (s.handoff and not s.handoff.done()):
                await asyncio.sleep(0.01)

    asyncio.run(asyncio.wait_for(run(), 10))
    assert planned == [1]
