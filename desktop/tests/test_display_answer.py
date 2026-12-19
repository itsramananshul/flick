import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock

from flick.live.agent import LiveAgent
from flick.server.howto import answer_hint
from flick.talk import verdict
from flick.wording import MAX_ANSWER, display_answer


def test_answer_layout_survives_each_route():
    body = "First\n\n" + "  - another line\n" * 250 + "Last"
    assert verdict("answer " + body) == ("answer", body)
    assert body in answer_hint("question", body)
    emit = AsyncMock()
    asyncio.run(LiveAgent.tool_say(SimpleNamespace(s=SimpleNamespace(emit=emit)), body))
    emit.assert_awaited_once_with("say", text=body)


def test_answer_boundaries():
    assert display_answer("x" * MAX_ANSWER) == "x" * MAX_ANSWER
    assert display_answer("first " + "x" * MAX_ANSWER) == "first…"
    assert display_answer("x" * (MAX_ANSWER - 1) + " more") == "x" * (MAX_ANSWER - 1) + "…"


def test_streamed_list_is_one_command_even_when_the_escape_is_split():
    from flick.commands import LineParser, quote

    text = "\n".join([f"{i}. item with enough text to cross the short line cap" for i in range(50)])
    text += "\npress cmd+w\nclick 10 20"
    for verb in ("say", "done"):
        parser = LineParser()
        wire = f"{verb} {quote(text)}"
        for char in wire:
            assert parser.feed(char) == []
        command, = parser.feed("\n")
        assert command.verb == verb and command.args["text"] == text
        assert "\n" not in command.raw
        assert not parser.flush()


def test_tool_decoded_newline_stays_inside_one_answer():
    from flick.commands import parse_all
    from flick.providers.chatgpt import split_lines

    text = "1. Top\npress cmd+w\n" + "2. More detail\n" * 200 + "Last"
    for verb in ("say", "done"):
        wire, = split_lines({"lines": [f'{verb} "{text}"']})
        assert "\n" not in wire
        parsed, = parse_all(wire)
        assert parsed.verb == verb and parsed.args["text"] == text


def test_broken_stream_does_not_run_the_next_line_as_an_action():
    from flick.commands import LineParser, Rejected

    for verb in ("say", "done", "type", "open", "answer"):
        parser = LineParser()
        assert not parser.feed(f'{verb} "first')
        broken, = parser.feed("\nclick 30")
        assert isinstance(broken, Rejected)
        assert not parser.feed(' 40\npress cmd+w\nend"\n')
        assert not parser.flush()


def test_streamed_answer_reaches_the_client_as_text(monkeypatch):
    from flick.providers.fake import FakeProvider
    from test_server import ack, client, send, until

    class Planner(FakeProvider):
        async def stream(self, *args, **kwargs):
            yield 'say "First' + "\\"
            yield 'nclick 10 20\\nLast"\n'
            yield 'done "Answered"\n'

    monkeypatch.setattr("flick.server.session.get_provider", lambda *_: Planner())

    async def run():
        async with client() as (ws, _):
            await send(ws, "input.text.append", text="What are the steps?")
            assert (await until(ws, "say"))["text"] == "First\nclick 10 20\nLast"
            for verb in ("say", "done"):
                command, = (await until(ws, "computer.commands"))["cmds"]
                assert command["line"].startswith(verb + " ") and "\n" not in command["line"]
                await ack(ws, command)
            await until(ws, "task.updated", state="done")

    asyncio.run(run())
