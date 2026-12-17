"""Agent CLI planners (OpenCode, Pi, Gemini CLI, Qwen Code, Cursor Agent, a
custom command) against private stub binaries. No real CLI, model or screen.

Each stub asserts Flick's lockdown is on its command line (no tools, no MCP,
no sessions, read-only modes), that no API key reached it, that it runs in an
empty private folder, and that the request arrived on stdin (or, for the
custom command, as the {prompt} argument), then prints a canned answer.
"""

import asyncio
import json
import sys

import pytest

from flick import accounts
from flick.providers import get_provider
from flick.providers.base import Frame, Message, ProviderError

pytestmark = pytest.mark.skipif(sys.platform == "win32", reason="POSIX ownership and process groups")

BINARIES = {
    "opencode": "opencode",
    "pi": "pi",
    "gemini-cli": "gemini",
    "qwen-code": "qwen",
    "cursor-agent": "cursor-agent",
}

# What each CLI must find on its command line.
LOCKDOWN = {
    "opencode": ["run", "--standalone", "--archived", "--format", "json"],
    "pi": ["--print", "--no-session", "--no-tools", "--no-mcp", "--no-extensions", "--no-skills", "--no-context-files"],
    "gemini-cli": ["--approval-mode", "plan", "--allowed-mcp-server-names", "__flick_none__", "--extensions", "none",
                   "--output-format", "json"],
    "qwen-code": ["--approval-mode", "plan", "--input-format", "stream-json", "--output-format", "stream-json"],
    "cursor-agent": ["--print", "--mode=ask", "--sandbox", "enabled", "--output-format", "stream-json"],
}


def good_output(vendor, text="click 3 4"):
    if vendor == "opencode":
        return [{"type": "step_start", "part": {}}, {"type": "text", "part": {"text": text}},
                {"type": "step_finish", "part": {"reason": "stop"}}]
    if vendor == "gemini-cli":
        return {"response": text, "stats": {"tools": {"totalCalls": 0}}}
    if vendor == "pi":
        return text
    return [{"type": "system", "subtype": "init"},
            {"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}},
            {"type": "result", "subtype": "success", "is_error": False, "result": text}]


@pytest.fixture
def stub(tmp_path, monkeypatch):
    folder = tmp_path / ".local/bin"
    folder.mkdir(parents=True)
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("PATH", ".")
    for key in ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY", "CURSOR_API_KEY"):
        monkeypatch.setenv(key, "never-forward")
    monkeypatch.setattr(accounts.chatgpt, "_candidate_dirs", lambda _: [str(folder)])

    def write(vendor, output=None, *, code=0, status=None, hang=False, name=None):
        output = good_output(vendor) if output is None else output
        lockdown = LOCKDOWN.get(vendor, [])
        exe = folder / (name or BINARIES.get(vendor, "mycli"))
        exe.write_text(f"""#!{sys.executable}
import json, os, sys, time
args = sys.argv[1:]
for key in ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY", "CURSOR_API_KEY"):
    assert key not in os.environ, key
status = {status!r}
if status is not None:
    print(status)
    sys.exit(0)
assert os.path.basename(os.getcwd()) == "work"
assert all(not f.startswith("frame-") or f.endswith(".jpg") for f in os.listdir("."))
for flag in {lockdown!r}:
    assert flag in args, flag
assert "secret request" not in " ".join(a for a in args if not a.startswith("[")) or {vendor!r} == "custom-cli"
request = sys.stdin.read()
if {vendor!r} == "custom-cli":
    assert "secret request" in " ".join(args)
    assert os.path.exists(args[args.index("--shot") + 1])
else:
    assert "secret request" in request, request[:200]
if {vendor!r} == "opencode":
    config = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])
    assert config["permission"] == {{"*": "deny"}}
    assert os.environ["XDG_CONFIG_HOME"] != os.path.expanduser("~/.config")
if {vendor!r} == "gemini-cli":
    policy = args[args.index("--policy") + 1]
    assert 'decision = "deny"' in open(policy).read()
    settings = json.load(open(os.environ["GEMINI_CLI_SYSTEM_SETTINGS_PATH"]))
    assert settings["tools"]["core"] == ["__flick_no_tools__"]
    assert "\\\\@" in request or "@" not in request
if {hang!r}:
    time.sleep(30)
output = {json.dumps(output)!r}
data = json.loads(output)
if isinstance(data, list):
    for event in data:
        print(json.dumps(event))
elif isinstance(data, dict):
    print(json.dumps(data))
else:
    print(data)
sys.exit({code})
""")
        exe.chmod(0o700)
        return exe

    return write


def run(spec, timeout=4, text="secret request"):
    async def ask():
        provider = get_provider(spec)
        provider.timeout = timeout
        messages = [Message("system", "Return commands."), Message("user", text)]
        return [part async for part in provider.stream(messages, images=[Frame(b"abc", 4, 5, 0)])]

    return asyncio.run(ask())


@pytest.mark.parametrize("vendor", sorted(BINARIES))
def test_each_cli_plans_once_with_tools_off(stub, vendor):
    stub(vendor)
    assert run(f"{vendor}:") == ["click 3 4"]
    assert get_provider(f"{vendor}:").name == f"{vendor}:default"


@pytest.mark.parametrize("vendor", sorted(BINARIES))
def test_a_failing_cli_fails_closed(stub, vendor):
    stub(vendor, code=3)
    with pytest.raises(ProviderError, match="tool-free"):
        run(f"{vendor}:")


@pytest.mark.parametrize(
    "vendor,output",
    [
        ("opencode", [{"type": "tool_use", "part": {}}, {"type": "step_finish", "part": {"reason": "stop"}}]),
        ("opencode", [{"type": "text", "part": {"text": "click 1 2"}}]),  # never finished
        ("opencode", [{"type": "error", "error": {"message": "Model unavailable"}}]),
        ("gemini-cli", {"response": "click 1 2", "stats": {"tools": {"totalCalls": 1}}}),
        ("gemini-cli", {"error": {"message": "quota"}}),
        ("qwen-code", [{"type": "assistant", "message": {"content": [{"type": "tool_use"}]}},
                       {"type": "result", "subtype": "success", "result": "x"}]),
        ("cursor-agent", [{"type": "tool_call", "subtype": "started"},
                          {"type": "result", "subtype": "success", "result": "x"}]),
        ("cursor-agent", [{"type": "result", "subtype": "success", "result": "x"},
                          {"type": "assistant", "message": {"content": []}}]),  # after the result
        ("cursor-agent", [{"type": "result", "subtype": "success", "is_error": True, "result": "x"}]),
        ("pi", ""),
        ("pi", "\n".join(["click 1 1"] * 40)),  # more lines than one turn may hold
    ],
)
def test_tool_use_errors_and_partial_output_are_refused(stub, vendor, output):
    stub(vendor, output)
    with pytest.raises(ProviderError, match="tool-free"):
        run(f"{vendor}:")


def test_model_names_cannot_become_flags(stub):
    stub("opencode")
    with pytest.raises(ProviderError, match="model"):
        get_provider("opencode:--auto")
    assert get_provider("opencode:anthropic/claude-sonnet").name == "opencode:anthropic/claude-sonnet"


def test_untrusted_binary_is_refused(stub):
    stub("pi").chmod(0o777)
    with pytest.raises(ProviderError):
        run("pi:")


def test_turn_times_out(stub):
    stub("pi", hang=True)
    with pytest.raises(ProviderError, match="timed out"):
        run("pi:", timeout=1)


def test_custom_command_needs_a_trusted_absolute_template(stub, monkeypatch, tmp_path):
    exe = stub("custom-cli", "click 5 6", name="mycli")
    monkeypatch.delenv("FLICK_CUSTOM_CLI", raising=False)
    with pytest.raises(ProviderError, match="FLICK_CUSTOM_CLI"):
        run("custom-cli:")
    monkeypatch.setenv("FLICK_CUSTOM_CLI", "mycli --ask {prompt} --shot {screenshot}")
    with pytest.raises(ProviderError, match="trusted absolute"):
        run("custom-cli:")
    monkeypatch.setenv("FLICK_CUSTOM_CLI", f"{exe} --ask {{prompt}}")
    with pytest.raises(ProviderError, match="FLICK_CUSTOM_CLI"):
        run("custom-cli:")
    monkeypatch.setenv("FLICK_CUSTOM_CLI", f"{exe} --ask {{prompt}} --shot {{screenshot}}")
    # The prompt is one argument: screen text cannot add arguments or run a shell.
    assert run("custom-cli:", text="secret request; rm -rf ~ $(id)") == ["click 5 6"]


def test_status_commands_only_where_one_exists(stub, tmp_path):
    """Gemini CLI and Qwen Code have no status command: never run (a bare run
    could start a model turn). The others answer with their own status."""
    home = tmp_path
    stub("pi", status="ready")
    stub("cursor-agent", status="Logged in as someone")
    stub("opencode", status="[]")
    gemini = stub("gemini-cli", hang=True)
    found = accounts.detect(env={"PATH": "", "HOME": str(home)}, home=home, timeout=3)
    assert found["pi"] == accounts.SIGNED_IN
    assert found["cursor-agent"] == accounts.SIGNED_IN
    assert found["opencode"] == accounts.SIGNED_OUT
    assert found["gemini-cli"] == accounts.UNKNOWN  # found, not run (the stub would hang)
    assert found["qwen-code"] == accounts.MISSING
    assert gemini.exists()
