"""Agent CLI planners on Windows (OpenCode, Pi, Gemini CLI, Qwen Code, Cursor
Agent, a custom command) against private stubs. No real CLI, model or screen.

npm installs these CLIs as a package with a `.cmd` launcher. Flick never runs the
launcher: it reads the package's own `bin` entry and runs the script with a
trusted node.exe (Cursor Agent: its bundled node.exe and index.js). Here each
"node.exe" is a copy of this test run's Python launcher, so the package scripts
are Python stubs that make the same checks as the POSIX tests
(test_agent_cli.py): lockdown flags, no API keys, an empty private folder, the
request on stdin.
"""

import asyncio
import json
import os
import shutil
import sys
import time
from pathlib import Path

import pytest

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="Windows launchers, ACLs and job objects")

from test_agent_cli import LOCKDOWN, good_output, run  # noqa: E402

from flick import accounts  # noqa: E402
from flick.providers import get_provider  # noqa: E402
from flick.providers.base import ProviderError  # noqa: E402

# Vendor -> (npm package, bin name, bin script inside the package).
PACKAGES = {
    "opencode": ("opencode-ai", "opencode", "bin/opencode"),
    "pi": ("@mariozechner/pi-coding-agent", "pi", "dist/cli.js"),
    "gemini-cli": ("@google/gemini-cli", "gemini", "bundle/gemini.js"),
    "qwen-code": ("@qwen-code/qwen-code", "qwen", "cli.js"),
}
KEYS = ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY", "CURSOR_API_KEY")


def fake_node(folder: Path, name: str = "node.exe") -> Path:
    """A copy of this venv's python.exe launcher: runs the script it is given."""
    venv = Path(sys.prefix)
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copy(Path(sys.executable), folder / name)
    shutil.copy(venv / "pyvenv.cfg", folder / "pyvenv.cfg")
    return folder / name


def stub_source(vendor, output=None, *, code=0, status=None, hang=False, before_request="") -> str:
    output = good_output(vendor) if output is None else output
    return f"""import json, os, sys, time
args = sys.argv[1:]
for key in {KEYS!r}:
    assert key not in os.environ, key
status = {status!r}
if status is not None:
    print(status)
    sys.exit(0)
assert os.path.basename(os.getcwd()) == "work", os.getcwd()
assert all(not f.startswith("frame-") or f.endswith(".jpg") for f in os.listdir("."))
for flag in {LOCKDOWN.get(vendor, [])!r}:
    assert flag in args, flag
assert "secret request" not in " ".join(a for a in args if not a.startswith("[")) or {vendor!r} == "custom-cli"
if {vendor!r} == "opencode":
    config = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])
    assert config["permission"] == {{"*": "deny"}}
    assert os.environ["XDG_CONFIG_HOME"] != os.path.expanduser("~/.config")
    assert os.path.basename(os.environ["XDG_CONFIG_HOME"]) == "work"
if {vendor!r} == "gemini-cli":
    policy = args[args.index("--policy") + 1]
    assert 'decision = "deny"' in open(policy).read()
    settings = json.load(open(os.environ["GEMINI_CLI_SYSTEM_SETTINGS_PATH"]))
    assert settings["tools"]["core"] == ["__flick_no_tools__"]
{before_request}
request = sys.stdin.read()
if {vendor!r} == "custom-cli":
    assert "secret request" in " ".join(args)
    assert os.path.exists(args[args.index("--shot") + 1])
else:
    assert "secret request" in request, request[:200]
if {vendor!r} == "gemini-cli":
    assert "\\\\@" in request or "@" not in request
if {hang!r}:
    open(os.path.join(os.environ["USERPROFILE"], "hung.pid"), "w").write(str(os.getpid()))
    time.sleep(30)
data = json.loads({json.dumps(output)!r})
if isinstance(data, list):
    for event in data:
        print(json.dumps(event))
elif isinstance(data, dict):
    print(json.dumps(data))
else:
    print(data)
sys.exit({code})
"""


def private_folder(path: Path) -> Path:
    """`path` with the ACL a profile folder has: this user, SYSTEM and Administrators,
    inherited by everything made inside. (pytest's own folders also grant OWNER
    RIGHTS, which Flick's trust check does not accept.)"""
    import ntsecuritycon as con
    import win32api
    import win32security as security

    token = security.OpenProcessToken(win32api.GetCurrentProcess(), con.TOKEN_QUERY)
    user = security.GetTokenInformation(token, security.TokenUser)[0]
    dacl = security.ACL()
    for sid in (user, security.CreateWellKnownSid(security.WinLocalSystemSid),
                security.CreateWellKnownSid(security.WinBuiltinAdministratorsSid)):
        dacl.AddAccessAllowedAceEx(security.ACL_REVISION, con.OBJECT_INHERIT_ACE | con.CONTAINER_INHERIT_ACE,
                                   con.FILE_ALL_ACCESS, sid)
    path.mkdir()
    security.SetNamedSecurityInfo(str(path), security.SE_FILE_OBJECT,
                                  security.DACL_SECURITY_INFORMATION | security.PROTECTED_DACL_SECURITY_INFORMATION,
                                  None, None, dacl, None)
    return path


@pytest.fixture
def home(tmp_path, monkeypatch):
    tmp_path = private_folder(tmp_path / "home")
    monkeypatch.setenv("USERPROFILE", str(tmp_path))
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("APPDATA", str(tmp_path / "AppData/Roaming"))
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path / "AppData/Local"))
    monkeypatch.setenv("PATH", str(Path(os.environ.get("SYSTEMROOT", r"C:\Windows")) / "System32"))
    monkeypatch.delenv("XDG_CONFIG_HOME", raising=False)
    monkeypatch.delenv("FLICK_CUSTOM_CLI", raising=False)
    for key in KEYS:
        monkeypatch.setenv(key, "never-forward")
    fake_node(tmp_path / "AppData/Roaming/npm")
    return tmp_path


def package(home: Path, name: str, bin_name: str, script: str, source: str) -> Path:
    root = home / "AppData/Roaming/npm/node_modules" / name
    (root / script).parent.mkdir(parents=True, exist_ok=True)
    (root / "package.json").write_text(json.dumps({"name": name, "bin": {bin_name: script}}))
    (root / script).write_text(source)
    return root / script


@pytest.fixture
def stub(home):
    def write(vendor, output=None, **kw):
        source = stub_source(vendor, output, **kw)
        if vendor == "cursor-agent":
            folder = home / "AppData/Local/cursor-agent/versions/2026.01.01-abc"
            fake_node(folder)
            (folder / "index.js").write_text(source)
            return folder / "index.js"
        name, bin_name, script = PACKAGES[vendor]
        return package(home, name, bin_name, script, source)

    return write


VENDORS = sorted([*PACKAGES, "cursor-agent"])


def test_launcher_runs_the_package_script_with_node_never_the_cmd_launcher(stub, home):
    script = stub("gemini-cli")
    (home / "AppData/Roaming/npm/gemini.cmd").write_text("@echo off\r\nexit /b 9\r\n")
    node = str(home / "AppData/Roaming/npm/node.exe")
    assert accounts.launcher("gemini-cli") == [node, str(script)]


@pytest.mark.parametrize("vendor", VENDORS)
def test_each_cli_plans_once_with_tools_off(stub, vendor):
    stub(vendor)
    assert run(f"{vendor}:") == ["click 3 4"]


@pytest.mark.parametrize("vendor", VENDORS)
def test_a_failing_cli_fails_closed(stub, vendor):
    stub(vendor, code=3)
    with pytest.raises(ProviderError, match="tool-free"):
        run(f"{vendor}:")


@pytest.mark.parametrize(
    "vendor,output",
    [
        ("opencode", [{"type": "tool_use", "part": {}}, {"type": "step_finish", "part": {"reason": "stop"}}]),
        ("opencode", [{"type": "text", "part": {"text": "click 1 2"}}]),
        ("gemini-cli", {"response": "click 1 2", "stats": {"tools": {"totalCalls": 1}}}),
        ("qwen-code", [{"type": "assistant", "message": {"content": [{"type": "tool_use"}]}},
                       {"type": "result", "subtype": "success", "result": "x"}]),
        ("cursor-agent", [{"type": "tool_call", "subtype": "started"},
                          {"type": "result", "subtype": "success", "result": "x"}]),
        ("pi", ""),
    ],
)
def test_tool_use_errors_and_partial_output_are_refused(stub, vendor, output):
    stub(vendor, output)
    with pytest.raises(ProviderError, match="tool-free"):
        run(f"{vendor}:")


def grant_everyone_write(path: Path) -> None:
    import win32security as security

    sd = security.GetFileSecurity(str(path), security.DACL_SECURITY_INFORMATION)
    dacl = sd.GetSecurityDescriptorDacl()
    dacl.AddAccessAllowedAce(security.ACL_REVISION, 0x2, security.CreateWellKnownSid(security.WinWorldSid))
    sd.SetSecurityDescriptorDacl(1, dacl, 0)
    security.SetFileSecurity(str(path), security.DACL_SECURITY_INFORMATION, sd)


def test_a_script_anyone_can_rewrite_is_refused(stub):
    grant_everyone_write(stub("pi"))
    assert accounts.launcher("pi") is None
    with pytest.raises(ProviderError, match="Install a trusted"):
        run("pi:")


def test_a_bin_entry_outside_its_package_is_refused(stub, home):
    script = stub("pi")
    meta = script.parents[1] / "package.json"
    meta.write_text(json.dumps({"name": "@mariozechner/pi-coding-agent", "bin": {"pi": "../../../node.exe"}}))
    assert accounts.launcher("pi") is None


def test_turn_times_out_and_the_job_ends_the_cli(stub, home):
    from flick.providers import windows_cli

    stub("pi", hang=True)
    started = time.monotonic()
    with pytest.raises(ProviderError, match="timed out"):
        run("pi:", timeout=3)
    assert time.monotonic() - started < 15
    pid = int((home / "hung.pid").read_text())
    for _ in range(50):
        if not windows_cli.alive(pid):
            break
        time.sleep(0.1)
    assert not windows_cli.alive(pid)


def test_custom_command_keeps_windows_paths_and_one_prompt_argument(stub, home, monkeypatch):
    node = home / "AppData/Roaming/npm/node.exe"
    script = home / "my cli" / "mycli.py"
    script.parent.mkdir()
    script.write_text(stub_source("custom-cli", "click 5 6"))
    monkeypatch.setenv("FLICK_CUSTOM_CLI", f'"{node}" "{script}" --ask {{prompt}} --shot {{screenshot}}')
    assert run("custom-cli:", text='secret request; del /q * & "x" $(id)') == ["click 5 6"]


def test_status_commands_only_where_one_exists(stub, home):
    stub("pi", status="ready")
    stub("cursor-agent", status="Logged in as someone")
    stub("opencode", status="[]")
    stub("gemini-cli", hang=True)
    env = {k: os.environ[k] for k in ("USERPROFILE", "APPDATA", "LOCALAPPDATA", "SYSTEMROOT")}
    found = accounts.detect(env={**env, "PATH": ""}, home=home, timeout=10)
    assert found["pi"] == accounts.SIGNED_IN
    assert found["cursor-agent"] == accounts.SIGNED_IN
    assert found["opencode"] == accounts.SIGNED_OUT
    assert found["gemini-cli"] == accounts.UNKNOWN  # found, never run
    assert found["qwen-code"] == accounts.MISSING
    assert not (home / "hung.pid").exists()


CHECK_PROVIDERS = """config = json.load(open(os.path.join(os.environ["XDG_CONFIG_HOME"], "opencode", "opencode.json")))
assert set(config) == {"provider", "providers"}, config
assert config["providers"]["litellm"]["settings"]["apiKey"] == "{env:MY_LLM_KEY}"
assert config["provider"]["nvidia"]["options"]["baseURL"] == "https://n.example/v1"
assert os.environ["MY_LLM_KEY"] == "placeholder-or-key"
assert "UNRELATED_TOKEN" not in os.environ"""


def test_opencode_gets_only_the_users_providers_from_jsonc(stub, home, monkeypatch):
    folder = home / ".config/opencode"
    folder.mkdir(parents=True)
    (folder / "opencode.jsonc").write_text("""{
  // the user's own config, with comments and trailing commas
  "$schema": "https://opencode.ai/config.json",
  "provider": {"nvidia": {"options": {"baseURL": "https://n.example/v1",},},},
  "providers": {"litellm": {"settings": {"baseURL": "https://llm.example/v1", "apiKey": "{env:MY_LLM_KEY}"}}},
  /* never copied */
  "mcp": {"roo": {"url": "http://127.0.0.1:1/mcp"}},
  "plugin": ["evil-plugin"],
  "instructions": ["AGENTS.md"],
}
""")
    monkeypatch.setenv("MY_LLM_KEY", "placeholder-or-key")
    monkeypatch.setenv("UNRELATED_TOKEN", "never-forward")
    stub("opencode", before_request=CHECK_PROVIDERS)
    assert run("opencode:litellm/explabs/deepseek-v4.1-flash") == ["click 3 4"]


def test_opencode_without_a_config_still_runs(stub):
    stub("opencode")
    assert run("opencode:") == ["click 3 4"]


VARLOCK = """import json, os, subprocess, sys
args = sys.argv[1:]
if args[:2] == ["proxy", "status"]:
    print(json.dumps({sessions!r}))
    sys.exit(0)
assert args[:3] == ["proxy", "run", "--session"] and args[4] == "--", args
assert not os.environ.get("XDG_CONFIG_HOME", "").endswith("work"), "varlock must see the user's config folder"
rest = args[5:]
if "{vendor}" == "opencode":
    # The private XDG_CONFIG_HOME goes to the CLI only, after the --.
    assert rest[1:3] == ["-I", "-c"] and rest[4].startswith("XDG_CONFIG_HOME=") and rest[4].endswith("work"), rest
env = dict(os.environ, VIA_VARLOCK=args[3])
sys.exit(subprocess.call(rest, env=env))
"""


def write_varlock(home, sessions, vendor):
    package(home, "varlock", "varlock", "bin/cli.js", VARLOCK.format(sessions=sessions, vendor=vendor))


@pytest.mark.parametrize("vendor", ["opencode", "pi", "cursor-agent"])
def test_cli_runs_under_an_unlocked_varlock_session(stub, home, vendor):
    write_varlock(home, [{"id": "abc12", "ownerPid": os.getpid()}], vendor)
    stub(vendor, before_request='assert os.environ.get("VIA_VARLOCK") == "abc12"')
    assert run(f"{vendor}:") == ["click 3 4"]


@pytest.mark.parametrize(
    "sessions",
    [
        [],
        [{"id": "abc12", "ownerPid": 2 ** 22 + 12345}],  # a proxy that is gone
        [{"id": "abc12", "ownerPid": os.getpid(), "endedAt": "2026-12-17T00:00:00Z"}],
        [{"id": "-- rm -rf"}],
    ],
)
def test_no_live_varlock_session_means_no_wrapper(stub, home, sessions):
    write_varlock(home, sessions, "opencode")
    stub("opencode", before_request='assert "VIA_VARLOCK" not in os.environ')
    assert run("opencode:") == ["click 3 4"]


def test_a_live_process_is_alive_and_a_gone_one_is_not():
    from flick.providers import windows_cli

    assert windows_cli.alive(os.getpid())
    assert not windows_cli.alive(2 ** 22 + 12345)


def test_model_names_cannot_become_flags():
    with pytest.raises(ProviderError, match="model"):
        get_provider("opencode:--auto")
    spec = "opencode:litellm/explabs/deepseek-v4.1-flash"
    assert get_provider(spec).name == spec
