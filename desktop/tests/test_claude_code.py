"""Exercise Claude Code via a private stub. No live CLI or screen is used."""

import asyncio
import json
import sys

import pytest

from flick import accounts
from flick.providers import get_provider
from flick.providers.base import Frame, Message, ProviderError

pytestmark = pytest.mark.skipif(sys.platform == "win32", reason="POSIX ownership and process groups")

INIT = {"type": "system", "subtype": "init", "tools": [], "mcp_servers": []}
DONE = {"type": "result", "subtype": "success", "is_error": False, "result": "click 3 4"}
PLAN = {"loggedIn": True, "authMethod": "claude.ai"}


@pytest.fixture
def stub(tmp_path, monkeypatch):
    folder = tmp_path / ".local/bin"
    folder.mkdir(parents=True)
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("PATH", ".")
    monkeypatch.setenv("ANTHROPIC_API_KEY", "never-forward")
    monkeypatch.setenv("CLAUDE_CODE_OAUTH_TOKEN", "never-forward")
    monkeypatch.setattr(accounts.chatgpt, "_candidate_dirs", lambda _: [str(folder)])

    def write(*events, status=PLAN, hang=False):
        executable = folder / "claude"
        executable.write_text(f"""#!{sys.executable}
import json, os, sys, time
assert not os.listdir(".")
assert "ANTHROPIC_API_KEY" not in os.environ and "CLAUDE_CODE_OAUTH_TOKEN" not in os.environ
if sys.argv[1:] == ["auth", "status"]:
    print({json.dumps(status)!r})
    sys.exit(0)
args = sys.argv[1:]
assert "secret request" not in str(args)
assert all(flag in args for flag in ["--restricted", "--safe-mode", "--strict-mcp-config", "--no-chrome",
    "--no-session-persistence", "--disable-slash-commands", "--print"])
assert args[args.index("--tools")+1] == ""
assert args[args.index("--permission-prompts")+1] == "none"
assert args[args.index("--permission-mode")+1] == "dontAsk"
assert json.loads(args[args.index("--mcp-config")+1]) == {{"mcpServers":{{}}}}
assert json.loads(args[args.index("--settings")+1])["disableAllHooks"]
assert args[args.index("--model")+1] == "sonnet"
payload = json.load(sys.stdin)
image, text = payload["message"]["content"]
assert image["source"]["data"] == "YWJj"
assert "secret request" in text["text"]
if {hang!r}:
    time.sleep(30)
for event in {events!r}:
    print(json.dumps(event))
""")
        executable.chmod(0o700)
        return executable

    return write


def run(timeout=4):
    async def ask():
        provider = get_provider("claude-code:sonnet")
        provider.timeout = timeout
        messages = [Message("system", "Return commands."), Message("user", "secret request")]
        return [part async for part in provider.stream(messages, images=[Frame(b"abc", 4, 5, 0)])]

    return asyncio.run(ask())


def test_plan_uses_stdin_and_preserves_api_alias(stub):
    stub(INIT, {"type": "assistant", "message": {"content": [{"type": "text", "text": "click 3 4"}]}}, DONE)
    assert run() == ["click 3 4"]
    assert get_provider("claude-code:").name == "claude-code:default"
    assert get_provider("claude:test").name == "anthropic:test"


@pytest.mark.parametrize("status", [{"loggedIn": False}, {"loggedIn": True}, {"loggedIn": True, "authMethod": "api_key"}])
def test_non_plan_login_fails_closed(stub, status):
    stub(INIT, DONE, status=status)
    with pytest.raises(ProviderError, match="Sign in"):
        run()


@pytest.mark.parametrize(
    "events",
    [
        [DONE],
        [dict(INIT, tools=["Bash"]), DONE],
        [dict(INIT, mcp_servers=[{"name": "external"}]), DONE],
        [INIT, {"type": "assistant", "message": {"content": [{"type": "tool_use"}]}}, DONE],
        [INIT, dict(DONE, is_error=True, result="sensitive error")],
        [INIT, DONE, DONE],
    ],
)
def test_rejects_unverified_or_tool_using_output(stub, events):
    stub(*events)
    with pytest.raises(ProviderError, match="tool-free"):
        run()


def test_untrusted_binary_and_flag_injection_are_refused(stub):
    stub(INIT, DONE).chmod(0o777)
    with pytest.raises(ProviderError, match="trusted"):
        run()
    with pytest.raises(ProviderError, match="model name"):
        get_provider("claude-code:--tools")


def test_turn_times_out(stub):
    stub(hang=True)
    with pytest.raises(ProviderError, match="timed out"):
        run(1)


def test_newer_cli_status_events_are_accepted(stub):
    """Claude Code 2.1.35x adds `system` progress events: `dev_intent` (before
    init) and `thinking_tokens` (while it thinks). They carry no text or tool."""
    status = {"type": "system", "subtype": "thinking_tokens", "tokens": 12}
    stub({"type": "system", "subtype": "dev_intent", "kind": "x"}, INIT, status,
         {"type": "assistant", "message": {"content": [{"type": "text", "text": "click 3 4"}]}}, status, DONE)
    assert run() == ["click 3 4"]


@pytest.mark.parametrize(
    "events",
    [
        [{"type": "system", "subtype": "thinking_tokens"}, DONE],  # still no init
        [INIT, {"type": "system", "subtype": "hook_response"}, DONE],  # any other system event
        [INIT, {"type": "system", "subtype": "init", "tools": [], "mcp_servers": []}, DONE],  # init twice
        [INIT, DONE, {"type": "system", "subtype": "thinking_tokens"}],  # anything after the result
    ],
)
def test_other_system_events_still_fail_closed(stub, events):
    stub(*events)
    with pytest.raises(ProviderError, match="tool-free"):
        run()


def test_a_usage_limit_is_named(stub):
    stub(INIT, dict(DONE, is_error=True, result="You've hit your limit. It resets at 3pm."))
    with pytest.raises(ProviderError, match="Claude has reached its usage limit"):
        run()
