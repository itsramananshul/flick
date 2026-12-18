"""Browser shortcuts (find bar, back, forward, reload, new tab) run locally
only when the client says keys go to a web browser (client.state
front_is_browser; no list of names). Elsewhere the same keys do something else
(cmd+r is Run in Xcode and Reply in Mail, cmd+[ outdents in code editors), so
the phrase goes to the model as before. Undo stays global. No TCP, model or
real input."""

import asyncio

import pytest

from brain_host import as_brain_host
from test_instant import NoNetwork, ack, client, send, until

from flick import instant

BROWSER_PHRASES = ["Open the find bar.", "find", "go back", "go forward", "reload", "refresh", "new tab", "atrás"]


@pytest.mark.parametrize("platform", ["macos", "windows", "linux"])
def test_browser_shortcuts_go_to_the_model_outside_a_browser(platform):
    for text in BROWSER_PHRASES:
        assert instant.match(text, platform=platform) is None, text  # not said: not a browser
        assert instant.match(text, platform=platform, browser=False) is None, text


def test_browser_shortcuts_run_locally_in_a_browser():
    assert instant.match("reload", platform="macos", browser=True).keys == ("cmd", "r")
    assert instant.match("go back", platform="windows", browser=True).keys == ("alt", "left")


@pytest.mark.parametrize("browser", [False, True])
def test_undo_stays_global(browser):
    assert instant.match("undo", platform="macos", browser=browser).keys == ("cmd", "z")
    assert instant.match("deshacer", platform="windows", browser=browser).keys == ("control", "z")


def test_open_the_find_bar_is_not_opened_as_an_app():
    # Without the shortcut, "open the find bar" must not fall through to
    # `open "find bar"`.
    assert instant.match("open the find bar", platform="macos") is None


@pytest.mark.parametrize("said", [{"front_is_browser": False}, {}])
def test_reload_outside_a_browser_presses_nothing(monkeypatch, said):
    """Over the wire: with the app keys go to not a browser, or not said,
    "reload" is not an instant cmd+r; it goes to the model (stopped here
    before it is built, so no command is ever sent)."""
    as_brain_host(monkeypatch, "macos")
    NoNetwork(monkeypatch)
    models, planned = [], []
    monkeypatch.setattr(instant, "plan", lambda *a, **k: planned.append(a) or [])

    def to_the_model(*args, **kwargs):
        models.append(args[:1])
        raise ValueError("test: the phrase reached the model")

    monkeypatch.setattr("flick.server.session.get_provider", to_the_model)
    # The session's planner spec (openai:) must pass the missing-key check to
    # reach the stand-in above; nothing is sent.
    monkeypatch.setenv("OPENAI_API_KEY", "test-key")

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "client.state", held=[], frontmost_app="Safari", **said)
            await send(ws, "input.text.append", text="reload")
            await until(ws, "error")
            assert models and not s.acted

    asyncio.run(run())
    assert models and planned == []


def test_reload_with_a_browser_in_front_runs_locally(monkeypatch):
    as_brain_host(monkeypatch, "macos")
    net = NoNetwork(monkeypatch)

    async def run():
        async with client("drive") as (ws, s):
            await send(ws, "client.state", held=[], frontmost_app="A New Browser", front_is_browser=True)
            await send(ws, "input.text.append", text="reload")
            c = (await until(ws, "computer.commands"))["cmds"][0]
            assert c["line"] == "press cmd+r"
            await ack(ws, c)
            await until(ws, "task.updated", state="done")
            await asyncio.wait_for(s.job, 1)

    asyncio.run(run())
    assert net.calls == []


def test_a_report_that_stops_saying_it_is_unknown_again():
    async def wait_until(true):
        async with asyncio.timeout(2):
            while not true():
                await asyncio.sleep(0.01)

    async def run():
        async with client("dry-run") as (ws, s):
            await send(ws, "client.state", held=[], front_is_browser=True)
            await wait_until(s.in_browser)
            await send(ws, "client.state", held=[], frontmost_app="Mail")
            await wait_until(lambda: not s.in_browser())

    asyncio.run(run())
