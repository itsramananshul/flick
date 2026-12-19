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
        ("opencode", [{"type": "error", "error": {"message": "Something broke"}}]),
        ("gemini-cli", {"response": "click 1 2", "stats": {"tools": {"totalCalls": 1}}}),
        ("gemini-cli", {"error": {"message": "Something broke"}}),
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


@pytest.mark.parametrize("code", [0, 1])
@pytest.mark.parametrize(
    "vendor,output,said",
    [
        ("opencode", [{"type": "error", "error": {"data": {"message": "Monthly usage limit reached. KEY-123"}}}],
         "OpenCode has reached its usage limit"),
        ("gemini-cli", {"error": {"message": "quota"}}, "reached its usage limit"),
        ("qwen-code", [{"type": "result", "is_error": True, "error": {"message": "429"}}], "reached its usage limit"),
        ("opencode", [{"type": "error", "error": {"type": "provider.no-route", "message": "Model unavailable: a/b"}}],
         "OpenCode can't use this model"),
    ],
)
def test_a_limit_or_a_missing_model_is_named(stub, vendor, output, said, code):
    stub(vendor, output, code=code)
    with pytest.raises(ProviderError, match=said) as error:
        run(f"{vendor}:")
    assert "KEY-123" not in str(error.value)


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


def write_opencode_config(tmp_path, config):
    folder = tmp_path / ".config/opencode"
    folder.mkdir(parents=True)
    (folder / "opencode.json").write_text(json.dumps(config))


def test_opencode_gets_only_the_users_providers(stub, tmp_path, monkeypatch):
    """A model like litellm/... must resolve inside Flick's empty config, but only the
    provider definitions and the env vars they name come along: no MCP, no plugins."""
    write_opencode_config(tmp_path, {
        "providers": {"litellm": {"settings": {"baseURL": "https://llm.example/v1", "apiKey": "{env:MY_LLM_KEY}"}}},
        "mcp": {"roo": {"url": "http://127.0.0.1:1/mcp"}},
        "plugin": ["evil-plugin"],
        "instructions": ["AGENTS.md"],
    })
    monkeypatch.setenv("MY_LLM_KEY", "placeholder-or-key")
    monkeypatch.setenv("UNRELATED_TOKEN", "never-forward")
    exe = stub("opencode")
    exe.write_text(exe.read_text().replace("request = sys.stdin.read()", """config = json.load(open(os.path.join(os.environ["XDG_CONFIG_HOME"], "opencode", "opencode.json")))
assert set(config) == {"providers"}, config
assert config["providers"]["litellm"]["settings"]["apiKey"] == "{env:MY_LLM_KEY}"
assert os.environ["MY_LLM_KEY"] == "placeholder-or-key"
assert "UNRELATED_TOKEN" not in os.environ
request = sys.stdin.read()""", 1))
    assert run("opencode:litellm/some-model") == ["click 3 4"]


def test_opencode_without_a_config_still_runs(stub):
    stub("opencode")
    assert run("opencode:") == ["click 3 4"]


def write_varlock(tmp_path, sessions):
    exe = tmp_path / ".local/bin/varlock"
    exe.write_text(f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
if args[:2] == ["proxy", "status"]:
    print(json.dumps({sessions!r}))
    sys.exit(0)
assert args[:3] == ["proxy", "run", "--session"] and args[4] == "--", args
assert not os.environ.get("XDG_CONFIG_HOME", "").endswith("work"), "varlock must see the user's config folder"
os.environ["VIA_VARLOCK"] = args[3]
if args[5] == "/usr/bin/env":
    assert args[6].startswith("XDG_CONFIG_HOME=") and args[6].endswith("work"), args
    os.environ["XDG_CONFIG_HOME"] = args[6].split("=", 1)[1]
    args = args[:5] + args[7:]
os.execv(args[5], args[5:])
""")
    exe.chmod(0o700)


@pytest.mark.parametrize("vendor", ["opencode", "pi"])
def test_cli_runs_under_an_unlocked_varlock_session(stub, tmp_path, vendor):
    import os
    write_varlock(tmp_path, [{"id": "abc12", "ownerPid": os.getpid()}])
    exe = stub(vendor)
    exe.write_text(exe.read_text().replace("request = sys.stdin.read()",
                                           'assert os.environ.get("VIA_VARLOCK") == "abc12"\nrequest = sys.stdin.read()', 1))
    assert run(f"{vendor}:") == ["click 3 4"]


@pytest.mark.parametrize("sessions", [[], [{"id": "abc12", "ownerPid": 2 ** 22 + 12345}], [{"id": "-- rm -rf"}]])
def test_no_live_varlock_session_means_no_wrapper(stub, tmp_path, sessions):
    write_varlock(tmp_path, sessions)
    exe = stub("opencode")
    exe.write_text(exe.read_text().replace("request = sys.stdin.read()",
                                           'assert "VIA_VARLOCK" not in os.environ\nrequest = sys.stdin.read()', 1))
    assert run("opencode:") == ["click 3 4"]
