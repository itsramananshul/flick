"""A fast planner beside the user's own: simple steps go to it first, and the
user's provider takes over when it fails or the task is more than a step.

No TCP, model or OS input: fake planners, and for the session tests real
WebSocket frames.
"""

import asyncio
import json

import httpx
import pytest

from test_elements import client, payload
from test_gate_bypasses import LOW, el
from test_server import send

from flick.config import CWD_CONFIG_UNTRUSTED, Config
from flick.providers import _http, get_provider
from flick.providers.base import ProviderBusy, ProviderError
from flick.providers.fake import FakeProvider
from flick.providers.router import RoutedProvider, simple_request
from flick.types import Message

MSGS = [Message("system", "s"), Message("user", "u")]


class Failing(FakeProvider):
    """Fails before or after it wrote, or stays silent for `first_token_s`."""

    def __init__(self, exc=None, after="", **kw):
        super().__init__("failing", **kw)
        self.exc, self.after = exc, after

    async def stream(self, messages, **kw):
        self.calls.append({"messages": messages})
        if self.first_token_s:
            await asyncio.sleep(self.first_token_s)
        if self.after:
            yield self.after
        if self.exc:
            raise self.exc


@pytest.fixture(autouse=True)
def no_rest_carried_over():
    """What one test's fast planner did never rests another's."""
    from flick.providers import router

    router._rests.clear()
    yield
    router._rests.clear()


def collect(p):
    async def go():
        return "".join([c async for c in p.stream(MSGS)])

    return asyncio.run(go())


# ------------------------------------------------------------------ the router
def test_the_fast_planner_answers_a_fast_turn_alone():
    fast, strong = FakeProvider("fast", "press #2\n"), FakeProvider("strong", "click 1 1\n")
    p = RoutedProvider(fast, strong)
    assert p.route(True) == "fast" and collect(p) == "press #2\n"
    assert (len(fast.calls), len(strong.calls)) == (1, 0)
    assert p.name == "fake:fast" and not p.failed and p.timing is fast.timing


def test_a_turn_that_is_not_simple_goes_to_the_users_provider():
    fast, strong = FakeProvider("fast", "press #2\n"), FakeProvider("strong", "click 1 1\n")
    p = RoutedProvider(fast, strong)
    assert p.route(False) == "strong" and collect(p) == "click 1 1\n"
    assert (len(fast.calls), len(strong.calls)) == (0, 1) and p.name == "fake:strong"


@pytest.mark.parametrize(
    "fast",
    [
        Failing(ProviderError("HTTP 500 from proxy")),
        Failing(ProviderBusy("busy")),
        Failing(httpx.ConnectError("no route")),
        Failing(),  # an empty reply
        Failing(first_token_s=0.3),  # nothing within the deadline
    ],
)
def test_a_fast_planner_that_fails_before_it_wrote_hands_the_same_turn_over(fast):
    strong = FakeProvider("strong", "click 1 1\n")
    p = RoutedProvider(fast, strong, first_text_s=0.05)
    p.route(True)
    assert collect(p) == "click 1 1\n"  # nothing of the fast reply went out, so nothing can run twice
    assert p.failed and p.why and p.name == "fake:strong" and len(strong.calls) == 1
    assert p.route(True) == "fast" and not p.failed  # the brain decides what the next turn asks


def test_a_fast_planner_that_fails_after_it_wrote_ends_the_turn_there():
    strong = FakeProvider("strong", "click 1 1\n")
    p = RoutedProvider(Failing(ProviderError("dropped"), after="press #2\n"), strong)
    p.route(True)
    assert collect(p) == "press #2\n"  # that line may have run: the same turn is never planned again
    assert p.failed and len(strong.calls) == 0


def test_a_fast_planner_that_keeps_failing_is_left_out_for_a_while(monkeypatch):
    from flick.providers import router

    now = [1000.0]
    monkeypatch.setattr(router.time, "monotonic", lambda: now[0])
    rest = router.Rest()
    fast, strong = Failing(ProviderError("HTTP 502")), FakeProvider("strong", "press #1\n")

    def turn():
        p = RoutedProvider(fast, strong, rest=rest)  # a new one per task, as the session makes them
        lane = p.route(True)
        collect(p)
        return lane

    assert [turn(), turn()] == ["fast", "fast"]  # two failures in a row
    assert turn() == "strong" and len(fast.calls) == 2  # not asked while it rests
    now[0] += router.REST_S + 1
    assert turn() == "fast" and len(fast.calls) == 3  # one more try
    assert turn() == "strong"  # which failed: it rests again
    fast.exc = None  # the server is back
    now[0] += router.REST_S + 1
    fast.after = "press #2\n"
    assert turn() == "fast" and rest.failures == 0
    assert turn() == "fast"


def test_both_write_in_the_users_providers_coordinate_space():
    fast, strong = FakeProvider("fast"), FakeProvider("strong")
    fast.coordinate_space, strong.coordinate_space = "norm1000", "pixels"
    assert RoutedProvider(fast, strong).coordinate_space == "pixels"


@pytest.mark.parametrize(
    "text",
    ["click the sign in button", "open the downloads page", "turn on dark mode", "Go to the pricing tab.", "mute this"],
)
def test_short_single_steps_are_simple(text):
    assert simple_request(text)


@pytest.mark.parametrize(
    "text",
    [
        "",
        "open the settings and turn on dark mode",
        "find the cheapest flight to Delhi",
        "summarize this page",
        "reply to Anna that I will be late",
        "delete the selected files",
        "why is this build failing",
        "go through every row of the table one by one, check the value in the last column, note it",
    ],
)
def test_chains_judgements_writing_and_risky_requests_are_not(text):
    assert not simple_request(text)


# ------------------------------------------------------------------ the config
def test_the_fast_planner_is_off_unless_the_user_names_one(monkeypatch):
    assert Config().fast_provider == ""
    assert "fast_provider" in CWD_CONFIG_UNTRUSTED  # a cloned repo cannot send the screen's list elsewhere


def test_a_litellm_proxy_is_an_openai_compatible_server_with_its_own_key(monkeypatch):
    monkeypatch.setenv("LITELLM_API_KEY", "sk-test-not-a-key")
    cfg = Config()
    cfg.base_urls["litellm"] = "https://proxy.example/v1"
    p = get_provider("litellm:acme/flash", cfg)
    assert p.name == "litellm:acme/flash" and p.base_url == "https://proxy.example/v1"
    assert p.headers()["authorization"] == "Bearer sk-test-not-a-key"
    with pytest.raises(ProviderError, match="no address for litellm"):
        collect(get_provider("litellm:acme/flash", Config()))  # no built-in address


def test_an_idle_connection_outlives_the_pause_between_two_requests():
    async def go():
        c = _http.client("https://proxy.example/v1")
        try:
            return c._transport._pool._keepalive_expiry
        finally:
            await _http.aclose_all()

    assert asyncio.run(go()) == _http.KEEPALIVE_S >= 60


def test_warming_opens_the_connection_without_the_key(monkeypatch):
    seen = []

    async def head(self, url, **kw):
        seen.append((url, dict(self.headers)))
        return httpx.Response(404)

    monkeypatch.setattr(httpx.AsyncClient, "head", head)
    monkeypatch.setenv("LITELLM_API_KEY", "sk-test-not-a-key")
    cfg = Config()
    cfg.base_urls["litellm"] = "https://proxy.example/v1"

    async def go():
        try:
            await get_provider("litellm:acme/flash", cfg).warm()
        finally:
            await _http.aclose_all()

    asyncio.run(go())
    assert [u for u, _ in seen] == ["https://proxy.example/v1"]
    assert "authorization" not in seen[0][1]


# ----------------------------------------------------------------- the session
KEYS = [el(n, "AXButton", name, 10 * n, 10) for n, name in enumerate(("Back", "Reload", "Send", "Share", "Print", "Help", "More"), 1)]


async def run_task(monkeypatch, task, fast, strong, elements=KEYS):
    """Run `task` with a fast planner beside the user's; returns the lines the client ran."""
    monkeypatch.setenv("FLICK_FAKE_ANSWERS", json.dumps({"risk": LOW, "step_done": 1.0}))
    monkeypatch.setattr(
        "flick.server.session.get_provider", lambda spec, *_: fast if spec.endswith(":fast") else strong
    )
    ran = []
    async with client(decider="fake", mode="drive") as (ws, s):
        s.cfg.provider, s.cfg.fast_provider = "openai-compatible:strong", "openai-compatible:fast"
        s.confirmations = False
        await send(ws, "ax.elements", **payload(*elements))
        await asyncio.sleep(0.05)
        await send(ws, "input.text.append", text=task)
        async with asyncio.timeout(5):
            while True:
                event = json.loads(await ws.recv())
                kind, data = event["type"], event["data"]
                if kind == "computer.commands":
                    for c in data["cmds"]:
                        ran.append(c["line"])
                        await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                elif kind == "task.updated" and data.get("state") in ("done", "failed", "stopped", "cancelled"):
                    return ran


def test_a_simple_step_on_a_listed_screen_is_planned_by_the_fast_one(monkeypatch):
    fast = FakeProvider("fast", 'press #5 "Print"\ndone "pressed Print"\n')
    strong = FakeProvider("strong", 'press #1 "Back"\ndone "x"\n')
    ran = asyncio.run(run_task(monkeypatch, "print this page", fast, strong))
    assert ran[0] == "press #5" and fast.calls and not strong.calls  # the user's provider is never asked
    assert fast.calls[0]["images"] == 0  # the list is the screen: no screenshot goes to the fast one


def test_a_longer_request_never_reaches_the_fast_one(monkeypatch):
    fast = FakeProvider("fast", 'press #5 "Print"\ndone "x"\n')
    strong = FakeProvider("strong", 'press #1 "Back"\ndone "went back"\n')
    ran = asyncio.run(run_task(monkeypatch, "go back and then print the page before it", fast, strong))
    assert ran[0] == "press #1" and strong.calls and not fast.calls


def test_a_screen_the_list_does_not_describe_goes_to_the_users_provider(monkeypatch):
    fast = FakeProvider("fast", "click 5 5\n")
    strong = FakeProvider("strong", ['click 20 20\ndone "clicked"\n', 'done "clicked"\n'])
    asyncio.run(run_task(monkeypatch, "print this page", fast, strong, elements=KEYS[:2]))
    assert strong.calls and not fast.calls


def test_when_the_fast_one_fails_the_users_provider_plans_the_task(monkeypatch):
    fast = Failing(ProviderError("HTTP 500 from proxy"))
    strong = FakeProvider("strong", ['press #5 "Print"\n', 'done "printed"\n'])
    ran = asyncio.run(run_task(monkeypatch, "print this page", fast, strong))
    assert ran[0] == "press #5"
    assert len(fast.calls) == 1 and len(strong.calls) == 2  # the same turn, then the rest of the task


def test_a_fast_reply_with_no_command_sends_the_rest_to_the_users_provider(monkeypatch):
    fast = FakeProvider("fast", "I would press the Print button.\n")
    strong = FakeProvider("strong", 'press #5 "Print"\ndone "printed"\n')
    ran = asyncio.run(run_task(monkeypatch, "print this page", fast, strong))
    assert ran[0] == "press #5" and len(fast.calls) == 1 and strong.calls  # the fast one is not asked again


def test_without_a_key_the_fast_one_is_left_out(monkeypatch):
    strong = FakeProvider("strong", 'press #5 "Print"\ndone "printed"\n')
    monkeypatch.delenv("LITELLM_API_KEY", raising=False)
    monkeypatch.setattr("flick.server.session.get_provider", lambda spec, *_: strong)

    async def go():
        async with client(decider="fake", mode="drive") as (ws, s):
            s.cfg.provider, s.cfg.fast_provider = "openai-compatible:strong", "litellm:acme/flash"
            return s.planner()

    assert asyncio.run(go()) is strong


# ------------------------------------------------- a proxy that caches answers
def text_of(messages):
    return "\n".join(m.content for m in messages)


def test_the_same_request_on_another_screen_is_another_prompt(monkeypatch):
    """A proxy that caches by the request's text must never answer one screen
    with the plan made for another."""
    other = [el(n, "AXButton", name, 10 * n, 10) for n, name in enumerate(("Open", "Save", "Print", "Close", "Undo", "Redo", "Find"), 1)]
    asked = []
    for elements in (KEYS, other):
        fast = FakeProvider("fast", 'press #3\ndone "pressed"\n')
        asyncio.run(run_task(monkeypatch, "print this page", fast, FakeProvider("strong", 'done "x"\n'), elements=elements))
        asked.append(text_of(fast.calls[0]["messages"]))
    assert asked[0] != asked[1]
    assert '"Share"' in asked[0] and '"Share"' not in asked[1] and '"Undo"' in asked[1]


def test_a_second_turn_after_a_step_is_another_prompt(monkeypatch):
    fast = FakeProvider("fast", ['press #5 "Print"\n', 'done "printed"\n'])
    asyncio.run(run_task(monkeypatch, "print this page", fast, FakeProvider("strong", 'done "x"\n')))
    assert len(fast.calls) == 2
    first, second = (text_of(c["messages"]) for c in fast.calls)
    assert first != second and "press #5" in second  # what it did is in what it is asked next


def test_no_two_requests_to_a_litellm_proxy_are_the_same_text(monkeypatch):
    """The retry of an unchanged prompt (a step that changed nothing, the
    same request asked again) is a new text too, so a cache cannot answer it."""
    monkeypatch.setenv("LITELLM_API_KEY", "sk-test-not-a-key")
    cfg = Config()
    cfg.base_urls["litellm"] = "https://proxy.example/v1"
    p = get_provider("litellm:acme/flash", cfg)
    a, b = p.payload(MSGS, (), 800), p.payload(MSGS, (), 800)
    assert a["messages"] != b["messages"] and a["messages"][0] == b["messages"][0] == {"role": "system", "content": "s"}
    for sent in (a, b):
        last = sent["messages"][-1]
        assert last["role"] == "user" and last["content"].startswith("u\n\n[request ")  # at the end: the start still matches
    assert MSGS[-1].content == "u"  # the brain's own messages are not changed

    class Picture:
        def data_url(self):
            return "data:image/png;base64,AAAA"

    c, d = p.payload(MSGS, (Picture(),), 800), p.payload(MSGS, (Picture(),), 800)
    assert c["messages"][-1]["content"][0] == d["messages"][-1]["content"][0]  # the picture as it was
    assert c["messages"][-1]["content"][-1]["text"] != d["messages"][-1]["content"][-1]["text"]


def test_other_servers_get_the_prompt_as_it_is():
    cfg = Config()
    cfg.base_urls["openai-compatible"] = "http://127.0.0.1:8080/v1"
    p = get_provider("openai-compatible:local", cfg)
    assert p.payload(MSGS, (), 800) == p.payload(MSGS, (), 800)
    assert p.payload(MSGS, (), 800)["messages"][-1] == {"role": "user", "content": "u"}
