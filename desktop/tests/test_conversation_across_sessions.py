"""Typed requests with the microphone off each come in a session of their own:
the answer to Flick's question still has to find the request it belongs to."""

import asyncio

import pytest
from test_task_ids_across_sessions import app_session
from ws_test_server import APP_OWNER_TOKEN, socket_dir

from flick.config import Config
from flick.server import Hub
from flick.server.session import DETAIL


def two_sessions(first, second, token=APP_OWNER_TOKEN):
    async def run():
        hub = Hub(Config(provider="fake", decider="fake"), owner_token=token)
        with socket_dir() as tmp:
            async with app_session(hub, tmp, "a") as (_, s):
                first(s)
            async with app_session(hub, tmp, "b") as (ws, s):
                result = second(s)
                if asyncio.iscoroutine(result):
                    await result

    asyncio.run(run())


def asked(s):
    s._history = [(s.clock.now(), s.mode, "type 1 2 3 4", "Where should I type it?", True, "")]
    s.remember_question("type 1 2 3 4", "Where should I type it?")


def test_an_answer_reaches_the_question_of_the_session_before():
    def check(s):
        text, hint = s.question_reply("in the browser")
        assert text == "in the browser" and hint.startswith(DETAIL)
        assert "type 1 2 3 4" in hint and "Where should I type it?" in hint
        assert s.history == [("type 1 2 3 4", "Where should I type it?", True, "")]
        assert 0 <= s.clock.now() - s._history[-1][0] < 30

    two_sessions(asked, check)


def test_a_client_that_did_not_start_the_brain_gets_nothing():
    def check(s):
        assert s.question is None and s.history == []

    two_sessions(asked, check, token=None)


def test_a_session_for_one_app_does_not_learn_of_the_whole_screen():
    def check(s):
        said = s.conversation()
        s.question = None
        s._history = []
        s.capture_mode = "app"
        s.take_up(said)
        assert s.question is None and s.history == []

    two_sessions(asked, check)


@pytest.mark.parametrize("had", [True, False])
def test_clearing_memory_forgets_the_earlier_session_too(had):
    def first(s):
        asked(s)
        s.memory = "recent" if had else ""

    async def check(s):
        assert s.had_memory == had
        await s.receive('{"type":"memory.set","data":{"text":""}}')
        assert bool(s.history) != had

    two_sessions(first, check)
